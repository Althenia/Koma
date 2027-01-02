---
type: Feature map
title: Koma feature matrix
description: Acceptance cases for the Windows and macOS reader, accounts, offline library and release lifecycle.
status: draft
generated: {by: ycoding, at: "2026-12-29T11:54:43Z"}
verified: []
sources:
  - {id: map, resource: 'repo:///docs/design/feature-map.csv', title: Where every control is now}
  - {id: pages, resource: 'repo:///apps/desktop/tests/discovery.rs', title: Linked and numbered result windows}
  - {id: book, resource: 'repo:///apps/desktop/src/ui/reader/detail.rs', title: Opened book and download choices}
  - {id: originals, resource: 'repo:///crates/provider/src/network_contract.rs', title: Original and resampled page fixtures}
  - {id: fonts, resource: 'repo:///apps/desktop/tests/design.rs', title: Windows face and glyph checks}
  - {id: settings, resource: 'repo:///apps/desktop/src/ui/settings.rs', title: Account and font choices}
  - {id: instance, resource: 'repo:///apps/desktop/src/instance.rs', title: Link protocol and second launch}
  - {id: private, resource: 'repo:///apps/desktop/src/ui/provider_view.rs', title: Isolated provider pages}
  - {id: share, resource: 'repo:///apps/desktop/src/ui/reader/share.rs', title: Windows Share bitmap source}
  - {id: sync, resource: 'repo:///crates/domain/src/records/sync.rs', title: Snapshot states and review}
  - {id: interrupt, resource: 'repo:///crates/provider/src/connection/interrupt.rs', title: Interruptible read transport}
  - {id: routes, resource: 'repo:///crates/provider/src/connection.rs', title: Host file and request cancellation}
  - {id: links, resource: 'repo:///scripts/coverage.py', title: Offline coverage index check}
  - {id: driver, resource: 'repo:///scripts/desktop_test.cs', title: Synthetic desktop actions and capture limits}
  - {id: desktop, resource: 'repo:///scripts/desktop_test.ps1', title: Interactive Windows test prerequisites}
  - {id: coverage, resource: 'repo:///docs/coverage/Behaviors.csv', title: Native paths and related checks}
  - {id: inventory, resource: 'repo:///docs/coverage/README.md', title: Source and provider key}
  - {id: shell, resource: 'repo:///apps/desktop/src/ui/shell.rs', title: Focus and navigation}
  - {id: queue, resource: 'repo:///apps/desktop/src/ui/downloads.rs', title: Transfer controls}
  - {id: jobs, resource: 'repo:///crates/domain/src/transfers.rs', title: Queue and conversion settings}
  - {id: media, resource: 'repo:///apps/desktop/src/ui/media.rs', title: Cover retry}
  - {id: sizing, resource: 'repo:///crates/domain/src/reader.rs', title: Page sizing and direction}
  - {id: checks, resource: 'repo:///scripts/package_test.ps1', title: Package inspection}
  - {id: sessions, resource: 'repo:///crates/provider/src/account/tests.rs', title: Account fixtures}
  - {id: views, resource: 'repo:///apps/desktop/tests/workflows.rs', title: Catalog and profile fixtures}
  - {id: ui, resource: 'repo:///apps/desktop/src/ui.rs', title: Native views and event handling}
  - {id: input, resource: 'repo:///apps/desktop/src/input.rs', title: Text editing}
  - {id: domain, resource: 'repo:///crates/domain/src/lib.rs', title: Library and query rules and tests}
  - {id: net, resource: 'repo:///crates/provider/src/lib.rs', title: Providers and archive tests}
  - {id: account, resource: 'repo:///crates/provider/src/account.rs', title: Session lifetime and routing}
  - {id: helper, resource: 'repo:///apps/desktop/SignIn.cs', title: Windows sign-in window}
  - {id: cli, resource: 'repo:///apps/desktop/src/main.rs', title: Version commands}
  - {id: build, resource: 'repo:///apps/desktop/build.rs', title: Build identity}
  - {id: setup, resource: 'repo:///installer/koma.iss', title: Installer lifecycle}
  - {id: package, resource: 'repo:///scripts/windows.ps1', title: Windows packaging and signing}
  - {id: workflow, resource: 'repo:///.github/workflows/windows.yml', title: Windows CI}
  - {id: public, resource: 'repo:///crates/provider/examples/verify_public.rs', title: Opt-in public provider check}
  - {id: readme, resource: 'repo:///README.md', title: Native usage and development}
  - {id: acceptance, resource: 'repo:///docs/ACCEPTANCE.md', title: Local acceptance and Windows release limits}
  - {id: install, resource: 'repo:///docs/INSTALL-GUIDE.md', title: Installation and recovery}
  - {id: release, resource: 'repo:///docs/release/v0.4.0-alpha.1.md', title: Release notes}
  - {id: licenses, resource: 'repo:///docs/LICENSES.md', title: Packaged notices and inventory}
---

# Koma feature matrix

The 79 cases describe expected behavior. None has a result for 0.4.0-alpha.1 yet.[^acceptance] Filter `docs/coverage/Behaviors.csv` by `Matrix cases` for source paths, test names and limits. “Related checks” and “Desktop script” cover parts of a case. “Scenario only” means no automated check was identified.[^coverage][^inventory] The offline index check is `python3 -B scripts/coverage.py`.[^links]

## What defines the cases

- **Owner direction, 2026-12-29:** E-Hentai is only the sign-in for ExHentai, each site has its own page, and results have pages.
- **Controls:** [the feature map](design/feature-map.csv) lists where every control is now.[^map]
- **Scope:** `Folio-Handoff/YCoding-Mac.md` §§2–5 calls for Folio and equivalents of JHenTai and nhentai v2. Do not ship sample books.[^readme]
- **Accounts:** The E-Hentai forum session opens ExHentai. Stay signed in keeps it in Windows Credential Manager or, on macOS, in `sign-ins.json` in Koma's data folder; otherwise it stays in memory. The private window for provider pages does not reuse it.[^account][^helper][^private]

