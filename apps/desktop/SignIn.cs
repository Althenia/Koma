using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Text;
using System.Runtime.InteropServices;
using System.IO;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

sealed class SignIn : Form {
    const string Eh = "https://e-hentai.org/";
    const string Ex = "https://exhentai.org/";
    const string Forums = "https://forums.e-hentai.org/";
    const string Nh = "https://nhentai.net/";
    WebView2 browser;
    readonly PrivateFontCollection fonts = new PrivateFontCollection();
    readonly Panel welcome = new Panel { Dock=DockStyle.Fill };
    readonly Label message = new Label { Dock=DockStyle.Fill, TextAlign=ContentAlignment.TopCenter, Padding=new Padding(20,8,20,0) };
    readonly Label title = new Label { Dock=DockStyle.Top, Height=56, TextAlign=ContentAlignment.BottomCenter, UseCompatibleTextRendering=true };
    readonly Button cancel = new Button { Text="Cancel", AutoSize=true, Height=32 };
    readonly Uri destination;
    readonly Button back = new Button { Text="Back", AutoSize=true, Height=32, Enabled=false };
    readonly Button reload = new Button { Text="Reload", AutoSize=true, Height=32, Enabled=false };
    bool visitingEx;
    IntPtr pixel;

    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);

    static Bitmap Logo(bool dark) {
        using (var stream = typeof(SignIn).Assembly.GetManifestResourceStream(dark ? "dark.png" : "light.png"))
        using (var bitmap = new Bitmap(stream)) return new Bitmap(bitmap);
    }

    Font Heading() {
        try {
            using (var stream = typeof(SignIn).Assembly.GetManifestResourceStream("pixel.ttf"))
            using (var reader = new BinaryReader(stream)) {
                var bytes = reader.ReadBytes((int)stream.Length);
                pixel = Marshal.AllocCoTaskMem(bytes.Length);
                Marshal.Copy(bytes,0,pixel,bytes.Length);
                fonts.AddMemoryFont(pixel,bytes.Length);
                return new Font(fonts.Families[0],18,FontStyle.Regular);
            }
        } catch { return new Font("Segoe UI",16,FontStyle.Bold); }
    }

    protected override void Dispose(bool disposing) {
        base.Dispose(disposing);
        if (!disposing) return;
        fonts.Dispose();
        if (pixel != IntPtr.Zero) { Marshal.FreeCoTaskMem(pixel); pixel = IntPtr.Zero; }
    }
    readonly Label label = new Label { Dock=DockStyle.Top, Height=40, Padding=new Padding(12,0,12,0), TextAlign=ContentAlignment.MiddleLeft, AutoEllipsis=true };
    readonly Button finish = new Button { AutoSize=true, Height=32, Enabled=false };
    readonly JavaScriptSerializer json = new JavaScriptSerializer { MaxJsonLength=65536 };
    readonly bool nh;
    readonly string lifetime;
    Dictionary<string, object> forum;
    bool closing;
    int result = 1;
    byte[] output;

    static Uri ReadDestination(Stream input) {
        var bytes = new byte[512];
        for (int i=0; i<bytes.Length; i++) {
            int next = input.ReadByte();
            if (next == 10) {
                string address = System.Text.Encoding.ASCII.GetString(bytes,0,i);
                const string routes = @"\Ahttps://(?:e-hentai\.org/(?:uconfig|home)\.php|exhentai\.org/uconfig\.php|nhentai\.net/g/[1-9][0-9]{0,19}/|(?:(?:alt|www)\.)?hentaiverse\.org/(?:\?s=Battle&(?:ss=ba&)?encounter=[a-zA-Z0-9_-]{1,256})?)\z";
                if (!Regex.IsMatch(address,routes,RegexOptions.CultureInvariant)) return null;
                return new Uri(address,UriKind.Absolute);
            }
            if (next < 33 || next > 126) return null;
            bytes[i]=(byte)next;
        }
        return null;
    }

    bool Allowed(string address) {
        Uri uri;
        if (!Uri.TryCreate(address, UriKind.Absolute, out uri) || uri.Scheme != "https" ||
            !uri.IsDefaultPort || uri.UserInfo.Length != 0) return false;
        if (destination != null) {
            if (address.Contains("\\") || uri.HostNameType != UriHostNameType.Dns) return false;
            if (uri.Host == destination.Host) return true;
            if (destination.Host == "nhentai.net") return false;
            if (uri.Host == "forums.e-hentai.org") return true;
            return destination.Host.EndsWith("hentaiverse.org",StringComparison.Ordinal) &&
                (uri.Host == "hentaiverse.org" || uri.Host == "www.hentaiverse.org" || uri.Host == "alt.hentaiverse.org");
        }
        return nh ? uri.Host == "nhentai.net" :
            uri.Host == "forums.e-hentai.org" || uri.Host == "e-hentai.org" || uri.Host == "exhentai.org";
    }

    SignIn(bool useNh, bool remember, bool dark, Uri page) {
        destination = page;
        nh = useNh;
        lifetime = remember ? "Remember in Windows Credential Manager" : "This session only";
        Text = "Koma  |  " + (nh ? "nhentai" : "ExHentai") + " sign-in";
        Icon = System.Drawing.Icon.ExtractAssociatedIcon(Application.ExecutablePath);
        Font = new Font("Segoe UI", 10);
        BackColor = dark ? Color.FromArgb(13,14,19) : Color.FromArgb(243,243,249);
        ForeColor = dark ? Color.FromArgb(242,242,250) : Color.FromArgb(25,25,39);
        title.Font = Heading();
        title.Text = nh ? "Sign in to nhentai" : "Sign in to ExHentai";
        message.Text = nh ? "This account is separate from your ExHentai account." : "ExHentai uses your E-Hentai forum account.";
        if (destination != null) {
            lifetime = "Private view";
            Text = "Koma  |  " + destination.Host;
            title.Text = "Opening " + destination.Host;
            message.Text = "This window does not use or save your Koma sign-in.";
            cancel.Text = "Return to Koma";
        }
        welcome.Controls.Add(message);
        welcome.Controls.Add(title);
        welcome.Padding = new Padding(16,20,16,16);
        var heading = new Panel { Dock=DockStyle.Top, Height=52, Padding=new Padding(12,8,12,8) };
        var logo = new PictureBox { Dock=DockStyle.Left, Width=112, Padding=new Padding(0,0,12,0), Image=Logo(dark), SizeMode=PictureBoxSizeMode.Zoom, AccessibleName="Koma" };
        label.Dock = DockStyle.Fill;
        heading.Controls.Add(label);
        heading.Controls.Add(logo);
        AutoScaleDimensions = new SizeF(96,96);
        AutoScaleMode = AutoScaleMode.Dpi;
        MinimumSize = new Size(640,360);
        Width = Math.Min(930, Screen.FromPoint(System.Windows.Forms.Cursor.Position).WorkingArea.Width);
        Height = Math.Min(780, Screen.FromPoint(System.Windows.Forms.Cursor.Position).WorkingArea.Height);
        StartPosition = FormStartPosition.CenterScreen;
        var bar = new FlowLayoutPanel { Dock=DockStyle.Bottom, AutoSize=true, FlowDirection=FlowDirection.RightToLeft, Padding=new Padding(8) };
        cancel.Click += (s,e) => Close();
        CancelButton = cancel;
        bar.Controls.Add(cancel);
        if (destination != null) {
            back.Click += (s,e) => {
                if (browser.CoreWebView2.CanGoBack) browser.CoreWebView2.GoBack();
            };
            reload.Click += (s,e) => browser.CoreWebView2.Reload();
            bar.Controls.Add(reload);
            bar.Controls.Add(back);
        } else if (!nh) {
            finish.Text = "Continue after forum sign-in";
            finish.Click += ContinueForum;
            bar.Controls.Add(finish);
        }
        label.Text = lifetime + "  ·  Opening a private Microsoft Edge window…";
        Controls.Add(welcome);
        foreach (Button button in bar.Controls) {
            button.FlatStyle = FlatStyle.Flat;
            button.FlatAppearance.BorderSize = 1;
            button.FlatAppearance.BorderColor = dark ? Color.FromArgb(142,145,166) : Color.FromArgb(95,97,119);
            button.ForeColor = ForeColor;
            button.BackColor = BackColor;
            button.Padding = new Padding(6,2,6,2);
        }
        finish.BackColor = dark ? Color.FromArgb(115,227,189) : Color.FromArgb(6,97,74);
        finish.ForeColor = dark ? Color.FromArgb(13,14,19) : Color.White;
        Controls.Add(heading);
        Controls.Add(bar);
        Load += (s,e) => {
            var area = Screen.FromControl(this).WorkingArea;
            MinimumSize = new Size(Math.Min(area.Width,MinimumSize.Width),Math.Min(area.Height,MinimumSize.Height));
            Width = Math.Min(area.Width,Width);
            Height = Math.Min(area.Height,Height);
            CenterToScreen();
        };
        FormClosing += (s,e) => closing = true;
        FormClosed += (s,e) => logo.Image.Dispose();
        Shown += OpenProvider;
    }

    async void OpenProvider(object sender, EventArgs args) {
        try {
            var folder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Koma", destination == null ? "PrivateView" : "ProviderView");
            var env = await CoreWebView2Environment.CreateAsync(null,folder);
            if (closing) return;
            browser = new WebView2 { Dock=DockStyle.Fill, DefaultBackgroundColor=BackColor };
            Controls.Add(browser);
            browser.BringToFront();
            var options = env.CreateCoreWebView2ControllerOptions();
            options.IsInPrivateModeEnabled = true;
            await browser.EnsureCoreWebView2Async(env,options);
            if (closing) return;
            var core = browser.CoreWebView2;
            if (!core.Profile.IsInPrivateModeEnabled) throw new InvalidOperationException();
            core.Settings.IsPasswordAutosaveEnabled = false;
            core.Settings.IsGeneralAutofillEnabled = false;
            core.Settings.IsWebMessageEnabled = false;
            core.Settings.AreHostObjectsAllowed = false;
            core.Settings.AreDevToolsEnabled = false;
            core.Settings.IsStatusBarEnabled = false;
            core.NewWindowRequested += (s,e) => e.Handled = true;
            core.LaunchingExternalUriScheme += (s,e) => e.Cancel = true;
            core.DownloadStarting += (s,e) => e.Cancel = true;
            if (destination != null) {
                core.Settings.AreDefaultContextMenusEnabled = false;
                core.BasicAuthenticationRequested += (s,e) => e.Cancel = true;
                core.ClientCertificateRequested += (s,e) => { e.Cancel = true; e.Handled = true; };
                core.PermissionRequested += (s,e) => e.State = CoreWebView2PermissionState.Deny;
                core.FrameNavigationStarting += (s,e) => {
                    if (!Allowed(e.Uri) && !e.Uri.StartsWith("https://challenges.cloudflare.com/",StringComparison.Ordinal)) e.Cancel = true;
                };
                core.HistoryChanged += (s,e) => { if (!closing) back.Enabled = core.CanGoBack; };
                browser.KeyDown += (s,e) => {
                    if (e.KeyCode == Keys.Escape) { e.Handled=true; Close(); }
                    else if (e.Alt && e.KeyCode == Keys.Left && core.CanGoBack) { e.Handled=true; core.GoBack(); }
                };
            }
            core.NavigationStarting += (s,e) => {
                if (!Allowed(e.Uri)) {
                    e.Cancel = true;
                    label.Text = destination == null ? "This page is outside the selected sign-in service." : "This page is outside the selected provider.";
                    return;
                }
                label.Text = lifetime + "  ·  https://" + new Uri(e.Uri).Host;
            };
            core.NavigationCompleted += async (s,e) => {
                if (closing) return;
                if (destination != null) {
                    back.Enabled = core.CanGoBack;
                    reload.Enabled = true;
                    if (!e.IsSuccess && e.WebErrorStatus != CoreWebView2WebErrorStatus.OperationCanceled)
                        label.Text = "Could not open the provider. Reload or return to Koma.";
                    return;
                }
                if (forum != null) {
                    if (!e.IsSuccess) {
                        visitingEx = false;
                        finish.Enabled = true;
                        label.Text = "Could not reach ExHentai. Koma checks it again after you finish.";
                    } else if (new Uri(core.Source).Host == "exhentai.org") {
                        var found = await core.ExecuteScriptAsync("!!document.querySelector('input[name=f_search], .glink')");
                        if (closing) return;
                        visitingEx = false;
                        finish.Enabled = true;
                        label.Text = found == "true" ? "ExHentai opens for this account." : "ExHentai does not open for this account.";
                    }
                }
                else if (!e.IsSuccess && e.WebErrorStatus != CoreWebView2WebErrorStatus.OperationCanceled)
                    label.Text = "Could not open the provider. Reload the page or cancel and try again.";
            };
            welcome.Visible = false;
            if (destination != null) {
                core.Navigate(destination.AbsoluteUri);
                return;
            }
            if (nh) core.WebResourceResponseReceived += ReceiveLogin;
            finish.Enabled = !nh;
            core.Navigate(nh ? Nh+"login" : Forums+"index.php?act=Login");
        } catch {
            if (closing) return;
            result = 2;
            if (browser != null) { Controls.Remove(browser); browser.Dispose(); browser = null; }
            finish.Visible = false;
            cancel.Text = "Close";
            label.Text = lifetime;
            back.Visible = false;
            reload.Visible = false;
            title.Text = destination == null ? "Private sign-in is unavailable" : "Private provider view is unavailable";
            message.Text = "Install or update Microsoft Edge WebView2 Runtime and try again. Your saved sign-in has not changed.";
            welcome.Visible = true;
            cancel.Focus();
        }
    }

    async void ReceiveLogin(object sender, CoreWebView2WebResourceResponseReceivedEventArgs args) {
        try {
            if (closing || args.Request.Uri != Nh+"api/v2/auth/login" || args.Request.Method != "POST" ||
                args.Response.StatusCode != 200 || !Allowed(browser.CoreWebView2.Source)) return;
            using (var stream = await args.Response.GetContentAsync())
            using (var reader = new StreamReader(stream)) {
                if (closing) return;
                var data = new char[65537];
                int length = await reader.ReadBlockAsync(data,0,data.Length);
                if (closing || length == data.Length) return;
                var body = json.Deserialize<Dictionary<string,object>>(new String(data,0,length));
                var access = body["access_token"] as string;
                var refresh = body["refresh_token"] as string;
                if (String.IsNullOrEmpty(access) || String.IsNullOrEmpty(refresh)) throw new InvalidDataException();
                Complete(new Dictionary<string,object> {{"access_token",access},{"refresh_token",refresh}});
            }
        } catch {
            if (!closing) label.Text = "Could not verify nhentai sign-in. Cancel and try again.";
        }
    }

    async Task<Dictionary<string,object>> ForumSession(CoreWebView2CookieManager manager) {
        var cookies = await manager.GetCookiesAsync(Eh);
        if (closing) return null;
        var pair = new Dictionary<string,CoreWebView2Cookie>();
        foreach (var cookie in cookies) {
            if (cookie.Name == "ipb_member_id" || cookie.Name == "ipb_pass_hash") pair.Add(cookie.Name,cookie);
        }
        if (pair.Count != 2) return null;
        var session = new Dictionary<string,object>();
        var values = new List<string>();
        long expiry = Int64.MaxValue;
        foreach (var name in new[] {"ipb_member_id", "ipb_pass_hash"}) {
            var cookie = pair[name];
            if (String.IsNullOrWhiteSpace(cookie.Value) || cookie.Value.Contains(";")) return null;
            if (!cookie.IsSession) expiry = Math.Min(expiry,new DateTimeOffset(cookie.Expires.ToUniversalTime()).ToUnixTimeSeconds());
            values.Add(name+"="+cookie.Value);
            var shared = manager.CreateCookie(name,cookie.Value,"exhentai.org","/");
            shared.IsSecure = true;
            shared.IsHttpOnly = true;
            manager.AddOrUpdateCookie(shared);
        }
        session["cookie"] = String.Join("; ",values);
        if (expiry != Int64.MaxValue) session["expires_at"] = expiry;
        return session;
    }

    async void ContinueForum(object sender, EventArgs args) {
        finish.Enabled = false;
        try {
            var core = browser.CoreWebView2;
            if (forum == null) {
                forum = await ForumSession(core.CookieManager);
                if (closing) return;
                if (forum == null) { label.Text = "Complete forum sign-in in this window first."; return; }
                finish.Text = "Use this account in Koma";
                visitingEx = true;
                core.Navigate(Ex);
                return;
            }
            var cookies = await core.CookieManager.GetCookiesAsync(Ex);
            if (closing) return;
            foreach (var cookie in cookies) {
                if (cookie.Name == "igneous" && !String.IsNullOrWhiteSpace(cookie.Value)) {
                    forum["cookie"] = forum["cookie"] + "; igneous=" + cookie.Value;
                    break;
                }
            }
            Complete(forum);
        } catch {
            visitingEx = false;
            if (!closing) label.Text = "Could not verify forum sign-in. Cancel and try again.";
        } finally {
            if (!closing && !visitingEx) finish.Enabled = true;
        }
    }

    void Complete(Dictionary<string,object> session) {
        if (closing) return;
        output = System.Text.Encoding.UTF8.GetBytes(json.Serialize(session));
        result = 0;
        Close();
    }

    [STAThread] static int Main(string[] args) {
        if (!Console.IsInputRedirected || !Console.IsOutputRedirected || args.Length != 3 || (args[2] != "dark" && args[2] != "light")) return 4;
        bool viewing = args[0] == "view" && args[1] == "isolated";
        if (!viewing && ((args[0] != "nhentai" && args[0] != "forum") || (args[1] != "remember" && args[1] != "once"))) return 4;
        try {
            var input = Console.OpenStandardInput();
            Uri page = viewing ? ReadDestination(input) : null;
            if (viewing && page == null) return 4;
            Task.Run(() => {
                try { input.ReadByte(); } finally { Environment.Exit(1); }
            });
            try { SetProcessDpiAwarenessContext(new IntPtr(-4)); } catch (EntryPointNotFoundException) { }
            Application.EnableVisualStyles();
            using (var form = new SignIn(args[0] == "nhentai",args[1] == "remember", args[2] == "dark",page)) {
                Application.Run(form);
                if (viewing) return form.result == 2 ? 2 : 0;
                if (form.result == 0) {
                    using (var stream = Console.OpenStandardOutput()) stream.Write(form.output,0,form.output.Length);
                }
                return form.result;
            }
        } catch { return 4; }
    }
}
