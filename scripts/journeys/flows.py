import contextlib
import hashlib
import json
import pathlib
import plistlib
import shutil
import struct
import subprocess
import time

from app import KEYS, SIZES, DeadRoute, Releases, Sites, World, bundle, end, pictures, png, running

ALL = []
DEBUG = None
VERSION = "0.4.0-beta.2"
NEWER = "0.4.0-beta.3"
TITLE = 32
BAR = 68
NARROW = 1000
PLACES = ("nav-0", "nav-1", "nav-8", "nav-2", "nav-3", "nav-11", "nav-7")
CHORDS = ("cmd+1", "cmd+2", "cmd+3", "cmd+4", "cmd+5", "cmd+6", "cmd+7", "cmd+8", "cmd+9", "cmd+0", "cmd+o")


def flow(check):
    ALL.append((check.__name__.replace("_", " "), check))
    return check


@contextlib.contextmanager
def opened(work, binary, fixture="library", mode="refuse", **library):
    route = DeadRoute()
    route.mode = mode
    world = World(work / "flow", binary, fixture, route, **library)
    try:
        world.start()
        yield world, route
    finally:
        world.stop()
        route.close()


def inside(world, node):
    return node["frame"][0] - world.window[0], node["frame"][1] - world.window[1] - TITLE


def card(world, index=0):
    return world.find(f"book-*-{world.url(index)}")


@flow
def the_places_and_their_keys_share_one_top_bar(work, binary, views):
    with opened(work, binary) as (world, _):
        for place in PLACES + ("commands",):
            assert inside(world, world.reveal(place))[1] < BAR, f"{place} is not in the top bar"
        for gone in ("rail-toggle", "bottom-nav-*", "src-seg-*", "global-search"):
            assert not world.find(gone), f"{gone} is still shown"
        for chord in CHORDS:
            world.key(chord)
            assert "Ctrl+" not in world.texts(), f"{chord}: a label still says Ctrl on macOS"
            world.capture(views / f"key-{chord.replace('+', '-')}.png")
        assert "E-Hentai" not in [n.get("title") for n in world.tree()], "E-Hentai is offered as a source"


@flow
def ai_starts_from_books_and_keeps_setup_separate_from_downloads(work, binary, views):
    with opened(work, binary) as (world, _):
        world.press("nav-11")
        world.until(lambda: world.find("ai-library"), "the AI tab has no way to choose a book")
        assert world.find("ai-import") and not world.find("download-options")
        assert not world.find("enhance-status-*") and not world.find("setup-cancel")
        world.capture(views / "ai-books.png")
        world.click("ai-decensor-2")
        check_book_start(world, world.url(2))
        world.until(lambda: world.find("enhance-setup"), "stopped setup has no way back")
        world.press("enhance-setup")
        world.until(lambda: world.find("setup-cancel"), "cannot recover setup")
        world.press("setup-cancel")
        world.press("enhance-cancel-1")
        world.until(lambda: not world.find("enhance-cancel-1"), "batch not cancelled")
        world.press("ai-shelf")
        world.press("ai-library")
        world.until(lambda: card(world), "AI does not open the library")
        world.key("alt+left")
        world.press("ai-settings")
        world.until(lambda: world.find("enhance-setup-now"), "AI does not open enhancement setup")
        world.key("cmd+5")
        assert world.find("download-options") and not world.find("ai-settings")
        command(world, "Go to AI", "Go to AI")
        world.until(lambda: world.find("ai-import"), "the command does not open AI")
        world.press("ai-import")
        world.until(lambda: world.find("import-back"), "AI does not open import")
    with opened(work, binary, fixture="empty") as (world, _):
        world.key("cmd+0")
        world.until(lambda: world.find("ai-library"), "empty AI view offers no library route")
        assert world.find("ai-import") and not world.find("ai-decensor-*")
        world.capture(views / "ai-empty.png")


@flow
def a_site_says_why_it_failed_and_retries(work, binary, views):
    with opened(work, binary) as (world, route):
        assert not [line for line in route.seen if "exhentai" in line or "nhentai" in line], "a site loaded at start"
        world.key("cmd+3")
        world.until(lambda: any("nhentai" in line for line in route.seen), "nhentai opened without loading", 10)
        world.until(lambda: "Try again" in world.texts() or world.find("*retry*"), "the failure offers no retry", 15)
        world.capture(views / "site-offline.png")
        asked = len(route.seen)
        retry = world.find("*retry*")
        assert retry, "there is no retry control"
        world.press(retry[0]["id"])
        world.until(lambda: len(route.seen) > asked, "retry sends nothing", 10)


@flow
def a_book_opens_in_the_wall_and_esc_gives_the_place_back(work, binary, views):
    with opened(work, binary) as (world, _):
        world.key("cmd+4")
        assert not world.find("detail-read"), "a book is open before one was chosen"
        world.press(f"book-*-{world.url(1)}")
        band = world.reveal("detail-read")
        assert inside(world, band)[1] > inside(world, card(world, 1)[0])[1], "the book did not open below its row"
        x, y, width, height = world.window
        for _ in range(20):
            if card(world) and card(world)[0]["frame"][1] > y + height / 4:
                break
            world.call(op="scroll", x=x + width / 2, y=y + height / 2, dy=240)
            world.settle()
        world.press(f"book-*-{world.url(0)}")
        titles = [n.get("title") or n.get("label") or n.get("value") for n in world.find("detail-title")]
        assert titles == [world.library["entries"][0]["title"]], f"a second book did not replace the first: {titles}"
        world.capture(views / "book-in-wall.png")
        world.key("escape")
        assert not world.find("detail-read"), "Esc keeps the book open"
        world.until(lambda: any(n.get("focused") for n in card(world)), "focus did not return to the book", 4)


@flow
def the_book_can_stand_beside_the_list(work, binary, views):
    with opened(work, binary, shelf_options=dict(beside=True), window_size=[1440, 900]) as (world, _):
        world.key("cmd+4")
        world.resize(1440, 900)
        world.press(f"book-*-{world.url(0)}")
        band = world.reveal("detail-read")
        assert card(world, 1), "the list left the screen"
        edge = max(n["frame"][0] + n["frame"][2] for index in range(8) for n in card(world, index))
        assert band["frame"][0] > edge, "the book is not to the right of the list"
        world.capture(views / "book-beside.png")
        world.resize(1199, 800)
        assert world.reveal("detail-read")["frame"][0] - world.window[0] < world.window[2] / 2, (
            "below 1200 px the book still stands beside the list"
        )


