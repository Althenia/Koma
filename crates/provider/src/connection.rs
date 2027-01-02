use super::*;
use anyhow::anyhow;
#[cfg(not(target_os = "macos"))]
use anyhow::bail;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::Read,
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, LazyLock, Mutex, RwLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use ureq::{
    Proxy, ProxyProtocol,
    config::{Config, ConfigBuilder},
    http::Uri,
    tls::{RootCerts, TlsConfig, TlsProvider},
    typestate::AgentScope,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::NextTimeout,
    },
};

mod interrupt;
mod lookup;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

pub const PROVIDERS: [&str; 4] = [
    "e-hentai.org",
    "api.e-hentai.org",
    "exhentai.org",
    "nhentai.net",
];

fn routable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 198 && matches!(b, 18 | 19))
                || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 88 && c == 99))
        }
        IpAddr::V6(v) => {
            v.segments()[0] & 0xe000 == 0x2000
                && !matches!(
                    v.segments(),
                    [0x2001, 0xdb8, ..]
                        | [0x2002, ..]
                        | [0x2001, 0..=0x1ff, ..]
                        | [0x3fff, 0..=0xfff, ..]
                )
        }
    }
}

#[cfg(windows)]
fn local_file(path: &Path) -> bool {
    use std::{
        os::windows::fs::MetadataExt,
        path::{Component, Prefix},
    };
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, 58, 92, 0];
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6) {
        return false;
    }
    let mut current = std::path::PathBuf::new();
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return false;
        }
        current.push(component);
        if let Component::Normal(name) = component
            && (name.to_string_lossy().contains(':')
                || !std::fs::symlink_metadata(&current)
                    .is_ok_and(|m| m.file_attributes() & 0x400 == 0))
        {
            return false;
        }
    }
    true
}
#[cfg(not(windows))]
fn local_file(path: &Path) -> bool {
    !path.to_string_lossy().starts_with("//")
}

pub fn read_hosts(path: &Path) -> Result<BTreeMap<String, IpAddr>> {
    const LIMIT: u64 = 65536;
    ensure!(
        path.is_absolute() && local_file(path),
        "Choose a local file on this device."
    );
    let meta = std::fs::symlink_metadata(path).context("Cannot access the host file.")?;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT,
        "Choose a regular text file up to 64 KiB."
    );
    let mut text = String::new();
    std::fs::File::open(path)
        .context("Cannot open the host file.")?
        .take(LIMIT + 1)
        .read_to_string(&mut text)
        .context("Use a UTF-8 host file.")?;
    ensure!(
        text.len() as u64 == meta.len(),
        "The file changed. Choose it again."
    );
    let mut hosts = BTreeMap::new();
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let n = i + 1;
        let mut parts = line.split_ascii_whitespace();
        let ip = parts
            .next()
            .and_then(|s| s.parse::<IpAddr>().ok())
            .filter(|ip| routable(*ip))
            .with_context(|| format!("Line {n} needs a public IP address."))?;
        let host = parts.next().unwrap_or_default().to_ascii_lowercase();
        ensure!(
            PROVIDERS.contains(&host.as_str()) && parts.next().is_none(),
            "Line {n} must contain one address and one listed provider."
        );
        ensure!(
            hosts.insert(host, ip).is_none(),
            "Repeated provider on line {n}."
        );
    }
    ensure!(!hosts.is_empty(), "No provider addresses in this file.");
    Ok(hosts)
}

pub fn validate(p: &ConnectionOptions) -> Result<()> {
    ensure!(
        (1..=60).contains(&p.connect_seconds),
        "Connect time must be 1–60 seconds."
    );
    ensure!(
        (1..=120).contains(&p.receive_seconds),
        "Receive time must be 1–120 seconds."
    );
    ensure!(p.retries <= 2, "Choose 0–2 retries.");
    ensure!(
        p.page_minutes <= 1440 && (1..=1440).contains(&p.image_minutes),
        "Use up to 1,440 minutes. Images need at least one minute."
    );
    if p.proxy.manual() {
        ensure!(
            proxy_address(&p.endpoint).is_some(),
            "Enter a proxy server name and port without a scheme or credentials."
        );
        ensure!(
            !p.authenticate || p.proxy == ProxyMode::Https,
            "Proxy sign-in needs a verified HTTPS proxy."
        );
    }
    ensure!(
        p.host_source != HostSource::LocalFile || !p.hosts.is_empty(),
        "Choose a host file before applying."
    );
    ensure!(
        p.host_source != HostSource::Dns || p.hosts.is_empty(),
        "Clear host overrides to use DNS."
    );
    ensure!(
        p.hosts.is_empty() || p.proxy == ProxyMode::Direct,
        "Manual host addresses require Direct."
    );
    ensure!(
        p.hosts
            .iter()
            .all(|(host, ip)| PROVIDERS.contains(&host.as_str()) && routable(*ip)),
        "Use a public address for a listed provider."
    );
    Ok(())
}

