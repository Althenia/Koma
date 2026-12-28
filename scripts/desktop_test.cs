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
    static readonly string[] Tabs = { "Home", "Discover", "Library", "Downloads", "History", "Favorites", "Read later", "Settings" };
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
                    first.Control("begin-discover", "Discover galleries");
                    first.Snapshot("empty-home", 0);
                    first.Invoke("begin-discover", "Discover galleries");
                    first.Control("search-now", "Search");
                    first.Snapshot("empty-discover", 1);
                    first.Key('1', true);
                    first.Invoke("begin-sources", "Set up sources");
                    first.Control("once-Eh", "Sign in for this session");
                    first.Control("once-Nh", "Sign in for this session");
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
                        schema = 1, dark = mode == "dark", manual_theme = true, startup = 2, reduced_motion = true,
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
                        reopened.Control("detail-read", "Resume \u00b7 2");
                        reopened.Key(0x1b);
                        reopened.ResumeFromGrid(book);
                        reopened.Key(0x1b);
                        reopened.Control("detail-read", "Resume");
                        reopened.Key('8', true);
                        reopened.Control("home", "Simple Home \u00b7 On");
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
        return root.FindFirst(TreeScope.Descendants, new PropertyCondition(AutomationElement.HasKeyboardFocusProperty, true));
    }

    void EnterOnButton(string id, string label) {
        Control(id, label);
        for (int step = 0; step <= 64; ++step) {
            var current = FocusedButtonOrField();
            if (current != null && current.Current.AutomationId == id) {
                Require(current.Current.ControlType == ControlType.Button && current.Current.HasKeyboardFocus,
                    "Keyboard focus left " + label);
                Key(0x0d);
                return;
            }
            if (step == 64) break;
            Key(0x09);
            Until(delegate {
                var next = FocusedButtonOrField();
                return next != null && (current == null || !next.Equals(current));
            }, "Tab did not advance toward " + label);
        }
        throw new InvalidOperationException("Tab could not reach " + label);
    }

    void ResumeFromGrid(string book) {
        EnterOnButton("grid-" + book, "Far Shore");
        Control("detail-read", "Resume \u00b7 2");
        Control("detail-copy", "Copy to Downloads");
        Snapshot("resume-details", 2, Sky[0]);
        EnterOnButton("detail-read", "Resume \u00b7 2");
        Page(2, "resumed-enter");
    }

    void Exercise(string book) {
        Control("grid-" + book, "Far Shore");
        IntPtr small, large;
        uint dpi = GetDpiForWindow(window);
        Require(SendMessageTimeout(window, 0x7f, IntPtr.Zero, (IntPtr)dpi, 3, 5000, out small) != IntPtr.Zero &&
            small != IntPtr.Zero, "The window did not supply its caption icon.");
        Require(SendMessageTimeout(window, 0x7f, (IntPtr)1, (IntPtr)dpi, 3, 5000, out large) != IntPtr.Zero &&
            large != IntPtr.Zero && small != large, "Alt+Tab needs a separate large icon.");
        Snapshot("startup-library", 2, Sky[0]);
        Navigation(book, 959, 720);
        Navigation(book, 1920, 1080);
        Navigation(book, 1366, 768);
        SettingsAndReader(book);
    }

    void Navigation(string book, int logicalWidth, int logicalHeight) {
        Resize(logicalWidth, logicalHeight);
        Control("rail-toggle", logicalWidth < 960 ? "Expand navigation" : "Collapse navigation");
        int[] artwork = { Sky[1], -1, Sky[0], -1, Sky[1], Sky[0], Sky[3], -1 };
        for (int i = 0; i < Tabs.Length; ++i) {
            Key('1' + i, true);
            switch (i) {
                case 0: Control("featured-details", "Details"); break;
                case 1: Control("search-now", "Search"); break;
                case 2: Control("grid-" + book, "Far Shore"); break;
                case 3: Control("transfer-regex", "Regex"); break;
                case 4: ShelfTitle("Grey Point"); break;
                case 5: ShelfTitle("Windward"); break;
                case 6: ShelfTitle("Amber Ridge"); break;
                case 7: Control("dark", "Dark theme \u00b7 " + (dark ? "On" : "Off")); break;
            }
            string suffix = logicalWidth == 1366 ? "" : "-" + logicalWidth;
            Snapshot(Tabs[i].ToLowerInvariant().Replace(' ', '-') + suffix, i, artwork[i], true);
        }
    }

    void ExpandCategories(string text, bool expand) {
        var element = Control("pick-category", text);
        CheckWindow();
        Require(element.Current.ProcessId == child.Id, "Foreign category selector.");
        var selector = (ExpandCollapsePattern)element.GetCurrentPattern(ExpandCollapsePattern.Pattern);
        Require(selector.Current.ExpandCollapseState == (expand ? ExpandCollapseState.Collapsed : ExpandCollapseState.Expanded),
            "Incorrect category menu state.");
        if (expand) selector.Expand(); else selector.Collapse();
        Until(() => (Find("category-all") != null) == expand, "The category menu did not change visibility.");
    }

    void ToggleCategory(string id, string label, bool wasSelected) {
        var element = Control(id, label);
        CheckWindow();
        Require(element.Current.ProcessId == child.Id, "Foreign category option.");
        var option = (TogglePattern)element.GetCurrentPattern(TogglePattern.Pattern);
        Require(option.Current.ToggleState == (wasSelected ? ToggleState.On : ToggleState.Off), "Incorrect checkmark for " + label);
        option.Toggle();
        Until(delegate {
            var updated = Find(id);
            return updated != null && ((TogglePattern)updated.GetCurrentPattern(TogglePattern.Pattern)).Current.ToggleState ==
                (wasSelected ? ToggleState.Off : ToggleState.On);
        }, "Category was not toggled: " + label);
    }

    void ReopenCategoriesWithPointer(string label) {
        var client = Client();
        var selector = ClientBounds(Control("pick-category", label), client);
        double scale = GetDpiForWindow(window) / 96.0;
        int x = selector.Left + (int)Math.Round(63 * scale);
        int y = selector.Top + selector.Height / 2;
        Require(selector.Contains(x, y), "Category click outside the selector.");
        var point = (IntPtr)((y << 16) | x);
        CheckWindow();
        Require(PostMessage(window, 0x200, IntPtr.Zero, point) && PostMessage(window, 0x201, (IntPtr)1, point) &&
            PostMessage(window, 0x202, IntPtr.Zero, point), "Cannot click category selector.");
        Control("category-4", "Manga \u00b7 Selected");
        Control("category-2", "Doujinshi \u00b7 Selected");
        Require(!child.WaitForExit(650), "Koma exited while hovering over the expanded selector.");
        Snapshot("category-pointer", 1);
        Require(ClientBounds(Control("pick-category", label), Client()) == selector, "Category selector moved.");
        using (var keys = new Bitmap(Path.Combine(output, theme + "-category-multiple.png")))
        using (var pointer = new Bitmap(Path.Combine(output, theme + "-category-pointer.png"))) {
            for (int row = selector.Top + (int)Math.Round(6 * scale); row < selector.Top + (int)Math.Round(26 * scale); ++row)
                for (int col = selector.Left + (int)Math.Round(13 * scale); col < selector.Left + (int)Math.Round(154 * scale); ++col)
                    Require(keys.GetPixel(col, row).ToArgb() == pointer.GetPixel(col, row).ToArgb(),
                        "Category count changed or was covered after reopening with the pointer.");
        }
        Key(0x1b);
        Until(() => Find("category-all") == null, "The pointer-opened menu did not close.");
    }

    void CategoryFilters() {
        string[] names = { "Doujinshi", "Manga", "Artist CG", "Game CG", "Western", "Non-H", "Image Set", "Cosplay", "Asian Porn", "Misc" };
        int[] bits = { 2, 4, 8, 16, 512, 256, 32, 64, 128, 1 };
        const string all = "Category \u00b7 All";
        const string manga = "Category \u00b7 Manga";
        const string pair = "Category \u00b7 Selected: 2";
        Control("pick-category", all);
        Control("pick-site", "All sources");
        Require(Find("category-4") == null, "The closed dropdown must not expose category controls.");
        foreach (var size in new[] { new Size(640, 360), new Size(1366, 768) }) {
            Resize(size.Width, size.Height);
            Until(delegate {
                var client = Client();
                var bounds = new Rectangle(Point.Empty, client.Size);
                var field = Named("Search by title, artist or tag", ControlType.Edit);
                var picker = Find("pick-category");
                if (field == null || picker == null) return false;
                var input = ClientBounds(field, client);
                var menu = ClientBounds(picker, client);
                return input.Width >= 32 && menu.Width >= 32 && bounds.Contains(input) && bounds.Contains(menu) &&
                    menu.Bottom > input.Top && menu.Top < input.Bottom && !menu.IntersectsWith(input);
            }, "Category control must sit beside Discover search at " + size.Width);
            ExpandCategories(all, true);
            Control("category-all", "All \u00b7 Selected");
            for (int i = 0; i < bits.Length; ++i) Control("category-" + bits[i], names[i]);
            Snapshot("category-options-" + size.Width, 1);
            ExpandCategories(all, false);
            Require(Find("category-4") == null, "The collapsed category menu is still accessible.");
        }
        var originalSearch = ClientBounds(Control("search-now", "Search"), Client());
        EnterOnButton("pick-category", all);
        EnterOnButton("category-4", "Manga");
        Control("pick-category", manga);
        ToggleCategory("category-2", "Doujinshi", false);
        Control("pick-category", pair);
        Control("category-4", "Manga \u00b7 Selected");
        Control("category-2", "Doujinshi \u00b7 Selected");
        Require(ClientBounds(Control("search-now", "Search"), Client()) == originalSearch,
            "Adding categories moved the Search button.");
        Snapshot("category-multiple", 1);
        Key(0x1b);
        Until(() => Find("category-2") == null, "Category selection did not close.");
        Control("pick-site", "All sources");
        EnterOnButton("pick-site", "All sources");
        Invoke("scope-Some(Ex)", "ExHentai");
        Control("pick-site", "ExHentai");
        Control("pick-category", pair);
        Invoke("search-now", "Search");
        Control("sign-in-Ex", "ExHentai");
        Require(Find("sign-in-Eh") == null && Find("sign-in-Nh") == null, "Search switched sources.");
        Snapshot("category-signed-out", 1);
        EnterOnButton("pick-site", "ExHentai");
        Invoke("scope-Some(Nh)", "nhentai");
        Control("pick-site", "nhentai");
        Until(() => Find("sign-in-Ex") == null, "A stale result survived the source change.");
        ReopenCategoriesWithPointer(pair);
        ExpandCategories(pair, true);
        ToggleCategory("category-2", "Doujinshi \u00b7 Selected", true);
        Control("pick-category", manga);
        ToggleCategory("category-4", "Manga \u00b7 Selected", true);
        Control("pick-category", all);
        ToggleCategory("category-1", "Misc", false);
        Control("pick-category", "Category \u00b7 Misc");
        ToggleCategory("category-all", "All", false);
        Control("pick-category", all);
        Control("pick-site", "nhentai");
        ToggleCategory("category-8", "Artist CG", false);
        Control("pick-category", "Category \u00b7 Artist CG");
        Key('F', true);
        Until(() => Find("category-all") == null, "Ctrl+F left the category menu open.");
        Control("pick-category", "Category \u00b7 Artist CG");
        Invoke("reset", "Clear filters and results");
        Control("pick-category", all);
        Control("pick-site", "All sources");
    }

    void SettingsAndReader(string book) {
        Invoke("home", "Simple Home \u00b7 Off");
        Control("home", "Simple Home \u00b7 On");
        Invoke("settings-Accounts", "Sources");
        Control("once-Eh", "Sign in for this session");
        Control("remember-Eh", "Remember on this PC");
        Control("once-Nh", "Sign in for this session");
        Control("remember-Nh", "Remember on this PC");
        Snapshot("sign-in-entry", 7);
        Key('3', true);
        Control("grid-" + book, "Far Shore");
        FilterLibrary(book);
        Key('K', true);
        Control("command-Home", "Home");
        Snapshot("palette");
        Key(0x1b);
        Until(() => Find("command-Home") == null, "Escape did not dismiss the palette.");
        Key('K', true);
        Control("command-Home", "Home");
        Key(0x28);
        Key(0x0d);
        Control("search-now", "Search");
        CategoryFilters();
        Key('3', true);
        Control("grid-" + book, "Far Shore");
        Key('B', true);
        Control("rail-toggle", "Expand navigation");
        Snapshot("collapsed", 2, Sky[0], true);
        Key('B', true);
        Control("rail-toggle", "Collapse navigation");
        foreach (int w in new[] { 640, 960, 1279, 1280 }) {
            Resize(w, w == 640 ? 360 : 720);
            Control("rail-toggle", w < 960 ? "Expand navigation" : "Collapse navigation");
            Snapshot("library-" + w, 2, -1, true);
        }
        Invoke("view-Gallery", "Gallery");
        Control("gallery-next", "Next book");
        Resize(640,360);
        Until(delegate {
            var next = Find("gallery-next");
            var details = Find("featured-details");
            if (next == null || details == null) return false;
            var client = Client();
            var bounds = new Rectangle(0,0,client.Width,client.Height);
            return bounds.Contains(ClientBounds(next,client)) && bounds.Contains(ClientBounds(details,client));
        }, "The compact gallery hid the filmstrip or details button.");
        Snapshot("compact-gallery", 2, Sky[0], true);
        Resize(1366,768);
        Invoke("view-Grid", "Grid");
        Control("grid-" + book, "Far Shore");
        MaximizeLibrary();
        Resize(1920, 1080);
        Key(0x24);
        Key(0x0d);
        Control("detail-read", "Read");
        Control("detail-copy", "Copy to Downloads");
        Snapshot("details", 2, Sky[0]);
        Key(0x1b);
        Control("grid-" + book, "Far Shore");
        Key(0x20);
        Page(1, "reader");
        Key(0x27);
        Page(2, "next-page");
        Resize(1366, 768);
        Page(2, "reader-1366");
        Resize(959, 720);
        Page(2, "reader-959");
        Resize(640, 360);
        Page(2, "reader-640");
        Resize(1366, 768);
        Key(0x1b);
        Control("detail-read", "Resume");
    }

    void Reconnect(string pages) {
        ShelfTitle("Coast");
        Key(0x0d);
        Control("detail-cover-retry", "Retry cover");
        Key(0x0d);
        Key(0x24);
        Control("retry-page-1", "Retry page 1");
        Directory.Move(pages + "-disconnected", pages);
        Key('U');
        Page(1, "restored-first-page");
        Key(0x1b);
        Control("detail-read", "Resume");
        Until(() => Find("detail-cover-retry") == null && Find("preview-retry-2") == null &&
            Find("preview-retry-3") == null && Find("preview-retry-4") == null,
            "A reconnected book left failed artwork on the details page.");
        Key(0x1b);
        ShelfTitle("Coast");
        Snapshot("restored-cover", 2, Sky[0]);
    }

    void Recovery(string pages) {
        ShelfTitle("Coast");
        Key(0x20);
        Control("reader-jump", "1 / 4");
        WaitForArt(Sky[0]);
        using (var blocked = new PendingPage(Path.Combine(pages, "2.png"))) {
            Key(0x27);
            blocked.WaitForRead();
            Control("reader-jump", "2 / 4");
            Require(Find("retry-page-2") == null, "Pending read reported as a failure.");
            Snapshot("loading");
        }
        Page(2, "loaded");
        string third = Path.Combine(pages, "3.png");
        var valid = File.ReadAllBytes(third);
        File.WriteAllBytes(third, new byte[] { 0 });
        Key(0x27);
        Control("reader-jump", "3 / 4");
        Control("retry-page-3", "Retry page 3");
        Snapshot("error");
        File.WriteAllBytes(third, valid);
        Invoke("retry-page-3", "Retry page 3");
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
        Control("nav-2", "Library, 5000 ");
        Control("grid-" + book, "Far Shore");
        startup.Stop();
        var launch = startup.Elapsed.TotalMilliseconds;
        Resize(1366, 768);
        Snapshot("start", 2, Sky[0]);
        var cycles = new List<object>();
        double worstTurn = 0, worstFilter = 0;
        var clock = new Stopwatch();
        for (int i = 0; i < 10; ++i) {
            Key('1', true);
            Control("featured-details", "Details");
            Key('3', true);
            Control("grid-" + book, "Far Shore");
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
            Control("reader-jump", "1 / 4");
            var open = clock.Elapsed.TotalMilliseconds;
            WaitForArt(Sky[0]);
            var openImage = clock.Elapsed.TotalMilliseconds;
            Key(0x27);
            Control("reader-jump", "2 / 4");
            WaitForArt(Sky[1]);
            clock.Restart();
            Key(0x25);
            Control("reader-jump", "1 / 4");
            var turn = clock.Elapsed.TotalMilliseconds;
            worstTurn = Math.Max(worstTurn, turn);
            WaitForArt(Sky[0]);
            var turnImage = clock.Elapsed.TotalMilliseconds;
            Key(0x1b);
            Control("detail-read", "Resume");
            Key(0x1b);
            Control("grid-" + book, "Far Shore");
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

    void Page(int n, string name) {
        Control("reader-jump", n + " / 4");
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
            schema = 1, entries = books, startup = 2, manual_theme = true, dark = night, reduced_motion = true, clipboard = false,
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
        throw new TimeoutException(reason == null ? message : message + reason());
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
        }, "Missing control: " + text);
        return element;
    }

    void Invoke(string id, string text) {
        var element = Control(id, text);
        CheckWindow();
        Require(element.Current.ProcessId == child.Id, "Foreign automation element.");
        ((InvokePattern)element.GetCurrentPattern(InvokePattern.Pattern)).Invoke();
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
            var field = Named("Filter by title, artist or tag", ControlType.Edit);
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
        Until(() => Find("grid-" + book) != null && Named("Quiet Bay", ControlType.Button) == null,
            "The filter did not narrow the Library to Far Shore.");
        Key(0x0d);
        Snapshot("library-filtered", 2, Sky[0]);
        Key('F', true);
        Key('A', true);
        Key(0x08);
        ShelfTitle("Quiet Bay");
        Key(0x1b);
        Until(delegate {
            var field = Named("Filter by title, artist or tag", ControlType.Edit);
            return field != null && !field.Current.HasKeyboardFocus;
        }, "Escape did not leave the filter.");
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

    static int IconInk(Bitmap image, Rectangle button, double scale, bool night) {
        bool compact = button.Width < 80 * scale;
        double center = compact ? button.Width / 2.0 + 5.5 * scale : 29 * scale;
        int left = button.Left + (int)Math.Ceiling(center - 9 * scale);
        int top = button.Top + (int)Math.Ceiling(button.Height / 2.0 - 9 * scale);
        int side = (int)Math.Floor(18 * scale);
        var icon = new Rectangle(left, top, side, side);
        if (!button.Contains(icon)) return 0;
        int ink = 0, minX = icon.Right, maxX = icon.Left, minY = icon.Bottom, maxY = icon.Top;
        for (int y = icon.Top; y < icon.Bottom; ++y) {
            for (int x = icon.Left; x < icon.Right; ++x) {
                var pixel = image.GetPixel(x, y);
                int lightness = (pixel.R + 2 * pixel.G + pixel.B) / 4;
                if (night ? lightness < 96 : lightness > 160) continue;
                ++ink;
                minX = Math.Min(minX, x);
                minY = Math.Min(minY, y);
                maxX = Math.Max(maxX, x);
                maxY = Math.Max(maxY, y);
            }
        }
        if (maxX - minX + 1 < 8 * scale || maxY - minY + 1 < 8 * scale || ink > side * side * 0.8) return 0;
        return ink;
    }

    void Snapshot(string name, int tab = -1, int illustration = -1, bool checkRail = false) {
        string filename = theme + "-" + name + ".png";
        if (tab >= 0) Control("nav-" + tab, Tabs[tab]);
        var iconInk = new Dictionary<string, int>();
        string missingIcon = null;
        Until(delegate {
            CheckWindow();
            var client = Client();
            var bounds = new Rectangle(0, 0, width, height);
            if (client.Size != bounds.Size) return false;
            if (name == "sign-in-entry") {
                Require(Find("forget-Eh") == null && Find("forget-Nh") == null &&
                    Find("once-Eh") != null && Find("once-Nh") != null, "Signed-out entry no longer available.");
            }
            using (var image = Capture(client)) {
                if (image == null || image.Size != bounds.Size || Client() != client) return false;
                if (tab >= 0) {
                    var nav = Find("nav-" + tab);
                    if (nav == null) return false;
                    var selected = ClientBounds(nav, client);
                    if (!bounds.Contains(selected) || selected.Width < 32 || selected.Height < 32) return false;
                    bool night = theme == "first" ? Count(image, selected, 0x1b2a3d) > Count(image, selected, 0xd6e5fb) : dark;
                    if (Count(image, selected, night ? 0x1b2a3d : 0xd6e5fb) < selected.Width * selected.Height / 64) return false;
                    if (Count(image, bounds, night ? 0x141a23 : 0xf8f9ff) < 100) return false;
                    double scale = GetDpiForWindow(window) / 96.0;
                    for (int index = 0; index < Tabs.Length; ++index) {
                        if (index != tab && !checkRail) continue;
                        var item = index == tab ? nav : Find("nav-" + index);
                        if (item == null) return false;
                        var area = ClientBounds(item, client);
                        if (area.IsEmpty || !bounds.Contains(area)) return false;
                        int pixels = IconInk(image, area, scale, night);
                        if (pixels < 18 * scale * scale) {
                            missingIcon = Tabs[index];
                            return false;
                        }
                        iconInk[Tabs[index]] = pixels;
                    }
                    missingIcon = null;
                } else if (name == "palette" && Count(image, bounds, dark ? 0x18202b : 0xeff4ff) < 500) return false;
                if (name == "loading" || name == "error") {
                    var panel = new Rectangle(width / 2 - 90, height / 2 - 60, 180, 120);
                    int fill = Count(image, panel, dark ? 0x18202b : 0xeff4ff);
                    if (fill < 600 || fill == 1350) return false;
                }
                if (illustration >= 0 && Count(image, bounds, illustration) < (tab == -1 ? 600 : 60)) return false;
                CheckWindow();
                image.Save(Path.Combine(output, filename), ImageFormat.Png);
                Evidence.Add(new { filename, width, height, dpi = GetDpiForWindow(window), iconInk });
                Console.WriteLine("{0}: {1}x{2}", filename, width, height);
                return true;
            }
        }, "Wrong view, pixels or client bounds: " + filename,
            () => missingIcon == null ? "" : "; missing or low-contrast icon: " + missingIcon);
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
