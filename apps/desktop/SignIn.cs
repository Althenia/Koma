using System;
using System.IO;
using System.Windows.Forms;
using System.Collections.Generic;
using System.Web.Script.Serialization;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

class SignIn : Form {
    readonly WebView2 browser = new WebView2 {Dock=DockStyle.Fill};
    readonly Label label = new Label {Dock=DockStyle.Top,Height=36,AutoEllipsis=true};
    readonly Button finish = new Button {Dock=DockStyle.Bottom,Height=46,Enabled=false};
    readonly JavaScriptSerializer json = new JavaScriptSerializer();
    readonly bool nh;
    Dictionary<string,string> session;
    bool allowed(Uri uri) {
        return uri.Scheme=="https" && uri.IsDefaultPort && (nh ? uri.Host=="nhentai.net" :
            uri.Host=="exhentai.org" || uri.Host=="forums.e-hentai.org" || uri.Host=="e-hentai.org");
    }
    public SignIn(bool useNh) {
        nh=useNh;
        Text="Folio  |  "+(nh?"nhentai":"ExHentai")+" sign-in";
        Width=930; Height=780; StartPosition=FormStartPosition.CenterScreen;
        Controls.Add(browser); Controls.Add(label); Controls.Add(finish);
        label.Text="Opening a private Microsoft Edge window…";
        finish.Text=nh?"Complete sign-in above":"After forum sign-in, continue to ExHentai";
        Shown+=async (s,e)=>{
            try {
                var folder=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"Folio","PrivateView");
                var env=await CoreWebView2Environment.CreateAsync(null,folder);
                var options=env.CreateCoreWebView2ControllerOptions();
                options.IsInPrivateModeEnabled=true;
                await browser.EnsureCoreWebView2Async(env,options);
                var core=browser.CoreWebView2;
                if(!core.Profile.IsInPrivateModeEnabled) throw new Exception();
                core.Settings.IsPasswordAutosaveEnabled=false;
                core.Settings.IsGeneralAutofillEnabled=false;
                core.Settings.IsWebMessageEnabled=false;
                core.Settings.AreHostObjectsAllowed=false;
                core.NewWindowRequested+=(o,a)=>a.Handled=true;
                core.DownloadStarting+=(o,a)=>a.Cancel=true;
                core.NavigationStarting+=(o,a)=>{
                    Uri u;
                    if(!Uri.TryCreate(a.Uri,UriKind.Absolute,out u)||!allowed(u)){a.Cancel=true;return;}
                    label.Text="Signing in at https://"+u.Host;
                };
                if(nh)core.WebResourceResponseReceived+=async(o,a)=>{
                    try{
                        if(a.Request.Uri!="https://nhentai.net/api/v2/auth/login" || a.Request.Method!="POST" || a.Response.StatusCode!=200)return;
                        using(var stream=await a.Response.GetContentAsync())
                        using(var reader=new StreamReader(stream)){
                            var body=json.Deserialize<Dictionary<string,object>>(reader.ReadToEnd());
                            var access=body["access_token"] as string;
                            var refresh=body["refresh_token"] as string;
                            if(String.IsNullOrEmpty(access)||String.IsNullOrEmpty(refresh))return;
                            session=new Dictionary<string,string>{{"access_token",access},{"refresh_token",refresh}};
                            finish.Text="Use this nhentai account in Folio"; finish.Enabled=true;
                        }
                    } catch {label.Text="Folio could not confirm the login response. Close and try again.";}
                };
                finish.Enabled=!nh;
                finish.Click+=async(o,a)=>{
                    try {
                        if(!nh){
                            if(new Uri(core.Source).Host!="exhentai.org"){
                                core.Navigate("https://exhentai.org/");return;
                            }
                            var cookies=await core.CookieManager.GetCookiesAsync("https://exhentai.org/");
                            var items=new List<string>();
                            foreach(var cookie in cookies)
                                if(cookie.Name=="ipb_member_id"||cookie.Name=="ipb_pass_hash"||cookie.Name=="igneous")
                                    items.Add(cookie.Name+"="+cookie.Value);
                            if(items.Count<2){label.Text="ExHentai has not granted access. Check your account.";return;}
                            session=new Dictionary<string,string>{{"cookie",String.Join("; ",items)}};
                        }
                        if(session==null)return;
                        using(var output=Console.OpenStandardOutput()){
                            var bytes=System.Text.Encoding.UTF8.GetBytes(json.Serialize(session));
                            output.Write(bytes,0,bytes.Length);
                        }
                        Close();
                    } catch {label.Text="Could not confirm the session. Close and try again.";}
                };
                core.NavigationCompleted+=(o,a)=>{
                    if(!nh && new Uri(core.Source).Host=="exhentai.org")finish.Text="Use this ExHentai account in Folio";
                };
                core.Navigate(nh?"https://nhentai.net/login":"https://forums.e-hentai.org/index.php?act=Login");
            } catch {MessageBox.Show("Install or update Microsoft Edge WebView2 Runtime, then try again.");Environment.ExitCode=2;Close();}
        };
    }
    [STAThread] static void Main(string[] args){
        if(!Console.IsOutputRedirected||args.Length!=1)return;
        Application.EnableVisualStyles();Application.Run(new SignIn(args[0]=="nhentai"));
    }
}
