# Third-Party Dependencies and License Review

Complete machine-readable inventory is generated per build in `Koma-<version>-sbom.cdx.json` (CycloneDX 1.5).

| Component | Version | License | Role | Notice Included |
| --- | --- | --- | --- | --- |
| `gpui` / `gpui_platform` | 0.3.0 | Apache-2.0 | Native Windows GPU UI framework and adapted text input | `docs/GPUI-LICENSE` |
| `reqwest` / `tokio` / `rustls` | Locked in `Cargo.lock` | MIT / Apache-2.0 / ISC | HTTPS client and async runtime | Cargo metadata / SBOM |
| `serde` / `serde_json` | 1.x | MIT / Apache-2.0 | Local JSON library, settings, and provider serialization | Cargo metadata / SBOM |
| `image` / `zip` | Locked in `Cargo.lock` | MIT / Apache-2.0 | Bounded image decoding, WebP-to-PNG conversion, ZIP archives | Cargo metadata / SBOM |
| `keyring` | Locked in `Cargo.lock` | MIT / Apache-2.0 | Windows Credential Manager session storage | Cargo metadata / SBOM |
| `Microsoft.Web.WebView2` | 1.0.3537.50 | Microsoft WebView2 SDK License | Isolated Windows sign-in helper (`login/SignIn.exe`) | `login/LICENSE.txt`, `login/NOTICE.txt` |

No GPL/AGPL runtime dependencies or Python runtimes are included in the application or installer.