@flow
def keyboard_opens_reads_and_returns(work, binary, views):
    with opened(work, binary) as (world, _):
        world.key("cmd+4")
        world.tab_to(f"book-*-{world.url(0)}")
        world.key("enter")
        world.until(lambda: world.find("detail-read"), "Enter does not open the book")
        world.key("enter")
        world.until(lambda: not card(world), "a second Enter does not start reading")
        world.key("right")
        world.until(lambda: world.profile()["progress"][world.url(0)] > 4, "the page turn is not saved")
        world.key("i")
        world.capture(views / "reader.png")
        world.press("reader-back")
        world.until(lambda: world.find("detail-read") and card(world), "closing does not return to the book")


@flow
def labels_are_whole_where_there_is_room_in_every_language(work, binary, views):
    fonts = pathlib.Path(__file__).resolve().parents[2] / "apps/desktop/assets/fonts"
    cut = []
    for language in ("en", "zh-CN", "zh-TW", "ko", "pt-BR", "ru"):
        with opened(work, binary, locale=language) as (world, _):
            world.resize(1366, 768)
            for chord, names in (("cmd+4", (("import-folders", "SemiBold", 26), ("wall-sort", "Regular", 20),
                                            ("wall-view", "Regular", 20))),
                                 ("cmd+3", (("more-languages", "Regular", 20),)),
                                 ("cmd+5", (("download-options", "Regular", 20),)),
                                 # The dead route makes the book's details fail, so its panel offers another try.
                                 ("cmd+4", (("detail-retry", "Regular", 0), ("detail-transfers", "Regular", 26),
                                            ("detail-favorite", "Regular", 26), ("detail-later", "Regular", 26)))):
                world.key(chord)
                if names[0][0] == "detail-retry":
                    world.press(f"book-*-{world.url(0)}")
                    world.until(lambda: world.find("detail-retry"), "a failed book offers no other try", 20)
                for name, weight, beside in names:
                    node = world.reveal(name)
                    label = node.get("label") or node.get("title")
                    needs = world.call(op="measure", text=label, font=str(fonts / f"Geist-{weight}.ttf"))["width"]
                    has = node["frame"][2] - 12 - beside
                    if has < needs - 1:
                        cut.append(f"{language} {label!r} has {has:.0f} of {needs:.0f} px")
            world.capture(views / f"labels-{language}.png")
    assert not cut, "; ".join(cut)


@flow
def saved_books_are_counted_and_shown_as_finished(work, binary, views):
    with opened(work, binary) as (world, _):
        world.key("cmd+5")
        world.press("state-all")
        world.resize(1366, 960)
        rows = {n["id"] for n in world.until(lambda: world.find("inspect-*"), "no saved book is listed")}

        def count(name):
            node = world.find(name)[0]
            return int((node.get("label") or node.get("title")).rsplit(" ", 1)[1])

        assert (count("state-all"), count("state-Finished")) == (len(rows), len(rows)), (
            f"All {count('state-all')} and Finished {count('state-Finished')} stand above {len(rows)} books"
        )
        world.capture(views / "downloads-finished.png")
        world.press("state-Finished")
        world.settle()
        assert {n["id"] for n in world.find("inspect-*")} == rows, "Finished hides the saved books"
        assert world.find("offline-*") and world.find("download-decen-*"), "completed books lack direct actions"
        world.press("state-Paused")
        world.until(lambda: not world.find("inspect-*"), "Paused shows finished books")
        assert count("state-Finished") == len(rows), "a chosen state changes the other counts"


@flow
def a_long_list_of_downloads_scrolls_to_its_end(work, binary, views):
    with opened(work, binary, "queue") as (world, _):
        world.key("cmd+5")
        jobs = world.library["transfers"]
        first, last = (f"inspect-{jobs[index]['gallery']['url']}" for index in (0, -1))
        drawn = world.until(lambda: world.find("inspect-*"), "no job is shown")
        assert len(drawn) <= 24, f"{len(drawn)} of {len(jobs)} jobs are drawn at once"
        left, top, width, height = world.window
        for pattern, dy in ((last, -600), (first, 600)):
            for _ in range(40):
                if world.find(pattern):
                    break
                world.call(op="scroll", x=left + width / 2, y=top + height * 0.7, dy=dy)
            world.reveal(pattern)
            world.capture(views / f"downloads-{'end' if dy < 0 else 'start'}.png")


@flow
def the_pages_of_a_long_book_are_paged(work, binary, views):
    with opened(work, binary) as (world, _):
        world.key("cmd+4")
        world.press(f"book-*-{world.url(7)}")
        first = {n["id"] for n in world.find("preview-*")}
        world.press("preview-next")
        world.until(lambda: {n["id"] for n in world.find("preview-*")} - first, "the previews do not move on")


@flow
def folders_are_imported_with_the_system_dialog(work, binary, views):
    with opened(work, binary, "empty") as (world, _):
        source = world.root / "comics"
        for name in ("[ito haru] Night Train [English]", "Blue Hours", "Salt"):
            pictures(source / name, 4, len(name))
        world.key("cmd+o")
        world.press("*choose-folders*")
        world.choose_in_dialog(source)
        world.until(lambda: world.find("import-begin"), "the found books are not offered for review", 20)
        world.capture(views / "import-review.png")
        world.press("import-begin")
        world.until(lambda: len(world.profile().get("entries", [])) == 3, "three folders did not become three books", 30)
        assert any("Night Train" in e["title"] for e in world.profile()["entries"])
        assert sorted(source.glob("*/*.png")), "importing moved or removed the originals"


@flow
def a_known_folder_is_looked_through_again(work, binary, views):
    with opened(work, binary, "import") as (world, _):
        world.key("cmd+o")
        world.press("import-again-*")
        world.until(lambda: world.find("import-begin"), "a new folder is not offered", 20)
        world.press("import-begin")
        world.until(lambda: len(world.profile()["entries"]) == 2, "the new folder was not added", 30)
        world.key("cmd+o")
        world.press("import-forget-*")
        world.until(lambda: not world.profile().get("scan_roots"), "the folder is not forgotten")
        assert len(world.profile()["entries"]) == 2, "forgetting a folder removed its books"


