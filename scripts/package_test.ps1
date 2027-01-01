param([string]$Artifacts, [string]$Version, [string]$Commit, [switch]$SkipInstaller)

$ErrorActionPreference = 'Stop'
$numbers = ($Version -split '-')[0]
Add-Type -AssemblyName System.IO.Compression.FileSystem
$windowsHost = $env:OS -eq 'Windows_NT'
if ($windowsHost) {
    Add-Type -AssemblyName System.Drawing
} else {
    if (-not $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER) { throw 'Set a Cargo runner to execute the packaged Windows binary' }
    Write-Host 'Checking PE resources directly; Windows shell icon extraction requires a Windows host.'
}
$iconPath = Join-Path $PSScriptRoot '../apps/desktop/assets/brand/koma.ico'
$expected = @(
    'Koma.exe', 'login/SignIn.exe', 'login/Microsoft.Web.WebView2.Core.dll',
    'login/Microsoft.Web.WebView2.WinForms.dll', 'login/WebView2Loader.dll',
    'login/LICENSE.txt', 'login/NOTICE.txt', 'docs/GPUI-LICENSE', 'docs/OFL.txt', 'docs/OFL-Fraunces.txt', 'docs/OFL-NotoSansCJK.txt',
    'docs/INSTALL-GUIDE.md', 'docs/LICENSES.md', 'docs/LICENSE', 'docs/NOTICE'
)
$sbom = "Koma-$Version-sbom.cdx.json"
$setup = "Koma-Setup-$Version-x64.exe"
$files = @('Koma-x64.zip', $sbom)
if (-not $SkipInstaller) { $files += $setup }
$lines = foreach ($name in $files) {
    $hash = (Get-FileHash -LiteralPath (Join-Path $Artifacts $name) -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $name"
}
if (Compare-Object $lines (Get-Content -LiteralPath (Join-Path $Artifacts 'SHA256SUMS.txt')) -CaseSensitive) {
    throw 'Release checksums differ from the artifacts'
}
$bom = Get-Content -Raw -LiteralPath (Join-Path $Artifacts $sbom) | ConvertFrom-Json
if ($bom.bomFormat -ne 'CycloneDX' -or $bom.specVersion -ne '1.5' -or
    $bom.metadata.component.name -cne 'Koma' -or $bom.metadata.component.version -cne "$Version+$Commit") {
    throw 'Invalid Koma SBOM identity'
}
foreach ($name in 'gpui', 'Microsoft.Web.WebView2', 'Fraunces.ttf', 'Geist-Regular.ttf', 'Geist-SemiBold.ttf', 'GeistPixelSquare.ttf', 'NotoSansCJKsc-Regular.otf') {
    if ($name -cnotin $bom.components.name) { throw "Missing SBOM component $name" }
}

function Assert-Embedded($Executable, $Assets) {
    $binary = [Text.Encoding]::GetEncoding(28591)
    $image = $binary.GetString([IO.File]::ReadAllBytes($Executable))
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
    $registry = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath((Join-Path $cargoHome 'registry/src'))
    foreach ($root in $registry, (Split-Path $PSScriptRoot -Parent)) {
        foreach ($prefix in @($root, $root.Replace('\', '/')) | Select-Object -Unique) {
            if ($image.Contains($binary.GetString([Text.Encoding]::UTF8.GetBytes($prefix)))) {
                throw "Local build path in $(Split-Path $Executable -Leaf)"
            }
        }
    }
    foreach ($asset in $Assets) {
        $path = Join-Path $PSScriptRoot "../apps/desktop/assets/$asset"
        $bytes = [IO.File]::ReadAllBytes($path)
        $pattern = $binary.GetString($bytes)
        if (-not $bytes.Length -or -not $image.Contains($pattern)) { throw "Missing or changed $asset in $Executable" }
    }
}

function Read-Resource($Pe, $Type, $Id) {
    $root = $Pe.PEHeaders.PEHeader.ResourceTableDirectory
    $section = $Pe.GetSectionData($root.RelativeVirtualAddress)
    $offset = 0
    foreach ($key in $Type,$Id,$null) {
        $count = $section.GetReader(($offset + 12), 2).ReadUInt16() + $section.GetReader(($offset + 14), 2).ReadUInt16()
        $entry = $offset + 16
        $offset = $null
        for ($i = 0; $i -lt $count; $i++) {
            if ($null -eq $key -or $key -eq $section.GetReader($entry, 4).ReadUInt32()) {
                $offset = $section.GetReader(($entry + 4), 4).ReadUInt32() -band 0x7fffffff
                break
            }
            $entry += 8
        }
        if ($null -eq $offset) { throw "Missing PE resource $Type/$Id" }
    }
    $address = $section.GetReader($offset, 4).ReadInt32()
    $size = $section.GetReader(($offset + 4), 4).ReadInt32()
    return ,($Pe.GetSectionData($address).GetReader().ReadBytes($size))
}

function Assert-PeResources($Path, $Title) {
    $pe = [System.Reflection.PortableExecutable.PEReader]::new([IO.File]::OpenRead($Path))
    try {
        $info = [Text.Encoding]::Unicode.GetString((Read-Resource $pe 16 $null))
        $fields = @{ ProductName = 'Koma'; FileVersion = "$numbers.0" }
        if ($Title) {
            $fields.CompanyName = 'Althenia'
            $fields.FileDescription = $Title
            $fields.ProductVersion = $Version
        }
        $padding = ''
        if (-not $Title) {
            $padding = '[ ]*'
            $fields.CompanyName = 'Althenia'
            $fields.FileDescription = "Koma Windows x64 Installer ($Commit)"
            $fields.ProductVersion = $Version
        }
        foreach ($field in $fields.Keys) {
            $value = [regex]::Escape($fields[$field])
            if ($info -cnotmatch "${field}\x00{1,2}${value}${padding}\x00") { throw "Wrong $field in $Path" }
        }
        $groupId = if ($Title -ceq 'Koma') { 1 } else { $null }
        $group = Read-Resource $pe 14 $groupId
        $ico = [IO.File]::ReadAllBytes($iconPath)
        $count = [BitConverter]::ToUInt16($ico, 4)
        if ([BitConverter]::ToUInt16($group, 4) -ne $count) { throw "Wrong icon count: $Path" }
        for ($i = 0; $i -lt $count; $i++) {
            $id = [BitConverter]::ToUInt16($group, 18 + 14 * $i)
            $bytes = Read-Resource $pe 3 $id
            $size = [BitConverter]::ToInt32($ico, 14 + 16 * $i)
            $start = [BitConverter]::ToInt32($ico, 18 + 16 * $i)
            if ([Convert]::ToBase64String($bytes) -cne [Convert]::ToBase64String($ico, $start, $size)) {
                throw "Wrong icon frame $i in $Path"
            }
        }
    } finally { $pe.Dispose() }
}

function Assert-Executable($Path, $Title) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        if ($reader.ReadUInt16() -ne 0x5a4d) { throw "Not a Windows executable: $Path" }
        $reader.BaseStream.Position = 60
        $header = $reader.ReadUInt32()
        $reader.BaseStream.Position = $header
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) { throw "Not x64: $Path" }
        $reader.BaseStream.Position = $header + 24
        if ($reader.ReadUInt16() -ne 0x20b) { throw "Not PE32+: $Path" }
        $reader.BaseStream.Position = $header + 24 + 68
        if ($reader.ReadUInt16() -ne 2) { throw "Not a Windows GUI application: $Path" }
    } finally { $reader.Dispose() }
    if (-not $windowsHost) {
        Assert-PeResources $Path $Title
        return
    }
    $file = [Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
    if ($file.ProductName -cne 'Koma' -or $file.FileDescription -cne $Title -or $file.CompanyName -cne 'Althenia' -or
        $file.FileVersion -ne "$numbers.0" -or $file.ProductVersion -ne $Version) { throw "Wrong metadata: $Path" }
}

function Get-IconImage($Path) {
    $icon = [Drawing.Icon]::ExtractAssociatedIcon($Path)
    if (-not $icon) { throw "Missing icon: $Path" }
    $bitmap = $icon.ToBitmap()
    $stream = [IO.MemoryStream]::new()
    try {
        $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
        return [Convert]::ToBase64String($stream.ToArray())
    } finally {
        $stream.Dispose()
        $bitmap.Dispose()
        $icon.Dispose()
    }
}

$zip = [IO.Compression.ZipFile]::OpenRead((Join-Path $Artifacts 'Koma-x64.zip'))
$temp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
try {
    if (Compare-Object $expected $zip.Entries.FullName -CaseSensitive) { throw 'Unexpected portable ZIP contents' }
    foreach ($entry in $zip.Entries) {
        if ($entry.Length -le 0) { throw "Empty ZIP entry $($entry.FullName)" }
    }
    [IO.Compression.ZipFileExtensions]::ExtractToDirectory($zip, $temp)
    $desktop = Join-Path $temp 'Koma.exe'
    $helper = Join-Path $temp 'login/SignIn.exe'
    Assert-Executable $desktop 'Koma'
    Assert-Executable $helper 'Koma Sign-in'
    $shared = @('brand/lockup-light.png','brand/lockup-dark.png','fonts/GeistPixelSquare.ttf')
    Assert-Embedded $helper $shared
    Assert-Embedded $desktop @('fonts/Fraunces.ttf', 'fonts/GeistPixelSquare.ttf', 'fonts/Geist-Regular.ttf', 'fonts/Geist-SemiBold.ttf', 'fonts/NotoSansCJKsc-Regular.otf')
    if ($windowsHost) {
        $brand = Get-IconImage $iconPath
        foreach ($binary in $desktop,$helper) {
            if ((Get-IconImage $binary) -cne $brand) { throw "Wrong icon: $binary" }
        }
    }
    if (-not $SkipInstaller) {
        $path = Join-Path $Artifacts $setup
        if ($windowsHost) {
            if ((Get-IconImage $path) -cne $brand) { throw 'Wrong setup icon' }
            $installer = [Diagnostics.FileVersionInfo]::GetVersionInfo($path)
            if ($installer.ProductName.TrimEnd(' ') -cne 'Koma' -or $installer.FileVersion.TrimEnd(' ') -ne "$numbers.0" -or
                $installer.ProductVersion.TrimEnd(' ') -cne $Version -or
                $installer.FileDescription.TrimEnd(' ') -cne "Koma Windows x64 Installer ($Commit)") { throw 'Wrong setup metadata' }
        } else {
            Assert-PeResources $path $null
        }
    }
    Push-Location -LiteralPath $temp
    try {
        if ($windowsHost) {
            $process = Start-Process -FilePath $desktop -ArgumentList '--version-file','version.txt' -WorkingDirectory $temp -Wait -PassThru
            $result = $process.ExitCode
        } else {
            $runner = @($env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER.Trim() -split '\s+')
            $runnerArgs = @($runner | Select-Object -Skip 1)
            & ($runner[0]) @runnerArgs $desktop '--version-file' 'version.txt'
            $result = $LASTEXITCODE
        }
        if ($result -ne 0) { throw "Koma --version-file exited with $result" }
        if ((Get-Content -LiteralPath 'version.txt' -Raw).TrimEnd() -cne "Koma $Version ($Commit) x86_64-pc-windows-msvc") {
            throw 'Packaged version, commit or target differs from release metadata'
        }
        if ($windowsHost) {
            $before = (Get-FileHash -LiteralPath 'version.txt').Hash
            foreach ($arguments in @('--version-file', '--version-file version.txt', '--version-file missing/version.txt')) {
                $test = Start-Process -FilePath $desktop -ArgumentList $arguments -WorkingDirectory $temp -Wait -PassThru
                if ($test.ExitCode -ne 2) { throw 'Koma did not reject a missing, occupied or unwritable version destination' }
            }
            if ((Get-FileHash -LiteralPath 'version.txt').Hash -ne $before) { throw 'Koma changed an existing version file' }
        }
    } finally { Pop-Location }
} finally {
    $zip.Dispose()
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
}
