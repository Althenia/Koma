# Changelog

## [0.4.0-alpha.7](docs/releases/v0.4.0-alpha.7.md) (pre-release)

- **Find censored areas** in the reader marks bars and mosaics without changing the page.
- **Review and decensor…** uses DiffusionCreamPy to generate a preview from selected areas without repeating detection.
- The **AI** tab brings setup, jobs and review together; open it with Cmd+0 or Ctrl+0.
- **Downloads** now shows transfers and imports separately from AI jobs.
- Reader notifications stay legible over light and dark pages and have a visible dismiss button.

## [0.4.0-alpha.6](docs/releases/v0.4.0-alpha.6.md) (pre-release)

- Enhance now rebuilds censor bars as well as mosaics. The detector's `bar` regions reach Auto and review like `mosaic` ones, so a page censored with bars is rebuilt instead of reported clean. Only the detector's null `background` class is dropped.
- The compare view names the kind of censor behind each uncertain area, and the enhancement copy says "censored areas" rather than "mosaic" wherever both kinds are meant.
- Saved masks from an earlier version keep working: a region recorded without a class reads back as a mosaic.

## [0.4.0-alpha.5](docs/releases/v0.4.0-alpha.5.md) (pre-release)

- Enhance pages on this computer from the reader, a book's menu or several books picked in the Library. **Auto** finds mosaics and rebuilds the confident ones; each step, detection alone, deblur and 2× or 4× enlarging can be chosen independently. The sheet shows the steps, page count, storage and graphics device first, and remembers a default and per-book recipes.
- The first enhancement downloads Koma's own runtime and models with progress, pause, resume and stop, while you keep reading. Enhancing work appears in Downloads; Settings → Enhancement manages the runtime, models and storage.
- Compare a page with its original under one zoom, with a draggable split, the mask on top, mask correction with undo, seeded reruns, versions, and export to a new folder or CBZ. Generated detail is labeled as an approximation. Chosen versions show in the reader without changing order, spreads or your place; reverting restores the originals, which are never changed.
- ExHentai and nhentai have tabs like a browser. Each tab keeps its own search, filters, sort order, page, scroll position and open book with its details, and switching back shows them at once.
- A tag, artist, group or **Related books** in a book's details opens in a new tab beside the current one, so your results stay where they were. Ctrl-click (macOS: Command-click) or a middle click opens it in the background.
- Ctrl+T opens a tab, Ctrl+W closes one, Ctrl+Shift+T reopens the last closed tab, Ctrl+Tab and Ctrl+Shift+Tab switch tabs, and you can drag tabs to reorder them. Closing the last tab empties it.
- Tabs come back after a restart with their searches and pages and load their books again.

## [0.4.0-alpha.4](docs/releases/v0.4.0-alpha.4.md) (pre-release)

- Make your own Library folders. Drag a cover onto the folder tray that appears while you drag, or choose **Move to folder…** on any book. Removing a folder keeps its books.
- **Tags** in the Library lists every tag on the shelf, so you can include or exclude books by tag.
- The reader shows two pages side by side like a book when the window is wider than tall. A picture that is already two pages wide fills the spread alone, and the pages after it pair up again.
- Pages turn with a page flip. Drag a page edge to turn it by hand; Esc puts it back. **Page turn** offers Page flip, Fade or Off.
- An opened book fills the view under the top bar. Previous and next book sit in its tab row with the book's place in the list.
- **Download** starts at once with your saved picture size and group and shows progress in the book's new **Download** tab. The choices come first only when Settings ask for them. A saved book shows **In Downloads**.
- **Pages** offers Auto, One or Two. A choice you made before is kept.
- End opens the last spread, and the first and last pages answer a further turn with a small bounce.
- Download from a book's details works again and no longer opens a separate picker.
- In a small window the opened book keeps its cover, actions and tabs visible.

## [0.4.0-alpha.3](docs/releases/v0.4.0-alpha.3.md) (pre-release)

- Choose 25, 50 or 100 books per page separately for ExHentai and nhentai.
- Book details and page previews have more room when you widen the window.
- **Download** stays beside **Read**, and the download button stays visible while you scroll through options.
- ExHentai shows the quoted archive price on the confirmation button.
- ExHentai can save original images when a book mixes full-size pages and separate original files.
- Going back or refreshing a gallery no longer repeats books at page boundaries.
- A failed jump keeps your place in the gallery.
- Filtered galleries no longer show a full page range when the site supplies none.
- nhentai shows its own tags instead of ExHentai categories.
- Short windows no longer cut off the language list or the button that returns you to results.
- macOS now includes the keyboard focus fix from the Windows version of alpha.2.
- Windows notices when a local book disappears or returns, even if the folder timestamp stays the same.
- Fixed a crash when closing Koma on Windows.
- The picture cache keeps recently viewed images when several files share a timestamp.

## [0.4.0-alpha.2](docs/releases/v0.4.0-alpha.2.md) (pre-release)

- macOS: The window buttons hide together with the top bar.
- Windows: Screen readers can press chosen buttons and open drop-down menus.
- Windows: The keyboard keeps working after pressed buttons disappear.

## [0.4.0-alpha.1](docs/releases/v0.4.0-alpha.1.md) (pre-release)

- New layout with a top bar and books that open in place.
- Separate ExHentai and nhentai pages with result pages.
- E-Hentai removed as a source; saved books move to ExHentai.
- Bulk import of folders, ZIP and CBZ files with picked covers.
- BMP and TIFF pictures.
- Updates installed from inside Koma.
- macOS: the Keychain is no longer used. Sign in and set the app lock once more.
- Per-site blocking rules and `ComicInfo.xml` in ZIP files.

## [0.3.0](docs/releases/v0.3.0.md)

- New dark and light themes.
- Filters picked from lists instead of typed.
- Language and translation filters.

## [0.2.0](docs/releases/v0.2.0.md)

- macOS on Apple silicon.
- Local folders, ZIP and CBZ files.
- One sign-in for E-Hentai and ExHentai.

## [0.1.0](docs/releases/v0.1.0.md)

- First release for Windows x64.
