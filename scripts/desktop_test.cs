using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.IO.Compression;
using Microsoft.Win32.SafeHandles;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows.Automation;
using Windows.Graphics.Capture;
using Windows.Storage.Streams;
using Windows.Graphics.DirectX;
using Windows.Graphics.DirectX.Direct3D11;
using Windows.Graphics.Imaging;

sealed class DesktopTest : IDisposable {
    static readonly int[] Places = { 0, 1, 8, 2, 3, 11, 7 };
    static readonly string[] PlaceNames = { "Home", "ExHentai", "nhentai", "Library", "Downloads", "AI", "Settings" };
    static readonly JavaScriptSerializer Json = new JavaScriptSerializer { MaxJsonLength = 16000000 };
    static readonly List<object> Evidence = new List<object>();
    static readonly int[] Sky = { 0x339aaf, 0xe98350, 0x7260ae, 0x3e9180 };
    static string executable, output;
    static bool withinBudget;
    static readonly string[] Titles = { "Grey Point", "Windward", "Amber Ridge", "Blue Hour", "Quiet Bay", "Far Shore" };
    readonly Stopwatch startup = new Stopwatch();
    static IDirect3DDevice device;
    readonly Process child;
    readonly string theme;
    readonly bool dark;
    IntPtr window;
    int width, height;