struct Routes {
    hosts: BTreeMap<String, IpAddr>,
    blocked: bool,
    /// Asks a public resolver when the system cannot find a provider; only for a
    /// direct connection, so a proxy keeps doing its own lookups.
    fallback: Option<lookup::Lookup>,
}

impl std::fmt::Debug for Routes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Routes")
            .field("hosts", &self.hosts)
            .field("blocked", &self.blocked)
            .field("fallback", &self.fallback.is_some())
            .finish()
    }
}

impl Routes {
    fn recover(
        &self,
        host: Option<&str>,
        port: u16,
        failed: ureq::Error,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let (Some(lookup), Some(host)) = (self.fallback, host) else {
            return Err(failed);
        };
        if !PROVIDERS.contains(&host) {
            return Err(failed);
        }
        let mut out = self.empty();
        for ip in lookup(host) {
            if out.try_push(SocketAddr::new(ip, port)).is_err() {
                break;
            }
        }
        if out.is_empty() { Err(failed) } else { Ok(out) }
    }
}

impl Resolver for Routes {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        if self.blocked {
            return Err(ureq::Error::InvalidProxyUrl);
        }
        if let Some(ip) = uri.host().and_then(|name| self.hosts.get(name)) {
            let mut out = self.empty();
            out.push(SocketAddr::new(*ip, uri.port_u16().unwrap_or(443)));
            return Ok(out);
        }
        DefaultResolver::default()
            .resolve(uri, config, timeout)
            .or_else(|failed| self.recover(uri.host(), uri.port_u16().unwrap_or(443), failed))
    }
}

#[cfg(debug_assertions)]
static STAND_IN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

#[cfg(debug_assertions)]
pub fn stand_in(address: &str) {
    if STAND_IN.set(address.to_owned()).is_ok() {
        install(Active::new(&ConnectionOptions::default(), None, false));
    }
}

#[cfg(debug_assertions)]
fn to_stand_in<T>(
    mut request: ureq::http::Request<T>,
    address: &str,
) -> Result<ureq::http::Request<T>, ureq::Error> {
    let uri = request.uri();
    let host = uri.host().unwrap_or_default();
    let path = uri.path_and_query().map_or("/", |path| path.as_str());
    *request.uri_mut() = format!("{address}/{host}{path}")
        .parse()
        .map_err(|_| ureq::Error::HostNotFound)?;
    Ok(request)
}

pub(super) fn requests() -> ConfigBuilder<AgentScope> {
    let config = Agent::config_builder().max_redirects(0);
    #[cfg(debug_assertions)]
    if let Some(address) = STAND_IN.get() {
        return config.https_only(false).middleware(
            |request: ureq::http::Request<ureq::SendBody>,
             next: ureq::middleware::MiddlewareNext| {
                next.handle(to_stand_in(request, address)?)
            },
        );
    }
    config.https_only(true)
}

/// The macOS TLS library searches the Keychain while it checks a certificate,
/// so on a Mac Koma brings its own TLS and Mozilla's root certificates.
pub fn tls() -> TlsConfig {
    let (provider, roots) = if cfg!(target_os = "macos") {
        (TlsProvider::Rustls, RootCerts::WebPki)
    } else {
        (TlsProvider::NativeTls, RootCerts::PlatformVerifier)
    };
    TlsConfig::builder()
        .provider(provider)
        .root_certs(roots)
        .build()
}

