import fnmatch
import hashlib
import http.server
import json
import os
import signal
import pathlib
import plistlib
import shutil
import socket
import struct
import urllib.parse
import subprocess
import threading
import time
import zipfile
import zlib

HERE = pathlib.Path(__file__).resolve().parent
KEYS = {
    "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11, "q": 12, "w": 13, "e": 14, "r": 15,
    "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28,
    "0": 29, "o": 31, "u": 32, "i": 34, "p": 35, "enter": 36, "l": 37, "j": 38, "k": 40, "n": 45, "m": 46,
    "f5": 96, "tab": 48, "space": 49, "backspace": 51, "escape": 53, "f11": 103, "f10": 109, "home": 115, "pageup": 116,
    "end": 119, "pagedown": 121, "left": 123, "right": 124, "down": 125, "up": 126,
}
# Koma must never ask for the Keychain. Here it cannot reach it, and a try ends the program.
GUARD = r"""(version 1)
(allow default)
(deny mach-lookup
  (global-name "com.apple.SecurityServer")
  (global-name "com.apple.secd")
  (global-name-regex #"^com\.apple\.securityd")
  (global-name-regex #"^com\.apple\.security\..*keychain")
  (with send-signal SIGKILL))
"""
# macOS opens an updated app itself, outside the guard, so the app is opened through this.
# It also drops the arguments of a guarded caller, so the ones an update passes are given again here.
STARTER = """#include <mach-o/dyld.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(int count, char **given) {
    char path[4096];
    unsigned size = sizeof path;
    if (_NSGetExecutablePath(path, &size)) return 1;
    strcpy(strrchr(path, '/') + 1, "Koma");
    char **all = calloc(count + 6, sizeof *all);
    all[0] = "sandbox-exec";
    all[1] = "-p";
    all[2] = GUARD;
    all[3] = path;
    memcpy(all + 4, given + 1, (count - 1) * sizeof *all);
    char mark[4200];
    strcpy(mark, path);
    for (int up = 0; up < 4; up++) *strrchr(mark, '/') = 0;
    strcat(mark, "/.Koma-update");
    if (count == 1 && !access(mark, F_OK)) {
        strcat(mark, "/started");
        all[4] = "--updated";
        all[5] = mark;
    }
    setenv("HOME", HOME, 1);
    execv("/usr/bin/sandbox-exec", all);
    return 1;
}
"""
SIZES = [(640, 360), (800, 900), (999, 700), (1000, 700), (1200, 800), (1440, 900), (1920, 1080)]


def png(width, height, seed):
    top = (90 + seed * 37 % 140, 60 + seed * 71 % 150, 110 + seed * 53 % 130)
    rows = b"".join(
        b"\0" + bytes(int(c * (1 - 0.6 * y / height)) for c in top) * width for y in range(height)
    )

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def archive(path, pages, seed, name):
    with zipfile.ZipFile(path, "w") as out:
        for page in range(1, pages + 1):
            out.writestr(name.format(page), png(600, 900, seed + page))


def pictures(folder, pages, seed):
    folder.mkdir(parents=True)
    for page in range(1, pages + 1):
        (folder / f"{page}.png").write_bytes(png(600, 900, seed + page))


class DeadRoute:
    def __init__(self):
        self.mode = "refuse"
        self.seen = []
        self.held = []
        self.socket = socket.socket()
        self.socket.bind(("127.0.0.1", 0))
        self.socket.listen(32)
        self.address = "127.0.0.1:%d" % self.socket.getsockname()[1]
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                client, _ = self.socket.accept()
            except OSError:
                return
            self.seen.append(client.recv(4096).split(b"\r\n")[0].decode(errors="replace"))
            if self.mode == "hang":
                self.held.append(client)
                continue
            client.sendall(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            client.close()

    def close(self):
        self.socket.close()
        for client in self.held:
            client.close()


def bundle(folder, binary, version, home):
    app = folder / "Koma.app"
    program = app / "Contents/MacOS/Koma"
    program.parent.mkdir(parents=True)
    shutil.copy2(binary, program)
    source = folder / "start.c"
    source.write_text(f"#define GUARD {json.dumps(GUARD)}\n#define HOME {json.dumps(str(home))}\n{STARTER}")
    subprocess.run(["clang", "-o", str(program.with_name("Start")), str(source)], check=True)
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(dict(
        CFBundleIdentifier="com.althenia.koma", CFBundleExecutable="Start", CFBundleName="Koma",
        CFBundlePackageType="APPL", CFBundleShortVersionString=version.split("-")[0], KomaVersion=version,
        NSHighResolutionCapable=True,
    )))
    for part in (program, app):
        subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", str(part)], check=True, capture_output=True)
    return app


