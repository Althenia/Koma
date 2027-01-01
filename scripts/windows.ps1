param(
    [string]$Version = '',
    [string]$Commit = '',
    [string]$SignPfx = '',
    [string]$SignPasswordFile = '',
    [string]$ExpectedThumbprint = '',
    [string]$FrameworkDir = '',
    [string]$InnoCompiler = '',
    [switch]$SkipInstaller
)

$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath (Split-Path $PSScriptRoot -Parent)
$target = 'x86_64-pc-windows-msvc'
$windowsHost = $env:OS -eq 'Windows_NT'
if (-not $windowsHost) {
    if ($SignPfx) { throw 'Authenticode signing requires Windows' }
    if (-not $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER) { throw 'Set CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER to run Windows tests and Koma' }
    if (-not $FrameworkDir) { throw 'Provide -FrameworkDir with the .NET Framework 4.8 reference assemblies' }
    $FrameworkDir = (Resolve-Path -LiteralPath $FrameworkDir).Path
    $compiler = (Get-Command csc -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
    Write-Host "Running Windows x64 tests via $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER"
} else {
    $compiler = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
}
if ($SkipInstaller) { Write-Host 'Installer excluded by -SkipInstaller' }

$manifest = Get-Content Cargo.toml -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?)"') { throw 'Expected a workspace version such as 1.2.3 or 1.2.3-alpha.1' }
if ($Version -and $Version -ne $Matches[1]) { throw 'Version must match Cargo.toml' }
$Version = $Matches[1]
$numbers = ($Version -split '-')[0]
if (-not $Commit) {
    $gitSha = (& git rev-parse --short=12 HEAD 2>$null)
    if ($LASTEXITCODE -eq 0 -and $gitSha) {
        $Commit = $gitSha.Trim()
    } else {
        $Commit = 'unknown'
    }
}
if ($Commit -notmatch '\A(?:[a-f0-9]{7,40}|unknown)\z') { throw 'Expected a git commit hash' }
if ($SignPfx -and -not $ExpectedThumbprint) { throw 'ExpectedThumbprint is required for a signed release' }
if (($ExpectedThumbprint -or $SignPasswordFile) -and -not $SignPfx) { throw 'SignPfx is required to sign' }
$env:KOMA_GIT_SHA = $Commit

function Invoke-Cargo {
    param([string[]]$CargoArgs)
    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) { throw "cargo $CargoArgs failed" }
}

$script:SignCert = $null
$secPass = $null

function Sign-Binary {
    param([string]$Path)
    Set-AuthenticodeSignature -LiteralPath $Path -Certificate $script:SignCert -HashAlgorithm SHA256 -TimestampServer 'http://timestamp.digicert.com' | Out-Null
    $check = Get-AuthenticodeSignature -LiteralPath $Path
    if ($check.Status -ne 'Valid' -or -not $check.TimeStamperCertificate -or $check.SignerCertificate.Thumbprint -ne $script:SignCert.Thumbprint) {
        throw "Authenticode signing failed for $Path (Status=$($check.Status): $($check.StatusMessage))"
    }
    if ($ExpectedThumbprint -and $check.SignerCertificate.Thumbprint -ne $ExpectedThumbprint) {
        throw "Unexpected signer thumbprint $($check.SignerCertificate.Thumbprint) on $Path"
    }
    Write-Host "Signed $Path => Status=$($check.Status) Thumbprint=$($check.SignerCertificate.Thumbprint) Timestamp=$($check.TimeStamperCertificate.Subject)"
}

Invoke-Cargo @('fmt', '--all', '--', '--check')
Invoke-Cargo @('clippy', '--workspace', '--all-targets', '--target', $target, '--locked', '--', '-D', 'warnings')
Invoke-Cargo @('test', '--workspace', '--target', $target, '--locked', '--no-fail-fast')
$targetFlags = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
try {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "$targetFlags -C target-feature=+crt-static".Trim()
    Invoke-Cargo @('build', '--release', '--target', $target, '--locked', '-p', 'koma-desktop')
} finally {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $targetFlags
}

