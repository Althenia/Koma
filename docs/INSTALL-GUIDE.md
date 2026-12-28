# Koma Installation, Upgrade, and Recovery Guide

## Requirements

- Windows 10 or Windows 11 (x64)
- Microsoft Edge WebView2 Runtime (only needed for in-app ExHentai and nhentai sign-in; installed by default on Windows 11)

No Rust toolchain, Python runtime, or local server is needed.

## Install

1. Download `Koma-Setup-0.1.0-x64.exe` and `SHA256SUMS.txt` from the private `Althenia/Koma` release.
2. Verify the download hash in PowerShell:
   ```powershell
   Get-FileHash .\Koma-Setup-0.1.0-x64.exe -Algorithm SHA256
   ```
3. Run `Koma-Setup-0.1.0-x64.exe` and follow the setup wizard. By default it installs per-user under `%LOCALAPPDATA%\Programs\Koma` without requiring administrator rights.
4. For unattended installation:
   ```powershell
   .\Koma-Setup-0.1.0-x64.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
   ```
5. Launch **Koma** from the Start menu.

## Optional: Trusting the Self-Signed Certificate

Builds are signed with a self-signed Authenticode certificate (`CN=Koma Self-Signed, O=Althenia`, SHA1 `A620B520F0ED826B1109A289F03D6A87E691C677`). Windows SmartScreen will warn on first launch unless you trust `Koma-SelfSigned.cer`:

1. Right-click `Koma-SelfSigned.cer` and choose **Install Certificate**.
2. Choose **Current User** -> **Place all certificates in the following store** -> **Trusted Root Certification Authorities**.

## Upgrade and Recovery

- Run the newer `Koma-Setup-<version>-x64.exe` over an existing installation. Setup closes running Koma processes and preserves your library, settings, reading progress, saved searches, and downloaded archives in `%LOCALAPPDATA%\Koma`.
- Running an older installer over a newer version is blocked automatically to prevent schema or data corruption.
- If an upgrade is interrupted, re-run the same installer to repair binaries in place.

## Uninstall and Data Removal

Uninstall Koma from **Settings -> Apps -> Installed apps** or the **Uninstall Koma** Start menu shortcut. Uninstalling removes only application binaries, shortcuts, and installer registry entries.

Your personal data is preserved at `%LOCALAPPDATA%\Koma`, and saved sign-in sessions remain in Windows Credential Manager. To remove all local data explicitly:

1. In Koma Settings, click **Forget** for each signed-in provider (or delete `koma` entries in Windows Credential Manager).
2. Delete `%LOCALAPPDATA%\Koma`.

## Common Issues

| Issue | Cause | Fix |
| --- | --- | --- |
| SmartScreen blocks setup or launch | Self-signed certificate not yet trusted | Import `Koma-SelfSigned.cer` into Current User Trusted Root CA, or click **More info -> Run anyway** |
| Sign-in window fails to open | Edge WebView2 Runtime missing | Install the official Evergreen WebView2 Runtime from Microsoft (`https://go.microsoft.com/fwlink/p/?LinkId=2124703`) |
| Installer refuses to proceed | Newer version already installed | Keep the newer version, or uninstall it explicitly before installing an older build |
| Offline gallery fails to open | Incomplete transfer or moved file | Re-download from Discover; Koma never overwrites completed ZIP archives |
