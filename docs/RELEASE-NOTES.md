# Koma 0.2.0 — Windows x64 candidate

This unsigned candidate has not been published. Windows acceptance is pending. Desktop checks exclude live provider changes such as posting comments, voting and editing provider favorites. The installer and portable ZIP use `Koma.exe`, with the same Koma icon and product name in Windows. The default packaging script produces `Koma-Setup-0.2.0-x64.exe`, `Koma-x64.zip`, a CycloneDX inventory and SHA-256 checksums.

## Reading and discovery

- The native interface uses bundled Geist and Geist Pixel Square fonts in light and dark themes, with Noto Sans CJK for missing glyphs. Ctrl+K opens commands and Ctrl+B toggles the sidebar.
- Search across providers with included and excluded tags, or open a gallery link with `--gallery`. E-Hentai and ExHentai now share one sign-in. ExHentai still checks access separately. nhentai keeps its own account.
- Add image folders, ZIPs and CBZs in Settings → Storage. Local books open in place. When changing download folders, copy and check existing downloads or switch folders without copying.
- With the default reader shortcuts, press G to jump to a page, T for thumbnails or M for reading options. Page Up and Page Down follow reading order even when you reverse direction.

## Optional settings

- Appearance lets you follow Windows, set separate light and dark accents, reorder navigation and choose a starting view. Ctrl+1 through Ctrl+8 keep their original destinations. Edge gestures and pressing Back twice to exit are optional.
- In Sources, check each site’s access separately. Open forum links as written or choose E-Hentai or ExHentai. Changing the destination does not grant access. Privacy controls include clipboard link detection and hiding the window content when inactive.
- In the reader, open **Keyboard and mouse shortcuts** to reassign keys and mouse buttons 4 and 5. Press O or Shift+F10 for page actions, including sharing an image. In Downloads settings, choose whether new jobs convert WebP to PNG and whether to resume manually after restarting.
- Maintenance can check GitHub for public releases on demand or at launch. Launch checks are off by default and never install updates. Set local or UTC timestamps, limit cover and command animations, or keep up to 128 local diagnostic events. Settings → About opens the third-party notices.

## Before upgrading

Back up the profile and books separately. Settings → Backups exports readable records, not book files or account credentials. An unreadable library is protected from normal saves. See [installation and recovery](INSTALL-GUIDE.md) before starting fresh.
