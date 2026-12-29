use super::*;
use anyhow::{anyhow, bail};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    hash::{BuildHasher, RandomState},
    io::{BufReader, Read, Write},
    sync::{Arc, LazyLock, Mutex},
    time::Instant,
};
use ureq::http::{Request, Response};

#[cfg(not(test))]
use account::{refresh, session};
#[cfg(test)]
use network_contract::{refresh, send, session};

struct Entry<K, V> {
    key: K,
    expires: Instant,
    data: Arc<Mutex<Option<V>>>,
}

pub(super) struct Cache<K, V>(Mutex<VecDeque<Entry<K, V>>>);

impl<K: Eq, V: Clone> Cache<K, V> {
    pub const fn new() -> Self {
        Self(Mutex::new(VecDeque::new()))
    }

    pub fn clear(&self, expired_only: bool) -> usize {
        let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let before = entries.len();
        let now = Instant::now();
        entries.retain(|e| expired_only && e.expires > now);
        before - entries.len()
    }

    pub fn remove(&self, key: &K) {
        self.remove_if(|k| k == key);
    }

    pub fn remove_if(&self, predicate: impl Fn(&K) -> bool) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|e| !predicate(&e.key));
    }

    pub fn get(
        &self,
        key: K,
        limit: usize,
        seconds: u64,
        load: impl FnOnce() -> Result<V>,
    ) -> Result<V> {
        connection::check_read()?;
        if seconds == 0 {
            return load();
        }
        let data = {
            let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            cache.retain(|e| e.expires > now);
            if let Some(entry) = cache.iter().find(|e| e.key == key) {
                entry.data.clone()
            } else {
                if cache.len() >= limit {
                    cache.pop_front();
                }
                let data = Arc::new(Mutex::new(None));
                cache.push_back(Entry {
                    key,
                    expires: now + Duration::from_secs(seconds),
                    data: data.clone(),
                });
                data
            }
        };
        let mut cell = data.lock().unwrap_or_else(|e| e.into_inner());
        connection::check_read()?;
        if let Some(v) = cell.as_ref() {
            return Ok(v.clone());
        }
        let v = load()?;
        connection::check_read()?;
        *cell = Some(v.clone());
        Ok(v)
    }
}

pub(super) fn scope(site: Site) -> Result<u64> {
    static STATE: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let token = credentials(site)?;
    Ok(STATE.hash_one(account::header(site, &token)))
}

pub(super) const FORUM_HOST: &str = "e-hentai.org";

pub(super) fn host(site: Site, path: &str) -> &'static str {
    match (site, path.split('?').next().unwrap_or_default()) {
        (Site::Ex, "/api.php") => "api.e-hentai.org",
        (
            Site::Ex,
            "/toplist.php" | "/home.php" | "/exchange.php" | "/hathperks.php" | "/news.php"
            | "/mytags" | "/stats.php",
        ) => FORUM_HOST,
        _ => site.host(),
    }
}

fn open_to_guests(site: Site, path: &str) -> bool {
    let page = path.split('?').next().unwrap_or_default();
    match site {
        Site::Ex => matches!(page, "/api.php" | "/toplist.php" | "/stats.php"),
        _ => !path.starts_with("/api/v2/favorites"),
    }
}

fn credentials(site: Site) -> Result<Value> {
    connection::check_read()?;
    ensure!(site != Site::Local, "Local books have no remote source");
    let token = session(site)?;
    if !token.is_null() {
        ensure!(
            account::header(site, &token).is_some(),
            "Sign in to {}",
            site.name()
        );
    }
    Ok(token)
}

#[cfg(not(test))]
fn send(client: &Agent, req: Request<Vec<u8>>) -> Result<Response<ureq::Body>, ureq::Error> {
    if req.method() == "GET" {
        client.run(req.map(|_| ()))
    } else {
        client.run(req)
    }
}