@flow
def another_cover_can_be_chosen(work, binary, views):
    with opened(work, binary) as (world, _):
        world.key("cmd+4")
        local = next(i for i, e in enumerate(world.library["entries"]) if e["site"] == "Local")
        world.click(f"book-*-{world.url(local)}", right=True)
        world.press("menu-cover")
        world.press("cover-page-3")
        world.capture(views / "cover-chooser.png")
        world.press("use-cover")
        world.until(
            lambda: world.profile().get("covers", {}).get(world.url(local), {}).get("page") == 3,
            "the chosen cover is not saved",
        )
        world.stop()
        world.start()
        assert world.profile()["covers"][world.url(local)]["page"] == 3, "the cover did not survive a restart"


@flow
def e_hentai_data_moves_to_exhentai_once(work, binary, views):
    with opened(work, binary, "ehentai") as (world, _):
        world.key("cmd+4")
        world.press("wall-view")
        world.press("view-*")
        world.until(lambda: world.profile().get("schema") == 2, "the moved library is not saved")
        moved = world.profile()
        assert "e-hentai.org/g/" not in (world.data / "library.json").read_text(), "an E-Hentai address is left"
        url = "https://exhentai.org/g/300100/abcdef0123/"
        assert [e["url"] for e in moved["entries"]] == [url], "the two copies of one gallery are not one book"
        assert moved["progress"] == {url: 5}, "the further progress did not win"
        assert moved["favorites"] == [url] and moved["later"] == [url] and moved["history"] == [url]
        assert moved["searches"][0]["source"] == "Ex"
        assert (world.data / "Downloads/exhentai.org-300100.zip").is_file(), "the download was not adopted"
        world.stop()
        world.start()
        again = world.profile()
        for key in ("entries", "progress", "favorites", "later"):
            assert again[key] == moved[key], f"{key} changed on the second start"


@flow
def a_damaged_library_is_kept_and_replaced(work, binary, views):
    with opened(work, binary, "damaged") as (world, _):
        world.key("cmd+9")
        world.press("settings-Storage")
        world.press("recover-library")
        world.press("backup-original")
        world.until(lambda: list(world.data.glob("library-damaged-*.json")), "the damaged file was not kept")
        world.until(lambda: (world.data / "library.json").exists() and world.profile()["entries"] == [],
                    "no new library was started")


@flow
def every_place_fits_every_size_in_both_themes(work, binary, views):
    faults, limits = [], set()
    for dark in (True, False):
        with opened(work, binary, dark=dark) as (world, _):
            for width, height in SIZES:
                got = world.resize(width, height)
                if got[0] < width:
                    limits.add(f"this screen stops at {got[0]} px, so {width} px was not checked")
                for chord, place in (("cmd+1", "home"), ("cmd+2", "exhentai"), ("cmd+3", "nhentai"),
                                     ("cmd+4", "library"), ("cmd+5", "downloads"), ("cmd+0", "ai"), ("cmd+9", "settings"),
                                     ("cmd+o", "import"), ("cmd+4", "book")):
                    world.key(chord)
                    if place == "book":
                        world.press(f"book-*-{world.url(0)}")
                    world.settle()
                    name = f"{place}-{got[0]}x{got[1]}-{'dark' if dark else 'light'}"
                    world.capture(views / f"{name}.png")
                    left, _, wide, _ = world.window
                    clipped = sorted(
                        n["id"] for n in world.nodes
                        if n.get("id") and world.visible(n)
                        and (n["frame"][0] < left or n["frame"][0] + n["frame"][2] > left + wide + 1)
                    )
                    if clipped:
                        faults.append(f"{name} clips {clipped[:3]}")
                    if place == "book":
                        world.key("escape")
    assert not faults, "; ".join(faults)
    return "pass", "; ".join(sorted(limits))


@flow
def an_update_is_found_stopped_put_off_and_installed(work, binary, views):
    if not DEBUG:
        return "not run", "needs a debug build: pass it with --debug-app"
    if b"--releases" not in DEBUG.read_bytes():
        return "not run", "--debug-app is a release build, which asks GitHub only; build it without --release"
    stage = work / "update"
    shutil.rmtree(stage, ignore_errors=True)
    installed = bundle(stage / "installed", DEBUG, VERSION, work / "flow/home")
    program = installed / "Contents/MacOS/Koma"
    newer = bundle(stage / "newer", DEBUG, NEWER, work / "flow/home")
    packed = stage / "Koma-macos-arm64.zip"
    subprocess.run(["/usr/bin/ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", str(newer), str(packed)], check=True)
    releases = Releases(NEWER, packed)
    route = DeadRoute()
    world = World(work / "flow", program, "library", route, maintenance=dict(automatic=False))

    def version():
        return plistlib.loads((installed / "Contents/Info.plist").read_bytes())["KomaVersion"]

    try:
        world.start("--releases", releases.address)
        world.key("cmd+9")
        world.press("settings-Help")
        world.press("updates-now")
        world.until(lambda: world.find("updates-install"), "the newer version is not offered", 30)
        assert "/stored" not in releases.seen, "looking downloaded the update"
        world.capture(views / "update-found.png")
        world.press("updates-install")
        world.until(lambda: "/stored" in releases.seen and world.find("updates-stop"), "no download to stop", 60)
        world.press("updates-pause")
        assert world.find("updates-resume") and version() == VERSION
        world.press("updates-resume")
        assert world.find("updates-pause") and releases.seen.count("/stored") == 1
        world.press("updates-pause")
        world.press("updates-stop")
        world.until(lambda: world.find("updates-install"), "Stop does not give the offer back", 30)
        assert version() == VERSION, "a stopped download changed the app"
        releases.stall = False
        world.press("updates-install")
        world.until(lambda: world.find("updates-restart"), "the download is never ready", 180)
        world.press("updates-later")
        assert not world.find("updates-later") and world.find("updates-restart"), "Later loses the way to restart"
        assert version() == VERSION and world.process.poll() is None, "Later installed or closed Koma"
        world.capture(views / "update-later.png")
        world.press("updates-restart")
        world.until(lambda: world.process.poll() is not None, "Restart now does not close Koma", 30)

        def restarted():
            if version() != NEWER:
                return None
            return running(f"{program} --updated")

        pids = world.until(restarted, "the new version does not open", 120)
        world.attach(max(pids))
        world.until(lambda: world.find("nav-0"), "the new copy shows no window", 30)
        world.capture(views / "update-installed.png")
        assert world.profile()["entries"] == world.library["entries"], "the library changed across the update"
    finally:
        world.stop()
        end(stage)
        releases.close()
        route.close()