class Releases:
    def __init__(self, version, archive):
        self.stall = True
        self.seen = []
        self.released = threading.Event()
        data = archive.read_bytes()
        listing = json.dumps([dict(
            tag_name=f"v{version}", draft=False, prerelease=True, body="- Faster",
            assets=[dict(id=5, name="Koma-macos-arm64.zip", size=len(data),
                         digest="sha256:" + hashlib.sha256(data).hexdigest())],
        )]).encode()
        releases = self

        class Answer(http.server.BaseHTTPRequestHandler):
            def log_message(self, *arguments):
                pass

            def reply(self, status, body=b"", **headers):
                self.send_response(status)
                for name, value in headers.items():
                    self.send_header(name, value)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                return body

            def do_GET(self):
                releases.seen.append(self.path)
                if self.path == "/releases?per_page=30":
                    self.wfile.write(self.reply(200, listing))
                elif self.path == "/releases/assets/5":
                    self.reply(302, Location=f"{releases.address}/stored")
                elif self.path == "/stored":
                    body = self.reply(200, data)
                    if releases.stall:
                        self.wfile.write(body[:len(body) // 2])
                        releases.released.wait(60)
                    else:
                        self.wfile.write(body)
                else:
                    self.reply(404)

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Answer)
        self.server.daemon_threads = True
        self.server.handle_error = lambda *arguments: None
        self.address = "http://127.0.0.1:%d" % self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.released.set()
        self.server.shutdown()
        self.server.server_close()


def running(program):
    found = subprocess.run(["pgrep", "-f", str(program)], capture_output=True, text=True)
    return [int(line) for line in found.stdout.split()]


def end(program):
    for pid in running(program):
        os.kill(pid, signal.SIGTERM)


class Sites:
    def __init__(self):
        self.seen = []
        sites = self

        class Answer(http.server.BaseHTTPRequestHandler):
            def log_message(self, *arguments):
                pass

            def send(self, kind, body):
                self.send_response(200)
                self.send_header("Content-Type", kind)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                sites.seen.append(self.path)
                host, _, rest = self.path[1:].partition("/")
                url = urllib.parse.urlsplit("/" + rest)
                query = dict(urllib.parse.parse_qsl(url.query))
                if url.path.endswith((".png", ".jpg", ".webp")):
                    self.send("image/png", png(200, 300, len(self.path)))
                elif host == "nhentai.net":
                    self.send("application/json", json.dumps(nhentai(url.path, query)).encode())
                elif host == "exhentai.org":
                    self.send("text/html; charset=utf-8", exhentai(query).encode())
                else:
                    self.send_error(404)

            def do_POST(self):
                sites.seen.append(self.path)
                asked = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                found = [
                    dict(gid=number, token=token, filecount="4", thumb=f"https://ehgt.org/t/{number}.png",
                         title=f"Harbor {number}", uploader="Stand In", rating="4.5", posted="1700000000",
                         torrentcount="0", category="Manga", tags=["artist:ito haru"])
                    for number, token in asked.get("gidlist", [])
                ]
                self.send("application/json", json.dumps(dict(gmetadata=found)).encode())

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Answer)
        self.server.daemon_threads = True
        self.server.handle_error = lambda *arguments: None
        self.address = "http://127.0.0.1:%d" % self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()


def nhentai(path, query):
    if path in ("/api/v2/cdn", "/api/v2/config"):
        return dict(thumb_servers=["https://t1.nhentai.net"], image_servers=["https://i1.nhentai.net"])

    def row(number):
        return dict(id=number, num_pages=4, english_title=f"Lantern {number}",
                    thumbnail=f"galleries/{number}/thumb.png", tag_ids=[])

    if path.endswith("/related"):
        return dict(result=[row(7001), row(7002)])
    if path.startswith("/api/v2/galleries/") and path.rsplit("/", 1)[1].isdigit():
        number = int(path.rsplit("/", 1)[1])
        pages = [dict(number=n, path=f"galleries/{number}/{n}.png") for n in range(1, 5)]
        return dict(id=number, num_pages=4, pages=pages, tags=[], title=dict(english=f"Lantern {number}"),
                    cover=dict(path=f"galleries/{number}/cover.png"))
    page = int(query.get("page", 1))
    return dict(result=[row(page * 1000 + n) for n in range(1, 26)], num_pages=30, per_page=25, total=750)