fn proxy(p: &ConnectionOptions) -> Result<Option<Proxy>> {
    #[cfg(debug_assertions)]
    if STAND_IN.get().is_some() {
        return Ok(None);
    }
    let kind = match p.proxy {
        ProxyMode::Direct => return Ok(None),
        ProxyMode::System => {
            #[cfg(windows)]
            return windows::system();
            #[cfg(target_os = "macos")]
            return macos::system();
            #[cfg(not(any(windows, target_os = "macos")))]
            bail!("System proxy settings are unavailable on this device.");
        }
        ProxyMode::Http => ProxyProtocol::Http,
        ProxyMode::Https => ProxyProtocol::Https,
        ProxyMode::Socks4 => ProxyProtocol::Socks4,
        ProxyMode::Socks5 => ProxyProtocol::Socks5,
    };
    let (host, port) = proxy_address(&p.endpoint).context("Invalid proxy address")?;
    let builder = Proxy::builder(kind).host(host).port(port);
    if p.authenticate {
        #[cfg(windows)]
        return windows::authenticated(&p.endpoint, host, port).map(Some);
        #[cfg(target_os = "macos")]
        return macos::authenticated(&p.endpoint, host, port).map(Some);
        #[cfg(not(any(windows, target_os = "macos")))]
        bail!("Proxy sign-in needs Windows or macOS.");
    }
    Ok(Some(
        builder
            .build()
            .map_err(|_| anyhow!("Invalid proxy address"))?,
    ))
}

struct ReadState {
    canceled: AtomicBool,
    generation: u64,
}

#[derive(Clone)]
pub struct ReadControl(Arc<ReadState>);
impl Default for ReadControl {
    fn default() -> Self {
        let generation = ACTIVE.read().unwrap_or_else(|e| e.into_inner()).generation;
        Self(Arc::new(ReadState {
            canceled: AtomicBool::new(false),
            generation,
        }))
    }
}

thread_local! {
    static CURRENT: RefCell<Option<ReadControl>> = const { RefCell::new(None) };
    static STOPPED: RefCell<Option<Stopped>> = const { RefCell::new(None) };
}
type Stopped = Box<dyn Fn() -> bool>;

struct ReadScope;
impl Drop for ReadScope {
    fn drop(&mut self) {
        CURRENT.take();
    }
}

struct StopScope(Option<Stopped>);
impl Drop for StopScope {
    fn drop(&mut self) {
        STOPPED.set(self.0.take());
    }
}

pub fn until<T>(stopped: impl Fn() -> bool + 'static, work: impl FnOnce() -> T) -> T {
    let _scope = StopScope(STOPPED.replace(Some(Box::new(stopped))));
    work()
}

