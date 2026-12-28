# Run from a Windows x64 checkout with MSVC and Windows SDK installed.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
$target = 'x86_64-pc-windows-msvc'
function Invoke-Cargo {
    param([string[]]$CargoArgs)
    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) { throw "cargo $CargoArgs failed" }
}
Invoke-Cargo @('fmt', '--all', '--', '--check')
Invoke-Cargo @('clippy', '--workspace', '--all-targets', '--target', $target, '--locked', '--', '-D', 'warnings')
Invoke-Cargo @('test', '--workspace', '--target', $target, '--locked')
Invoke-Cargo @('build', '--release', '--target', $target, '--locked', '-p', 'koma-desktop')
$dir = Join-Path (Get-Location) "target/$target/release"
$login = Join-Path $dir 'login'
New-Item $login -ItemType Directory -Force | Out-Null
$zip = Join-Path (Get-Location) 'target/webview.zip'
$version = '1.0.3537.50'
Invoke-WebRequest -UseBasicParsing "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/$version/microsoft.web.webview2.$version.nupkg" -OutFile $zip
if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne '5ea526bbd728adda0da4d31219267e96460494a427e4894c4e09d9f320f4b9aa') {throw 'Unexpected WebView2 SDK hash'}
Expand-Archive $zip -DestinationPath target/sdk -Force
Copy-Item target/sdk/lib/net462/Microsoft.Web.WebView2.Core.dll,target/sdk/lib/net462/Microsoft.Web.WebView2.WinForms.dll,target/sdk/runtimes/win-x64/native/WebView2Loader.dll,target/sdk/LICENSE.txt,target/sdk/NOTICE.txt $login -Force
$compiler = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
& $compiler /nologo /target:winexe /platform:x64 "/out:$login/SignIn.exe" "/lib:$login" /reference:System.Web.Extensions.dll,System.Windows.Forms.dll,System.Drawing.dll,Microsoft.Web.WebView2.Core.dll,Microsoft.Web.WebView2.WinForms.dll apps/desktop/SignIn.cs
if ($LASTEXITCODE -ne 0) { throw 'Sign-in helper compilation failed' }
Compress-Archive -Path "$dir/koma-desktop.exe",$login,docs/GPUI-LICENSE -DestinationPath target/Koma-x64.zip -Force