$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$out = (Resolve-Path -LiteralPath $targetDir).Path
$work = Join-Path $out ([guid]::NewGuid().ToString())
New-Item -Path $work -ItemType Directory | Out-Null
try {
    $dir = Join-Path $work 'portable'
    $login = Join-Path $dir 'login'
    $docs = Join-Path $dir 'docs'
    $release = Join-Path $work 'release'
    New-Item -Path $login,$docs,$release -ItemType Directory -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $out "$target/release/koma-desktop.exe") -Destination (Join-Path $dir 'Koma.exe')
    Copy-Item -LiteralPath 'LICENSE','NOTICE','docs/GPUI-LICENSE','docs/INSTALL-GUIDE.md','docs/LICENSES.md','apps/desktop/assets/fonts/OFL.txt','apps/desktop/assets/fonts/OFL-Fraunces.txt','apps/desktop/assets/fonts/OFL-NotoSansCJK.txt' -Destination $docs
    $zip = Join-Path $work 'webview.zip'
    $webviewVersion = '1.0.3537.50'
    Invoke-WebRequest -UseBasicParsing "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/$webviewVersion/microsoft.web.webview2.$webviewVersion.nupkg" -OutFile $zip
    if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne '5ea526bbd728adda0da4d31219267e96460494a427e4894c4e09d9f320f4b9aa') { throw 'Unexpected WebView2 SDK hash' }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $sdk = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        foreach ($path in @(
            'lib/net462/Microsoft.Web.WebView2.Core.dll',
            'lib/net462/Microsoft.Web.WebView2.WinForms.dll',
            'runtimes/win-x64/native/WebView2Loader.dll',
            'LICENSE.txt', 'NOTICE.txt'
        )) {
            $item = $sdk.GetEntry($path)
            if (-not $item) { throw "Missing SDK file $path" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($item, (Join-Path $login $item.Name))
        }
    } finally { $sdk.Dispose() }

    $metadata = Join-Path $work 'AssemblyInfo.cs'
    @"
    using System.Reflection;
    [assembly: AssemblyTitle("Koma Sign-in")]
    [assembly: AssemblyCompany("Althenia")]
    [assembly: AssemblyProduct("Koma")]
    [assembly: AssemblyVersion("$numbers.0")]
    [assembly: AssemblyFileVersion("$numbers.0")]
    [assembly: AssemblyInformationalVersion("$Version")]
