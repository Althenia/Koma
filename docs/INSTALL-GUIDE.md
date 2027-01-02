# Koma 0.4.0 installation

Download Koma from the project's Releases page. An installed 0.3.0 is not offered this version, so install it by hand once. After that, Koma looks for new versions on GitHub and installs one after you press **Update**.

Koma keeps one profile per user: `%LOCALAPPDATA%\Koma` on Windows and `~/Library/Application Support/Koma` on macOS. The installer and portable copies share it. Close one copy before starting another.

## Check the download

The Windows packages are unsigned. The Mac app is ad hoc signed, not notarized. Compare the full SHA-256 hash of your download with the entry in `SHA256SUMS.txt` on the [release page](https://github.com/Althenia/Koma/releases/tag/v0.4.0). Stop on a mismatch.

```powershell
Get-FileHash .\Koma-Setup-0.4.0-x64.exe -Algorithm SHA256
```

On macOS, use `shasum -a 256 Koma-0.4.0-arm64.dmg`. A checksum does not show who built the file. Do not install a certificate or bypass system security policy.

## Install

**Windows 10 or 11 x64:** run `Koma-Setup-0.4.0-x64.exe`. The default is per user under `%LOCALAPPDATA%\Programs\Koma`. For unattended setup, add `/CURRENTUSER /VERYSILENT /SUPPRESSMSGBOXES /NORESTART`. To run without installing, extract all of `Koma-x64.zip` and keep `login` and `docs` beside `Koma.exe`. Sign-in needs .NET Framework 4.8 and Microsoft Edge WebView2 Runtime.

**macOS 13 or later, Apple silicon:** open the DMG and copy Koma to Applications.

## Upgrade from 0.3.0

1. Close Koma and copy the profile, your download folder and your book folders to safe storage.
2. Install 0.4.0 over the old version.
3. Open Koma. Saved E-Hentai books, reading places, favorites, history, downloads, searches and rules move to ExHentai once. Where both sites had the same book, they merge and the further reading place wins.

Books on ExHentai need an E-Hentai account that may open it. Sign in under Settings → Sites and accounts.

## Add your books

Choose **Import folders** in Library, or drop folders, ZIP or CBZ files on the window. Koma changes nothing in them unless you choose **Copy to the Koma folder**.

## Change the download folder

Finish or cancel queued and paused downloads. Open Settings → Downloads and change **Folder**. **Copy the books too** checks each copy and keeps the old files. **Only new books** leaves the old ones where they are.

## Back up and recover

Open Settings → Storage and backup and choose **Back up**. A backup holds the library, places, searches and rules, not books or passwords. To restore one, look inside it first and choose what comes back.

If the library cannot load, close Koma and copy `library.json`. Then open Settings → Storage and backup → **Start a new library…** → **Keep damaged file and start fresh**. Downloads stay in place.

## Uninstall

Sign out under Settings → Sites and accounts and turn off the app lock under Privacy and lock. Then uninstall Koma in Windows Settings → Apps, or delete the app. The profile and saved passwords stay. Deleting the profile permanently removes its records, backups and default downloads. On macOS it also removes the saved sign-ins and the app lock, which are `sign-ins.json` and `app-lock.json` in that folder.

| Problem | What to check |
| --- | --- |
| Sign-in won't open (Windows) | Check `login\SignIn.exe` and install or update WebView2 Runtime. |
| ExHentai stays closed after sign-in | The E-Hentai account may not have access yet. |
| "Cannot read the app lock" (macOS) | Delete `app-lock.json` in `~/Library/Application Support/Koma`, choose **Try again** and set the lock again. |
| An imported book is missing | Restore its folder or choose **Look again** in Import. |
| A page shows as broken | Import checks each JPEG's header and end. Replace the damaged file. |
| "A newer Koma version saved this library" | Use that newer version or restore your copy of `library.json`. |
| nhentai or ExHentai does not answer | Choose **Try again**. On a direct connection Koma asks Cloudflare or Google DNS over HTTPS when your network cannot find the site. A proxy or host addresses under Settings → Connection still apply first. |