@flow
def a_failed_cover_is_tried_again(work, binary, views):
    with opened(work, binary) as (world, _):
        index = next(i for i, e in enumerate(world.library["entries"]) if e["site"] == "Local")
        path = pathlib.Path(world.url(index))
        sound = path.read_bytes()
        world.stop()
        path.write_bytes(b"not a zip")
        world.start()
        world.key("cmd+4")
        world.press(f"book-*-{world.url(index)}")
        world.until(lambda: world.find("detail-cover-retry"), "the failed cover offers no retry", 15)
        world.capture(views / "cover-failed.png")
        path.write_bytes(sound)
        world.press("detail-cover-retry")
        world.until(lambda: not world.find("detail-cover-retry"), "the repaired cover still says it failed", 15)


@flow
def refreshing_home_loads_failed_covers_again(work, binary, views):
    for refresh in (lambda world: world.key("cmd+r"), lambda world: command(world, "Refresh", "Refresh Home")):
        with opened(work, binary) as (world, _):
            world.stop()
            world.library["entries"] = [e for e in world.library["entries"] if e["site"] == "Local"]
            path = pathlib.Path(world.url())
            sound = path.read_bytes()
            path.write_bytes(b"not a zip")
            world.write()
            world.start()
            world.key("cmd+1")
            time.sleep(2)
            assert not world.coloured(views / "home-failed.png"), "a damaged book has a cover"
            path.write_bytes(sound)
            time.sleep(2)
            assert not world.coloured(views / "home-failed.png"), "the cover came back without a refresh"
            refresh(world)
            world.until(lambda: world.coloured(views / "home-refreshed.png"), "refreshing Home leaves the cover failed", 15)


@flow
def the_top_bar_hides_and_comes_back_as_chosen(work, binary, views):
    def wheel(world, dy):
        left, top, width, height = world.window
        world.call(op="scroll", x=left + width / 2, y=top + height * 0.8, dy=dy)
        world.settle()

    def buttons(world):
        return world.call(op="buttons")["frame"][0] >= world.window[0]

    def shown(world):
        moved = top - inside(world, world.find("wall-view")[0])[1]
        assert abs(moved) < 2 or abs(moved - BAR) < 2, f"the list moved by {moved} px"
        there = moved < 2
        assert buttons(world) == there, "the window buttons did not go with the bar"
        return there

    for mode, hides, shows in (("HideDown", -240, 120), ("HideUp", 120, -240), ("Off", -240, 120), ("Always", -240, 120)):
        with opened(work, binary, shelf_options={"bar": mode}) as (world, _):
            world.resize(1000, 600)
            world.key("cmd+4")
            top = inside(world, world.find("wall-view")[0])[1]
            assert buttons(world), f"{mode}: the window buttons are not there at first"
            if mode == "HideUp":
                wheel(world, shows)
                assert shown(world), f"{mode}: scrolling down hid the bar"
            wheel(world, hides)
            stays = mode in ("Off", "Always")
            assert shown(world) == stays, f"{mode}: the bar did not follow the choice"
            world.capture(views / f"bar-{mode}.png")
            if stays:
                continue
            wheel(world, shows)
            assert shown(world), f"{mode}: the bar did not come back"
            wheel(world, hides)
            world.tab_to("nav-*")
            assert shown(world), f"{mode}: focus in the bar did not bring it back"
            world.key("cmd+1")
            wheel(world, shows)
            assert buttons(world), f"{mode}: the bar is not there on Home"
            wheel(world, hides)
            assert not buttons(world), f"{mode}: the bar did not follow the choice on Home"


@flow
def bookmarks_reopen_an_exact_page_independently_of_progress(work, binary, views):
    with opened(work, binary, reduced_motion=False, reader=dict(immersive=False)) as (world, _):
        url = world.url(2)
        world.key("cmd+4")
        world.press(f"book-*-{url}")
        world.press("detail-read")
        world.press("reader-bookmark")
        world.until(lambda: world.profile().get("bookmarks", {}).get(url) == [2], "bookmark not persisted")
        world.press("reader-right")
        world.until(lambda: world.profile()["progress"][url] != 2, "page did not advance")
        world.stop()
        world.start()
        world.key("cmd+4")
        world.press("shelf-bookmarks")
        world.capture(views / "bookmarks.png")
        world.press("bm-open-*-2")
        world.until(lambda: world.profile()["progress"][url] == 2, "bookmark opened the last read page")
        world.press("reader-bookmark")
        world.until(lambda: url not in world.profile()["bookmarks"], "bookmark was not removed")


@flow
def the_reader_turns_pages_by_its_buttons(work, binary, views):
    # Saves wait for five quiet seconds, longer than the immersive hide timer.
    with opened(work, binary, reader=dict(immersive=False)) as (world, _):
        world.key("cmd+4")
        world.press(f"book-*-{world.url(0)}")
        world.press("detail-read")
        world.until(lambda: world.find("reader-right"), "the reader has no turn buttons")

        def page():
            return world.profile()["progress"][world.url(0)]

        for first, second in (("reader-right", "reader-left"), ("reader-left", "reader-right")):
            start = page()
            world.press(first)
            world.until(lambda: page() != start, f"{first} turns no page", 25)
            world.press(second)
            world.until(lambda: page() == start, f"{second} does not turn back", 25)
        world.capture(views / "reader-buttons.png")


@flow
def the_archive_page_opens_sets_its_limit_and_goes_back(work, binary, views):
    with opened(work, binary) as (world, _):
        world.key("cmd+5")
        world.press("open-archives")

        def limit():
            found = world.find("archive-jobs-more") + world.find("archive-jobs-less")
            return sorted(n.get("title") or n.get("label") or "" for n in found)

        before = world.until(limit, "the archive page has no limit for jobs")
        world.press("archive-jobs-less")
        if limit() == before:
            world.press("archive-jobs-more")
        world.until(lambda: limit() != before, "the limit does not change")
        changed = limit()
        world.capture(views / "archives.png")
        world.press("archives-back")
        world.until(lambda: world.find("download-options"), "Back does not return to Downloads")
        world.stop()
        world.start()
        world.key("cmd+5")
        world.press("open-archives")
        world.until(lambda: limit() == changed, "the limit did not survive a restart")