## Shell, presentation and navigation

| Case | Initial state → action | Observable outcome | Forbidden effect | Candidate path and limits | Verification source |
|---|---|---|---|---|---|
| [ ] N01 | Empty profile → launch, then open ExHentai, nhentai and Import from Home | Home invites a first book; each action opens its place | No sample history, download or sign-in starts | collections/home; shell | Desktop script |
| [ ] N02 | Use the top bar, then Ctrl+1 through Ctrl+9 | Home, ExHentai, nhentai, Library, Downloads, History, Read later, Favorites and Settings open in that order; the current place is marked | Switching places must not change membership, progress or downloads | frame: KEYS; shell: handle_key | Desktop script + related checks |
| [ ] N03 | Book open → press Ctrl+K, choose a place; repeat and press Esc | The place replaces the book; Esc closes commands without choosing | No action on the book underneath | shell: open_palette, execute, close_palette | Desktop script |
| [ ] N04 | Any place or reader → Ctrl+F, then type | Text goes into the visible query line | No hidden edit or reader shortcut from the text | shell: focus_search (F04) | Desktop script |
| [ ] N05 | Search focused → type accented text, select by mouse and keyboard, copy/cut/paste, compose with IME, use Home/End and Delete/Backspace | Visible text, selection and committed query agree; deleting a grapheme removes it as a unit | No split character, duplicate IME commit or accidental page turn | input: selection, clipboard, UTF-16 and composition[^input] | Desktop script |
| [ ] V01 | Choose Dark, Light or Like the system and each color, restart and switch through Commands | Bar, lists, book and controls use the chosen theme and color; the choice survives restart | No unreadable input, clipped control or lost focus at display scaling | platform: follow_appearance, frame_style; theme: accent | Desktop script + related checks |
| [ ] V02 | Clean Windows profile without separately installed app fonts → launch offline; inspect headings, controls, counters and Chinese, Japanese and Korean titles in both themes at normal and high DPI | Geist Pixel Square for headings and folios, Geist for body text, readable CJK fallback with no missing glyphs | No silent substitution of Segoe UI/Consolas for supported glyphs; no network dependency on first launch | ui: run; settings: font fallbacks; design: embedded_reading_faces_shape_headings_digits_and_body_without_system_installs (F02)[^fonts] | Related checks |

## Sites and saved searches

| Case | Initial state → action | Observable outcome | Forbidden effect | Candidate path and limits | Verification source |
|---|---|---|---|---|---|
| [ ] Q01 | Empty query line on a site → press Enter, then type a title and press Enter | Empty search lists the site with its filters; a title searches that site | No forced tag chip and no search on the other site | discover: submit | Related checks |
| [ ] Q02 | Seed tags plus tags learned from results/library → type `colour`, `jp`, a partial artist name | Canonical exact/alias matches precede prefixes then substrings; at most eight; selected chips excluded | No duplicate learned suggestion; no silent change to typed title | catalog: ranked_hints; discover: suggestions; discovery: suggest_localized | Related checks |
| [ ] Q03 | Suggestions visible → use +/− or wrap with Up/Down and Enter/Shift+Enter; click a chip to invert, × to remove; Backspace with text then on empty field | Correct typed tag and polarity; choosing clears draft; text deletes first, then last chip only | No search on selecting a highlighted hint; same tag cannot be both included and excluded | discover: choose_tag, collection_key, toolbar | Related checks |
| [ ] Q04 | Title plus included full color and excluded Japanese → search each site | ExHentai uses other:"full color$"; nhentai uses tag:"full color"; the exclusion keeps minus and namespace | No loss of quoting, title or exclusion | domain: Query::compile; provider advanced: compile | Related checks |
| [ ] Q05 | Search each site, cancel a slow one, retry, then compare a failure with an empty result | Each site keeps its own query, filters, list and page and reports its own state | No failure on one site changes the other; no invented rows | catalog: one per site | Related checks |
| [ ] Q06 | Slow search → start another before it finishes; repeat with Reset | Only the latest results arrive; the previous page stays until the new one is there; Reset clears terms and filters | A late reply cannot fill the cleared page | discover: cancel_discovery; catalog | Related checks |
| [ ] Q07 | Open cards with and without optional metadata, with blocked and malformed rows | Title, tags, page count and cover match the chosen book; missing fields stay empty | No tags from another book; unrelated links are not results | provider discovery; nhentai: row; collections/card | Related checks |
| [ ] Q08 | Text, source and mixed chips set → Save search twice, restart, click saved label, then × and restart | One saved query; label distinguishes source and exclusions; restore populates text/chips and searches; deletion persists | No duplicate or deletion of another query | discover: saved_panel, restore_query; domain: Query::label | Related checks |

## Library, details and reader

