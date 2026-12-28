use super::*;
use net::connection as network;
use network::ReadControl;

type Field = Entity<input::TextInput>;
const BUDGETS: [&str; 5] = [
    "Connect · seconds",
    "Receive · seconds",
    "Read retries",
    "Pages · minutes",
    "Images · minutes",
];

pub(super) struct Panel {
    mode: ProxyMode,
    endpoint: Field,
    auth: bool,
    budgets: [Field; 5],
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
            budgets: BUDGETS.map(|label| input::create(cx, label)),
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
        let fields = [
            p.connect_seconds,
            p.receive_seconds,
            u16::from(p.retries),
            p.page_minutes,
            p.image_minutes,
        ];
        for (field, value) in self.budgets.iter().zip(fields) {
            field.update(cx, |input, c| input.set(&value.to_string(), w, c));
        }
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
        let value = |i: usize| {
            self.budgets[i]
                .read(cx)
                .content
                .trim()
                .parse::<u16>()
                .map_err(|_| anyhow::anyhow!("Enter a whole number for {}.", BUDGETS[i]))
        };
        let mut p = ConnectionOptions {
            proxy: self.mode,
            endpoint: if self.mode.manual() {
                self.endpoint.read(cx).content.trim().to_owned()
            } else {
                String::new()
            },
            authenticate: self.auth && self.mode == ProxyMode::Https,
            connect_seconds: value(0)?,
            receive_seconds: value(1)?,
            retries: u8::try_from(value(2)?).map_err(|_| anyhow::anyhow!("Choose 0–2 retries."))?,
            page_minutes: value(3)?,
            image_minutes: value(4)?,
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
                format!(
                    "Remove the saved proxy sign-in for {} from Windows? This cannot be undone.",
                    p.endpoint
                ),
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
                            "Proxy sign-in removed from macOS Keychain."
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

    pub(super) fn connection_settings(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let panel = &self.connection;
        let mut view = column().gap_2().w_full().child(heading("Connection", 18.));
        if panel.busy {
            view = view.child(meta(panel.notice.clone(), t));
            if panel.check.is_some() {
                view = view.child(row().child(self.button(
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
                )));
            }
            return view.into_any_element();
        }
        let mut modes = row().flex_wrap();
        for mode in [
            ProxyMode::Direct,
            ProxyMode::System,
            ProxyMode::Http,
            ProxyMode::Https,
            ProxyMode::Socks4,
            ProxyMode::Socks5,
        ] {
            modes = modes.child(self.button(
                cx,
                format!("proxy-{mode:?}"),
                if mode == panel.mode {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Secondary
                },
                mode.label(),
                move |s, _, _| {
                    s.connection.mode = mode;
                    s.connection.forget = None;
                },
            ));
        }
        view = view.child(meta("These settings apply to provider requests. Sign-in windows use Windows network settings.",t)).child(modes);
        if panel.mode == ProxyMode::Direct {
            let direct = "Direct ignores proxy settings. A host address overrides DNS, not the TLS name. Domain fronting is unavailable.";
            let mut controls = row().flex_wrap().child(title("Address source"));
            for (source, label) in [
                (HostSource::Dns, "System DNS"),
                (HostSource::Manual, "Manual"),
                (HostSource::LocalFile, "Local file"),
            ] {
                controls = controls.child(self.button(
                    cx,
                    format!("host-source-{source:?}"),
                    if source == panel.source {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Secondary
                    },
                    label,
                    move |s, _, c| {
                        s.connection.source = source;
                        if source == HostSource::LocalFile && s.connection.file_hosts.is_empty() {
                            s.choose_hosts(c);
                        }
                    },
                ));
            }
            view = view.child(meta(direct, t)).child(controls);
            if panel.source == HostSource::LocalFile {
                let format = "UTF-8, up to 64 KiB. One public IP and provider name per line, separated by a space. Only listed providers are accepted. Other hosts use DNS.";
                view = view.child(meta(format, t));
                for host in network::PROVIDERS {
                    let addr = panel
                        .file_hosts
                        .get(host)
                        .map_or_else(|| "System DNS".to_owned(), ToString::to_string);
                    view = view.child(
                        row()
                            .flex_wrap()
                            .child(div().w(px(145.)).child(host))
                            .child(addr),
                    );
                }
                view = view.child(row().child(self.button(
                    cx,
                    "replace-hosts-file",
                    ButtonKind::Quiet,
                    if panel.file_hosts.is_empty() {
                        "Choose a file"
                    } else {
                        "Import another file"
                    },
                    |s, _, c| s.choose_hosts(c),
                )));
            }
            if panel.source == HostSource::Manual {
                view = view.child(meta(
                    "Leave a field blank for system DNS. Use a public IP address to override it.",
                    t,
                ));
                for (host, input) in network::PROVIDERS.into_iter().zip(&panel.addresses) {
                    view = view.child(
                        row()
                            .flex_wrap()
                            .child(div().w(px(145.)).child(host))
                            .child(div().min_w(px(180.)).flex_1().child(input.clone())),
                    );
                }
            }
        } else if panel.mode == ProxyMode::System {
            let system = "Windows uses the current user's fixed proxy and host exceptions. Reapply after network changes. PAC scripts and automatic discovery are unavailable.";
            view = view.child(meta(system, t));
        } else {
            let manual = "Enter host:port without credentials. Only manual HTTPS proxies support Basic sign-in. Windows stores it separately for each address.";
            view = view.child(meta(manual, t)).child(panel.endpoint.clone());
            if panel.mode == ProxyMode::Https {
                view = view.child(
                    row()
                        .flex_wrap()
                        .child(self.button(
                            cx,
                            "proxy-auth",
                            if panel.auth {
                                ButtonKind::Selected
                            } else {
                                ButtonKind::Secondary
                            },
                            "Use saved sign-in",
                            |s, _, _| s.connection.auth = !s.connection.auth,
                        ))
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
                        ))
                        .when(panel.forget.is_some(), |r| {
                            r.child(self.button(
                                cx,
                                "proxy-cancel",
                                ButtonKind::Quiet,
                                "Cancel",
                                |s, _, _| {
                                    s.connection.forget = None;
                                    s.connection.notice.clear();
                                },
                            ))
                        }),
                );
            }
        }
        let mut fields = row().flex_wrap();
        for (name, input) in BUDGETS.into_iter().zip(&panel.budgets) {
            fields = fields.child(
                column()
                    .gap_1()
                    .w(px(138.))
                    .child(meta(name, t))
                    .child(input.clone()),
            );
        }
        let budget = "Connect 1–60 s · Receive 1–120 s · 0–2 retries for temporary read failures. Writes are never replayed.";
        let cache = "Cache up to 1,440 minutes. Set pages to 0 to skip page and suggestion caching. Images need at least one minute.";
        let controls = row()
            .flex_wrap()
            .child(self.button(
                cx,
                "connection-apply",
                ButtonKind::Primary,
                "Apply settings",
                |s, w, c| s.connection_action(Action::Apply, w, c),
            ))
            .child(self.button(
                cx,
                "connection-reset",
                ButtonKind::Quiet,
                "Undo edits",
                |s, w, c| {
                    s.connection.populate(&s.lib.connection, w, c);
                    s.connection.notice.clear();
                },
            ))
            .child(self.button(
                cx,
                "connection-test",
                ButtonKind::Secondary,
                "Test active route",
                |s, w, c| s.connection_action(Action::Test, w, c),
            ));
        let eviction = row()
            .flex_wrap()
            .child(self.button(
                cx,
                "cache-expired",
                ButtonKind::Secondary,
                "Clear expired pages",
                |s, _, _| {
                    let n = network::clear_pages(true);
                    s.connection_notice(format!("Expired entries cleared: {n}."), false);
                },
            ))
            .child(self.button(
                cx,
                "cache-pages",
                ButtonKind::Secondary,
                "Clear pages",
                |s, _, _| {
                    let n = network::clear_pages(false);
                    s.connection_notice(
                        format!("Page and suggestion entries cleared: {n}."),
                        false,
                    );
                },
            ))
            .child(self.button(
                cx,
                "cache-images",
                ButtonKind::Secondary,
                "Clear images",
                |s, _, c| {
                    s.clear_images(c);
                    s.connection_notice("Image cache cleared.".into(), false);
                },
            ));
        view = view
            .child(fields)
            .child(meta(budget, t))
            .child(meta(cache, t))
            .child(controls)
            .child(heading("Memory cache", 18.).mt_2())
            .child(meta(
                "Clearing the cache leaves books, downloads and sign-ins intact.",
                t,
            ))
            .child(eviction);
        if !panel.notice.is_empty() {
            view = view.child(
                meta(panel.notice.clone(), t).text_color(rgb(if panel.failed {
                    t.danger
                } else {
                    t.muted
                })),
            );
        }
        view.into_any_element()
    }
}