def exhentai(query):
    top = int(query.get("next", 1001)) - 1
    numbers = range(top, max(top - 25, 0), -1)
    rows = "".join(
        f'<div><a href="https://exhentai.org/g/{n}/abcdef0123/"><div class="glink">Harbor {n}</div></a>'
        f'<img src="https://ehgt.org/t/{n}.png"><div>4 pages</div></div>'
        for n in numbers
    )
    older = f'<a id="unext" href="/?next={min(numbers)}">next</a>' if min(numbers, default=1) > 1 else ""
    newer = f'<a id="uprev" href="/?prev={top}">previous</a>' if top < 1000 else ""
    return f'<div class="itg gld">{rows}</div>{newer}{older}'


class World:
    def __init__(self, root, binary, fixture, route, **library):
        self.root = root
        self.binary = binary
        self.home = root / "home"
        self.data = self.home / "Library/Application Support/Koma"
        self.books = root / "books"
        self.process = None
        self.driver = None
        self.nodes = []
        shutil.rmtree(root, ignore_errors=True)
        self.data.mkdir(parents=True)
        self.books.mkdir()
        self.environment = {**os.environ, "HOME": str(self.home)}
        self.library = self.seed(fixture, route)
        if library:
            self.library.update(library)
        self.write()

    def seed(self, fixture, route):
        base = dict(
            schema=2, dark=True, manual_theme=True, reduced_motion=True, startup=2, window_size=[1366, 768],
            connection=dict(proxy="Http", endpoint=route.address, retries=0, connect_seconds=2, receive_seconds=2),
        )
        if fixture == "empty":
            return base
        if fixture == "damaged":
            return None
        downloads = self.data / "Downloads"
        downloads.mkdir()
        if fixture == "ehentai":
            return self.ehentai(base, downloads)
        if fixture == "import":
            return self.imported(base)
        entries = []
        titles = ["Night Train", "Blue Hours", "Orchard After Rain", "Paper Cranes", "The Lighthouse Keeper", "Salt",
                  "Winter Post", "Low Tide"]
        for index, title in enumerate(titles):
            pages = 6 + 3 * index
            tags = [
                dict(kind="artist", name="ito haru" if index % 2 == 0 else "mara vey"),
                dict(kind="language", name="english" if index % 3 else "japanese"),
                dict(kind="tag", name="full color"),
                dict(kind="category", name="manga" if index % 3 else "doujinshi"),
            ]
            if index % 3 == 2:
                path = self.books / f"{title}.cbz"
                archive(path, pages, index, "{:03}.png")
                entries.append(dict(site="Local", url=str(path), title=title, cover=str(path), pages=pages, tags=tags))
                continue
            site, host = ("Ex", "exhentai.org") if index % 3 == 0 else ("Nh", "nhentai.net")
            number = 300100 + index
            archive(downloads / f"{host}-{number}.zip", pages, index, "{:04}.png")
            tail = "abcdef0123/" if site == "Ex" else ""
            entries.append(
                dict(site=site, url=f"https://{host}/g/{number}/{tail}", title=title, cover="", pages=pages, tags=tags)
            )
        urls = [entry["url"] for entry in entries]
        base.update(
            entries=entries,
            favorites=urls[1:5],
            later=urls[4:7],
            history=[urls[0], urls[2], urls[3]],
            progress={urls[0]: 4, urls[2]: 2, urls[3]: 5},
            directory=str(downloads),
        )
        if fixture == "downloads":
            states = ["Queued", "Paused", "Failed", "Complete"]
            base["transfers"] = [
                dict(
                    gallery=entries[index], folder=str(downloads), state=state,
                    done=entries[index]["pages"] if state == "Complete" else index, png=False, group="",
                    priority=False, ticket=index + 1, recovering=False,
                )
                for index, state in zip([0, 1, 3, 4], states)
            ]
            base["transfer_options"] = dict(manual=True)
        if fixture == "queue":
            jobs = []
            for number in range(60):
                book = dict(site="Nh", url=f"https://nhentai.net/g/{400000 + number}/", title=f"Job {number:02}",
                            cover="", pages=8, tags=[])
                jobs.append(dict(gallery=book, folder=str(downloads), state="Paused", done=1, png=False, group="",
                                 priority=False, ticket=number + 1, recovering=False))
            base["transfers"] = jobs
            base["transfer_options"] = dict(manual=True)
        return base

    def ehentai(self, base, downloads):
        old, new = ("https://%s.org/g/300100/abcdef0123/" % host for host in ("e-hentai", "exhentai"))
        archive(downloads / "e-hentai.org-300100.zip", 8, 1, "{:04}.png")
        book = dict(title="Night Train", cover="", pages=8, tags=[])
        base.update(
            schema=1,
            entries=[dict(book, site="Eh", url=old), dict(book, site="Ex", url=new)],
            progress={old: 5, new: 2},
            favorites=[old, new],
            later=[old],
            history=[old],
            searches=[dict(text="night", chips=[], source="Eh")],
            directory=str(downloads),
        )
        return base

    def imported(self, base):
        source = self.root / "comics"
        for name in ("Known Book", "New Book"):
            pictures(source / name, 4, len(name))
        known = str(source / "Known Book")
        base.update(
            entries=[dict(site="Local", url=known, title="Known Book", cover=known, pages=4, tags=[])],
            scan_roots=[str(source)],
        )
        return base

    def sign_in(self, host, secret):
        target = self.data / "sign-ins.json"
        target.write_text(json.dumps({f"site {host}": json.dumps(secret)}))
        target.chmod(0o600)

    def url(self, index=0):
        return self.library["entries"][index]["url"]

    def write(self):
        target = self.data / "library.json"
        if self.library is None:
            target.write_text("{ damaged")
        else:
            target.write_text(json.dumps(self.library))

    def profile(self):
        return json.loads((self.data / "library.json").read_text())

    def start(self, *arguments):
        self.log = open(self.root / "koma.log", "ab")
        self.process = subprocess.Popen(
            ["/usr/bin/sandbox-exec", "-p", GUARD, self.binary, *arguments], env=self.environment, stdout=self.log, stderr=self.log
        )
        self.attach(self.process.pid)

    def attach(self, pid):
        if self.driver and self.driver.poll() is None:
            self.driver.terminate()
            self.driver.wait(10)
        self.driver = subprocess.Popen(
            [self.root.parent / "ax", str(pid)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
        )
        # AppKit can publish the window before GPUI exposes its controls. Bring
        # that window forward first so the first accessible frame can render.
        self.until(lambda: self.tree() and self.window, "Koma opens a window", 20)
        self.call(op="activate")
        self.until(lambda: self.find("*"), "Koma exposes window controls", 20)
        self.settle()

    def stop(self):
        for process in (self.driver, self.process):
            if process and process.poll() is None:
                process.terminate()
                process.wait(10)
        self.driver = self.process = None

    def call(self, **command):
        self.driver.stdin.write(json.dumps(command) + "\n")
        self.driver.stdin.flush()
        return json.loads(self.driver.stdout.readline())

    def tree(self):
        reply = self.call(op="tree")
        self.window = reply.get("window")
        self.nodes = reply["nodes"]
        return self.nodes

    def settle(self, limit=4):
        end = time.monotonic() + limit
        before = None
        while time.monotonic() < end:
            after = self.signature()
            if after and after == before:
                return after
            before = after
            time.sleep(0.15)
        return before

    def signature(self):
        return tuple(
            (n.get("id"), n.get("title"), n.get("label"), n.get("value"), n.get("selected"), n.get("focused"),
             tuple(n["frame"]))
            for n in self.tree()
        )

    def until(self, check, what, limit=8):
        end = time.monotonic() + limit
        while True:
            found = check()
            if found:
                return found
            ended = self.process and self.process.poll()
            assert ended != -signal.SIGKILL, f"{what}: Koma was ended because it tried to reach the Keychain"
            assert time.monotonic() < end, what if ended is None else f"{what}: Koma ended with {ended}"
            time.sleep(0.15)

    def find(self, pattern):
        literal = pattern.replace("[", "[[]")
        return [n for n in self.tree() if n.get("id") and fnmatch.fnmatchcase(n["id"], literal)]

    def texts(self):
        return "\n".join(
            str(n[key]) for n in self.tree() for key in ("title", "label", "value", "hint") if n.get(key)
        )

    def center(self, node):
        x, y, width, height = node["frame"]
        return x + width / 2, y + height / 2

    def visible(self, node):
        x, y = self.center(node)
        left, top, width, height = self.window
        if not (left <= x <= left + width and top <= y <= top + height):
            return False
        while node["up"] >= 0:
            node = self.nodes[node["up"]]
            if str(node.get("id", "")).endswith("-panel"):
                left, top, width, height = node["frame"]
                return left <= x <= left + width and top <= y <= top + height
        return True

    def reveal(self, pattern):
        found = self.until(lambda: self.find(pattern), f"control {pattern} is on screen or in its list", 4)
        place, last = 0.5, None
        for _ in range(40):
            node = self.find(pattern)[0]
            if self.visible(node):
                return node
            if node["frame"] == last:
                # In a small window the middle can lie above the list.
                place = 0.8 if place == 0.5 else 0.5
            last = node["frame"]
            x, y = self.center(node)
            left, top, width, height = self.window
            self.call(
                op="scroll", x=min(max(x, left + 8), left + width - 8), y=top + height * place,
                dy=-240 if y > top + height / 2 else 240,
            )
        raise AssertionError(f"control {pattern} cannot be scrolled into view ({found[0]['id']})")

    def ensure_active(self):
        # AppKit can deactivate the resized window while leaving its old AX
        # tree visible. Refresh it before resolving any control or focus ID.
        def active():
            return self.call(op="active")["active"]

        if not active():
            self.call(op="activate")
            self.until(active, "Koma did not become active")
            self.settle()

    def press(self, pattern):
        self.ensure_active()
        node = self.reveal(pattern)
        assert (node.get("title") or node.get("label") or "").strip(), f"{node['id']} has no accessible name"
        assert self.call(op="press", node=node["i"])["ok"], f"{node['id']} refused to be pressed"
        self.settle()
        return node

    def click(self, pattern, count=1, right=False):
        x, y = self.center(self.reveal(pattern))
        self.call(op="click", x=x, y=y, count=count, right=right)
        self.settle()

    def key(self, chord):
        self.ensure_active()
        *flags, name = chord.split("+") if chord != "=" else [chord]
        self.call(op="key", code=KEYS[name], flags=flags)
        self.settle(2)

    def type(self, text):
        self.call(op="text", text=text)
        self.settle(2)

    def tab_to(self, pattern):
        literal = pattern.replace("[", "[[]")
        visited = []
        for _ in range(220):
            self.key("tab")
            self.ensure_active()
            focused = [n for n in self.nodes if n.get("focused") and n.get("id")]
            if focused:
                if fnmatch.fnmatchcase(focused[-1]["id"], literal):
                    return focused[-1]
                if visited[:1] == [focused[-1]["id"]] and len(visited) > 3:
                    break
                visited.append(focused[-1]["id"])
        raise AssertionError(f"Tab never reaches {pattern}; visited {len(visited)} controls")

    def choose_in_dialog(self, folder):
        time.sleep(1)
        self.call(op="key", code=KEYS["g"], flags=["cmd", "shift"], screen=True)
        time.sleep(0.5)
        self.call(op="text", text=str(folder), screen=True)
        for _ in range(2):
            time.sleep(0.5)
            self.call(op="key", code=KEYS["enter"], flags=[], screen=True)
        self.settle()

    def resize(self, width, height):
        def request():
            reply = self.call(op="resize", w=width, h=height + 32)
            # ax.swift returns this only before either AX write, when the window
            # is temporarily absent. Never replay a resize that already ran.
            if reply == {"ok": False}:
                return False
            assert "window" in reply, f"unexpected resize response: {reply}"
            return True

        self.until(request, f"no accessible Koma window to resize to {width}x{height}")
        self.settle()
        # AppKit can constrain the size or replace the window during layout.
        frame = self.until(lambda: self.tree() and self.window,
                           f"no window after resizing to {width}x{height}")
        assert len(frame) == 4 and frame[2] > 0 and frame[3] > 32, f"invalid window frame: {frame}"
        return int(frame[2]), int(frame[3]) - 32

    def capture(self, path):
        ids = self.call(op="windows")["ids"]
        assert ids, "Koma has no window to capture"
        path.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["screencapture", "-x", "-o", "-l", str(ids[0]), str(path)], check=True)
        assert path.stat().st_size > 1000, f"{path.name} is empty"

    def coloured(self, path):
        """Whether the middle of the window shows a picture. Koma's own surfaces there are grey."""
        self.capture(path)
        middle = self.root / "middle.bmp"
        subprocess.run(["sips", "-c", "80", "80", "-s", "format", "bmp", str(path), "--out", str(middle)],
                       check=True, capture_output=True)
        data = middle.read_bytes()
        start, step = struct.unpack_from("<I", data, 10)[0], struct.unpack_from("<H", data, 28)[0] // 8
        spread = [max(data[i:i + 3]) - min(data[i:i + 3]) for i in range(start, len(data) - step + 1, step)]
        return sum(spread) / len(spread) > 25
