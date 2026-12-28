# Run from a Windows x64 checkout with MSVC, Windows SDK, and Inno Setup 6 installed.
param(
    [string]$Version = '',
    [string]$Commit = '',
    [string]$SignPfx = '',
    [string]$SignPasswordFile = '',
    [string]$ExpectedThumbprint = '',
    [switch]$SkipInstaller
)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
$target = 'x86_64-pc-windows-msvc'

if (-not $Version) {
    $cargoToml = Get-Content Cargo.toml -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $matches[1]
    } else {
        throw 'Unable to read workspace version from Cargo.toml'
    }
}
if (-not $Commit) {
    $gitSha = (& git rev-parse --short=12 HEAD 2>$null)
    if ($LASTEXITCODE -eq 0 -and $gitSha) {
        $Commit = $gitSha.Trim()
    } else {
        $Commit = 'unknown'
    }
}
$env:KOMA_GIT_SHA = $Commit

function Invoke-Cargo {
    param([string[]]$CargoArgs)
    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) { throw "cargo $CargoArgs failed" }
}

function Find-SignTool {
    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
    if ($cmd) { return $cmd }
    $kitsRoot = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
    if (Test-Path $kitsRoot) {
        $found = Get-ChildItem $kitsRoot -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1 -ExpandProperty FullName
        if ($found) { return $found }
    }
    return $null
}

$script:SignToolPath = $null
$script:SignPassPlain = $null

function Sign-Binary {
    param([string]$Path)
    if (-not $script:SignToolPath) {
        $script:SignToolPath = Find-SignTool
        if (-not $script:SignToolPath) { throw 'signtool.exe not found in PATH or Windows Kits' }
    }
    & $script:SignToolPath sign /fd SHA256 /f $SignPfx /p $script:SignPassPlain /tr 'http://timestamp.digicert.com' /td SHA256 $Path
    if ($LASTEXITCODE -ne 0) {
        & $script:SignToolPath sign /fd SHA256 /f $SignPfx /p $script:SignPassPlain $Path
        if ($LASTEXITCODE -ne 0) { throw "signtool failed for $Path (exit $LASTEXITCODE)" }
    }
    $check = Get-AuthenticodeSignature -FilePath $Path
    if (-not $check.SignerCertificate) {
        throw "Authenticode signing failed for $Path"
    }
    if ($ExpectedThumbprint -and $check.SignerCertificate.Thumbprint -ne $ExpectedThumbprint) {
        throw "Unexpected signer thumbprint $($check.SignerCertificate.Thumbprint) on $Path"
    }
    Write-Host "Signed $Path => Status=$($check.Status) Thumbprint=$($check.SignerCertificate.Thumbprint)"
}

Invoke-Cargo @('fmt', '--all', '--', '--check')
Invoke-Cargo @('clippy', '--workspace', '--all-targets', '--target', $target, '--locked', '--', '-D', 'warnings')
Invoke-Cargo @('test', '--workspace', '--target', $target, '--locked')
Invoke-Cargo @('build', '--release', '--target', $target, '--locked', '-p', 'koma-desktop')

$dir = Join-Path (Get-Location) "target\$target\release"
$login = Join-Path $dir 'login'
New-Item $login -ItemType Directory -Force | Out-Null
$zip = Join-Path (Get-Location) 'target\webview.zip'
$webviewVersion = '1.0.3537.50'
Invoke-WebRequest -UseBasicParsing "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/$webviewVersion/microsoft.web.webview2.$webviewVersion.nupkg" -OutFile $zip
if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne '5ea526bbd728adda0da4d31219267e96460494a427e4894c4e09d9f320f4b9aa') { throw 'Unexpected WebView2 SDK hash' }
Expand-Archive $zip -DestinationPath target\sdk -Force
Copy-Item target\sdk\lib\net462\Microsoft.Web.WebView2.Core.dll,target\sdk\lib\net462\Microsoft.Web.WebView2.WinForms.dll,target\sdk\runtimes\win-x64\native\WebView2Loader.dll,target\sdk\LICENSE.txt,target\sdk\NOTICE.txt $login -Force

$compiler = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
$signInOut = Join-Path $login 'SignIn.exe'
$signInSrc = Join-Path (Get-Location) 'apps\desktop\SignIn.cs'
& $compiler '/nologo' '/target:winexe' '/platform:x64' "/out:$signInOut" "/lib:$login" `
    '/reference:System.Web.Extensions.dll' `
    '/reference:System.Windows.Forms.dll' `
    '/reference:System.Drawing.dll' `
    '/reference:Microsoft.Web.WebView2.Core.dll' `
    '/reference:Microsoft.Web.WebView2.WinForms.dll' `
    $signInSrc
if ($LASTEXITCODE -ne 0) { throw 'Sign-in helper compilation failed' }

$doSign = $false
if ($SignPfx) {
    if (-not $SignPasswordFile -or -not (Test-Path $SignPasswordFile)) {
        throw 'SignPasswordFile is required when SignPfx is provided'
    }
    $script:SignPassPlain = (Get-Content $SignPasswordFile -Raw).Trim()
    $doSign = $true
    Sign-Binary -Path (Join-Path $dir 'koma-desktop.exe')
    Sign-Binary -Path (Join-Path $login 'SignIn.exe')
}

$portableZip = Join-Path (Get-Location) 'target/Koma-x64.zip'
Compress-Archive -Path "$dir/koma-desktop.exe",$login,docs/GPUI-LICENSE,docs/INSTALL-GUIDE.md,docs/LICENSES.md -DestinationPath $portableZip -Force

$artifacts = @($portableZip)

if (-not $SkipInstaller) {
    $iscc = Get-Command iscc.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
    if (-not $iscc) {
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
    $installerPath = Join-Path (Get-Location) "target\$installerBase.exe"
    $issPath = Join-Path (Get-Location) 'installer\koma.iss'
    & $iscc "/DMyAppVersion=$Version" "/DMyAppCommit=$Commit" "/DMySourceDir=$dir" "/DMyRepoDir=$(Get-Location)" "/DMyOutputDir=$(Join-Path (Get-Location) 'target')" "/DMyOutputBaseFilename=$installerBase" $issPath
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed' }
    if ($doSign) {
        Sign-Binary -Path $installerPath
    }
    $artifacts += $installerPath
}

$sbomPath = Join-Path (Get-Location) "target/Koma-$Version-sbom.cdx.json"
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
$sbom | ConvertTo-Json -Depth 6 | Set-Content -Path $sbomPath -Encoding UTF8
$artifacts += $sbomPath

$sumsPath = Join-Path (Get-Location) 'target/SHA256SUMS.txt'
$sumLines = foreach ($a in $artifacts) {
    $h = (Get-FileHash $a -Algorithm SHA256).Hash.ToLowerInvariant()
    "$h  $(Split-Path $a -Leaf)"
}
Set-Content -Path $sumsPath -Value $sumLines -Encoding Ascii