| Case | Initial state → action | Observable outcome | Forbidden effect | Candidate path and limits | Verification source |
|---|---|---|---|---|---|
| [ ] L01 | Unsaved gallery → add to Library, Favorites and Read later; revisit and remove just one shelf | One library entry; independent shelf membership and counts survive restart | Removing a shelf flag must not discard progress or another flag | reader/detail: shelves; collections/menu: choose_shelf_action; domain: keep, toggle | Related checks |
| [ ] L02 | Gallery on both shelves, in history, with progress and ZIP → Remove from Library, then restart | Entry, both flags, history and saved position gone; other galleries intact | No deletion of ZIP on disk, saved searches or unrelated metadata | reader/detail: confirm_removal; domain: remove | Related checks |
| [ ] L03 | Mixed library → filter by shelf, language, source, status, title and tag; reset | Only matching books remain; no match offers to clear the filters | No remote search or change of membership | collections/filters; domain: filtered | Desktop script + related checks |
| [ ] L04 | Unequal books → change sort and each of the five views; reopen Koma | Same books in the chosen order and view; A to Z ignores case | Sorting cannot rewrite history or discard results | collections: set_layout; profile: load | Related checks |
| [ ] L05 | Read A, B, then A again → relaunch, resume from Home; separately Tab to A in Library, Enter, Tab to Resume and Enter; scroll through 51 history entries, reset one book's progress and clear history | A leads history once. Both routes reopen its saved page. Unread books show zero progress; resetting or clearing preserves books and files. | Opening details alone does not count as reading | collections/home: home; shelves: shelf, reset_progress, clear_history; driver: ResumeFromWall, EnterOnButton | Desktop script + related checks |
| [ ] L06 | Unreadable `library.json` in disposable profile → launch and change a setting; separately use unwritable storage | Bad file remains byte-for-byte intact; attempted save reports failure; readable state survives a normal restart | No silent overwrite of corrupt data with defaults | profile: load, recover, save; ui: prepare_close; platform: discard_changes | Related checks |
| [ ] R01 | Choose a book in a list, then press Enter on the opened book; repeat from a text field | The book opens in place with its facts and Pages, comments, Versions, Rate and tag, and Download; Enter reads on; Esc closes it | No resume while editing; no empty book | reader/detail; reader/facts | Desktop script + related checks |
| [ ] R02 | Long book open → page through the Pages tab, then open a preview | Previews follow the chosen group; browsing them leaves progress alone; opening a page saves it | No page past the end | reader/detail: thumbnail | Related checks |
| [ ] R03 | Open page 2 of five → use arrows, canvas and Left/Right; toggle `s`/Spread and `r`/RTL; visit last page | Single steps by one, spread by two; RTL reverses direction and pane order; unpaired final page displays alone | No page zero, sixth page or change of gallery | reader: reader_key, turn; domain reader: pages, reverse | Desktop script + related checks |
| [ ] R04 | Long gallery → use First/Last, Home/End, numbered stops, the seek bar and ±10 near both ends; toggle `f` and fit control; restart | Counter and image track clamped page; fit-page contains whole image, fit-width uses available width; restored preferences and progress | No stretching or cropping in fit-page; fit cannot advance page | reader/input: page_stops; reader/controls: jump_controls; domain reader: page_size (F04) | Related checks |
| [ ] R05 | Page unavailable → Retry after restoring access, Back/Esc to details, Back to list | Error names page; retry loads same page; two exits restore details then prior view | No different page, duplicate history or download on retry | reader: retry_visible; media: record_visible_page; driver: Recovery on local pages | Desktop script + related checks |
| [ ] R06 | Gallery spans multiple thumbnail sheets → open a later E/Ex page, then nhentai page N | Correct page image, not its cover or page N−1; missing page reports unavailable | No page from another host/gallery or redirect carrying credentials | provider gallery: page_link, page; nhentai: image | Related checks |

## Downloads and offline use

| Case | Initial state → action | Observable outcome | Forbidden effect | Candidate path and limits | Verification source |
|---|---|---|---|---|---|
| [ ] D01 | Two workers configured, no transfers → enqueue three distinct galleries, then enqueue one again | Downloads opens; at most two workers advance, third queues; one row per gallery, count and page totals visible | No duplicate fetch/ZIP for repeat action | downloads: download, pump_downloads; domain transfers: next | Related checks |
| [ ] D02 | Active job and waiting job → pause/resume each, including queued job after all workers finish | Paused job stops at page boundary; Resume continues or starts without another enqueue | No completed pages lost, third concurrent worker or permanently idle resumed job | downloads: apply_transfer; domain transfers: act (F03) | Related checks |
| [ ] D03 | Queued, running, paused or on last page → Cancel; retry stopped item, then Remove task only | Canceled job stops; partial file gone; retry starts one fresh transfer; dismiss removes row | No partial final ZIP, completed ZIP deletion or lingering queued execution | downloads: request_transfer, apply_transfer; downloads/actions: review_removal, remove_reviewed; archive: clear_staging | Related checks |
| [ ] D04 | Transfer fails mid-page → inspect Downloads, restore source, Retry | Stopped state, not Read offline; retry produces a complete ordered ZIP; complete row can be dismissed and archive reopened | No partial presented as complete; no changes to other jobs | downloads: receive_transfer; archive/downloads: run_download; archive: verify | Related checks |
| [ ] D05 | Two galleries share title, and one already has a ZIP → download each | Distinct site/ID paths; existing target rejected unchanged; new ZIP has one numbered entry per page | No overwrite or collision based on displayed title | provider archive: archive_path, write | Related checks |
| [ ] D06 | Mixed WebP/PNG/JPEG pages → download once per setting; toggle during transfer and while another job waits | With conversion on, WebP pages become readable PNG; off keeps original; other formats stay unchanged | No conversion of an existing ZIP or change to a running job; check queued-job timing (F05) | domain transfers: queue_transfer; provider archive: prepare_page (F05) | Related checks |
| [ ] D07 | Complete ZIP and saved position → disconnect, restart, open Downloads/Read offline and browse library covers | Archive remains listed without running job; first page supplies offline cover; all pages including last open; progress restores | No provider login/network needed; `.part` never offered for reading | media: refresh_offline, retry_image; provider archive: read_page (F07) | Related checks |
| [ ] D08 | Moved, truncated, wrong-page-count or oversized archive → reopen; try untrusted/oversized online image | Missing ZIP not listed; invalid complete file yields page error; malformed or over-limit image rejected | No unbounded decode or silent replacement of existing ZIP; no credentials on media requests | provider archive: open_zip, zip_page; provider: validate_image | Related checks |