"@ | Set-Content -LiteralPath $metadata -Encoding ASCII
    $icon = Join-Path (Get-Location) 'apps/desktop/assets/brand/koma.ico'
    $signInOut = Join-Path $login 'SignIn.exe'
    $signInSrc = Join-Path (Get-Location) 'apps/desktop/SignIn.cs'
    $compilerArgs = @(
        '-nologo', '-target:winexe', '-platform:x64', '-codepage:65001',
        "-win32icon:$icon", "-out:$signInOut", "-lib:$login",
        '-resource:apps/desktop/assets/brand/lockup-light.png,light.png',
        '-resource:apps/desktop/assets/brand/lockup-dark.png,dark.png',
        '-resource:apps/desktop/assets/fonts/GeistPixelSquare.ttf,pixel.ttf',
        '-reference:System.Web.Extensions.dll', '-reference:System.Windows.Forms.dll',
        '-reference:System.Drawing.dll', '-reference:Microsoft.Web.WebView2.Core.dll',
        '-reference:Microsoft.Web.WebView2.WinForms.dll'
    )
    if ($FrameworkDir) {
        $compilerArgs += @('-nostdlib+', "-lib:$FrameworkDir", '-reference:mscorlib.dll', '-reference:System.dll', '-reference:System.Core.dll')
    }
    & $compiler @compilerArgs $signInSrc $metadata
    if ($LASTEXITCODE -ne 0) { throw 'Sign-in helper compilation failed' }

    $doSign = $false
    if ($SignPfx) {
        if (-not $SignPasswordFile -or -not (Test-Path -LiteralPath $SignPasswordFile)) {
            throw 'SignPasswordFile is required when SignPfx is provided'
        }
        $pass = (Get-Content -LiteralPath $SignPasswordFile -Raw).TrimEnd("`r", "`n")
        $secPass = ConvertTo-SecureString $pass -AsPlainText -Force
        $pass = $null
        $script:SignCert = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new(
            (Resolve-Path -LiteralPath $SignPfx).Path, $secPass,
            [System.Security.Cryptography.X509Certificates.X509KeyStorageFlags]::DefaultKeySet
        )
        if ($ExpectedThumbprint -and $script:SignCert.Thumbprint -ne $ExpectedThumbprint) { throw 'Unexpected signing certificate' }
        $doSign = $true
        Sign-Binary -Path (Join-Path $dir 'Koma.exe')
        Sign-Binary -Path (Join-Path $login 'SignIn.exe')
    }

    $portableZip = Join-Path $release 'Koma-x64.zip'
    $archive = [IO.Compression.ZipFile]::Open($portableZip, 'Create')
    try {
        foreach ($item in (Get-ChildItem -LiteralPath $dir -Recurse -File | Sort-Object FullName)) {
            $name = $item.FullName.Substring($dir.Length + 1).Replace('\', '/')
            $entry = $archive.CreateEntry($name)
            $entry.LastWriteTime = [datetimeoffset]'2000-01-01T00:00:00Z'
            $stream = $entry.Open()
            try {
                $source = $item.OpenRead()
                try { $source.CopyTo($stream) } finally { $source.Dispose() }
            } finally { $stream.Dispose() }
        }
    } finally { $archive.Dispose() }

    $artifacts = @($portableZip)

    if (-not $SkipInstaller) {
        $iscc = $InnoCompiler
        if (-not $iscc) { $iscc = Get-Command iscc.exe -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source }
        if (-not $iscc -and $windowsHost) {
            foreach ($cand in @(
                "$env:ProgramFiles\Inno Setup 7\ISCC.exe",
                "${env:ProgramFiles(x86)}\Inno Setup 7\ISCC.exe",
                "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
                "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
                "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
            )) {
                if (Test-Path $cand) { $iscc = $cand; break }
            }
        }
        if (-not $iscc) { throw 'Inno Setup (ISCC.exe) not found' }
        $installerBase = "Koma-Setup-$Version-x64"
        $installerPath = Join-Path $release "$installerBase.exe"
        $issPath = Join-Path (Get-Location) 'installer/koma.iss'
        $repo = (Get-Location).Path
        $source = $dir
        $destination = $release
        if (-not $windowsHost) {
            $source = 'Z:' + $source.Replace('/', '\')
            $repo = 'Z:' + $repo.Replace('/', '\')
            $destination = 'Z:' + $destination.Replace('/', '\')
            $issPath = 'Z:' + $issPath.Replace('/', '\')
        }
        $setupArgs = @("/DMyAppVersion=$Version", "/DMyAppNumbers=$numbers", "/DMyAppCommit=$Commit", "/DMySourceDir=$source",
            "/DMyRepoDir=$repo", "/DMyOutputDir=$destination", "/DMyOutputBaseFilename=$installerBase", $issPath)
        if ($windowsHost) {
            & $iscc @setupArgs
        } else {
            $runner = @($env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER.Trim() -split '\s+')
            $runnerArgs = @($runner | Select-Object -Skip 1)
            & ($runner[0]) @runnerArgs $iscc @setupArgs
        }
        if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed' }
        if ($doSign) {
            Sign-Binary -Path $installerPath
        }
        $artifacts += $installerPath
    }

    $sbomPath = Join-Path $release "Koma-$Version-sbom.cdx.json"
    $lockLines = Get-Content Cargo.lock
    $components = New-Object System.Collections.ArrayList
    $curName = $null; $curVer = $null
    foreach ($line in $lockLines) {
        if ($line -eq '[[package]]') {
            if ($curName -and $curVer) {
                [void]$components.Add([ordered]@{ type = 'library'; name = $curName; version = $curVer; purl = "pkg:cargo/$curName@$curVer" })
            }
            $curName = $null; $curVer = $null
        } elseif ($line -match '^name = "([^"]+)"') {
            $curName = $matches[1]
        } elseif ($line -match '^version = "([^"]+)"') {
            $curVer = $matches[1]
        }
    }
    if ($curName -and $curVer) {
        [void]$components.Add([ordered]@{ type = 'library'; name = $curName; version = $curVer; purl = "pkg:cargo/$curName@$curVer" })
    }
    [void]$components.Add([ordered]@{ type = 'library'; name = 'Microsoft.Web.WebView2'; version = $webviewVersion; purl = "pkg:nuget/Microsoft.Web.WebView2@$webviewVersion" })

    foreach ($font in 'Fraunces.ttf', 'Geist-Regular.ttf', 'Geist-SemiBold.ttf', 'GeistPixelSquare.ttf', 'NotoSansCJKsc-Regular.otf') {
        $hash = (Get-FileHash -LiteralPath "apps/desktop/assets/fonts/$font" -Algorithm SHA256).Hash.ToLowerInvariant()
        [void]$components.Add([ordered]@{
            type = 'file'
            name = $font
            hashes = @(@{ alg = 'SHA-256'; content = $hash })
            licenses = @(@{ license = @{ id = 'OFL-1.1' } })
        })
    }
    $sbom = [ordered]@{
        bomFormat = 'CycloneDX'
        specVersion = '1.5'
        version = 1
        metadata = [ordered]@{
            timestamp = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
            component = [ordered]@{
                type = 'application'
                name = 'Koma'
                version = "$Version+$Commit"
            }
        }
        components = $components
    }
    [IO.File]::WriteAllText($sbomPath, ($sbom | ConvertTo-Json -Depth 8))
    $artifacts += $sbomPath

    $sumsPath = Join-Path $release 'SHA256SUMS.txt'
    $sumLines = foreach ($a in $artifacts) {
        $h = (Get-FileHash -LiteralPath $a -Algorithm SHA256).Hash.ToLowerInvariant()
        "$h  $(Split-Path $a -Leaf)"
    }
    Set-Content -LiteralPath $sumsPath -Value $sumLines -Encoding Ascii
    & (Join-Path $PSScriptRoot 'package_test.ps1') -Artifacts $release -Version $Version -Commit $Commit -SkipInstaller:$SkipInstaller
    foreach ($file in ($artifacts + $sumsPath)) {
        Move-Item -LiteralPath $file -Destination $out -Force
    }
} finally {
    if ($script:SignCert) { $script:SignCert.Dispose() }
    if ($secPass) { $secPass.Dispose() }
    Remove-Item -LiteralPath $work -Recurse -Force
}
