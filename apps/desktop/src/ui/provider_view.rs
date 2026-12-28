use super::*;
mod destination;
use destination::{Destination, outcome};

impl Desk {
    pub(super) fn close_provider_control(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.usage.provider.as_ref().map(|_| {
            self.button(
                cx,
                "provider-close",
                ButtonKind::Secondary,
                "Close private provider window",
                |s, _, _| s.usage.provider = None,
            )
        })
    }
    pub(super) fn provider_page(&mut self, address: &str, cx: &mut Context<Self>) {
        if self.lock.locked() || self.usage.provider.is_some() {
            return;
        }
        let Some(page) = Destination::new(address) else {
            self.status = "Koma cannot open this provider address.".into();
            return;
        };
        self.usage.cancel_review();
        let dark = self.lib.dark;
        let (opened, input) = async_channel::bounded(1);
        let (closed, exit) = async_channel::bounded(1);
        let start = thread::Builder::new()
            .name("provider-view".into())
            .spawn(move || {
                let Ok(path) = std::env::current_exe() else {
                    return;
                };
                #[cfg(windows)]
                let helper = path.with_file_name("login").join("SignIn.exe");
                #[cfg(target_os = "macos")]
                let helper = {
                    let bundled = path.with_file_name("KomaSignIn");
                    if bundled.is_file() {
                        bundled
                    } else {
                        path.with_file_name("login").join("SignIn")
                    }
                };
                let Ok(mut child) = page.command(helper, dark).spawn() else {
                    return;
                };
                let connected = child.stdin.take().is_some_and(|mut pipe| {
                    page.write(&mut pipe).is_ok() && opened.send_blocking(pipe).is_ok()
                });
                if !connected {
                    let _ = child.kill();
                }
                let code = child.wait().ok().and_then(|status| status.code());
                let _ = closed.send_blocking(code);
            });
        if start.is_err() {
            self.status = "Cannot start the private provider window.".into();
            return;
        }
        self.status.clear();
        self.usage.provider = Some(cx.spawn(async move |this, c| {
            let pipe = input.recv().await;
            let result = exit.recv().await.ok().flatten();
            drop(pipe);
            let _ = this.update(c, |s, c| {
                s.usage.provider = None;
                if let Err(message) = outcome(result) {
                    s.status = message.into();
                }
                c.notify();
            });
        }));
    }
}