## Accounts and access

Use authorized test accounts only after integration. Record host, result and session lifetime, never cookies, token values, browser contents or credential-store dumps.

| Case | Initial state → action | Observable outcome | Forbidden effect | Candidate path and limits | Verification source |
|---|---|---|---|---|---|
| [ ] A01 | Signed out → sign in with E-Hentai without staying signed in; repeat with access denied, then restart | Koma proves ExHentai opens, or says the account has no access; the session ends on exit | No persistent cookie, restricted access or change to nhentai | SignIn.cs, SignIn.swift; account: sign_in, check (F01) | Desktop script + related checks |
| [ ] A02 | Stay signed in → restart, lose the network, retry, sign out and restart | The session returns after restart, survives a failed check and is gone after sign-out; repeating sign-out is harmless | No session in library JSON; nhentai is unaffected | account: session, store, forget; settings: account_action | Desktop script + related checks |
| [ ] A03 | Use each site’s search, pages and images, including a redirect to another origin | Only ExHentai hosts get the forum cookie; only nhentai account endpoints get its token | No credential sent to a CDN or unrelated origin; no values recorded | account: header; transport: fetch, media | Related checks |
| [ ] A04 | nhentai signed out → Sign in once, Check access and relaunch; repeat with remember, then use expired access token and sign out | Session-only access ends on exit. Remembered access survives restart. Refresh rotates the token and retries once. Sign-out clears local state and reports an unconfirmed remote logout. | No indefinite retry, stale rotation overwriting new session or change to E/Ex credential | account: refresh, verify, forget; transport: fetch | Desktop script + related checks |
| [ ] A05 | Valid existing session → cancel new sign-in or complete with denied access; repeat without helper/runtime | Failure shown, no new session committed; old valid session still usable; missing WebView2 gives recovery guidance | No capture outside private provider window; no credential values in UI, logs or data files | SignIn.cs[^helper]; account: prompt, sign_in; settings: receive_account. Test denied login separately from Ex entitlement | Related checks |

## Installation, recovery and delivery