    [MTAThread]
    static int Main(string[] args) {
        try {
            Require(args.Length == 3 && GetProcAddress(GetModuleHandle("ntdll.dll"), "wine_get_version") == IntPtr.Zero,
                "This check requires Windows, not a compatibility layer.");
            Require(SetProcessDpiAwarenessContext(new IntPtr(-4)), "Cannot establish per-monitor DPI awareness.");
            Require(GraphicsCaptureSession.IsSupported(), "Windows Graphics Capture is unavailable.");
            executable = args[0];
            output = args[1];
            device = CreateDevice();
            using (device)
            using (var blocked = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp)) {
                blocked.ExclusiveAddressUse = true;
                blocked.Bind(new IPEndPoint(IPAddress.Loopback, 0));
                var large = Path.Combine(args[2], "budget");
                var target = Seed(large, false, blocked.LocalEndPoint.ToString(), 5000);
                using (var budget = new DesktopTest(large, "budget")) budget.Measure(target);
                using (var first = new DesktopTest(Path.Combine(args[2], "empty"), "first")) {
                    first.Control("start-exhentai", "");
                    first.Snapshot("empty-home", 0);
                }
                // Still without books, but no site may be reached from here on.
                var offline = Path.Combine(args[2], "offline");
                Directory.CreateDirectory(Path.Combine(offline, "Koma"));
                File.WriteAllText(Library(offline), Json.Serialize(new {
                    schema = 2, connection = new { proxy = "Http", endpoint = blocked.LocalEndPoint.ToString(), retries = 0 }
                }), new UTF8Encoding(false));
                using (var first = new DesktopTest(offline, "first")) {
                    first.Invoke("start-nhentai", "Open nhentai");
                    first.Control("site-retry", "");
                    first.Snapshot("empty-nhentai", 8);
                    first.Key('2', true);
                    first.Control("site-sign-in", "");
                    first.Snapshot("empty-exhentai", 1);
                    first.Key('9', true);
                    first.Invoke("settings-Accounts", "");
                    first.Control("sign-in-Ex", "Sign in");
                    first.Control("sign-in-Nh", "Sign in");
                    first.Snapshot("empty-sources", 7);
                }
                foreach (var mode in new[] { "light", "dark" }) {
                    var folder = Path.Combine(args[2], mode);
                    string book = Seed(folder, mode == "dark", blocked.LocalEndPoint.ToString());
                    using (var app = new DesktopTest(folder, mode)) app.Exercise(book);
                    var recovery = Path.Combine(args[2], "recovery-" + mode);
                    Directory.CreateDirectory(Path.Combine(recovery, "Koma"));
                    var pages = Path.Combine(recovery, "Coast");
                    Directory.CreateDirectory(pages);
                    using (var zip = new ZipArchive(File.OpenRead(Path.Combine(folder, "Far Shore.zip")))) {
                        foreach (var entry in zip.Entries) {
                            using (var page = File.Create(Path.Combine(pages, entry.Name)))
                            using (var source = entry.Open()) source.CopyTo(page);
                        }
                    }
                    var sourcePath = @"\\?\" + pages;
                    var fixture = new {
                        schema = 2, dark = mode == "dark", manual_theme = true, startup = 2, reduced_motion = true,
                        entries = new[] { new { site = "Local", title = "Coast", url = sourcePath, cover = sourcePath, pages = 4, tags = new object[0] } },
                        reader = new { immersive = false, flow = "Single", preload_local = 0 },
                        connection = new { proxy = "Http", endpoint = blocked.LocalEndPoint.ToString(), retries = 0 }
                    };
                    File.WriteAllText(Library(recovery), Json.Serialize(fixture), new UTF8Encoding(false));
                    using (var app = new DesktopTest(recovery, mode)) app.Recovery(pages);
                    Directory.Move(pages, pages + "-disconnected");
                    using (var app = new DesktopTest(recovery, mode)) app.Reconnect(pages);
                    var saved = Json.Deserialize<Dictionary<string, object>>(File.ReadAllText(Library(folder)));
                    var progress = (Dictionary<string, object>)saved["progress"];
                    Require((int)progress[book] == 2 && (bool)saved["dark"] == (mode == "dark") &&
                        (int)saved["startup"] == 2 && (bool)saved["simple_home"] && !(bool)saved["clipboard"], "Reading position or preferences were not saved.");
                    using (var reopened = new DesktopTest(folder, mode)) {
                        reopened.Snapshot("relaunch-library", 2, Sky[0]);
                        reopened.Key(0x24);
                        reopened.Key(0x20);
                        reopened.Page(2, "resumed");
                        reopened.Key(0x1b);
                        reopened.Control("detail-read", "Read on from 2");
                        reopened.Key(0x1b);
                        reopened.ResumeFromWall(book);
                        reopened.Key(0x1b);
                        reopened.Control("detail-read", "Read on from");
                        reopened.Key('9', true);
                        reopened.Invoke("settings-Library", "");
                        reopened.Toggled("simple-home", true);
                        reopened.Snapshot("relaunch-settings", 7);
                    }
                }
            }
            File.WriteAllText(Path.Combine(output,"results.json"), Json.Serialize(new {
                windows = FileVersionInfo.GetVersionInfo(Path.Combine(Environment.SystemDirectory, "kernel32.dll")).FileVersion,
                product = FileVersionInfo.GetVersionInfo(executable).ProductVersion,
                signIn = "Signed-out Sources controls only; no provider pages or WebView2 login", frames = Evidence
            }));
            Require(withinBudget, "Performance target missed. See budget.json for measured values.");
            return 0;
        } catch (Exception error) {
            Console.Error.WriteLine(error.Message);
            return 1;
        }
    }

    AutomationElement FocusedButtonOrField() {
        CheckWindow();
        var root = AutomationElement.FromHandle(window);
        Require(root.Current.ProcessId == child.Id, "UI Automation process mismatch.");
        // Windows can report the caption's system menu as focused next to Koma's own control.
        return root.FindFirst(TreeScope.Descendants, new AndCondition(
            new PropertyCondition(AutomationElement.HasKeyboardFocusProperty, true),
            new NotCondition(new PropertyCondition(AutomationElement.AutomationIdProperty, "SystemMenuBar"))));
    }

    void EnterOnButton(string id, string label) {
        Control(id, label);
        for (int step = 0; step <= 96; ++step) {
            var current = FocusedButtonOrField();
            if (current != null && current.Current.AutomationId == id) {
                Require(current.Current.HasKeyboardFocus, "Keyboard focus left " + label);
                Key(0x0d);
                return;
            }
            if (step == 96) break;
            Key(0x09);
            Until(delegate {
                var next = FocusedButtonOrField();
                return next != null && (current == null || !next.Equals(current));
            }, "Tab did not advance toward " + label);
        }
        throw new InvalidOperationException("Tab could not reach " + label);
    }

    void ResumeFromWall(string book) {
        EnterOnButton(Card(book, "Far Shore").Current.AutomationId, "Far Shore");
        Control("detail-read", "Read on from 2");
        Control("detail-copy", "Copy to Downloads");
        Snapshot("resume-details", 2, Sky[0]);
        EnterOnButton("detail-read", "Read on from 2");
        Page(2, "resumed-enter");
    }

    AutomationElement Card(string book, string title) {
        AutomationElement found = null;
        Until(delegate {
            CheckWindow();
            foreach (AutomationElement element in AutomationElement.FromHandle(window).FindAll(TreeScope.Descendants,
                new PropertyCondition(AutomationElement.NameProperty, title))) {
                var id = element.Current.AutomationId;
                if (id.StartsWith("book-", StringComparison.Ordinal) && id.EndsWith(book, StringComparison.Ordinal)) found = element;
            }
            return found != null;
        }, "Missing book: " + title);
        return found;
    }

    void Toggled(string id, bool on) {
        Until(delegate {
            var element = Find(id);
            return element != null && ((TogglePattern)element.GetCurrentPattern(TogglePattern.Pattern)).Current.ToggleState ==
                (on ? ToggleState.On : ToggleState.Off);
        }, "Wrong state: " + id);
    }

    void Flip(string id, bool wasOn) {
        Toggled(id, wasOn);
        var element = Control(id, "");
        CheckWindow();
        Require(element.Current.ProcessId == child.Id, "Foreign automation element.");
        ((TogglePattern)element.GetCurrentPattern(TogglePattern.Pattern)).Toggle();
        Toggled(id, !wasOn);
    }

    void Click(string id) {
        var client = Client();
        var bounds = ClientBounds(Control(id, ""), client);
        int x = bounds.Left + bounds.Width / 2, y = bounds.Top + bounds.Height / 2;
        var point = (IntPtr)((y << 16) | x);
        CheckWindow();
        Require(PostMessage(window, 0x200, IntPtr.Zero, point) && PostMessage(window, 0x201, (IntPtr)1, point) &&
            PostMessage(window, 0x202, IntPtr.Zero, point), "Cannot click " + id);
    }

    void Wheel(int notches) {
        var client = Client();
        var point = (IntPtr)(((client.Top + client.Height / 2) << 16) | (client.Left + client.Width / 2));
        Require(PostMessage(window, 0x20a, (IntPtr)(notches * 120 << 16), point), "Cannot scroll.");
    }

    void Exercise(string book) {
        Card(book, "Far Shore");
        IntPtr small, large;
        uint dpi = GetDpiForWindow(window);
        Require(SendMessageTimeout(window, 0x7f, IntPtr.Zero, (IntPtr)dpi, 3, 5000, out small) != IntPtr.Zero &&
            small != IntPtr.Zero, "The window did not supply its caption icon.");
        Require(SendMessageTimeout(window, 0x7f, (IntPtr)1, (IntPtr)dpi, 3, 5000, out large) != IntPtr.Zero &&
            large != IntPtr.Zero && small != large, "Alt+Tab needs a separate large icon.");
        Snapshot("startup-library", 2, Sky[0]);
        Navigation(book, 999, 720);
        var largest = Largest();
        Navigation(book, largest.Width, largest.Height);
        Navigation(book, 1366, 768);
        SettingsAndReader(book);
    }

    void Navigation(string book, int logicalWidth, int logicalHeight) {
        Resize(logicalWidth, logicalHeight);
        string[] names = { "home", "exhentai", "nhentai", "library", "downloads", "history", "read-later", "favorites", "settings", "ai" };
        int[] tabs = { 0, 1, 8, 2, 3, 2, 2, 2, 7, 11 };
        int[] artwork = { -1, -1, -1, Sky[0], -1, Sky[1], Sky[3], Sky[0], -1, -1 };
        for (int i = 0; i < names.Length; ++i) {
            Key("1234567890"[i], true);
            switch (i) {
                case 0:
                    Control("hero-details", "Book details");
                    Control("home-sec-link-0", "");
                    break;
                case 1: Control("site-sign-in", ""); break;
                case 2: Control("site-retry", ""); break;
                case 3: Card(book, "Far Shore"); break;
                case 4: Control("download-options", ""); break;
                case 5: ShelfTitle("Grey Point"); break;
                case 6: ShelfTitle("Amber Ridge"); break;
                case 7: ShelfTitle("Windward"); break;
                case 8:
                    if (logicalWidth < 1000) Invoke("settings-menu-toggle", "Choose section");
                    Invoke("settings-Appearance", "");
                    Control("theme-" + (dark ? 0 : 1), dark ? "Dark" : "Light");
                    break;
                case 9: Control("ai-library", "Open the library"); break;
            }
            string suffix = logicalWidth == 1366 ? "" : "-" + logicalWidth;
            Snapshot(names[i] + suffix, tabs[i], artwork[i], true);
            Reachable(names[i]);
        }
    }

    void LanguageFilters() {
        Key('3', true);
        Control("site-retry", "");
        foreach (var size in new[] { new Size(640, 360), new Size(1366, 768) }) {
            Resize(size.Width, size.Height);
            bool narrow = size.Width < 1000;
            if (narrow) Invoke("narrow-filters", "");
            Until(delegate {
                var client = Client();
                var field = Field();
                var language = Find("language-english");
                if (field == null || language == null) return false;
                var input = ClientBounds(field, client);
                var word = ClientBounds(language, client);
                return input.Width >= 32 && word.Width >= 32 && input.Left >= 0 && input.Right <= client.Width &&
                    word.Left >= 0 && word.Right <= client.Width && !word.IntersectsWith(input);
            }, "Language filters must sit under the site query line at " + size.Width);
            Require(Find("kind-4") == null && Find("more-kinds") == null, "nhentai has no ExHentai kind presets.");
            Snapshot("language-options-" + size.Width, 8);
            if (narrow) {
                var client = Client();
                var view = new Rectangle(Point.Empty, client.Size);
                foreach (var id in new[] { "language-english", "language-japanese", "more-languages", "narrow-done", "narrow-clear" }) {
                    var r = ClientBounds(Control(id, ""), client);
                    Require(r.Width >= 24 && r.Height >= 22 && view.Contains(r), "Clipped compact filter: " + id);
                }
                Flip("language-english", false);
                Flip("language-japanese", false);
                Toggled("language-english", true);
                Flip("language-japanese", true);
                Flip("language-english", true);
                Click("more-languages");
                Control("language-korean", "Korean");
                Key(0x23);
                Until(delegate {
                    var last = Find("language-text cleaned");
                    if (last == null) return false;
                    var r = ClientBounds(last, client);
                    return r.Width >= 24 && r.Height >= 22 && view.Contains(r);
                }, "End did not reveal the last language in the compact menu.");
                Snapshot("language-last-640", 8);
                Key(0x1b);
                Until(() => Find("language-korean") == null, "Escape did not close the compact language menu.");
                for (int press = 0; press < 6; ++press) {
                    if (press == 1) Resize(size.Width, 720);
                    if (press > 0) Invoke("narrow-filters", "");
                    Invoke("narrow-done", "");
                    Until(() => Find("narrow-done") == null, "The filters stayed open.");
                    // Each pressed button left the page, and the keyboard must still work.
                    Key(0x09);
                    Until(() => FocusedButtonOrField() != null, "No key works after the filters closed.");
                }
            }
        }
        var query = ClientBounds(Field(), Client());
        Require(Find("language-korean") == null, "A closed menu must not expose its languages.");
        EnterOnButton("language-english", "English");
        Toggled("language-english", true);
        Flip("language-japanese", false);
        Toggled("language-english", true);
        Require(ClientBounds(Field(), Client()) == query, "Choosing languages moved the query line.");
        Snapshot("language-multiple", 8);
        Flip("language-japanese", true);
        Flip("language-english", true);
        Click("more-languages");
        Control("language-korean", "Korean");
        Require(!child.WaitForExit(650), "Koma exited while hovering over the open menu.");
        Snapshot("language-pointer", 8);
        Reachable("language menu");
        Invoke("language-korean", "Korean");
        // The multi-select menu must stay open after choosing a language.
        Control("more-languages", "1 chosen");
        Control("language-french", "French");
        Key('F', true);
        Until(delegate {
            var field = Field();
            return Find("language-french") == null && field != null && field.Current.HasKeyboardFocus;
        }, "Ctrl+F did not move focus from the language menu to search.");
        // The suggestions of the focused field cover the filters.
        Key(0x1b);
        Invoke("more-languages", "1 chosen");
        Invoke("language-korean", "Korean");
        Control("more-languages", "18 more");
        Control("language-french", "French");
        Key(0x1b);
        Until(() => Find("language-korean") == null, "Escape did not close the language menu.");
        Key('2', true);
        Control("site-sign-in", "");
        Require(Find("site-retry") == null, "The nhentai failure followed to ExHentai.");
        Snapshot("signed-out", 1);
        Key('3', true);
        Control("site-retry", "");
        Require(Find("kind-4") == null && Find("more-kinds") == null, "Kind filters followed to nhentai.");
        Until(() => Find("site-sign-in") == null, "A stale page survived the change of site.");
    }

    void SettingsAndReader(string book) {
        Key('9', true);
        Invoke("settings-Library", "");
        Flip("simple-home", false);
        Invoke("settings-Accounts", "");
        Control("sign-in-Ex", "Sign in");
        Control("stay-Ex", "Stay signed in");
        Control("sign-in-Nh", "Sign in");
        Control("stay-Nh", "Stay signed in");
        Snapshot("sign-in-entry", 7);
        Key('4', true);
        Card(book, "Far Shore");
        FilterLibrary(book);
        Key('K', true);
        Control("command-Go to Home", "Go to Home");
        Snapshot("palette");
        Key(0x1b);
        Until(() => Find("command-Go to Home") == null, "Escape did not dismiss the palette.");
        Key('K', true);
        Control("command-Go to Home", "Go to Home");
        // The list starts on Go to ExHentai, with Go to nhentai below it.
        Key(0x28);
        Key(0x0d);
        Control("site-retry", "");
        LanguageFilters();
        Key('4', true);
        Card(book, "Far Shore");
        foreach (int w in new[] { 640, 999, 1000, 1440 }) {
            Resize(w, w == 640 ? 360 : 720);
            Snapshot("library-after-filters-" + w, 2, -1, true);
        }
        Card(book, "Far Shore");
        MaximizeLibrary();
        var largest = Largest();
        Resize(largest.Width, largest.Height);
        Key(0x24);
        Key(0x0d);
        Control("detail-read", "Read");
        Control("detail-copy", "Copy to Downloads");
        Snapshot("details", 2, Sky[0]);
        foreach (var size in new[] { new Size(640, 360), largest }) {
            // The book's actions must fit immediately, even when the strip is below the fold.
            Key(0x1b);
            Until(() => Find("detail-read") == null, "The opened book did not close.");
            Resize(size.Width, size.Height);
            Key(0x24);
            Key(0x0d);
            Until(delegate {
                var read = Find("detail-read");
                var copy = Find("detail-copy");
                if (read == null || copy == null) return false;
                var client = Client();
                var bounds = new Rectangle(Point.Empty, client.Size);
                return bounds.Contains(ClientBounds(read, client)) && bounds.Contains(ClientBounds(copy, client));
            }, "Opened book actions require scrolling at " + size.Width);
            Until(delegate {
                var previous = Find("strip-previous");
                var next = Find("strip-next");
                if (previous == null || next == null) return false;
                var client = Client();
                var bounds = new Rectangle(0, 0, client.Width, client.Height);
                if (ClientBounds(next, client).Bottom > client.Height) {
                    Wheel(-1);
                    Thread.Sleep(150);
                    return false;
                }
                return bounds.Contains(ClientBounds(previous, client)) && bounds.Contains(ClientBounds(next, client));
            }, "The covers strip under the opened book is clipped at " + size.Width);
        }
        Snapshot("covers-strip", 2, Sky[0]);
        Reachable("opened book");
        Invoke("strip-previous", "Previous book");
        Control("detail-title", "Grey Point");
        Invoke("strip-next", "Next book");
        Control("detail-title", "Far Shore");
        Control("detail-read", "Read");
        Key(0x1b);
        Card(book, "Far Shore");
        Key(0x20);
        Page(1, "reader");
        WholePage();
        Reachable("reader");
        Key(0x27);
        Page(2, "next-page");
        Invoke("reader-left", "");
        Page(1, "turned-back-by-button");
        Invoke("reader-right", "");
        Page(2, "turned-on-by-button");
        Resize(1366, 768);
        Page(2, "reader-1366");
        WholePage();
        Resize(999, 720);
        Page(2, "reader-999");
        Resize(640, 360);
        Page(2, "reader-640");
        Resize(1366, 768);
        Key(0x1b);
        Control("detail-read", "Read on from");
    }

    void Reconnect(string pages) {
        ShelfTitle("Coast");
        Key(0x24);
        Key(0x0d);
        Control("detail-cover-retry", "Try again");
        Key(0x0d);
        Key(0x24);
        Control("retry-page-1", "Load again");
        Directory.Move(pages + "-disconnected", pages);
        Key('U');
        Page(1, "restored-first-page");
        Key(0x1b);
        Control("detail-read", "Read on from");
        Until(() => Find("detail-cover-retry") == null,
            "A reconnected book left failed artwork on the details page.");
        Key(0x1b);
        ShelfTitle("Coast");
        Snapshot("restored-cover", 2, Sky[0]);
    }

    void Recovery(string pages) {
        ShelfTitle("Coast");
        Key(0x24);
        Key(0x20);
        At(1);
        WaitForArt(Sky[0]);
        using (var blocked = new PendingPage(Path.Combine(pages, "2.png"))) {
            Key(0x27);
            blocked.WaitForRead();
            At(2);
            Require(Find("retry-page-2") == null, "Pending read reported as a failure.");
            Snapshot("loading");
        }
        Page(2, "loaded");
        string third = Path.Combine(pages, "3.png");
        var valid = File.ReadAllBytes(third);
        File.WriteAllBytes(third, new byte[] { 0 });
        Key(0x27);
        At(3);
        Control("retry-page-3", "Load again");
        Snapshot("error");
        File.WriteAllBytes(third, valid);
        Invoke("retry-page-3", "Load again");
        Page(3, "recovered");
        Require(Find("retry-page-3") == null, "Retry stayed visible after recovery.");
    }

    sealed class PendingPage : IDisposable {
        readonly SafeFileHandle file;
        readonly EventWaitHandle read = new EventWaitHandle(false, EventResetMode.ManualReset);
        readonly IntPtr request = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(NativeOverlapped)));
        readonly bool pendingRead;

        public PendingPage(string page) {
            file = CreateFile(page, 0x80000000, 7, IntPtr.Zero, 3, 0x40000000, IntPtr.Zero);
            var pending = new NativeOverlapped { EventHandle = read.SafeWaitHandle.DangerousGetHandle() };
            Marshal.StructureToPtr(pending, request, false);
            uint ignored;
            pendingRead = !file.IsInvalid && !DeviceIoControl(file, 0x90000, IntPtr.Zero, 0, IntPtr.Zero, 0, out ignored, request) &&
                Marshal.GetLastWin32Error() == 997;
            if (pendingRead) return;
            Dispose();
            throw new InvalidOperationException("Cannot defer the synthetic page read. Use a local NTFS test directory.");
        }

        public void WaitForRead() {
            uint ignored;
            Require(read.WaitOne(5000) && GetOverlappedResult(file, request, out ignored, false), "No read of page 2.");
        }

        public void Dispose() {
            if (pendingRead && !read.WaitOne(0)) {
                uint ignored;
                CancelIoEx(file, request);
                GetOverlappedResult(file, request, out ignored, true);
            }
            file.Dispose();
            read.Dispose();
            Marshal.FreeHGlobal(request);
        }
    }

    void WaitForArt(int color) {
        Until(delegate {
            var bounds = Client();
            using (var image = Capture(bounds)) {
                if (image == null || image.Size != bounds.Size) return false;
                var sample = new Rectangle(bounds.Width / 2 - 40, bounds.Height / 4, 80, 48);
                return Count(image, sample, color) > 40;
            }
        }, "The expected page illustration did not render.");
    }

    bool VisibleTitle(string title) {
        var tile = Named(title, ControlType.Button);
        if (tile == null) return false;
        var bounds = tile.Current.BoundingRectangle;
        var client = Client();
        return !bounds.IsEmpty && bounds.Top < client.Bottom && bounds.Bottom > client.Top;
    }

    void WaitForArtOnShelf(int color) {
        Until(delegate {
            var card = Named("Quiet Bay", ControlType.Button);
            if (card == null) return false;
            var client = Client();
            var region = card.Current.BoundingRectangle;
            if (region.IsEmpty) return false;
            var visible = Rectangle.Intersect(client, new Rectangle((int)region.Left, (int)region.Top,
                (int)region.Width, (int)region.Height));
            visible.Offset(-client.Left, -client.Top);
            using (var image = Capture(client)) {
                return image != null && Count(image, visible, color) > 60;
            }
        }, "Filtered cover did not load.");
    }

    void Measure(string book) {
        Card(book, "Far Shore");
        startup.Stop();
        var launch = startup.Elapsed.TotalMilliseconds;
        Resize(1366, 768);
        Snapshot("start", 2, Sky[0]);
        var cycles = new List<object>();
        double worstTurn = 0, worstFilter = 0;
        var clock = new Stopwatch();
        for (int i = 0; i < 10; ++i) {
            Key('1', true);
            Control("home-sec-link-0", "");
            Key('4', true);
            Card(book, "Far Shore");
            Key(0x24);
            Until(() => VisibleTitle("Far Shore"), "Home did not return to the first book.");
            clock.Restart();
            Key(0x22);
            Until(() => !VisibleTitle("Far Shore"), "Page Down did not scroll the shelf.");
            var scroll = clock.Elapsed.TotalMilliseconds;
            Key(0x23);
            Until(() => VisibleTitle("Atlas 0001"), "End did not reach book 5000.");
            if (i == 9) Snapshot("end", 2, Sky[0]);
            Key(0x24);
            Until(() => VisibleTitle("Far Shore"), "The library lost its top row.");
            FocusFilter();
            clock.Restart();
            Require(PostMessage(window, 0x102, (IntPtr)'q', (IntPtr)1), "Local filter input failed.");
            Until(() => !VisibleTitle("Far Shore") && VisibleTitle("Quiet Bay"), "Local filter did not respond.");
            var filter = clock.Elapsed.TotalMilliseconds;
            worstFilter = Math.Max(worstFilter, filter);
            WaitForArtOnShelf(Sky[1]);
            double filterImage = clock.Elapsed.TotalMilliseconds;
            Key(0x08);
            Until(() => VisibleTitle("Far Shore"), "Backspace did not restore the shelf.");
            Key(0x1b);
            Key(0x24);
            clock.Restart();
            Key(0x20);
            At(1);
            var open = clock.Elapsed.TotalMilliseconds;
            WaitForArt(Sky[0]);
            var openImage = clock.Elapsed.TotalMilliseconds;
            Key(0x27);
            At(2);
            WaitForArt(Sky[1]);
            clock.Restart();
            Key(0x25);
            At(1);
            var turn = clock.Elapsed.TotalMilliseconds;
            worstTurn = Math.Max(worstTurn, turn);
            WaitForArt(Sky[0]);
            var turnImage = clock.Elapsed.TotalMilliseconds;
            Key(0x1b);
            Control("detail-read", "Read on from");
            Key(0x1b);
            Card(book, "Far Shore");
            child.Refresh();
            cycles.Add(new {
                cycle = i + 1, scrollMs = scroll, filterFeedbackMs = filter, filteredImageObservedMs = filterImage, openFeedbackMs = open,
                openImageObservedMs = openImage, cachedTurnFeedbackMs = turn, cachedImageObservedMs = turnImage,
                workingSetBytes = child.WorkingSet64, peakWorkingSetBytes = child.PeakWorkingSet64
            });
        }
        child.Refresh();
        long peak = child.PeakWorkingSet64;
        const long limit = 768L * 1024 * 1024;
        withinBudget = launch <= 3000 && worstFilter <= 100 && worstTurn <= 100 && peak < limit;
        File.WriteAllText(Path.Combine(output, "budget.json"), Json.Serialize(new {
            scenario = "Shell.budget", books = 5000, usableWindowMs = launch, worstFilterFeedbackMs = worstFilter,
            worstCachedTurnFeedbackMs = worstTurn, peakWorkingSetBytes = peak, cycles, withinBudget,
            limits = new { launchMs = 3000, feedbackMs = 100, exclusivePeakBytes = limit },
            feedback = "UI Automation state; image times include window capture and readback",
            windows = FileVersionInfo.GetVersionInfo(Path.Combine(Environment.SystemDirectory, "kernel32.dll")).FileVersion,
            width, height, dpi = GetDpiForWindow(window)
        }));
    }

    // The bars stay on screen in this profile, so the 600 by 900 page has to fit between them.
    void WholePage() {
        int expected = 0, shown = 0;
        Until(delegate {
            expected = (int)Math.Round((height - (64 + 104) * GetDpiForWindow(window) / 96.0) * 600 / 900);
            using (var image = Capture(Client())) {
                if (image == null) return false;
                // Measure the contiguous page, not the turn arrows in the side margins.
                int left = image.Width / 2, right = left, y = image.Height / 2;
                while (left > 0 && !Near(image.GetPixel(left - 1, y), 0x090e0e)) --left;
                while (right < image.Width && !Near(image.GetPixel(right, y), 0x090e0e)) ++right;
                shown = right - left;
            }
            return Math.Abs(shown - expected) <= 4;
        }, "The reader's bars cover the page: ", () => shown + " px wide instead of " + expected);
    }

    void Page(int n, string name) {
        At(n);
        Snapshot(name, -1, Sky[n - 1]);
    }

    static string Library(string folder) { return Path.Combine(folder, "Koma", "library.json"); }

    static string Seed(string folder, bool night, string proxy, int count = 6) {
        Directory.CreateDirectory(Path.Combine(folder, "Koma"));
        var books = new List<object>();
        var paths = new List<string>();
        foreach (string title in Titles) {
            string file = Path.Combine(folder, title + ".zip");
            using (var zip = new ZipArchive(File.Create(file), ZipArchiveMode.Create)) {
                for (int page = 0; page < 4; page++) {
                    var image = zip.CreateEntry((page + 1) + ".png", CompressionLevel.NoCompression);
                    using (var stream = image.Open())
                    using (var bitmap = new Bitmap(600, 900))
                    using (var g = Graphics.FromImage(bitmap)) {
                        g.Clear(Color.FromArgb(Sky[(page + Titles.Length - paths.Count - 1) % 4] | unchecked((int)0xff000000)));
                        int x = 75 + (paths.Count * 83 + page * 97) % 310;
                        g.FillEllipse(Brushes.PaleGoldenrod, x, 200, 165, 165);
                        g.FillPolygon(Brushes.DarkSlateGray, new[] {new Point(0,620), new Point(x,320), new Point(600,550), new Point(600,900), new Point(0,900)});
                        g.FillRectangle(Brushes.MidnightBlue, 0, 620, 600, 280);
                        using (var font = new Font("Segoe UI", 38, FontStyle.Bold, GraphicsUnit.Pixel))
                            g.DrawString(page == 0 ? title : "Plate " + (page + 1), font, Brushes.White, 38, 55);
                        using (var png = new MemoryStream()) {
                            bitmap.Save(png, ImageFormat.Png);
                            png.WriteTo(stream);
                        }
                    }
                }
            }
            string url = @"\\?\" + file;
            paths.Add(url);
            books.Add(new { site = "Local", url, cover = url, title, pages = 4, tags = new object[0] });
        }
        var extra = new List<object>();
        for (int i = 1; i <= count - Titles.Length; ++i) {
            var title = "Atlas " + i.ToString("D4");
            string file = Path.Combine(folder, title + ".zip");
            File.Copy(Path.Combine(folder, Titles[i % Titles.Length] + ".zip"), file);
            string url = @"\\?\" + file;
            extra.Add(new { site = "Local", url, cover = url, title, pages = 4, tags = new object[0] });
        }
        books.InsertRange(0, extra);
        var library = new {
            schema = 2, entries = books, startup = 2, sort = "Recent", manual_theme = true, dark = night, reduced_motion = true, clipboard = false,
            history = new[] { paths[0] }, favorites = new[] { paths[1] }, later = new[] { paths[2] },
            progress = new Dictionary<string, int> { { paths[0], 3 } }, reader = new { immersive = false, flow = "Single" },
            connection = new { proxy = "Http", endpoint = proxy, retries = 0 }
        };
        File.WriteAllText(Library(folder), Json.Serialize(library), new UTF8Encoding(false));
        return paths[paths.Count - 1];
    }

    DesktopTest(string profile, string mode) {
        theme = mode;
        dark = mode == "dark";
        Directory.CreateDirectory(profile);
        var start = new ProcessStartInfo(executable) { UseShellExecute = false, WorkingDirectory = profile };
        foreach (string name in new[] { "LOCALAPPDATA", "APPDATA", "USERPROFILE", "TMP", "TEMP" })
            start.EnvironmentVariables[name] = profile;
        startup.Start();
        child = Process.Start(start);
        try {
            Until(delegate {
                child.Refresh();
                window = child.MainWindowHandle;
                return OwnsWindow() && IsWindowVisible(window);
            }, "No Koma main window for launched PID " + child.Id);
            if (mode != "budget") Resize(1280, 720);
        } catch { Dispose(); throw; }
    }

    bool OwnsWindow() {
        int pid;
        var cls = new StringBuilder(64);
        var title = new StringBuilder(64);
        return window != IntPtr.Zero && !child.HasExited && GetWindowThreadProcessId(window, out pid) != 0 && pid == child.Id &&
            GetClassName(window, cls, cls.Capacity) > 0 && cls.ToString() == "Zed::Window" &&
            GetWindowText(window, title, title.Capacity) > 0 && title.ToString() == "Koma";
    }

    void CheckWindow() {
        Require(OwnsWindow() && IsWindowVisible(window) && !IsIconic(window) && IsWindowEnabled(window) &&
            GetLastActivePopup(window) == window, "Koma window unavailable or blocked by another window.");
    }

    public void Dispose() {
        try {
            if (OwnsWindow()) Require(PostMessage(window, 0x10, IntPtr.Zero, IntPtr.Zero), "WM_CLOSE failed.");
            Require(child.WaitForExit(10000) && child.ExitCode == 0, "Koma did not exit cleanly.");
        } finally { child.Dispose(); }
    }

    static void Require(bool result, string message) {
        if (!result) throw new InvalidOperationException(message);
    }

    void Until(Func<bool> condition, string message, Func<string> reason = null) {
        var watch = Stopwatch.StartNew();
        do {
            Require(!child.HasExited, "Koma exited before: " + message);
            try { if (condition()) return; } catch (ElementNotAvailableException) { }
        } while (watch.ElapsedMilliseconds < 12000 && !child.WaitForExit(theme == "budget" ? 1 : 35));
        Record();
        throw new TimeoutException(reason == null ? message : message + reason());
    }

    void Record() {
        try {
            using (var image = Capture(Client()))
                if (image != null) image.Save(Path.Combine(output, "failed.png"), ImageFormat.Png);
            Console.WriteLine("Client {0}, {1} dpi. Controls:", Client(), GetDpiForWindow(window));
            foreach (AutomationElement element in AutomationElement.FromHandle(window).FindAll(TreeScope.Descendants, Condition.TrueCondition)) {
                var shown = element.Current;
                if (shown.AutomationId != "" || shown.Name != "")
                    Console.WriteLine("  {0} | {1} | {2}{3}", shown.AutomationId, shown.Name, shown.BoundingRectangle, shown.HasKeyboardFocus ? " | focus" : "");
            }
        } catch (Exception error) { Console.WriteLine("The failed view could not be recorded: " + error.Message); }
    }

    AutomationElement Find(string id) {
        CheckWindow();
        var root = AutomationElement.FromHandle(window);
        Require(root.Current.ProcessId == child.Id, "UI Automation process mismatch.");
        return root.FindFirst(TreeScope.Descendants, new PropertyCondition(AutomationElement.AutomationIdProperty, id));
    }

    AutomationElement Control(string id, string text) {
        AutomationElement element = null;
        Until(delegate {
            element = Find(id);
            return element != null && element.Current.Name.StartsWith(text, StringComparison.Ordinal);
        }, "Missing control: " + id + " " + text);
        return element;
    }

    void Invoke(string id, string text) {
        var element = Control(id, text);
        CheckWindow();
        Require(element.Current.ProcessId == child.Id, "Foreign automation element.");
        Require(Activate(element, true), "Assistive tools cannot activate " + id);
    }

    // What a screen reader does to a control, by the kind of control Koma says it is.
    static bool Activate(AutomationElement element, bool press) {
        object pattern;
        if (element.TryGetCurrentPattern(InvokePattern.Pattern, out pattern)) {
            if (press) ((InvokePattern)pattern).Invoke();
        } else if (element.TryGetCurrentPattern(TogglePattern.Pattern, out pattern)) {
            if (press) ((TogglePattern)pattern).Toggle();
        } else if (element.TryGetCurrentPattern(SelectionItemPattern.Pattern, out pattern)) {
            if (press) ((SelectionItemPattern)pattern).Select();
        } else if (element.TryGetCurrentPattern(ExpandCollapsePattern.Pattern, out pattern)) {
            var fold = (ExpandCollapsePattern)pattern;
            if (press && fold.Current.ExpandCollapseState == ExpandCollapseState.Expanded) fold.Collapse();
            else if (press) fold.Expand();
        } else return false;
        return true;
    }

    void Reachable(string place) {
        CheckWindow();
        var dead = new List<string>();
        foreach (AutomationElement element in AutomationElement.FromHandle(window).FindAll(TreeScope.Descendants, new OrCondition(
            new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Button),
            new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.CheckBox),
            new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.RadioButton),
            new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.MenuItem)))) {
            var shown = element.Current;
            if (shown.IsEnabled && shown.AutomationId != "" && !Activate(element, false)) dead.Add(shown.AutomationId);
        }
        Require(dead.Count == 0, place + ": assistive tools cannot activate " + string.Join(", ", dead.ToArray()));
    }

    AutomationElement Named(string name, ControlType type) {
        CheckWindow();
        return AutomationElement.FromHandle(window).FindFirst(TreeScope.Descendants, new AndCondition(
            new PropertyCondition(AutomationElement.ControlTypeProperty, type),
            new PropertyCondition(AutomationElement.NameProperty, name)));
    }

    void ShelfTitle(string name) {
        Until(() => Named(name, ControlType.Button) != null, "Missing local title: " + name);
    }

    void FocusFilter() {
        Key('F', true);
        Until(delegate {
            var field = Field();
            return field != null && field.Current.HasKeyboardFocus;
        }, "Ctrl+F did not focus the local library filter.");
    }

    void FilterLibrary(string book) {
        ShelfTitle("Quiet Bay");
        FocusFilter();
        foreach (char letter in "shore") {
            CheckWindow();
            Require(PostMessage(window, 0x102, (IntPtr)(int)letter, (IntPtr)1), "Local search input failed.");
        }
        Card(book, "Far Shore");
        Until(() => Named("Quiet Bay", ControlType.Button) == null, "The filter did not narrow the Library to Far Shore.");
        Key(0x0d);
        Snapshot("library-filtered", 2, Sky[0]);
        Key('F', true);
        Key('A', true);
        Key(0x08);
        ShelfTitle("Quiet Bay");
        Key(0x1b);
        Until(delegate {
            var field = Field();
            return field != null && !field.Current.HasKeyboardFocus;
        }, "Escape did not leave the filter.");
    }

    AutomationElement Field() {
        CheckWindow();
        return AutomationElement.FromHandle(window).FindFirst(TreeScope.Descendants,
            new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Edit));
    }

    void At(int page) {
        Until(delegate {
            var seek = Find("reader-seek");
            return seek != null && ((RangeValuePattern)seek.GetCurrentPattern(RangeValuePattern.Pattern)).Current.Value == page;
        }, "The reader is not on page " + page);
    }

    void Key(int key, bool control = false) {
        CheckWindow();
        int scan = 1 | (int)(MapVirtualKey((uint)key, 0) << 16);
        if (key >= 0x21 && key <= 0x28) scan |= 1 << 24;
        if (!control) {
            PostKey(key, scan);
            return;
        }
        int pid;
        uint from = GetCurrentThreadId(), to = GetWindowThreadProcessId(window, out pid);
        Require(pid == child.Id && to != 0 && AttachThreadInput(from, to, true), "Cannot attach to Koma input queue.");
        try {
            var state = new byte[256];
            var original = new byte[256];
            Require(GetKeyboardState(original), "Cannot read thread modifier state.");
            state[0x11] = state[0xa2] = state[key] = 128;
            try {
                Require(SetKeyboardState(state) && OwnsWindow() && PostMessage(window, 0x100, (IntPtr)key, (IntPtr)scan), "Key down failed.");
                Require(!child.WaitForExit(120) && OwnsWindow() && PostMessage(window, 0x101, (IntPtr)key,
                    (IntPtr)(scan | unchecked((int)0xc0000000))), "Key up failed.");
            } finally { Require(SetKeyboardState(original), "Cannot restore thread modifiers."); }
        } finally { Require(AttachThreadInput(from, to, false), "Cannot detach Koma input queue."); }
    }

    void PostKey(int key, int scan) {
        Require(OwnsWindow() && PostMessage(window, 0x100, (IntPtr)key, (IntPtr)scan) && OwnsWindow() &&
            PostMessage(window, 0x101, (IntPtr)key, (IntPtr)(scan | unchecked((int)0xc0000000))), "Koma key failed.");
    }

    Rectangle Client() {
        Rect r;
        Point p = new Point();
        if (!GetClientRect(window, out r) || !ClientToScreen(window, ref p)) throw new InvalidOperationException("Client bounds unavailable.");
        return new Rectangle(p.X, p.Y, r.Right, r.Bottom);
    }

    void MaximizeLibrary() {
        CheckWindow();
        var previous = Client().Size;
        Require(PostMessage(window, 0x112, (IntPtr)0xf030, IntPtr.Zero), "Maximize command failed.");
        Until(() => IsZoomed(window) && Client().Size != previous, "Library did not maximize.");
        var size = Client().Size;
        width = size.Width;
        height = size.Height;
        Snapshot("library-maximized", 2, Sky[0]);
        CheckWindow();
        Require(PostMessage(window, 0x112, (IntPtr)0xf120, IntPtr.Zero), "Restore command failed.");
        Until(() => !IsZoomed(window) && Client().Size == previous, "Library did not restore its size.");
    }

    // Windows keeps a window within its screen, so a smaller screen gets a smaller large window.
    Size Largest() {
        double scale = GetDpiForWindow(window) / 96.0;
        var client = Client();
        Rect outer;
        Require(GetWindowRect(window, out outer), "Window bounds unavailable.");
        int wide = GetSystemMetrics(59) - (outer.Right - outer.Left - client.Width);
        int high = GetSystemMetrics(60) - (outer.Bottom - outer.Top - client.Height);
        return new Size(Math.Min(1920, (int)(wide / scale)), Math.Min(1080, (int)(high / scale)));
    }

    void Resize(int logicalWidth, int logicalHeight) {
        CheckWindow();
        double scale = GetDpiForWindow(window) / 96.0;
        width = (int)Math.Ceiling(logicalWidth * scale);
        height = (int)Math.Ceiling(logicalHeight * scale);
        var client = Client();
        Rect outer;
        Require(GetWindowRect(window, out outer) && SetWindowPos(window, IntPtr.Zero, 0, 0,
            outer.Right - outer.Left + width - client.Width, outer.Bottom - outer.Top + height - client.Height,
            0x0002 | 0x0004 | 0x0010 | 0x4000), "Resize failed.");
        Until(() => Client().Size == new Size(width, height), "Unexpected client size at " + logicalWidth + "x" + logicalHeight);
    }

    static bool Near(Color pixel, int expected) {
        return Math.Abs(pixel.R - (expected >> 16)) <= 6 && Math.Abs(pixel.G - ((expected >> 8) & 255)) <= 6 &&
            Math.Abs(pixel.B - (expected & 255)) <= 6;
    }

    static int Count(Bitmap image, Rectangle area, int color) {
        int hits = 0;
        for (int y = area.Top; y < area.Bottom; y += 4)
            for (int x = area.Left; x < area.Right; x += 4)
                if (Near(image.GetPixel(x, y), color)) ++hits;
        return hits;
    }

    static Rectangle ClientBounds(AutomationElement button, Rectangle client) {
        var r = button.Current.BoundingRectangle;
        if (r.IsEmpty) return Rectangle.Empty;
        return new Rectangle((int)Math.Round(r.X) - client.Left, (int)Math.Round(r.Y) - client.Top,
            (int)Math.Round(r.Width), (int)Math.Round(r.Height));
    }

    static int Ink(Bitmap image, Rectangle area, int color) {
        int hits = 0;
        for (int y = area.Top; y < area.Bottom; ++y)
            for (int x = area.Left; x < area.Right; ++x) {
                var pixel = image.GetPixel(x, y);
                if (Math.Abs(pixel.R - (color >> 16)) <= 40 && Math.Abs(pixel.G - ((color >> 8) & 255)) <= 40 &&
                    Math.Abs(pixel.B - (color & 255)) <= 40) ++hits;
            }
        return hits;
    }

    void Snapshot(string name, int tab = -1, int illustration = -1, bool checkPlaces = false) {
        string filename = theme + "-" + name + ".png";
        if (tab >= 0) Control("nav-" + tab, PlaceNames[Array.IndexOf(Places, tab)]);
        Until(delegate {
            CheckWindow();
            var client = Client();
            var bounds = new Rectangle(0, 0, width, height);
            if (client.Size != bounds.Size) return false;
            if (name == "sign-in-entry") {
                Require(Find("sign-out-Ex") == null && Find("sign-out-Nh") == null &&
                    Find("sign-in-Ex") != null && Find("sign-in-Nh") != null, "Signed-out entry no longer available.");
            }
            using (var image = Capture(client)) {
                if (image == null || image.Size != bounds.Size || Client() != client) return false;
                if (tab >= 0) {
                    bool night = theme == "first" ? Count(image, bounds, 0x101717) > Count(image, bounds, 0xf9f5eb) : dark;
                    if (Count(image, bounds, night ? 0x101717 : 0xf9f5eb) < 100) return false;
                    double scale = GetDpiForWindow(window) / 96.0;
                    foreach (int place in Places) {
                        if (place != tab && !checkPlaces) continue;
                        var item = Find("nav-" + place);
                        if (item == null) return false;
                        var area = ClientBounds(item, client);
                        if (area.IsEmpty || !bounds.Contains(area) || area.Height < 24 || area.Bottom > 68 * scale) return false;
                        if (place != tab) continue;
                        int mark = night ? 0x8ae6c6 : 0x095b49;
                        if (Ink(image, area, mark) < 18 * scale * scale) return false;
                    }
                } else if (name == "palette" && Count(image, bounds, dark ? 0x1b2525 : 0xfffcf4) < 500) return false;
                if (name == "loading" || name == "error") {
                    // A blank page in place of the picture, with its text at the lower left.
                    var panel = new Rectangle(width / 2 - 140, height / 2 - 10, 280, 200);
                    if (Count(image, panel, 0x1b2525) < 1750 || Ink(image, panel, 0xfff9ee) < 200) return false;
                }
                if (illustration >= 0 && Count(image, bounds, illustration) < (tab == -1 ? 600 : 60)) return false;
                CheckWindow();
                image.Save(Path.Combine(output, filename), ImageFormat.Png);
                Evidence.Add(new { filename, width, height, dpi = GetDpiForWindow(window) });
                Console.WriteLine("{0}: {1}x{2}", filename, width, height);
                return true;
            }
        }, "Wrong view, pixels or client bounds: " + filename);
    }

    static IDirect3DDevice CreateDevice() {
        IntPtr d3d, dxgi = IntPtr.Zero, projected = IntPtr.Zero;
        Marshal.ThrowExceptionForHR(D3D11CreateDevice(IntPtr.Zero, 1, IntPtr.Zero, 32, IntPtr.Zero, 0, 7, out d3d, IntPtr.Zero, IntPtr.Zero));
        try {
            var iid = new Guid("54ec77fa-1377-44e6-8c32-88fd5f44c84c");
            Marshal.ThrowExceptionForHR(Marshal.QueryInterface(d3d, ref iid, out dxgi));
            Marshal.ThrowExceptionForHR(CreateDirect3D11DeviceFromDXGIDevice(dxgi, out projected));
            return (IDirect3DDevice)Marshal.GetObjectForIUnknown(projected);
        } finally {
            if (projected != IntPtr.Zero) Marshal.Release(projected);
            if (dxgi != IntPtr.Zero) Marshal.Release(dxgi);
            Marshal.Release(d3d);
        }
    }

    Bitmap Capture(Rectangle client) {
        var factory = (ICaptureInterop)WindowsRuntimeMarshal.GetActivationFactory(typeof(GraphicsCaptureItem));
        Guid iid = new Guid("79c3f95b-31f7-4ec2-a464-632ef5d30760");
        IntPtr raw;
        CheckWindow();
        Marshal.ThrowExceptionForHR(factory.CreateForWindow(window, ref iid, out raw));
        GraphicsCaptureItem item;
        try { item = (GraphicsCaptureItem)Marshal.GetObjectForIUnknown(raw); }
        finally { Marshal.Release(raw); }
        using (var pool = Direct3D11CaptureFramePool.CreateFreeThreaded(device, DirectXPixelFormat.B8G8R8A8UIntNormalized, 2, item.Size))
        using (var session = pool.CreateCaptureSession(item)) {
            session.IsCursorCaptureEnabled = false;
            session.StartCapture();
            Direct3D11CaptureFrame frame = null;
            Require(SpinWait.SpinUntil(() => (frame = pool.TryGetNextFrame()) != null, 3000), "No D3D frame for Koma.");
            using (frame) {
                Rect bounds;
                Marshal.ThrowExceptionForHR(DwmGetWindowAttribute(window, 9, out bounds, 16));
                if (bounds.Right - bounds.Left != frame.ContentSize.Width || bounds.Bottom - bounds.Top != frame.ContentSize.Height) {
                    if (!GetWindowRect(window, out bounds) || bounds.Right - bounds.Left != frame.ContentSize.Width ||
                        bounds.Bottom - bounds.Top != frame.ContentSize.Height) return null;
                }
                client.Offset(-bounds.Left, -bounds.Top);
                if (!new Rectangle(0, 0, frame.ContentSize.Width, frame.ContentSize.Height).Contains(client)) return null;
                var copy = SoftwareBitmap.CreateCopyFromSurfaceAsync(frame.Surface);
                var status = (Windows.Foundation.IAsyncInfo)copy;
                Require(SpinWait.SpinUntil(() => status.Status != Windows.Foundation.AsyncStatus.Started, 3000),
                    "D3D readback timed out.");
                using (var pixels = copy.GetResults()) {
                    if (pixels.BitmapPixelFormat != BitmapPixelFormat.Bgra8 || pixels.PixelWidth != frame.ContentSize.Width ||
                        pixels.PixelHeight != frame.ContentSize.Height) return null;
                    var buffer = new byte[checked(4 * pixels.PixelWidth * pixels.PixelHeight)];
                    var data = new Windows.Storage.Streams.Buffer((uint)buffer.Length);
                    pixels.CopyToBuffer(data);
                    using (var reader = DataReader.FromBuffer(data)) reader.ReadBytes(buffer);
                    var pinned = GCHandle.Alloc(buffer, GCHandleType.Pinned);
                    try {
                        using (var bitmap = new Bitmap(pixels.PixelWidth, pixels.PixelHeight, pixels.PixelWidth * 4,
                            PixelFormat.Format32bppRgb, pinned.AddrOfPinnedObject()))
                            return bitmap.Clone(client, PixelFormat.Format32bppRgb);
                    } finally { pinned.Free(); }
                }
            }
        }
    }

    [ComImport, Guid("3628e81b-3cac-4c60-b7f4-23ce0e0c3356"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface ICaptureInterop {
        [PreserveSig] int CreateForWindow(IntPtr hwnd, ref Guid iid, out IntPtr item);
    }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr security, uint mode, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool DeviceIoControl(SafeFileHandle file, uint code, IntPtr input, uint length, IntPtr output, uint size, out uint bytes, IntPtr pending);
    [DllImport("kernel32.dll")] static extern bool GetOverlappedResult(SafeFileHandle file, IntPtr pending, out uint count, bool wait);
    [DllImport("kernel32.dll")] static extern bool CancelIoEx(SafeFileHandle file, IntPtr pending);
    [DllImport("d3d11.dll")] static extern int D3D11CreateDevice(IntPtr adapter, int type, IntPtr software, int flags, IntPtr levels, int count, int sdk, out IntPtr devicePtr, IntPtr feature, IntPtr context);
    [DllImport("d3d11.dll")] static extern int CreateDirect3D11DeviceFromDXGIDevice(IntPtr dxgi, out IntPtr projected);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attr, out Rect r, int bytes);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] static extern IntPtr GetModuleHandle(string name);
    [DllImport("kernel32.dll", ExactSpelling=true)] static extern IntPtr GetProcAddress(IntPtr module, string name);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, IntPtr type, IntPtr dpi, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref Point p);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetLastActivePopup(IntPtr h);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder text, int size);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder text, int size);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out int pid);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("user32.dll")] static extern bool GetKeyboardState([Out] byte[] state);
    [DllImport("user32.dll")] static extern bool SetKeyboardState(byte[] state);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint key, uint mode);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern bool PostMessage(IntPtr h, uint msg, IntPtr key, IntPtr flags);
}