@flow
def quitting_right_after_a_change_keeps_it(work, binary, views):
    with opened(work, binary) as (world, _):
        world.key("cmd+9")
        world.press("settings-Library")
        before = world.profile().get("simple_home", False)
        node = world.reveal("simple-home")
        assert world.call(op="press", node=node["i"])["ok"], "simple-home refused to be pressed"
        time.sleep(0.3)
        world.call(op="key", code=KEYS["q"], flags=["cmd"])
        world.until(lambda: world.process.poll() is not None, "Cmd+Q does not quit", 4)
        assert world.profile().get("simple_home", False) != before, "the change was lost on quit"
        world.stop()
        world.start()
        world.key("cmd+9")
        world.press("settings-Library")
        assert world.profile().get("simple_home", False) != before, "the change is gone after a restart"
        world.capture(views / "after-quit.png")


def open_local_page_menu(world):
    world.until(lambda: world.find("reader-tools"), "the reader tools did not appear")
    world.key("o")
    world.until(lambda: world.find("reader-enhance"), "the local page menu did not open")


@flow
def detections_open_for_decensor_before_a_preview_exists(work, binary, views):
    """Seed only a detector result. Nothing is installed and no model is called."""
    for dark, size in ((True, (1366, 768)), (False, (800, 600))):
        with opened(work, binary, dark=dark) as (world, _):
            world.resize(*size)
            book = world.url(2)
            world.key("cmd+4")
            world.press(f"book-*-{book}")
            world.press("detail-read")
            assert not (world.data / "Images").exists(), "the isolated reader already has an image folder"
            open_local_page_menu(world)
            assert world.find("reader-detect") and not world.find("reader-decensor")
            world.press("reader-folder")
            world.until(lambda: world.find("reader-notice"), "the missing folder left no notice")
            assert "The folder is created when you save an image." in world.texts()
            world.until(lambda: world.coloured(views / f"reader-notice-{size[0]}.png"),
                        "the page behind the notice did not render")
            world.press("reader-notice")
            assert not world.find("reader-notice"), "pressing the notice did not dismiss it"
            open_local_page_menu(world)
            world.press("reader-detect")
            world.until(lambda: world.find("restore-run"), "direct detection did not open the recipe")
            assert "Find censored areas on 1 page" in world.texts()
            world.key("escape")
            assert world.find("reader-*") and not world.find("restore-run"), "Esc did not return to the reader"
            # This book resumes on page 2. Stored mask keys use zero-based page indices.
            folder = world.data / "Restoration" / "masks"
            folder.mkdir(parents=True, exist_ok=True)
            name = hashlib.sha256(f"{book}\n1".encode()).hexdigest()
            bounds = dict(x=180, y=400, width=240, height=60)
            mask = dict(width=600, height=900, window=bounds, runs=[0, 14400])
            region = dict(id=1, bounds=bounds, score=0.9, cell=0, mask=mask, review="Pending")
            region["class"] = "bar"
            saved = folder / f"{name}.json"
            saved.write_text(json.dumps(dict(width=600, height=900, detected=[region], edits=[])))
            open_local_page_menu(world)
            assert not world.find("reader-detect"), "saved detections still offer a fresh scan"
            world.press("reader-decensor")
            assert world.find("compare-include-1") and not world.find("compare-accept")
            button = world.reveal("compare-rerun")
            assert "Decen (R)" in (button.get("title") or button.get("label") or "")
            world.key("r")
            assert not world.find("setup-*") and not world.find("compare-version-*")
            world.until(lambda: world.coloured(views / f"decensor-review-{size[0]}.png"),
                        "the page did not render for review")
            world.press("compare-include-1")
            world.until(lambda: json.loads(saved.read_text())["edits"] == [{"Include": 1}],
                        "the review decision was not saved")
            world.key("escape")
            open_local_page_menu(world)
            world.press("reader-decensor")
            assert not world.find("compare-include-1"), "the reviewed area was forgotten"
            world.until(lambda: world.coloured(views / f"decensor-ready-{size[0]}.png"),
                        "the reviewed page did not render")
            world.key("cmd+z")
            world.until(lambda: world.find("compare-include-1"), "undo did not restore the pending bar")


def check_book_start(world, book):
    world.until(lambda: world.find("setup-cancel"), "one click did not start first-use setup", 15)
    assert not world.find("restore-run"), "whole-book shortcut still needs confirmation"
    world.press("setup-cancel")
    queue = world.data / "Restoration" / "queue.json"
    world.until(lambda: queue.is_file() and len(json.loads(queue.read_text())["jobs"]) == 12,
                "not all 12 pages were queued", 15)
    jobs = json.loads(queue.read_text())["jobs"]
    assert len({j["batch"] for j in jobs}) == 1
    assert jobs[0]["batch"] in json.loads((queue.parent / "batches.json").read_text())["automatic"]
    assert {j["page"]["book"] for j in jobs} == {book}
    assert sorted(j["page"]["index"] for j in jobs) == list(range(12))
    for job in jobs:
        recipe = job["recipe"]
        assert recipe["detect"] and recipe["reconstruct"]["diffusion_cream"]
        assert not recipe["deblur"] and not recipe["upscale"]
    return queue


def seed_book_previews(queue):
    """Stand in for the runtime only, using the submitted jobs and their real source hashes."""
    root = queue.parent
    saved = json.loads(queue.read_text())
    sources = json.loads((root / "batches.json").read_text())["sources"]
    entries = {}
    for i, job in enumerate(saved["jobs"]):
        if i < 2:
            image = png(600, 900, 40 + i)
            key = dict(page=job["page"], source=sources[str(job["id"])], mask="fixture", seed=20,
                       runtime="fixture", models=[], settings=[["Detect", "{}"], ["Reconstruct", "{}"]])
            variant = hashlib.sha256(image).hexdigest()
            (root / "results" / "variants" / f"{variant}.png").write_bytes(image)
            entries[variant] = dict(id=variant, key=key, kind="Preview", bytes=len(image), width=600,
                                    height=900, layout="Rgb", sha256=variant, used=i + 1)
            job["state"] = {"Done": {"variant": variant}}
        elif i == 2:
            job["state"] = {"Failed": {"error": "graphics-memory"}}
        else:
            job["state"] = {"Skipped": {"reason": "review" if i == 3 else "clean"}}
    index = root / "results" / "index.json"
    index.write_text(json.dumps(dict(entries=entries, clock=2, limit=None)))
    queue.write_text(json.dumps(saved))
    return index