| Case | Initial state → action | Observable outcome | Forbidden effect | Candidate path and limits | Verification source |
|---|---|---|---|---|---|
| [ ] I01 | Clean standard Windows 10/11 x64 user → compare setup SHA-256, install interactively, launch from Start | Matching hash; per-user binaries and adjacent login folder, Start and uninstall shortcuts, Installed Apps entry and version/commit/architecture/install path | No elevation by default, toolchain or local server; never replace another application’s protocol handler | Setup `[Files]`, `[Icons]`, `[Registry]`, `OwnGalleryLinks`; install guide | Related checks |
| [ ] I02 | Fresh profile without WebView2 → install; repeat on disposable profile with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART` | Wizard warns but install continues; silent install returns without launching UI; library usable without sign-in | Missing optional runtime must not block install; no forced reboot | Setup `InitializeSetup`, `[Run]`; helper startup error | Scenario only |
| [ ] I03 | Older installed version with library, preferences, searches, progress, ZIPs and remembered account → install newer; interrupt/re-run same version | One upgraded installation, correct metadata; identical user data and usable session; rerun repairs binaries | No second entry, erased data or rollback to stale binaries | Setup stable `AppId`, `CloseApplications`, files/registry; install guide | Scenario only |
| [ ] I04 | Newer version installed → run older setup interactively and silently | Downgrade refused; installed version and data unchanged | No partial binary replacement or registry downgrade | Setup `CompareSemVer`, `InitializeSetup` | Scenario only |
| [ ] I05 | Uninstall and reinstall with saved data; separately sign out before uninstalling and remove disposable user data | Uninstall removes app, shortcuts and installer entries; data/credentials survive reinstall unless explicitly removed | No automatic data or account deletion; manual cleanup limited to test profile | Setup files/icons/registry, account `forget`; install guide | Scenario only |
| [ ] I06 | Portable ZIP only → verify checksum, extract and launch with adjacent `login`; open Updates and help, run `--version`, `-V`, `--version-file PATH`; repeat with missing, occupied and unwritable destinations | Version, commit and target agree across About/CLI; Settings, Storage and backup shows the data location; file gets version line; invalid file request exits 2 | No overwrite, GUI launch from CLI or installer registration requirement | maintenance; CLI `handle_cli`[^cli][^build]; workflows: version_output_rejects_ambiguous_arguments_and_preserves_existing_files[^views]; package checks[^checks] | Related checks |
| [ ] I07 | Windows x64 build inputs → inspect packaging run and output manifest, including `-SkipInstaller` run | Locked fmt/lint/test/release sequence, pinned SDK hash before helper compilation, ZIP with licenses and helper; installer unless skipped; CycloneDX 1.5 lists Cargo lock entries and WebView2; sums match produced artifacts | No publish step, private signing material in package, or installer hash claimed for skipped build | Package `Invoke-Cargo`, SDK check, SBOM and sums; installer files; notices[^licenses] | Related checks |
| [ ] I08 | Signed release candidate → inspect desktop, helper and installer signatures against expected signer, timestamp and hashes; compare wrong-signer, missing-timestamp and unsigned builds | All three release signatures and timestamps match policy; untrusted signer, mismatched thumbprint or missing timestamp rejected; unsigned CI package distinguishable from signed release | Self-signed certificate must not imply machine trust; no automatic trust-store change | `Sign-Binary` checks desktop, helper and installer when signing is requested. Negative cases still need evidence (F06)[^package] | Scenario only |
| [ ] I09 | Push, pull request or manual Windows workflow → inspect job and artifact set | Windows 2025 job invokes packaging; setup, portable ZIP, SBOM and sums available for the run; failure not a successful release | No release publication, credentials persisted by checkout or inference of signing from CI success | Workflow `native`, upload step; package defaults[^workflow] | Related checks |

## Additional flows from the handoff

The handoff adds the following flows. The owner also requires “Library must support several view. such as list, gallary, grid, and so on.”

| Case | Initial state → action | Observable outcome | Forbidden effect | Candidate path and limits | Verification source |
|---|---|---|---|---|---|
| [ ] H01 | Filtered Library → switch list, gallery and grid; vary density, cover side and titles; set bottom navigation to Off, Always show, Hide scrolling down and Hide scrolling up; scroll both ways and restart | Each view preserves the sorted selection and progress. Shelf navigation follows its saved direction independently of reader controls. | No rerun of remote search, lost selection or duplicate entries; resizing one grid is not three views | collections/filters; collections/view | Desktop script + related checks |
| [ ] H02 | Overlapping pages and one invalid record → choose 25, 50 or 100 books per page; turn pages, jump by index, page, rank or date, retry or abandon a failed jump, refresh, change query mid-fetch and revisit | Each site keeps its own size. A new page replaces the old one only when ready; unique IDs, book length, counts and position stay consistent | No skipped provider pages, duplicate books, stale replies or public E fallback | catalog/window; discovery/paging[^pages] | Related checks |
| [ ] H03 | Two providers expose aliases, homonyms and provider-only tags → request live suggestions, include full colour, exclude Japanese, inspect returned metadata | Provider/locale/namespace preserved; EH/Ex `other:"full color$" -language:japanese$`; nhentai `tag:"full color" -language:japanese`; unsupported mappings identified | No silent loss of a filter or fabricated suggestion | discovery: suggest_localized; catalog: ranked_hints; advanced: translation_tools | Related checks |
| [ ] H04 | Large book open → type exact page between the endpoints, seek continuously, resize/minimize/maximize and return | Target image and counter agree; current page and layout survive changes | No rounding direct jump to nearest preset or loss of open book | reader/controls: seek_bar; reader/input: read_number; canvas: frames | Related checks |
| [ ] H05 | Interrupt process with active, paused and queued jobs → restart and restore automatically and manually | Recoverable jobs retain identity, order, group, conversion choice and progress; canceled work stays canceled | No partial treated as final or duplicate worker | transfers: restore_transfers; archive/recovery: recover_downloads. Site archive requests return for review, not automatic reauthorization | Related checks |
| [ ] H06 | Simulate disk full, permission loss, invalid image body with readable header, oversized archive and final-page cancellation → download then repair conditions | Actionable stopped state, no completed book until every page decodes in order; retry succeeds without harming completed files | Metadata/CRC alone must not stand in for decoding every page | archive: prepare_page, verify; archive/downloads: run_download_with; test disk failures separately | Related checks |
| [ ] H07 | Remembered account → choose session-only replacement; attempt second concurrent login, cancel or let helper time out; revoke nhentai test session remotely | First operation identifiable; prior remembered credential replaced only on success; expiry/denial distinguished from local forget; failed remote logout reported as unconfirmed | No second prompt racing first, stale credential resurrection or claim of logging out all sessions | account: prompt, sign_in, replace, forget; settings: receive_account; sources/queue: account_changed | Related checks |
| [ ] H08 | Gallery lists configured → open Home, newest, popular, watched tags, favorites and each top list; reorder tabs, change startup page, refresh and jump among advertised ranges | Selected feed, counts, period, tab order and return position correspond to selection | No silently showing general search in place of unavailable feed | collections/home; discover/page; catalog: page_for, ranges | Desktop script + related checks |
| [ ] H09 | With Koma locked, open a supported URL with -g or --gallery. Launch again with a Koma link, try Ctrl+L and Commands, unlock, open an approved private page and return. Resize split and full-screen views. | One primary window opens the requested gallery or page once after unlock. A private view returns without changing the account. Geometry and split proportions restore across DPI changes. | No automatic opening on clipboard detection, foreign origin, credential or draft transfer to the private view, or lock bypass | instance: launch, receive, open_address; shell: paste_link; ui: unlocked, open_link; provider_view: provider_page; platform: restore; collections/view | Desktop script + related checks |
| [ ] H10 | Choose Manga and Doujinshi under ExHentai Kind, turn pages, switch to nhentai and use a real category tag. Try scopes, exact/partial tags, uploader, description, notes, book length/rating, order and advanced flags. Search by file/image and save/edit/reorder a named search and quick tab | ExHentai matches either kind and all other terms. All kinds clears that restriction. nhentai keeps its tags and ignores legacy kind masks. Saved settings survive restart; duplicate names are rejected; translated tags and Chinese ordering remain distinct | No ExHentai preset on nhentai, unsupported override, unrequested upload or undeletable saved history | discover/saved; advanced: apply_filters, translation_tools, suspend_tab; domain advanced: follow, toggle_category | Desktop script + related checks |
| [ ] H11 | Gallery with a long title, many tags, revisions and cached details → resize down to 640 × 360; follow parent/newer/related/similar/uploader, paginate thumbnails, refresh, share, reset reading record | Read and Download remain in view without scrolling. Correct versions, translated titles, metadata and relationships; refresh invalidates stale item; reset affects selected record only | No wrong-gallery progress reset, invented metadata or stale access after restriction | reader/detail: follow_version, matching_books, gallery_menu; instance: share_address; gallery/details: refresh; media: clear_book_images[^book] | Related checks |
| [ ] H12 | Authorized test gallery → distinguish local shelf from remote favorite category, default and note; inspect ratings/statistics, tag votes/sets, watched/hidden tags and comments including collapsed thread | Server-supported operations show confirmed state, including edit/vote/block outcomes; unsupported/denied operations explicit | No live write without separate authority, synthetic success, or local favorite passed off as remote | community: comment_thread, remote_favorite, community_set, find_tags. Creation needs an empty slot; challenged posts require the provider site | Related checks |
| [ ] H13 | Odd-page book and adjacent local/online books → cycle nine read directions, first-page-alone, continuous layouts, webtoon and auto-turn modes; navigate both adjacent directions | Expected page order/stride, position and adjacent title in each mode; immersion survives Settings | No skipped terminal page, unintended next book or progress loss | reader: set_mode, change_book; domain reader: ReadingMode, adjacent_book | Related checks |
| [ ] H14 | Reader with zoomed page → configure tap zones, wheel, side buttons, touch, keyboard equivalents, pan, overlays, brightness, orientation, auto-scroll and preload limits | Each binding affects only its chosen action; screen/adaptive turns, keep-awake, budgets and orientation settings persist as specified | No inaccessible key-only action, unbounded preload or input to obscured page | reader/bindings: zone_editor, capture_reader_key; reader/input: can_preload, bar_visibility; collections: shelf_scroll | Related checks |
| [ ] H15 | Select a page → save, copy, use Share image, cancel or choose a recipient and try an external viewer. Choose a model directory, download or open a model, cancel a download, change scale and device, compare online/offline settings and remove processed images. | Windows Share offers the selected bitmap only; if unavailable, copy and save remain alternatives. Enhancement shows progress and cancellation. Originals remain readable. | No silent third-party dispatch or deletion of original images | reader/tools: share_image; reader/share: bitmap, show[^share]; reader/enhance: download_model, prepare_enhancement; resolution: install, scale | Related checks |
| [ ] H16 | Tasks in several groups → download a mix of already full-size and resampled pages using Original; choose priorities, image rate, gallery and ZIP limits, bulk pause/retry, regex/plain search, page and reorder groups and books, compare task-only and file deletion after a file change, update gallery version | Each original matches the source; a preview cannot substitute for it. Equal-priority schedule respects limits; unchanged images retained on update; metadata/tag refresh isolates invalid entries; group operations recover after interruption | No file deletion on task-only removal, duplicate transfer or silent destructive action | downloads/views: download_pager, batch_jobs; downloads/actions: review_removal, check_download_version; transfers/limits: reserve_image; archive/downloads: reuse_pages[^originals] | Desktop script + related checks |
| [ ] H17 | Account with test archive balance → compare ZIP export, site archive, torrent and H@H choices; preview cost, decline/authorize, pause, resume, cancel, re-unlock and extract; compare bot quotes and check-in separately | Confirmation and decline stay visible below the offer, including its price. Accurate permissions, pending/error states, retention and outdated indicators; optional provider/bot balance/check-in reflects actual service | No paid action, provider switch or external submission without authority | sources/queue: pause, resume; sources/jobs: run, extract_pages; sources/bot: preview, check_in, resolve. A local stop is not a provider cancellation | Related checks |
| [ ] H18 | Configured scan roots include local images, archives, Unicode/long paths, duplicates and unavailable drive → scan, sort/group, migrate, reconnect and read offline | Valid books open, bad subfolders isolated, adjacent navigation works; recovery does not duplicate files | No traversal outside destination, unbounded extraction or destructive move by default | storage: scan_books, relocate_downloads; local/relocation: copy_downloads; collections; ui/import | Desktop script + related checks |
| [ ] H19 | Locked profile with restricted gallery → unlock with password/Hello where available; resume from background; check identity, create an offered profile, review quota reset cost, decline or confirm, check image visibility and warning modes | Lock/obscuring protect content; site selection and entitlements truthful; quota failure exits loading; refusal costs nothing | No image flash, account crossover, unconfirmed reset or paid request | platform: guard_session, frame_style; media: image_curtain; usage: review_control, confirm. Inspect Windows previews and provider readback separately | Related checks |
| [ ] H20 | Block rules combine namespaces, thresholds, regex, title/tag/uploader/user/comment → apply, disable and restart | AND within rule, OR across rules; boundary counterexample remains visible; built-ins and custom rules distinct | No unrelated gallery hidden or irreversible loss on unblocking | records: rule_settings, gallery, comment_on; check individual toggles independently of the built-in list | Related checks |
| [ ] H21 | Populated test profile → selectively export/import, migrate and restore locally; choose a synchronized folder, inspect provider health and pending or online-only copies, publish, restore, delete, share by code and resolve conflicts | Reading positions, quick searches, rules, search and gallery history round-trip separately; failed migration/conflict preserves recoverable local data | No credentials in exports; no implicit sync or assumption of upstream infrastructure | records/sync: inspect, publish_selected, download, verify_source; records: preserve_conflicts. Check delivery on a second device. | Related checks |
| [ ] H22 | Settings and maintenance → change locale among six requested languages, palettes, startup, gestures, confirmations, frame rate and moving effects; check scheduled Dawn/HentaiVerse notices, release lookup, Updates and help, provider and diagnostic timestamps, log clearing and Ctrl+Shift+I in Storage | Selected settings restore; notifications honor schedule; diagnostic export sanitized; attribution remains available | No clearing library/credentials with cache or reporting update without source | maintenance: gallery_motion, maintenance_key, check_version, log_list; domain maintenance: provider_time; usage: schedule_usage | Related checks |
| [ ] H23 | Compare system and manual proxy modes with Direct using DNS, typed IPs and a local hosts file. Change the file after import. Simulate 403/410/429, Retry-After and timeout. Cancel stalled source and connection reads and press Esc while opening a link. | Only applied mappings affect the route. Invalid imports preserve the active route. Cancellation stops the selected read without replay or damage to the next request. Denied, gone and throttled responses stay distinct. | No fallback to disabled proxy, insecure TLS or bypass of entitlement | connection: choose_hosts, read_hosts, apply, check; discover: cancel_source; ui: cancel_link; interrupt: await_input; transport: exchange | Related checks |
| [ ] H24 | nhentai guest and authorized fixtures → popular/random/tagged/related, paged sorted numeric/date search, details, CDN-configured media, permission check, remote favorites/comments/blacklist | Correct IDs, aliases, ordered manifest and supported operations; local and provider state distinguishable | No inferred API support from EH behavior, fabricated writes or unauthorized account mutation | discovery: discover; nhentai: nh_config, resolve_tags; community: post_nh, resolve_blacklist; sources/jobs: run. Verify real permissions separately | Desktop script + related checks |
| [ ] H25 | Clean installed candidate → run keyboard-only journeys at 100/125/150/200% DPI, minimum/maximized, both themes; stress large libraries, parallel jobs and repeated navigation | Capture safe native renders; record launch, page-turn, search latency and peak memory against documented budgets; stable focus and open pages | No installed demo catalog or Python bridge; no synthetic probe called live evidence | scripts/journeys on macOS; the Windows desktop driver needs the new layout. Repeat at each host DPI and inspect the helper and taskbar.[^driver] | Desktop script + related checks |
| [ ] H26 | Authorized private artifact available after integration → retrieve the exact installer, compare digest/signature/publisher and expiry, install that file and repeat lifecycle/identity checks | Installed commit, architecture and version match candidate; private visibility, expiry and evidence trace back to the run | No release/tag/publication, disclosure or production sign-off for unsigned/untrusted/untested candidate | Historical: workflow uploads; no retrieval and installed comparison step identified | Scenario only |

### Windows equivalents and limits

| Case | What to distinguish |
|---|---|
| H09, H15 | Incoming gallery links use `koma-gallery:` or explicit Open. The reader is a Windows Share **source** for the selected bitmap, not a registered Share target for incoming galleries.[^instance][^setup][^share] |
| H21 | Windows can fetch an online-only snapshot for review. A local write or deletion does not prove propagation to another device. Check the sync provider separately.[^sync] |
| H23 | Direct mode accepts manual addresses or a local UTF-8 hosts file. Import takes a snapshot. Without them, a listed provider that system DNS cannot find is looked up through DNS over HTTPS at 1.1.1.1, then 8.8.8.8. Cancel interrupts a pending read; DNS and new connections remain subject to timeouts.[^routes][^interrupt] |

### Provider and coverage boundaries

| Mode | Candidate path[^coverage] | Pending evidence |
|---|---|---|
| ExHentai | Forum sign-in, access check, listing, pages and ZIP | Real entitlement and denial, paging and metadata |
| nhentai | v2 feeds and filters, tags, CDN, gallery manifest, community, token refresh/logout | Current capabilities versus original schema `2.0.0+31a48cf`; guest, entitled and restricted cases independently |
| Mixed | Round-robin results and per-host statuses | Mixed failure, paging, duplicate and alias collisions without credential crossover |
| Offline | Shelves, history, progress, complete ZIPs, imported folders, ZIP and CBZ | Real restart/disconnect, corrupt files, scans and interrupted transfer recovery |

`Folio-Handoff/Folio-Coverage.csv` has 2,745 leads, F0001–F2745, not 2,745 distinct product features or tests. The brief pins JHenTai `v8.0.18+348` / `a4280350fd6c9726d5c311ae90e3988c38970cb4` as a minimum. The source index records dispositions and provider review boundaries.[^inventory] The pins do not establish current upstream parity, account rights or live responses.

## Regression checks from d7d885b

Use the baseline to reproduce each risk. Check the result on the current build.

| Finding | Cases | Original risk → candidate source |
|---|---|---|
| F01 | A01–A03 | Ex-only cookie → `session` verifies restored forum credentials against E-Hentai. `check` tests each origin separately. Denial on ExHentai must leave E-Hentai usable.[^account][^sessions] |
| F02 | V02 | System fonts only → `run` loads Geist, Geist Pixel Square and Noto Sans CJK SC. Compare multilingual shaping with the actual headings and counters.[^ui][^fonts] |
| F03 | D02 | Idle resumed job → `apply_transfer` pumps the queue after the action. Resume with no worker finishing.[^queue] |
| F04 | N04, R04 | Hidden input and fixed canvas → `focus_search` switches away from active details or reader; `page_size` computes fit. Compare a tall page in both modes.[^shell][^sizing] |
| F05 | D06 | Worker-time conversion choice → `queue_transfer` captures `png` when queued. Compare jobs added before and after a toggle.[^jobs] |
| F06 | I08–I09 | Optional signing without a timestamp → signed builds require `ExpectedThumbprint`. `Sign-Binary` rejects a mismatched signer, a status other than `Valid` or a missing timestamp certificate. CI requests an unsigned build. Check each artifact independently.[^package][^workflow][^release] |
| F07 | D07, D08 | No cover retry → `retry_image` clears a failed frame and requests it again. Retry a failed cover after restoring access.[^media] |

## Design review cases

Compare the built app with the feature map and the case text.[^map]

| Case | Initial state → action | Observable outcome | Forbidden effect | Reference and native comparison | Verification source |
|---|---|---|---|---|---|
| [ ] B01 | 1440×900 Home with books in progress | Continue reading leads, then saved searches with new books | No sample book in a real profile | Feature map, Home rows | Design review |
| [ ] B02 | ExHentai and nhentai with filters set | One query line, filter rows, count, list and page bar; only search words are typed | One site’s failure must not hide the other’s books | Feature map, site pages | Design review |
| [ ] B03 | Reader on a two-page spread, right to left | Whole pages, top bar, turn buttons beside the page number and page strip | No control left over the pages when hidden | Feature map, reader | Design review |
| [ ] B04 | The same places below 1000 px and at 1440 px | Every control stays reachable; long English, Japanese and Thai titles truncate | No overlapping text | Feature map | Design review |

## Verification

On macOS, `python3 -B scripts/journeys --app <Koma binary> --out <folder>` presses every control in the feature map against a built app. `scripts/desktop_test.ps1` needs an interactive Windows desktop and still drives the earlier layout.[^map][^desktop][^driver]

Record the case ID, revision or artifact hash, environment, observation and evidence below. Mark a case passed only after checking its forbidden effect. Keep a failed or blocked case unchecked and record what differed. Use synthetic titles and redacted evidence.

| Case group | Related source, not execution evidence | Still needs observation on the integrated build |
|---|---|---|
| N, V | Theme, glyph shaping, placement, focus and navigation checks.[^fonts][^ui][^input][^views][^coverage] | Clean-profile launch, visible keyboard focus/editing, palette, actual font face, both themes and display scaling. |
| Q, L | Domain tests `translations`, `no_duplicates`, `suggestion_ranking_and_aliases`, `saved_search_labels_and_local_filtering`, `interleaving_and_reader_stepping`; provider `listing`.[^domain][^net] | Drive UI with mixed/empty/error results, stale responses, local filters, replay and restart. Compare corrupt test file before/after. |
| R, D | Domain stepping/spread; provider `offline_pages_use_only_complete_archives`, `rejects_unrelated_origin`, `archive_webp_conversion_dedup_cancel_and_offline_cover`. Opt-in `verify_public` covers public E-Hentai/nhentai metadata, cover, decoded ZIP pages and duplicate rejection, not private sessions.[^domain][^net][^public] | Observe image geometry, controls and progress; queue three transfers, interrupt/retry, inspect entries and compare archives; reopen offline after process restart. |
| A | `credential_headers_share_only_the_forum_cookie` and account fixtures cover header routing and replacement, not a real provider login.[^net][^sessions] | Authorized Windows account-holder run or record blocked. Check each origin, permission, forget and restart separately; never attach secret values. |
| I | Package checks inspect resources and checksums, not installed behavior.[^setup][^package][^checks][^workflow][^install] | Compare clean install, upgrade, interrupted repair, downgrade, uninstall, portable use and signature/inventory evidence on the same candidate. |
| H01–H24 | Related fixtures by target, not full journeys.[^coverage] | Check every limit, provider and recovery path, including unsupported actions. |
| H25–H26 | Desktop captures, performance thresholds and package checks.[^driver][^checks] | Record measurements and artifact identity separately. |
| B01–B04 | Design briefs and exports only.[^map] | Compare the selected layout with the alternatives. Use H25 for native captures. |

| Case ID | Integrated revision / artifact | Environment | Actual result (pass / fail / blocked) | Evidence reference |
|---|---|---|---|---|

[^map]: `docs/design/feature-map.csv`
[^pages]: `apps/desktop/tests/discovery.rs`
[^book]: `apps/desktop/src/ui/reader/detail.rs`
[^originals]: `crates/provider/src/network_contract.rs`
[^ui]: `apps/desktop/src/ui.rs`
[^input]: `apps/desktop/src/input.rs`
[^domain]: `crates/domain/src/lib.rs`
[^net]: `crates/provider/src/lib.rs`
[^account]: `crates/provider/src/account.rs`
[^helper]: `apps/desktop/SignIn.cs` (A01–A05 sign-in helper)
[^cli]: `apps/desktop/src/main.rs`
[^build]: `apps/desktop/build.rs`
[^setup]: `installer/koma.iss`
[^package]: `scripts/windows.ps1`
[^workflow]: `.github/workflows/windows.yml`
[^public]: `crates/provider/examples/verify_public.rs`
[^readme]: `README.md`
[^acceptance]: `docs/ACCEPTANCE.md`
[^install]: `docs/INSTALL-GUIDE.md`
[^release]: `docs/release/v0.4.0-alpha.1.md`
[^licenses]: `docs/LICENSES.md`
[^coverage]: `docs/coverage/Behaviors.csv`
[^inventory]: `docs/coverage/README.md`
[^shell]: `apps/desktop/src/ui/shell.rs`
[^queue]: `apps/desktop/src/ui/downloads.rs`
[^jobs]: `crates/domain/src/transfers.rs`
[^media]: `apps/desktop/src/ui/media.rs`
[^sizing]: `crates/domain/src/reader.rs`
[^checks]: `scripts/package_test.ps1`
[^sessions]: `crates/provider/src/account/tests.rs`
[^views]: `apps/desktop/tests/workflows.rs`
[^desktop]: `scripts/desktop_test.ps1`
[^driver]: `scripts/desktop_test.cs`
[^fonts]: `apps/desktop/tests/design.rs`
[^settings]: `apps/desktop/src/ui/settings.rs`
[^instance]: `apps/desktop/src/instance.rs`
[^private]: `apps/desktop/src/ui/provider_view.rs`
[^share]: `apps/desktop/src/ui/reader/share.rs`
[^sync]: `crates/domain/src/records/sync.rs`
[^interrupt]: `crates/provider/src/connection/interrupt.rs`
[^routes]: `crates/provider/src/connection.rs`
[^links]: `scripts/coverage.py`
