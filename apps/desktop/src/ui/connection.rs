use super::*;
use crate::ui::settings::actions;
use koma_desktop::options::neighbor;
use net::connection as network;
use network::ReadControl;

type Field = Entity<input::TextInput>;
const BUDGETS: [(&str, &str, &[u16]); 5] = [
    ("Wait for a connection", "s", &[1, 5, 10, 15, 30, 60]),
    ("Wait for an answer", "s", &[1, 10, 15, 30, 60, 120]),
    ("Try again", "×", &[0, 1, 2]),
    (
        "Keep pages in memory",
        "min",
        &[0, 5, 15, 30, 60, 360, 1440],
    ),
    (
        "Keep pictures in memory",
        "min",
        &[1, 5, 15, 30, 60, 360, 1440],
    ),
];

pub(super) struct Panel {
    mode: ProxyMode,
    endpoint: Field,
    auth: bool,
    budgets: [u16; 5],
    addresses: [Field; 4],
    source: HostSource,
    file_hosts: std::collections::BTreeMap<String, std::net::IpAddr>,
    busy: bool,
    check: Option<ReadControl>,
    notice: String,
    failed: bool,
    forget: Option<String>,
}

impl Panel {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            mode: ProxyMode::Direct,
            endpoint: input::create(cx, "Proxy host:port"),
            auth: false,
            budgets: [0; 5],
            addresses: network::PROVIDERS
                .map(|host| input::create(cx, &format!("{host} · use DNS"))),
            source: HostSource::Dns,
            file_hosts: Default::default(),
            busy: false,
            check: None,
            notice: String::new(),
            failed: false,
            forget: None,
        }
    }

    fn populate(&mut self, p: &ConnectionOptions, w: &Window, cx: &mut App) {
        self.mode = p.proxy;
        self.auth = p.authenticate;
        self.forget = None;
        self.endpoint
            .update(cx, |input, c| input.set(&p.endpoint, w, c));
        self.budgets = [
            p.connect_seconds,
            p.receive_seconds,
            u16::from(p.retries),
            p.page_minutes,
            p.image_minutes,
        ];
        self.source = p.mapping_source();
        self.file_hosts.clear();
        if self.source == HostSource::LocalFile {
            self.file_hosts.clone_from(&p.hosts);
        }
        for (field, host) in self.addresses.iter().zip(network::PROVIDERS) {
            let address = p
                .hosts
                .get(host)
                .filter(|_| self.source == HostSource::Manual)
                .map(ToString::to_string)
                .unwrap_or_default();
            field.update(cx, |input, c| input.set(&address, w, c));
        }
    }

    fn options(&self, cx: &App) -> anyhow::Result<ConnectionOptions> {
        let mut p = ConnectionOptions {
            proxy: self.mode,
            endpoint: if self.mode.manual() {
                self.endpoint.read(cx).content.trim().to_owned()
            } else {
                String::new()
            },
            authenticate: self.auth && self.mode == ProxyMode::Https,
            connect_seconds: self.budgets[0],
            receive_seconds: self.budgets[1],
            retries: u8::try_from(self.budgets[2])
                .map_err(|_| anyhow::anyhow!("Choose 0–2 retries."))?,
            page_minutes: self.budgets[3],
            image_minutes: self.budgets[4],
            host_source: if self.mode == ProxyMode::Direct {
                self.source
            } else {
                HostSource::Dns
            },
            hosts: Default::default(),
        };
        if p.host_source == HostSource::LocalFile {
            p.hosts.clone_from(&self.file_hosts);
        }
        if p.host_source == HostSource::Manual {
            for (field, host) in self.addresses.iter().zip(network::PROVIDERS) {
                let address = field.read(cx).content.trim();
                if !address.is_empty() {
                    p.hosts.insert(
                        host.into(),
                        address.parse().map_err(|_| {
                            anyhow::anyhow!("Enter an IP address for {host}, or leave it blank.")
                        })?,
                    );
                }
            }
        }
        network::validate(&p)?;
        Ok(p)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Apply,
    SignIn,
    Forget,
    Test,
}

