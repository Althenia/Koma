# Using Koma

## Find your way around

The top bar holds Home, ExHentai, nhentai, Library, AI, Downloads and Settings.

- **ExHentai and nhentai** each keep their own tabs, and every tab keeps its own search, filters and page. Type the words you search for and pick the rest from the filter rows. The bar at the bottom turns pages, and ExHentai can also jump to a date.
- **Library** holds saved books, reading history and folders.
- **Settings** has a search line and one page per subject.

Sign in to ExHentai with your E-Hentai account. You can search, read and download individual pages on nhentai without signing in. Favorites, comments, site archives and torrents need an account.

## Keep searches in tabs

ExHentai and nhentai each have a row of tabs above the search line, like a browser. Each tab keeps its own words, filters, sort order, books per page, page, scroll position and open book with its details. Switching tabs shows all of that again at once.

- Click a tag, artist, group or other name in a book's details, or **Related books**, and the search opens in a new tab beside the current one. The tab you came from stays exactly as it was. Hold Ctrl (macOS: Command) while you click, or click with the middle button, to open the tab in the background.
- **+** or Ctrl+T opens an empty tab at the end of the row. **×**, a middle click on the tab or Ctrl+W closes it. Closing the last tab empties it instead.
- Ctrl+Shift+T opens the tab you closed last, at its place, with its search and page.
- Ctrl+Tab and Ctrl+Shift+Tab go to the next and previous tab. Drag a tab to move it.
- A tab shows a circular arrow while its books load and an info mark when they could not load. When there are many tabs, they get narrower and then the row scrolls.

Koma remembers your tabs, their order and the chosen tab when it closes, and loads their books again when you open it. To save memory, only the 8 tabs you used last keep their books while Koma runs. An older tab loads its page again when you go back to it.

## Choose how many books to show

On a paged gallery, open **25 per page** beside the sort order. Choose **25**, **50** or **100**. Koma starts at the first page and remembers the choice separately for each site. **Previous** and **Next** move by the selected number of results. Filters, hidden books and the end of the list can leave fewer books on a page.

**Book length** filters the books themselves. For example, **Up to 25** shows books with at most 25 pages. **Kind** is an ExHentai filter. On nhentai, use **All tags** or a search suggestion to pick a tag from that site.

## Download a book

**Read online** opens a search result or book in the reader without adding a download. The same reading settings and bookmarks apply.

**Downloads** separates **Queue**, **Completed** and **Failed**. Completed books offer **Read** and **Decen book**.

Open a book and choose **Download** beside the reading button. Koma starts at once with the picture size and group you used last and shows progress in the book's **Download** tab. If Settings ask you to choose first, the tab opens with the choices and a **Download** button that stays in place while you scroll. A saved book shows **In Downloads**.

- **Page by page, original images** saves the site's original pages in a ZIP. On ExHentai this uses your image quota. If Koma cannot verify that a page is the original, it stops rather than saving a smaller image. Choose **Page by page, smaller images** if you prefer those. On nhentai there is only one page size.
- **Original archive** asks ExHentai for its own ZIP. Review the quoted cost and choose whether to keep the ZIP after extraction. **Decline** or **Esc** returns to the choices without authorizing a charge.

## Sort your Library

**Bookmark page** in the reader saves a page in **Library → Bookmarks**, independently of your reading position. Press the bookmark again to remove it. Select several saved books and choose **Decen** to run them together.

Choose **New folder…** in the Library to make a folder for any books you like. Drag a cover onto a folder in the tray that appears while you drag, or choose **Move to folder…** on a book. Esc stops a drag. Removing a folder keeps its books in your library.

**Tags** lists every tag on the current shelf. Include or exclude tags to narrow the shelf.

## Import your folders

Press Ctrl+O, or drop folders, ZIP or CBZ files on the window. Koma looks through every folder inside, makes a book of each folder of pictures, sorts the pages and takes title and artist from the folder name. Check the list, then leave the files where they are or copy them to the Koma folder.

Koma picks each cover. To change one, click it in the list or choose **Choose another cover** on the book.

## Read like a book

When the window is wider than tall, the reader shows two pages side by side, mirrored for right to left. A picture that is already two pages wide fills the spread alone, and the pages after it pair up again. Press S or choose **One** under **Pages** for single pages; Koma keeps that choice.

Pages turn with a page flip. Click or tap either side, use the arrow keys, Page Up/Page Down or Home/End, or drag a page edge and let go past half way. Esc puts a dragged page back. Choose **Fade** or **Off** under **Page turn**. With reduced motion on, pages turn at once.

## Enhance pages

Koma can find censored areas, rebuild them, remove blur and enlarge pages, all on this computer. Only books whose pages are on the device can be enhanced: local books and downloaded ones. Pages are never uploaded.

**Decen book** starts setup if needed and checks every page of a local or downloaded book. Koma repairs detected bars and mosaics, then checks the result again. If anything remains, it tries a new seed. A clear result becomes active automatically without replacing a version you chose. After four unsuccessful passes the page stays unchanged for review. The detector can miss areas or flag the wrong ones.

**AI → Books** lists books on this device. **Processing** shows progress and lets you pause or stop. If you stop setup, the job stays queued. **Completed** offers **Read**, **Compare** and, when needed, **Review**. **Retry failed** runs only failed pages.

