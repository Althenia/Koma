# Koma v0.1.0 Release Notes

Initial Windows x64 release of **Koma**, a native Rust + GPUI gallery library, multi-source discovery client, and offline reader.

## Highlights

- **Windows x64 Installer & Portable Package**: Ships as a versioned Inno Setup installer (`Koma-Setup-0.1.0-x64.exe`) with Start menu registration, Installed Apps entry, downgrade protection, WebView2 check, and `%LOCALAPPDATA%\Koma` preservation, plus portable `Koma-x64.zip`.
- **Studio Core Light & Dark UI**: Native GPUI interface with keyboard navigation (`Ctrl+K`, `Ctrl+F`, `Ctrl+1`–`Ctrl+8`), ranked tag/alias autocomplete, include/exclude chips, and About metadata in Settings.
- **Multi-Source Discovery**: Supports E-Hentai, authenticated ExHentai, and nhentai separately or interleaved with per-source status and error reporting.
- **Reader & Offline Downloads**: Single and two-page spread layouts, RTL/LTR toggle, page/width fit, page scrubber, keyboard shortcuts, 2-worker concurrent ZIP download queue, optional WebP-to-PNG conversion, and safe cancellation without partial archives.
- **In-App Accounts**: Isolated Windows WebView2 sign-in helper (`login/SignIn.exe`) supporting session-only memory login or persistent Windows Credential Manager storage.
- **Signing & Integrity**: Binaries and installer are Authenticode-signed with the project self-signed certificate (`Koma-SelfSigned.cer`), accompanied by `SHA256SUMS.txt` and CycloneDX 1.5 SBOM (`Koma-0.1.0-sbom.cdx.json`).