fn untrusted(e: &ureq::Error) -> bool {
    match e {
        ureq::Error::Tls(_) => true,
        #[cfg(not(target_os = "macos"))]
        ureq::Error::NativeTls(_) => true,
        #[cfg(target_os = "macos")]
        ureq::Error::Rustls(_) => true,
        // A refused certificate reaches ureq as an I/O error of the handshake.
        #[cfg(target_os = "macos")]
        ureq::Error::Io(e) => e.kind() == std::io::ErrorKind::InvalidData,
        _ => false,
    }
}

fn reason(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Timeout(_) => anyhow!("Connection timed out. Retry."),
        ureq::Error::InvalidProxyUrl | ureq::Error::ConnectProxyFailed(_) => {
            anyhow!("Proxy connection failed. Check the address and proxy sign-in.")
        }
        e if untrusted(&e) => {
            anyhow!("TLS verification failed. Check your connection and system clock.")
        }
        _ => anyhow!("Connection failed. Check your connection and retry."),
    }
}

fn repeatable(e: &ureq::Error) -> bool {
    match e {
        ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => true,
        ureq::Error::Io(e) => matches!(
            e.kind(),
            std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::UnexpectedEof
        ),
        _ => false,
    }
}

pub(super) fn probe(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Check canceled.");
    let mut response = exchange(
        &https("https://nhentai.net/api/v2/cdn")?,
        None,
        None,
        Purpose::Check(cancel),
    )?;
    ensure!(
        response.status().is_success(),
        "Public provider endpoint denied access."
    );
    let result: Value = response
        .body_mut()
        .with_config()
        .limit(64_000)
        .read_json()
        .context("Provider response unavailable")?;
    ensure!(!cancel.load(Ordering::Acquire), "Check canceled.");
    ensure!(
        result["image_servers"]
            .as_array()
            .is_some_and(|s| !s.is_empty()),
        "Invalid provider response"
    );
    Ok(())
}

#[derive(Debug)]
pub(super) struct Unavailable;
impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Image unavailable. Retry.")
    }
}
impl std::error::Error for Unavailable {}

enum Purpose<'a> {
    Provider(Site),
    Check(&'a AtomicBool),
    Image,
    Original,
}