- **From the reader**, open **More** (O) and choose **Enhance…**. Pick this page, the pages on screen or the whole book.
- **From a book**, open its menu and choose **Enhance…** for the whole book.
- **From the Library**, Cmd-click (Ctrl-click on Windows) books, Shift-click a run, or press X on the selected cover, then choose **Enhance…** in the bar at the bottom. Esc clears the choice.

**Auto** finds censored areas and rebuilds confident ones with MOSS. **Decen** uses DiffusionCreamPy. **Find only** saves marks without changing pixels. **Adjust steps** lets you combine detection, reconstruction, blur removal and enlargement, set strength and size, or save a recipe with **Remember for this book** or **Use for all books**. The footer shows the steps, count and estimated space before you start.

The first time, Koma downloads its own runtime and models into its own folder and shows the size, progress, **Pause**, **Resume** and **Stop setup**. You can keep reading. The pages you asked for continue by themselves when setup is done. **AI** lists enhancement jobs and their controls. **Downloads** is for transfers.

Rebuilt areas are generated. They approximate what the censor hid and are labeled that way.

### Compare and correct

For a detection-only pass, choose **More → Find censored areas**. When detections are available, choose **Review** in the **AI** tab or **More → Review and Decen…** in the reader. Amber marks selected areas. Uncertain bars and mosaics stay out until you choose **Take in**. Correct the mask with Add (A), Erase (E), Leave out or take in (X) and Expand (G); undo with Cmd+Z.

**Decen (R)** runs the [DiffusionCreamPy](https://github.com/Schwi-AI/DiffusionCreamPy) workflows locally on the selected areas without running detection, deblurring or enlarging again. On first use, Koma needs Animagine XL 4.0 Opt and ControlNet Union SDXL ProMax (9.45 GB together). Matching files can be imported under **Settings → Enhancement**. The generated preview opens in the same view. It is an approximation, not the original hidden detail. A different seed makes another version. **Auto** continues to use MOSS.

To revisit a result, choose **Compare with the original** on a page or **Compare** in **AI**. Drag the split, press F to fit or 1 for actual pixels, scroll with Cmd or Ctrl to zoom, hold Space for the original, press M for the mask. Pick a version, then **Use this version** (Enter) or **Discard**. **Export…** writes the book in reading order to a new folder or CBZ, each page as its chosen version or its original. **Revert this book to its originals** removes the results; the original files are never changed.

The reader shows chosen versions in place of the originals without changing the page order, spreads, direction, bookmarks or your place. **Show enhanced pages** in the book menu switches back to the originals. Settings → Enhancement holds the default recipe, the runtime and models, and the storage limit for previews.

## Updates

The **Update** notice opens the release notes. You can pause, resume or stop the download. Koma verifies the file before offering a restart. **Later** keeps the downloaded update until Koma closes.

## Shortcuts

On macOS, use Command for Ctrl, except in Ctrl+Tab. Elsewhere in Koma, Ctrl+Tab moves the keyboard focus like Tab, and Ctrl+1 to Ctrl+9 always open places, not tabs.

| Keys | Action |
| --- | --- |
| Ctrl+1 to Ctrl+9 | Home, ExHentai, nhentai, Library, Downloads, History, Read later, Favorites, Settings |
| Ctrl+0 | AI |
| Ctrl+O | Import |
| Ctrl+K / Ctrl+F | Commands / search |
| Ctrl+B / Ctrl+Shift+F | More filters / saved searches |
| Ctrl+L | Open a copied gallery link |
| Ctrl+T / Ctrl+W | New tab / close tab, on ExHentai and nhentai |
| Ctrl+Shift+T | Open the closed tab again |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab (Control on macOS too) |
| Alt+Left | Back |
| Alt+Right or Alt+PageDown, Alt+PageUp | Next, previous result page |
| F5 or Ctrl+R | Reload the result page |
| Enter twice, or Space | Read the selected book |
| V / L | Favorite / Read later for the selected book |
| F11 (macOS: ⌃⌘F) | Full screen |
| Ctrl+Shift+L (macOS: ⌃⌘L) | Lock |

In the reader:

| Keys | Action |
| --- | --- |
| ←/→, Page Up/Page Down | Turn pages |
| Home / End / G / T | First / last / go to page / all pages |
| R / S / F / M | Direction / two pages / fit / options |
| O or Shift+F10 | More |
| = / - / 0 | Zoom in / out / reset |
| I / P / U / Esc | Controls / turn by itself / reload / back, or put back a dragged page |
| E (Windows) | Sharpen the picture |
| [ / ] | Previous / next book |

In the comparison view:

| Keys | Action |
| --- | --- |
| ←/→ | Previous / next page |
| Shift+←/→ | Move the split |
| Alt+arrows | Pan |
| F / 1 / = / - | Fit / actual pixels / zoom in / out |
| Space (hold) / O / M | Original while held / original / mask |
| H / A / E / X / G | Move / add / erase / leave out or take in / expand |
| [ / ] | Smaller / larger brush |
| Cmd+Z / Shift+Cmd+Z | Undo / redo mask edits |
| R / Enter / Esc | Run the area again / use this version / back to reading |
