param(
    [Parameter(Mandatory)][Alias('Exe','KomaExe')][string]$Koma,
    [Alias('Output','OutDir')][string]$OutputDirectory = (Join-Path $PWD 'desktop-renders')
)

$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne 'Win32NT' -or -not [Environment]::Is64BitProcess -or
    -not [Environment]::UserInteractive -or $env:WINEPREFIX) {
    throw 'Use an interactive x64 Windows desktop with a clean test account.'
}
function Assert-LocalPath([string]$Path) {
    if ($Path -notmatch '^[A-Za-z]:[\\/]' -or [IO.DriveInfo]::new([IO.Path]::GetPathRoot($Path)).DriveType -ne 'Fixed') {
        throw 'Use local fixed storage for the executable, captures and synthetic files.'
    }
}
$exePath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Koma)
Assert-LocalPath $exePath
$binary = Get-Item -LiteralPath $exePath
$version = $binary.VersionInfo
if ($binary.Name -ine 'Koma.exe' -or $version.ProductName -cne 'Koma' -or
    $version.CompanyName -cne 'Althenia' -or $version.FileDescription -cne 'Koma' -or
    $binary.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
    throw 'Supply the installed local Althenia Koma.exe.'
}
if (Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Koma')) {
    throw 'Use a clean Windows test account with no Koma profile or saved accounts.'
}
$dest = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
Assert-LocalPath $dest
if (Test-Path -LiteralPath $dest) {
    throw 'Choose a new local output directory. Existing runs are never replaced.'
}
$framework = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
$metadata = Join-Path $env:WINDIR 'System32\WinMetadata'
# Windows keeps these forwarding assemblies in its own cache, also where no SDK is installed.
$forwarding = 'System.Runtime', 'System.Runtime.InteropServices.WindowsRuntime', 'System.Runtime.InteropServices', 'System.Collections' |
    ForEach-Object { (Get-Item "$env:WINDIR\Microsoft.NET\assembly\GAC_MSIL\$_\v4.0_*\$_.dll" | Select-Object -First 1).FullName }
$references = @(
    'System.Drawing.dll', 'System.Web.Extensions.dll', 'System.IO.Compression.dll',
    "$framework\WPF\WindowsBase.dll", "$framework\WPF\UIAutomationClient.dll", "$framework\WPF\UIAutomationTypes.dll",
    "$metadata\Windows.Foundation.winmd", "$metadata\Windows.Graphics.winmd", "$metadata\Windows.Storage.winmd",
    "$metadata\Windows.System.winmd", "$metadata\Windows.UI.winmd"
) + $forwarding | ForEach-Object { "/reference:$_" }
$work = Join-Path ([IO.Path]::GetTempPath()) ('koma-qa-' + [guid]::NewGuid().ToString('N'))
Assert-LocalPath $work
if ([IO.DriveInfo]::new([IO.Path]::GetPathRoot($work)).DriveFormat -ne 'NTFS') {
    throw 'The pending page test needs a local NTFS temp directory.'
}
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $driver = Join-Path $work 'DesktopTest.exe'
    & "$framework\csc.exe" /nologo /platform:x64 /target:exe "/out:$driver" @references "$PSScriptRoot\desktop_test.cs"
    if ($LASTEXITCODE -ne 0) { throw 'Desktop driver compilation failed.' }
    New-Item -ItemType Directory -Path $dest | Out-Null
    & $driver $binary.FullName $dest $work
    $status = $LASTEXITCODE
    $budget = Join-Path $dest 'budget.json'
    if (Test-Path -LiteralPath $budget) {
        Get-Content -LiteralPath $budget -Raw | ConvertFrom-Json | Select-Object books,usableWindowMs,worstFilterFeedbackMs,worstCachedTurnFeedbackMs,peakWorkingSetBytes,withinBudget
    }
    if ($status -ne 0) { throw "Native desktop checks failed. See $dest" }
    Get-ChildItem -LiteralPath $dest -Filter '*.png' | Sort-Object Name | Select-Object Name,Length
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}