fn exchange(
    url: &Url,
    body: Option<&Value>,
    auth: Option<(&str, String)>,
    purpose: Purpose<'_>,
) -> Result<Response<ureq::Body>> {
    type Limits = Mutex<HashMap<String, (Instant, u16)>>;
    static RETRY: LazyLock<Limits> = LazyLock::new(Default::default);
    let host = url.host_str().context("Missing host")?;
    #[cfg(test)]
    let host = &format!("{host}/{:?}", std::thread::current().id());
    if let Some((until, status)) = RETRY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(host)
        .copied()
        && let Some(left) = until.checked_duration_since(Instant::now())
    {
        bail!("HTTP {status}. Retry in {} seconds.", left.as_secs() + 1);
    }
    let image = matches!(purpose, Purpose::Image);
    let mut req = Request::builder().uri(url.as_str());
    if let Some((k, v)) = &auth {
        req = req.header(*k, account::confidential(v)?);
    }
    let req = if let Some(json) = body {
        req.method("POST")
            .header("content-type", "application/json")
            .body(serde_json::to_vec(json)?)
    } else {
        req.body(vec![])
    }
    .context("Invalid provider request")?;
    let (client, limit, generation) = connection::snapshot()?;
    let safe_read = body.is_none()
        && !matches!(purpose, Purpose::Image | Purpose::Original)
        && !url.as_str().contains("inline_set=")
        && !url.path().ends_with("/random");
    let mut attempts = 0;
    let started = Instant::now();
    let budget = client
        .config()
        .timeouts()
        .global
        .context("Request deadline missing")?;
    let budget = crate::archive::transfer_deadline(budget)?;
    let res = loop {
        connection::check_read()?;
        if let Purpose::Check(cancel) = purpose {
            ensure!(!cancel.load(Ordering::Acquire), "Check canceled.");
        }
        let remaining = budget
            .checked_sub(started.elapsed())
            .context("Connection timed out. Retry.")?;
        let retry = safe_read && attempts < limit;
        let outbound = client
            .configure_request(req.clone())
            .timeout_global(Some(remaining))
            .http_status_as_error(false)
            .build();
        let result = send(&client, outbound);
        connection::check_read()?;
        ensure!(
            connection::snapshot()?.2 == generation,
            "Connection settings changed. Retry."
        );
        match result {
            Ok(response)
                if retry
                    && matches!(response.status().as_u16(), 502..=504)
                    && !response.headers().contains_key("retry-after") => {}
            Ok(response) => break response,
            Err(e) if retry && repeatable(&e) => {}
            Err(e) if image && repeatable(&e) => bail!(Unavailable),
            Err(e) => return Err(reason(e)),
        }
        connection::check_read()?;
        attempts += 1;
        if let Purpose::Provider(site) = purpose {
            ensure!(
                account::header(site, &credentials(site)?) == auth,
                "Sign-in changed. Retry."
            );
        }
    };
    match res.status().as_u16() {
        200..=299 => Ok(res),
        301..=303 | 307 | 308 if matches!(purpose, Purpose::Original) => Ok(res),
        300..=399 => bail!("Sign in or check provider access. Redirect refused."),
        401 => Ok(res),
        403 => bail!("HTTP 403. Access denied. Check your sign-in or provider challenge."),
        429 | 503 if res.headers().contains_key("retry-after") => {
            let secs = res.headers()["retry-after"]
                .to_str()
                .ok()
                .and_then(|s| {
                    s.trim().parse::<u64>().ok().or_else(|| {
                        httpdate::parse_http_date(s).ok().map(|d| {
                            d.duration_since(std::time::SystemTime::now())
                                .map_or(0, |d| d.as_secs() + 1)
                        })
                    })
                })
                .unwrap_or(60);
            if let Some(until) = Instant::now().checked_add(Duration::from_secs(secs)) {
                RETRY
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(host.to_owned(), (until, res.status().as_u16()));
            }
            bail!("HTTP {}. Retry in {secs} seconds.", res.status().as_u16());
        }
        429 => bail!("HTTP 429. Too many requests. Retry later."),
        509 => bail!("Image quota exceeded. Retry later."),
        404 | 410 | 500..=599 if image => bail!(Unavailable),
        404 if matches!(purpose, Purpose::Provider(Site::Ex)) && url.path().starts_with("/g/") => {
            let mut response = res;
            let raw = response
                .body_mut()
                .with_config()
                .limit(100_000)
                .read_to_string()
                .unwrap_or_default();
            Err(crate::gallery::unavailable(&raw))
        }
        n @ (404 | 410) => bail!("HTTP {n}. Gallery unavailable or removed."),
        n => bail!("HTTP {n}. Provider request failed."),
    }
}

/// Only the validated full-image endpoint gets the account cookie. Its file host never does.
pub(super) fn original(url: &Url, session: u64) -> Result<Response<ureq::Body>> {
    let site = Site::Ex;
    ensure!(
        url.host_str() == Some(site.host()) && url.path() == "/fullimg.php",
        "Invalid original link"
    );
    let auth = account::header(site, &credentials(site)?).context("Sign in for originals.")?;
    ensure!(session == scope(site)?, "Sign-in changed. Refresh first.");
    let response = exchange(url, None, Some(auth), Purpose::Original)?;
    ensure!(session == scope(site)?, "Sign-in changed. Refresh first.");
    Ok(response)
}

pub(super) fn request(site: Site, path: &str) -> Result<String> {
    fetch(site, path, None)
}

