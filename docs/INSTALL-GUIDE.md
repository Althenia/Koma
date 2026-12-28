# Koma 0.2.0 for Windows x64

On Windows 10 or 11, only sign-in and private provider windows need .NET Framework 4.8 and Microsoft Edge WebView2 Runtime.

## Check the candidate

This build is unsigned. Obtain `SHA256SUMS.txt` through a trusted channel. In PowerShell, hash your download:

```powershell
Get-FileHash .\Koma-Setup-0.2.0-x64.exe -Algorithm SHA256
Get-FileHash .\Koma-x64.zip -Algorithm SHA256
```

Compare the full hash with the matching filename. Stop on a mismatch. A checksum does not establish who built the file. Do not install a certificate or bypass Windows security policy.

## Install or unpack

Run `Koma-Setup-0.2.0-x64.exe` and choose the installation scope. The default is per user under `%LOCALAPPDATA%\Programs\Koma`. Launch Koma from Start. For unattended per-user setup:

```powershell
.\Koma-Setup-0.2.0-x64.exe /CURRENTUSER /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
```

Alternatively, extract all of `Koma-x64.zip` into a fresh folder and open `Koma.exe`. Keep `login` and `docs` beside it. Both versions use the same Windows user’s `%LOCALAPPDATA%\Koma` profile. Opening it again brings its window forward. Close it before starting a different copy.

The installer registers `koma-gallery:` links if the name is free. Choose **Copy Koma link** in a gallery. To open it with the portable app, use Ctrl+L or paste the link into Commands.

## Change the download folder

Finish or cancel queued and paused jobs first. Under Settings → Storage, choose a downloads folder. **Copy and switch** checks the copies and keeps the originals. **Switch only** leaves files behind. Ctrl+Shift+R here restores the default path without deleting files.

## Upgrade and recover

1. In Settings → Backups, choose **Back up all**. Snapshots in `Backups` are readable JSON records, not copies of local books, credentials or device settings.
2. Close Koma. Copy the entire profile and any external book and download folders to safe storage. The default download folder is `%LOCALAPPDATA%\Koma\Downloads`.
3. Run setup in the existing scope and directory. If interrupted, rerun the same installer. Setup blocks downgrades in that scope.
4. To recover records, choose Settings → Backups → Local backups and review the snapshot before applying changes.

If the library cannot load, close Koma and preserve `library.json` before restoring a known good copy. For a newer library format, use a compatible newer Koma. For a damaged file, Settings → Storage → **Start a new library…** → **Keep damaged file and start fresh** saves the original as `library-damaged-*.json`. Downloads stay in place.

## Uninstall

To remove saved access, sign out under Settings → Sources, forget saved proxy credentials under Connection and turn off app lock under Privacy before uninstalling. Uninstall Koma in Windows Settings → Apps or delete the extracted program folder. Neither action clears the profile or Windows Credential Manager. Deleting the profile permanently removes its records, backups and default downloads. Check external folders separately.

| Problem | What to check |
| --- | --- |
| Sign-in won’t open | Check `login\SignIn.exe` and install or update WebView2 Runtime. |
| Offline book missing | Restore the original path or choose Scan again in Storage. |