impl ReadControl {
    pub fn cancel(&self) {
        self.0.canceled.store(true, Ordering::Release);
    }
    pub fn canceled(&self) -> bool {
        self.0.canceled.load(Ordering::Acquire)
    }
    pub fn same_read(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn probe(&self) -> Result<()> {
        self.run(|| check(&self.0.canceled))
    }
    pub fn run<T>(&self, read: impl FnOnce() -> Result<T>) -> Result<T> {
        ensure!(!self.canceled(), "Read canceled.");
        ensure!(
            CURRENT.with_borrow(Option::is_none),
            "Another read is active."
        );
        {
            let state = ACTIVE.read().unwrap_or_else(|e| e.into_inner());
            ensure!(
                !state.blocked && state.generation == self.0.generation,
                "Connection settings changed or blocked. Retry."
            );
            let mut active = state.reads.lock().unwrap_or_else(|e| e.into_inner());
            let current = Arc::downgrade(&self.0);
            active.retain(|control| control.strong_count() > 0 && !control.ptr_eq(&current));
            active.push(current);
        }
        CURRENT.set(Some(self.clone()));
        let _scope = ReadScope;
        check_read()?;
        let result = read();
        check_read()?;
        result
    }
}

pub(super) fn check_read() -> Result<()> {
    ensure!(
        !CURRENT.with_borrow(|read| read.as_ref().is_some_and(ReadControl::canceled))
            && !STOPPED.with_borrow(|stopped| stopped.as_ref().is_some_and(|stopped| stopped())),
        "Read canceled."
    );
    Ok(())
}

struct Active {
    agent: Agent,
    options: ConnectionOptions,
    blocked: bool,
    generation: u64,
    reads: Mutex<Vec<Weak<ReadState>>>,
}

impl Active {
    fn new(p: &ConnectionOptions, proxy: Option<Proxy>, blocked: bool) -> Self {
        let direct = proxy.is_none();
        let connect = Duration::from_secs(p.connect_seconds.into());
        let receive = Duration::from_secs(p.receive_seconds.into());
        let config = requests()
            .max_idle_connections(24)
            .max_idle_connections_per_host(8)
            .proxy(proxy)
            .timeout_global(Some(connect + receive))
            .timeout_connect(Some(connect))
            .timeout_resolve(Some(connect))
            .timeout_recv_response(Some(receive))
            .timeout_per_read(Some(receive))
            .user_agent({
                #[cfg(target_os = "macos")]
                {
                    concat!(
                        "Koma/",
                        env!("CARGO_PKG_VERSION"),
                        " (macOS desktop reader)"
                    )
                }
                #[cfg(not(target_os = "macos"))]
                {
                    concat!(
                        "Koma/",
                        env!("CARGO_PKG_VERSION"),
                        " (Windows desktop reader)"
                    )
                }
            })
            .tls_config(tls())
            .build();
        let agent = Agent::with_parts(
            config,
            interrupt::connector(),
            Routes {
                hosts: p.hosts.clone(),
                blocked,
                fallback: direct.then_some(lookup::public as lookup::Lookup),
            },
        );
        Self {
            agent,
            options: p.clone(),
            blocked,
            generation: 0,
            reads: Mutex::default(),
        }
    }
}

static ACTIVE: LazyLock<RwLock<Active>> =
    LazyLock::new(|| RwLock::new(Active::new(&ConnectionOptions::default(), None, false)));

pub(super) fn agent() -> Agent {
    ACTIVE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .agent
        .clone()
}

pub(super) fn snapshot() -> Result<(Agent, u8, u64)> {
    let state = ACTIVE.read().unwrap_or_else(|e| e.into_inner());
    ensure!(
        !state.blocked,
        "Connection blocked. Review the proxy in Settings."
    );
    ensure!(
        CURRENT.with_borrow(|read| {
            read.as_ref()
                .is_none_or(|read| read.0.generation == state.generation && !read.canceled())
        }),
        "Read canceled."
    );
    Ok((state.agent.clone(), state.options.retries, state.generation))
}

pub(super) fn page_seconds() -> u64 {
    u64::from(
        ACTIVE
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .options
            .page_minutes,
    ) * 60
}

pub fn clear_pages(expired_only: bool) -> usize {
    discovery::clear_suggestions(expired_only)
        + gallery::clear_links(expired_only)
        + nhentai::clear_pages(expired_only)
}

fn install(mut next: Active) {
    let mut current = ACTIVE.write().unwrap_or_else(|e| e.into_inner());
    next.generation = current.generation.wrapping_add(1);
    let old = std::mem::replace(&mut *current, next);
    drop(current);
    for control in old
        .reads
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .filter_map(|r| r.upgrade())
    {
        ReadControl(control).cancel();
    }
    clear_pages(false);
}

pub fn apply(p: &ConnectionOptions) -> Result<()> {
    validate(p)?;
    install(Active::new(p, proxy(p)?, false));
    Ok(())
}

pub fn restore(p: &ConnectionOptions) -> Result<()> {
    apply(p).inspect_err(|_| install(Active::new(&ConnectionOptions::default(), None, true)))
}

pub fn check(cancel: &std::sync::atomic::AtomicBool) -> Result<()> {
    transport::probe(cancel)
}

#[cfg(any(windows, target_os = "macos"))]
pub fn sign_in(p: &ConnectionOptions) -> Result<()> {
    validate(p)?;
    ensure!(
        p.proxy == ProxyMode::Https && p.authenticate,
        "Choose HTTPS for proxy sign-in."
    );
    #[cfg(windows)]
    windows::prompt(&p.endpoint)?;
    #[cfg(target_os = "macos")]
    macos::prompt(&p.endpoint)?;
    apply(p)
}

#[cfg(any(windows, target_os = "macos"))]
pub fn forget(p: &ConnectionOptions) -> Result<()> {
    ensure!(
        p.proxy == ProxyMode::Https && proxy_address(&p.endpoint).is_some(),
        "Select an HTTPS proxy."
    );
    validate(p)?;
    #[cfg(windows)]
    windows::forget(&p.endpoint)?;
    #[cfg(target_os = "macos")]
    macos::forget(&p.endpoint)?;
    apply(&ConnectionOptions {
        authenticate: false,
        ..p.clone()
    })
}