pub(super) fn fetch(site: Site, path: &str, body: Option<&Value>) -> Result<String> {
    ensure!(
        site != Site::Local
            && path.starts_with('/')
            && !path.starts_with("//")
            && !path.contains(['\\', '\r', '\n', '#']),
        "Invalid provider path"
    );
    let host = host(site, path);
    let url = Url::parse(&format!("https://{host}{path}"))?;
    for retry in [false, true] {
        let token = credentials(site)?;
        let auth = account::header(site, &token);
        if retry || !open_to_guests(site, path) {
            ensure!(auth.is_some(), "Sign in to {}", site.name());
        }
        let mut res = exchange(&url, body, auth, Purpose::Provider(site))?;
        if res.status() == 401 {
            if site == Site::Nh && !retry && !token.is_null() {
                connection::check_read()?;
                refresh(token)?;
                continue;
            }
            bail!("HTTP 401. Sign in to {} again.", site.name());
        }
        let raw = res
            .body_mut()
            .with_config()
            .limit(6_000_000)
            .lossy_utf8(true)
            .read_to_string()
            .context("Cannot read provider response")?;
        connection::check_read()?;
        if host == Site::Ex.host() && account::closed(&raw) {
            account::lose_access(&token)?;
            bail!("ExHentai doesn't open for this account. Check your sign-in.");
        }
        return Ok(raw);
    }
    bail!("Session expired. Sign in again.")
}

pub(super) fn api(site: Site, path: &str, body: Option<&Value>) -> Result<Value> {
    let raw = fetch(site, path, body)?;
    let v: Value =
        serde_json::from_str(&raw).context("Invalid provider response. Check access.")?;
    ensure!(
        v.get("error").is_none(),
        "Provider rejected the request. Check access."
    );
    Ok(v)
}

pub(super) fn https(raw: &str) -> Result<Url> {
    let url = secure_url(raw)?;
    ensure!(url.port().is_none(), "Unexpected provider port");
    Ok(url)
}

pub(super) fn secure_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw).context("Invalid link")?;
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && !raw.contains('\\'),
        "Untrusted link"
    );
    Ok(url)
}

pub(super) trait Store: Read + Write + Seek {
    fn clear(&mut self) -> std::io::Result<()>;
}

impl Store for File {
    fn clear(&mut self) -> std::io::Result<()> {
        self.set_len(0)?;
        self.rewind()
    }
}

impl Store for Cursor<Vec<u8>> {
    fn clear(&mut self) -> std::io::Result<()> {
        self.get_mut().clear();
        self.rewind()
    }
}

pub(super) fn in_memory(load: impl FnOnce(&mut dyn Store) -> Result<()>) -> Result<Vec<u8>> {
    let mut picture = Cursor::new(Vec::new());
    load(&mut picture)?;
    Ok(picture.into_inner())
}

pub(super) fn receive(body: &mut ureq::Body, out: &mut dyn Store) -> Result<u64> {
    out.clear()?;
    let mut source = body.with_config().limit(MAX_IMAGE_BYTES).reader();
    Ok(std::io::copy(&mut source, out)?)
}

pub(super) fn media(url: &str) -> Result<Vec<u8>> {
    in_memory(|out| media_into(url, out))
}

pub(super) fn media_into(url: &str, out: &mut dyn Store) -> Result<()> {
    let parsed = secure_url(url)?;
    let host = parsed.host_str().context("Missing host")?;
    ensure!(
        parsed.port().is_none() || host.ends_with(".hath.network"),
        "Unexpected image port"
    );
    ensure!(
        [
            "ehgt.org",
            "hath.network",
            "nhentai.net",
            "exhentai.org",
            "e-hentai.org"
        ]
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}"))),
        "Untrusted image host"
    );
    ensure!(
        !parsed.path().ends_with("/509.gif"),
        "Image quota exceeded. Retry later."
    );
    let mut res = exchange(&parsed, None, None, Purpose::Image)?;
    ensure!(res.status().is_success(), "HTTP 401. Sign in again.");
    let size = receive(res.body_mut(), out).context("Cannot read image")?;
    ensure!(size > 0, "Empty image. Retry.");
    out.rewind()?;
    validate_picture(BufReader::new(out)).map_err(|_| anyhow!(Unavailable))?;
    Ok(())
}