@flow
def accepted_spreads_stay_visible_through_interrupted_turns(work, binary, views):
    """Use known-colour local fixtures at the model boundary, never real pages."""
    with opened(work, binary, reduced_motion=False,
                reader=dict(immersive=False, flow="Spread", first_alone=False)) as (world, _):
        url = world.url(2)
        world.press(f"book-*-{url}")
        world.press("detail-decensor")
        queue = check_book_start(world, url)
        world.stop()
        saved = json.loads(queue.read_text())
        sources = json.loads((queue.parent / "batches.json").read_text())["sources"]
        entries = {}
        for i, job in enumerate(saved["jobs"]):
            image = png(600, 900, (34, 49)[i % 2])
            variant = hashlib.sha256(image + bytes([i])).hexdigest()
            key = dict(page=job["page"], source=sources[str(job["id"])], mask="fixture", seed=i,
                       runtime="fixture", models=[], settings=[["Detect", "{}"], ["Reconstruct", "{}"]])
            (queue.parent / "results" / "variants" / f"{variant}.png").write_bytes(image)
            entries[variant] = dict(id=variant, key=key, kind="Accepted", bytes=len(image), width=600,
                                    height=900, layout="Rgb", sha256=hashlib.sha256(image).hexdigest(), used=i + 1)
            job["state"] = {"Done": {"variant": variant}}
        (queue.parent / "results" / "index.json").write_text(json.dumps(dict(entries=entries, clock=len(entries), limit=None)))
        queue.write_text(json.dumps(saved))
        world.start()
        world.resize(1366, 768)
        world.press(f"book-*-{url}")
        world.press("detail-read")
        world.until(lambda: "Compare versions" in world.texts(), "accepted spread did not load")
        assert world.find("reader-seek")[0]["value"] == 2
        world.capture(views / "spread-start.png")
        paths = []
        for button in ("reader-right", "reader-left", "reader-right", "reader-left"):
            node = world.reveal(button)
            assert world.call(op="press", node=node["i"])["ok"]
            expected = 4 if button == "reader-right" else 2
            world.until(lambda: world.find("reader-seek")[0]["value"] == expected, "spread did not turn")
            path = views / f"spread-turn-{len(paths)}.png"
            world.capture(path)
            paths.append(path)
        world.settle()
        assert world.find("reader-seek")[0]["value"] == 2
        paths.append(views / "spread-settled.png")
        world.capture(paths[-1])
        for path in [views / "spread-start.png", *paths]:
            bmp = world.root / "turn.bmp"
            subprocess.run(["sips", "-Z", "360", "-s", "format", "bmp", str(path), "--out", str(bmp)],
                           check=True, capture_output=True)
            data = bmp.read_bytes()
            start = struct.unpack_from("<I", data, 10)[0]
            width, height = struct.unpack_from("<ii", data, 18)
            height = abs(height)  # top-down BMPs have a negative row count
            step = struct.unpack_from("<H", data, 28)[0] // 8
            stride = (width * step + 3) // 4 * 4
            for x in (width * 35 // 100, width * 65 // 100):
                at = start + height // 2 * stride + x * step
                blue, green, red = data[at:at + 3]
                assert min(red, blue) > green + 40, (path.name, x, red, green, blue)


@flow
def decensor_book_keeps_the_whole_book_in_one_request(work, binary, views):
    for dark in (False, True):
        with opened(work, binary, dark=dark) as (world, _):
            book = world.url(2)
            world.resize(800, 600)
            world.press("nav-2")
            world.press(f"book-*-{book}")
            assert world.find("detail-decensor")
            world.press("detail-menu")
            assert world.find("menu-decensor-book")
            world.press("menu-enhance")
            world.press("restore-decensor")
            assert "Decen 12 pages" in world.texts()
            assert not world.find("restore-step-*") and not world.find("restore-default")
            world.key("escape")
            world.press("detail-read")
            world.until(lambda: world.find("reader-decensor-book"), "no whole-book action")
            open_local_page_menu(world)
            world.press("reader-enhance")
            world.press("restore-scope-2")
            world.press("restore-decensor")
            assert "Decen 12 pages" in world.texts() and not world.find("restore-step-*")
            world.capture(views / f"whole-book-{dark}.png")
            world.press("restore-scope-0")
            assert "Decen 1 page" in world.texts()
            world.press("restore-scope-2")
            world.press("restore-customize")
            assert world.find("restore-remember") and world.find("restore-default")
            world.press("restore-step-Deblur")
            world.press("restore-step-Upscale")
            assert world.find("restore-strength-*") and world.find("restore-scale-*")
            world.press("restore-customize")
            assert not world.find("restore-step-*") and "Decen 12 pages" in world.texts()
            world.press("restore-decensor")
            world.key("escape")
            assert not world.find("restore-run") and not world.find("setup-cancel")
            if dark:
                world.press("reader-back")
                world.tab_to("detail-decensor")
                world.key("enter")
            else:
                world.click("reader-decensor-book")
            queue = check_book_start(world, book)
            world.stop()
            index = seed_book_previews(queue)
            world.start()
            world.resize(*((1366, 768) if dark else (800, 600)))
            world.key("cmd+0")
            world.press("ai-completed")
            world.until(lambda: world.find("enhance-use-1"), "finished previews cannot be used together")
            assert world.find("enhance-compare-1") and world.find("enhance-review-1") and world.find("enhance-retry-1")
            assert "Use 2 previews" in world.texts() and "1 page failed" in world.texts()
            world.capture(views / f"ai-results-{dark}.png")
            world.press("enhance-use-1")
            world.until(lambda: not world.find("enhance-use-1") and "Previous choices were kept" in world.texts(),
                        "bulk preview use did not finish")
            assert [v["kind"] for v in json.loads(index.read_text())["entries"].values()] == ["Accepted", "Accepted"]
            world.stop()
            world.start()
            world.key("cmd+0")
            world.press("ai-completed")
            world.until(lambda: world.find("enhance-review-1"), "review missing on restart")
            assert not world.find("enhance-use-1")
            world.press("enhance-compare-1")
            world.until(lambda: world.find("compare-accept"), "compare missed the generated page")


@flow
def pages_are_enhanced_from_the_reader_details_and_a_library_selection(work, binary, views):
    """Every way into enhancing, at the sizes the brief names, in both themes, mostly by keyboard.
    Setup starts for real and is stopped at once; no model runs here."""
    def submitted(world, expected, stage):
        queue = world.data / "Restoration" / "queue.json"
        world.until(lambda: queue.is_file() and len(json.loads(queue.read_text())["jobs"]) >= len(expected),
                    f"{stage}: missing jobs", 15)
        jobs = json.loads(queue.read_text())["jobs"]
        actual = [(job["page"]["book"], job["page"]["index"]) for job in jobs]
        assert sorted(actual) == sorted(expected), f"{stage}: wrong books, missing or duplicate pages"
        return jobs

    local = 2
    for dark in (True, False):
        theme = "dark" if dark else "light"
        for width, height in ((1366, 768), (800, 600)):
            with opened(work, binary, dark=dark) as (world, _):
                assert world.resize(width, height) == (width, height)
                size = f"{width}x{height}"
                book = world.url(local)
                original = hashlib.sha256(pathlib.Path(book).read_bytes()).digest()
                world.key("cmd+4")
                world.press(f"book-*-{world.url(local)}")
                world.press("detail-read")
                open_local_page_menu(world)
                world.press("reader-enhance")
                world.until(lambda: world.find("restore-run"), "Enhance… opens no sheet")
                world.press("restore-scope-0")
                assert "Enhance 1 page" in world.texts()
                assert not world.find("restore-step-*")
                world.press("restore-customize")
                for step in ("Detect", "Reconstruct", "Deblur", "Upscale"):
                    assert world.find(f"restore-step-{step}"), f"the sheet has no {step} switch"
                world.capture(views / f"enhance-sheet-{size}-{theme}.png")
                world.press("restore-step-Upscale")
                world.until(lambda: world.find("restore-scale-*"), "turning on Enlarge offers no size")
                world.capture(views / f"enhance-sheet-upscale-{size}-{theme}.png")
                world.tab_to("restore-run")
                world.key("enter")
                world.until(lambda: world.find("setup-cancel") or world.find("setup-done"),
                            "running with nothing installed does not offer setup", 15)
                world.capture(views / f"enhance-setup-{size}-{theme}.png")
                expected = [(book, 1)]  # reader resumes on page two, queue indices start at zero
                assert submitted(world, expected, "Reader")[0]["recipe"]["upscale"]
                if world.find("setup-cancel"):
                    world.press("setup-cancel")
                world.press("reader-back")
                world.press("detail-menu")
                world.press("menu-enhance")
                assert "Enhance 12 pages" in world.texts() and not world.find("restore-scope-*")
                world.capture(views / f"enhance-details-{size}-{theme}.png")
                world.press("restore-run")
                world.until(lambda: world.find("setup-cancel"), "Details did not start setup")
                expected.extend((book, i) for i in range(12))
                jobs = submitted(world, expected, "Details")
                assert len({job["batch"] for job in jobs}) == 2
                world.press("setup-cancel")
                world.key("escape")
                world.key("cmd+5")
                world.until(lambda: world.find("download-options"), "Downloads did not open")
                assert not world.find("enhance-*"), "AI work was mixed into Downloads"
                world.key("cmd+0")
                world.until(lambda: world.find("enhance-cancel-*") or world.find("enhance-pause-*"),
                            "AI shows no enhancing work")
                assert not world.find("download-options"), "Downloads was mixed into AI"
                world.capture(views / f"enhance-jobs-{size}-{theme}.png")
                for cancel in world.find("enhance-cancel-*"):
                    world.press(cancel["id"])
                world.key("cmd+9")
                if world.find("settings-menu-toggle"):
                    world.press("settings-menu-toggle")
                world.press("settings-Enhancement")
                world.until(lambda: world.find("enhance-limit-*"), "Settings has no enhancement page")
                world.capture(views / f"enhance-settings-{size}-{theme}.png")
                world.key("cmd+4")
                world.tab_to(f"book-*-{world.url(local)}")
                world.key("x")
                world.until(lambda: world.find("multi-enhance-btn"), "X picks no book")
                world.capture(views / f"enhance-picked-{size}-{theme}.png")
                world.press("multi-enhance-btn")
                world.until(lambda: world.find("restore-close"), "the picked books open no sheet")
                world.capture(views / f"enhance-books-{size}-{theme}.png")
                assert "Enhance 12 pages" in world.texts() and not world.find("restore-scope-*")
                world.key("escape")
                world.key("escape")
                assert not world.find("multi-enhance-btn"), "Esc does not clear the picked books"
                world.tab_to(f"book-*-{book}")
                world.key("x")
                world.press("multi-enhance-btn")
                world.press("restore-run")
                world.until(lambda: world.find("setup-cancel"), "Library selection did not start setup")
                expected.extend((book, i) for i in range(12))
                jobs = submitted(world, expected, "Library")
                assert len({job["batch"] for job in jobs}) == 3
                assert all(job["state"] == "Cancelled" for job in jobs[:13])
                world.press("setup-cancel")
                assert hashlib.sha256(pathlib.Path(book).read_bytes()).digest() == original
    return "pass", "no model ran: compare, accept and export need an installed runtime"


SECRETS = dict(member="7314159", password="f00dfacecafe", igneous="0ddba11")


@contextlib.contextmanager
def stand_in(work, place):
    server = Sites()
    route = DeadRoute()
    world = World(work / "flow", DEBUG, "empty", route)
    try:
        world.sign_in("exhentai.org", dict(cookie=(
            f"ipb_member_id={SECRETS['member']}; ipb_pass_hash={SECRETS['password']}; "
            f"igneous={SECRETS['igneous']}"
        )))
        world.start("--sites", server.address)
        world.key(place)
        world.until(lambda: world.find("book-*"), "the stand-in page shows no books", 30)
        yield world, server
    finally:
        world.stop()
        server.close()
        route.close()


def site_flow(run):
    def check(work, binary, views):
        if not DEBUG:
            return "not run", "needs a debug build: pass it with --debug-app"
        if b"--sites" not in DEBUG.read_bytes():
            return "not run", "--debug-app has no --sites, so it can only ask the real sites"
        run(work, views)

    check.__name__ = run.__name__
    return flow(check)


def asked(world, server, part, what):
    world.until(lambda: any(part in path for path in server.seen), what, 20)


def command(world, typed, label):
    world.key("cmd+k")
    world.type(typed)
    world.press(f"command-{label}")


@site_flow
def closing_a_search_restores_the_previous_book_and_reopens_the_draft(work, views):
    with stand_in(work, "cmd+3") as (world, _):
        world.press("book-*-https://nhentai.net/g/1001/")
        world.press("book-tab-Overview")
        world.press("nh-new-tab")
        world.key("cmd+f")
        world.type("night")
        world.key("enter")
        world.until(lambda: world.find("nh-tab-close-1"), "second tab is missing")
        world.press("nh-tab-close-1")
        world.until(lambda: world.find("detail-read"), "the previous book was not restored")
        assert world.find("book-tab-Overview")[0].get("value") is True, "the book subtab was lost"
        world.press("nh-reopen-tab")
        world.until(lambda: "night" in world.texts().lower(), "closed query was lost")
        world.key("cmd+2")
        assert "night" not in world.texts().lower(), "nhentai draft leaked across sources"
        world.key("cmd+3")
        world.until(lambda: "night" in world.texts().lower(), "site switch lost the draft")
        world.capture(views / "restored-search.png")


@site_flow
def online_reading_leaves_the_download_queue_alone(work, views):
    for chord in ("cmd+2", "cmd+3"):
        with stand_in(work, chord) as (world, _):
            before = world.profile().get("transfers", [])
            world.press("result-read-*")
            world.until(lambda: world.find("reader-bookmark"), "result did not enter the reader")
            world.press("reader-back")
            world.press("detail-read")
            world.until(lambda: world.find("reader-bookmark"), "detail did not enter the reader")
            assert world.profile().get("transfers", []) == before == []
            world.capture(views / f"online-{chord}.png")


@site_flow
def a_kind_preset_and_refresh_ask_the_site_again(work, views):
    with stand_in(work, "cmd+2") as (world, server):
        world.press("more-kinds")
        world.press("cat-quick-1019")
        asked(world, server, "f_cats=1019", "Only Manga is not sent")
        world.settle()
        before = len([p for p in server.seen if p.startswith("/exhentai.org/?")])
        world.press("refresh-feed")
        world.until(lambda: len([p for p in server.seen if p.startswith("/exhentai.org/?")]) > before,
                    "Refresh does not ask the site again", 20)
        world.capture(views / "site-preset.png")


@site_flow
def similar_books_open_and_lead_back_to_the_original(work, views):
    with stand_in(work, "cmd+3") as (world, server):
        world.press("book-*-https://nhentai.net/g/1001/")
        world.press("book-tab-Versions")
        world.press("versions-related")
        asked(world, server, "/galleries/1001/related", "similar books are not asked for")
        world.until(lambda: world.find("related-origin") and world.find("book-*-https://nhentai.net/g/7001/"),
                    "the similar books are not shown", 20)
        world.press("related-origin")
        world.until(lambda: world.find("detail-read") and "Lantern 1001" in world.texts(),
                    "the original book does not come back", 20)
        world.capture(views / "site-original.png")


@site_flow
def a_gallery_size_changes_the_result_window_not_the_length_of_a_book(work, views):
    with stand_in(work, "cmd+3") as (world, server):
        server.seen.clear()
        world.press("books-per-page")
        world.press("books-per-page-50")
        asked(world, server, "page=2", "the larger result window never loads the second half")
        world.until(lambda: not world.find("stop-search"), "the larger window never settled", 20)
        world.press("site-pager-next")
        asked(world, server, "page=4", "Next must open books 51 through 100")
        world.until(lambda: world.find("book-*-https://nhentai.net/g/3001/"), "Next skipped a provider page", 20)
        world.press("site-pager-previous")
        world.until(lambda: world.find("book-*-https://nhentai.net/g/1001/"), "Previous lost the first window", 20)
        world.capture(views / "site-books-per-page.png")


@site_flow
def a_numbered_list_jumps_by_percent_and_by_ten_pages(work, views):
    with stand_in(work, "cmd+3") as (world, server):
        assert not world.find("kind-*") and not world.find("more-kinds"), "ExHentai kinds leaked to nhentai"
        for control, page in (("jump-pct-50", 15), ("jump-p-p10", 25), ("jump-p-m10", 15)):
            server.seen.clear()
            world.press("site-pager-date")
            world.press(control)
            asked(world, server, f"page={page}", f"{control} does not open page {page}")
            world.until(lambda: world.find(f"book-*-https://nhentai.net/g/{page * 1000 + 1}/"),
                        f"page {page} is not shown", 20)
        world.press("site-pager-date")
        world.press("jump-results")
        target = "book-*-https://nhentai.net/g/15025/"
        world.press("jump-idx-25")
        world.until(lambda: world.find(target) and world.visible(world.find(target)[0]),
                    "the chosen book does not come into view", 20)
        world.capture(views / "site-jumped.png")


@site_flow
def a_dated_list_jumps_by_percent_and_by_gallery_number(work, views):
    with stand_in(work, "cmd+2") as (world, server):
        server.seen.clear()
        world.press("site-pager-date")
        world.press("jump-pct-50")
        asked(world, server, "next=501", "50% does not ask for the middle of the list")
        server.seen.clear()
        world.press("site-pager-date")
        world.press("jump-number")
        for digit in "300":
            world.key(digit)
        world.press("go-index")
        asked(world, server, "next=301", "gallery 300 is not asked for")


@site_flow
def the_command_list_goes_to_a_gallery_and_a_percent(work, views):
    for typed, label, cursor in (
        ("500", "Go to gallery 500", "next=501"),
        ("25%", "Go to 25% of the list", "next=751"),
    ):
        with stand_in(work, "cmd+2") as (world, server):
            server.seen.clear()
            command(world, typed, label)
            asked(world, server, cursor, f"{typed} does not ask for {cursor}")


@site_flow
def inspect_query_shows_what_is_sent_and_no_secret(work, views):
    with stand_in(work, "cmd+2") as (world, server):
        def hidden(extra=()):
            shown = world.texts()
            for secret in [*SECRETS.values(), "ipb_pass_hash", *extra]:
                assert secret not in shown, f"Inspect query shows {secret}"

        world.key("cmd+f")
        world.type("harbor")
        world.key("enter")
        asked(world, server, "f_search=harbor", "the words are not sent")
        command(world, "Inspect", "Inspect query")
        world.until(lambda: world.find("inspect-close"), "Inspect query does not open")
        lines = "\n".join(str(n.get("value", "")) for n in world.tree() if n.get("role") == "AXStaticText")
        assert "harbor" in lines, "Inspect query does not show the words"
        hidden()
        world.capture(views / "site-inspect.png")
        world.press("inspect-close")
        world.press("more-filters")
        world.press("in-notes")
        world.key("escape")
        world.key("cmd+f")
        world.type("quietword")
        command(world, "Inspect", "Inspect query")
        world.until(lambda: "Private notes are not shown here." in world.texts(),
                    "a notes search does not say its words are withheld")
        panel = "\n".join(
            str(n.get(key, "")) for n in world.tree() for key in ("title", "label", "value")
            if n.get("role") not in ("AXTextField", "AXTextArea", "AXSearchField")
        )
        assert "quietword" not in panel, "Inspect query shows the private note words"
        hidden()