impl Desk {
    pub(super) fn restore_connection(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.connection.populate(&self.lib.connection, w, cx);
        if let Err(e) = network::restore(&self.lib.connection) {
            self.connection_notice(format!("Network paused. {e}"), true);
        }
    }

    fn choose_hosts(&mut self, cx: &mut Context<Self>) {
        if self.connection.busy {
            return;
        }
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import provider addresses".into()),
        });
        self.connection.busy = true;
        self.connection_notice("Choose a local UTF-8 hosts file.".into(), false);
        cx.spawn(async move |this, c| {
            let result = match selected.await {
                Ok(Ok(Some(paths))) if paths.len() == 1 => {
                    c.background_spawn(async move { network::read_hosts(&paths[0]).map(Some) }).await
                }
                Ok(Ok(_)) => Ok(None),
                _ => Err(anyhow::anyhow!("Cannot open the file picker.")),
            };
            let _ = this.update(c, |s, c| {
                s.connection.busy = false;
                match result {
                    Ok(Some(hosts)) => {
                        s.connection.source = HostSource::LocalFile;
                        s.connection.file_hosts = hosts;
                        let text = "Review the addresses, then apply settings. Koma saves the addresses, not the file path.";
                        s.connection_notice(text.into(), false);
                    }
                    Ok(None) => s.connection_notice("Import canceled. The active route is unchanged.".into(), false),
                    Err(e) => s.connection_notice(e.to_string(), true),
                }
                c.notify();
            });
        }).detach();
    }

    fn connection_notice(&mut self, message: String, failed: bool) {
        self.connection.failed = failed;
        self.status.clone_from(&message);
        self.connection.notice = message;
    }

    fn connection_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.connection.busy {
            return;
        }
        let mut p = if action == Action::Test {
            self.lib.connection.clone()
        } else {
            match self.connection.options(cx) {
                Ok(p) => p,
                Err(e) => {
                    self.connection_notice(e.to_string(), true);
                    return;
                }
            }
        };
        if action == Action::Forget
            && self.connection.forget.as_deref() != Some(p.endpoint.as_str())
        {
            self.connection.forget = Some(p.endpoint.clone());
            self.connection_notice(
                "Remove the saved proxy sign-in for {name} from Windows? This cannot be undone."
                    .replace("{name}", &p.endpoint),
                true,
            );
            return;
        }
        self.connection.forget = None;
        if action != Action::Test {
            self.cancel_discovery();
        }
        self.connection.busy = true;
        self.connection_notice(
            match action {
                Action::Test => "Checking the active route…",
                Action::SignIn => "Complete proxy sign-in in Windows.",
                _ => "Applying connection settings…",
            }
            .into(),
            false,
        );
        let cancel = ReadControl::default();
        if action == Action::Test {
            self.connection.check = Some(cancel.clone());
        }
        let control = cancel.clone();
        let job = cx.background_spawn(async move {
            let message = match action {
                Action::Test => control.probe().map(
                    |()| "Connected to the public nhentai endpoint. Account access was not tested.",
                ),
                Action::Apply => network::apply(&p).map(|()| "Settings applied to new requests."),
                Action::SignIn => {
                    p.authenticate = true;
                    network::sign_in(&p).map(
                        |()| "Proxy sign-in saved and applied. Test the route to check access.",
                    )
                }
                Action::Forget => {
                    p.authenticate = false;
                    network::forget(&p).map(|()| {
                        if cfg!(target_os = "macos") {
                            "Proxy sign-in removed from this Mac."
                        } else {
                            "Proxy sign-in removed from Windows."
                        }
                    })
                }
            };
            (p, message)
        });
        cx.spawn_in(w, async move |view, c| {
            let (p, result) = job.await;
            let _ = view.update_in(c, |s, w, cx| {
                if action == Action::Test
                    && !s
                        .connection
                        .check
                        .as_ref()
                        .is_some_and(|active| cancel.same_read(active))
                {
                    return;
                }
                let result = if cancel.canceled() {
                    Err(anyhow::anyhow!(
                        "Test canceled. Test the current route again."
                    ))
                } else {
                    result
                };
                s.connection.check = None;
                s.connection.busy = false;
                match result {
                    Ok(text) => {
                        if action != Action::Test {
                            s.cancel_discovery();
                            s.lib.connection = p;
                            s.connection.populate(&s.lib.connection, w, cx);
                            s.clear_images(cx);
                            s.save();
                        }
                        s.connection_notice(text.into(), false);
                    }
                    Err(e) => s.connection_notice(e.to_string(), true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn connection_settings(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let panel = &self.connection;
        let manual = panel.mode.manual();
        let kind = match panel.mode {
            ProxyMode::System => 0,
            ProxyMode::Direct => 1,
            _ => 2,
        };
        let route = self.choices(
            cx,
            "connection-kind",
            &[
                if cfg!(target_os = "macos") {
                    "Like macOS"
                } else {
                    "Like Windows"
                },
                "Direct",
                "Proxy",
            ],
            kind,
            |s, i, _, _| {
                s.connection.forget = None;
                s.connection.mode = match i {
                    0 => ProxyMode::System,
                    1 => ProxyMode::Direct,
                    _ if s.connection.mode.manual() => s.connection.mode,
                    _ => ProxyMode::Https,
                };
            },
        );
        let test = if panel.check.is_some() {
            self.button(
                cx,
                "connection-stop",
                ButtonKind::Secondary,
                "Cancel test",
                |s, _, _| {
                    if let Some(cancel) = s.connection.check.take() {
                        cancel.cancel();
                    }
                    s.connection.busy = false;
                    s.connection_notice("Test canceled.".into(), false);
                },
            )
        } else {
            self.button(
                cx,
                "connection-test",
                ButtonKind::Secondary,
                "Test",
                |s, w, c| s.connection_action(Action::Test, w, c),
            )
        };
        let mut page = column().child(setting_row(
            "Connection",
            "",
            actions()
                .child(route)
                .child(
                    row()
                        .min_w(px(96.))
                        .min_h(px(44.))
                        .justify_end()
                        .child(test),
                )
                .into_any_element(),
            t,
        ));
        if !panel.notice.is_empty() {
            let status = if panel.failed {
                meta("Failed", t)
                    .text_color(rgb(t.coral))
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            page = page.child(setting_row("Last test", panel.notice.clone(), status, t));
        }
        if panel.busy {
            return page;
        }
        if manual {
            const PROTOCOLS: [ProxyMode; 4] = [
                ProxyMode::Http,
                ProxyMode::Https,
                ProxyMode::Socks4,
                ProxyMode::Socks5,
            ];
            let protocol = self.pick(
                cx,
                "proxy-mode",
                "Proxy",
                PROTOCOLS
                    .iter()
                    .map(|mode| (format!("proxy-{mode:?}"), self.tr(mode.label()).to_owned()))
                    .collect(),
                PROTOCOLS
                    .iter()
                    .position(|m| *m == panel.mode)
                    .unwrap_or_default(),
                |s, i, _, _| {
                    s.connection.mode = PROTOCOLS[i];
                    s.connection.forget = None;
                },
            );
            page = page.child(setting_row(
                "Proxy",
                "Host and port, without a name or password",
                actions()
                    .child(protocol)
                    .child(div().w(px(240.)).child(panel.endpoint.clone()))
                    .into_any_element(),
                t,
            ));
            if panel.mode == ProxyMode::Https {
                page = page
                    .child(self.toggle_row(
                        cx,
                        "proxy-auth",
                        "Use saved sign-in",
                        "",
                        panel.auth,
                        |s, _, _| s.connection.auth = !s.connection.auth,
                    ))
                    .child(
                        actions()
                            .py(px(8.))
                            .child(self.button(
                                cx,
                                "proxy-login",
                                ButtonKind::Secondary,
                                "Sign in and apply",
                                |s, w, c| s.connection_action(Action::SignIn, w, c),
                            ))
                            .child(self.button(
                                cx,
                                "proxy-forget",
                                ButtonKind::Danger,
                                if panel.forget.is_some() {
                                    "Confirm removal"
                                } else {
                                    "Forget and apply"
                                },
                                |s, w, c| s.connection_action(Action::Forget, w, c),
                            )),
                    );
            }
        }
        if panel.mode == ProxyMode::Direct {
            const SOURCES: [HostSource; 3] =
                [HostSource::Dns, HostSource::Manual, HostSource::LocalFile];
            let source = self.pick(
                cx,
                "host-source",
                "Own addresses",
                SOURCES
                    .iter()
                    .zip(["None", "Typed here", "From a file"])
                    .map(|(source, label)| {
                        (format!("host-source-{source:?}"), self.tr(label).to_owned())
                    })
                    .collect(),
                SOURCES
                    .iter()
                    .position(|s| *s == panel.source)
                    .unwrap_or_default(),
                |s, i, _, c| {
                    s.connection.source = SOURCES[i];
                    if SOURCES[i] == HostSource::LocalFile && s.connection.file_hosts.is_empty() {
                        s.choose_hosts(c);
                    }
                },
            );
            page = page.child(setting_row(
                "Own addresses",
                "For networks that block a site by name",
                source,
                t,
            ));
            if panel.source == HostSource::LocalFile {
                for host in network::PROVIDERS {
                    let address = panel
                        .file_hosts
                        .get(host)
                        .map_or_else(|| self.tr("System DNS").to_owned(), ToString::to_string);
                    page = page.child(setting_row(
                        host,
                        "",
                        meta(address, t).into_any_element(),
                        t,
                    ));
                }
                page = page.child(actions().py(px(8.)).child(self.button(
                    cx,
                    "replace-hosts-file",
                    ButtonKind::Secondary,
                    "Choose a file",
                    |s, _, c| s.choose_hosts(c),
                )));
            }
            if panel.source == HostSource::Manual {
                for (host, input) in network::PROVIDERS.into_iter().zip(&panel.addresses) {
                    page = page.child(setting_row(
                        host,
                        "",
                        div().w(px(240.)).child(input.clone()).into_any_element(),
                        t,
                    ));
                }
            }
        }
        for (field, (name, unit, values)) in BUDGETS.into_iter().enumerate() {
            let current = panel.budgets[field];
            let stepper = self.sized_stepper(
                cx,
                format!("budget-{field}"),
                format!("{current} {unit}"),
                86.,
                move |s, delta, _, _| {
                    s.connection.budgets[field] = neighbor(values, current, delta);
                },
            );
            let mut control = actions().child(stepper);
            if field == 3 {
                control = control.child(self.button(
                    cx,
                    "cache-pages",
                    ButtonKind::Secondary,
                    "Empty",
                    |s, _, _| {
                        let n = network::clear_pages(false);
                        s.connection_notice(
                            format!("Page and suggestion entries cleared: {n}."),
                            false,
                        );
                    },
                ));
            }
            page = page.child(setting_row(name, "", control.into_any_element(), t));
        }
        if self
            .connection
            .options(cx)
            .map_or(true, |edited| edited != self.lib.connection)
        {
            page = page.child(
                actions()
                    .justify_start()
                    .py(px(12.))
                    .child(self.button(
                        cx,
                        "connection-apply",
                        ButtonKind::Primary,
                        "Apply",
                        |s, w, c| s.connection_action(Action::Apply, w, c),
                    ))
                    .child(self.button(
                        cx,
                        "connection-reset",
                        ButtonKind::Secondary,
                        "Undo edits",
                        |s, w, c| {
                            s.connection.populate(&s.lib.connection, w, c);
                            s.connection.notice.clear();
                        },
                    )),
            );
        }
        page
    }
}
