use super::*;
use anyhow::{anyhow, bail};
use serde_json::json;
use std::sync::{
    Mutex, MutexGuard,
    atomic::{AtomicBool, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};
use ureq::{Body, http::Request};

#[cfg(test)]
use tests as desktop;

const EXPIRED: &str = "Session expired. Sign in again.";
const INVALID: &str = "Invalid session. Sign in again.";
const NO_ACCESS: &str =
    "You are signed in to the forum, but ExHentai doesn't open for this account.";
const BUSY: &str = "Another account action is in progress.";
const UNCONFIRMED: &str = "Signed out locally. Remote sign-out unconfirmed.";

/// A saved sign-in nobody can read any more counts as signed out, so public
/// pages keep opening.
#[derive(Debug)]
struct Damaged;
impl std::fmt::Display for Damaged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(INVALID)
    }
}
impl std::error::Error for Damaged {}

struct Account {
    temporary: Option<Value>,
    verified: Option<Value>,
    expired: bool,
    closed: bool,
}

impl Account {
    const EMPTY: Self = Self {
        temporary: None,
        verified: None,
        expired: false,
        closed: false,
    };

    fn load(&self, key: Site) -> Result<Value> {
        if let Some(value) = &self.temporary {
            return Ok(value.clone());
        }
        match desktop::read(key)? {
            Some(bytes) => serde_json::from_slice(&bytes).map_err(|_| Damaged.into()),
            None => Ok(Value::Null),
        }
    }

    fn replace(&mut self, key: Site, value: Value, remember: bool) -> Result<()> {
        if remember {
            desktop::write(key, Some(&serde_json::to_vec(&value)?))?;
            self.temporary = None;
            self.verified = Some(value);
        } else {
            desktop::write(key, None)?;
            self.temporary = Some(value);
            self.verified = None;
        }
        self.expired = false;
        self.closed = false;
        Ok(())
    }
}

static FORUM: Mutex<Account> = Mutex::new(Account::EMPTY);
static NH: Mutex<Account> = Mutex::new(Account::EMPTY);
static PROMPT: Mutex<()> = Mutex::new(());
static ROTATION: Mutex<()> = Mutex::new(());

fn account(site: Site) -> Result<(Site, MutexGuard<'static, Account>)> {
    let (key, state) = match site {
        Site::Ex => (Site::Ex, &FORUM),
        Site::Nh => (Site::Nh, &NH),
        Site::Local => bail!("Local books need no account"),
    };
    Ok((
        key,
        state.lock().map_err(|_| anyhow!("Account unavailable"))?,
    ))
}

fn past_deadline(value: &Value) -> bool {
    value.get("expires_at").is_some_and(|expiry| {
        expiry.as_u64().is_none_or(|end| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .is_none_or(|now| now.as_secs() >= end)
        })
    })
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b))
}

fn cookie(raw: &str) -> Option<String> {
    let (mut member, mut pass, mut igneous) = (None, None, None);
    for item in raw.split(';') {
        let (name, value) = item.trim_start_matches(' ').split_once('=')?;
        if !token(value) {
            return None;
        }
        match name {
            "ipb_member_id"
                if member.is_none()
                    && value.bytes().all(|b| b.is_ascii_digit())
                    && value.parse::<u64>().ok()? > 0 =>
            {
                member = Some(value)
            }
            "ipb_pass_hash" if pass.is_none() => pass = Some(value),
            "igneous" if igneous.is_none() => igneous = Some(value),
            _ => return None,
        }
    }
    let mut result = format!("ipb_member_id={}; ipb_pass_hash={}", member?, pass?);
    if let Some(extra) = igneous {
        result.push_str("; igneous=");
        result.push_str(extra);
    }
    Some(result)
}

pub fn header(site: Site, value: &Value) -> Option<(&'static str, String)> {
    if past_deadline(value) {
        return None;
    }
    match site {
        Site::Ex => Some((
            "Cookie",
            super::usage::profile_cookie(site, cookie(value["cookie"].as_str()?)?),
        )),
        Site::Nh => {
            let access = value["access_token"].as_str()?;
            token(access).then(|| ("Authorization", format!("User {access}")))
        }
        Site::Local => None,
    }
}

fn validate(site: Site, value: &Value) -> Result<()> {
    ensure!(!past_deadline(value), EXPIRED);
    ensure!(header(site, value).is_some(), INVALID);
    if site == Site::Nh {
        ensure!(value["refresh_token"].as_str().is_some_and(token), INVALID);
    }
    Ok(())
}

fn stored(site: Site) -> Result<Value> {
    if site == Site::Local {
        return Ok(Value::Null);
    }
    let (key, state) = account(site)?;
    let value = match state.load(key) {
        Err(e) if e.is::<Damaged>() => Value::Null,
        found => found?,
    };
    if !value.is_null() {
        ensure!(!state.expired, EXPIRED);
        validate(site, &value)?;
    }
    Ok(value)
}

pub fn session(site: Site) -> Result<Value> {
    static RESTORE: [Mutex<()>; 2] = [Mutex::new(()), Mutex::new(())];
    let _restore = RESTORE[usize::from(site == Site::Nh)]
        .lock()
        .map_err(|_| anyhow!(BUSY))?;
    let value = stored(site)?;
    if value.is_null() {
        return Ok(value);
    }
    {
        let (_, state) = account(site)?;
        if state.temporary.as_ref() == Some(&value) || state.verified.as_ref() == Some(&value) {
            return Ok(value);
        }
    }
    confirm(site, value)
}

pub(crate) fn confidential(raw: &str) -> Result<ureq::http::HeaderValue> {
    let mut value = ureq::http::HeaderValue::from_str(raw).context(INVALID)?;
    value.set_sensitive(true);
    Ok(value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    SignedOut,
    Temporary,
    Remembered,
    ExpiredTemporary,
    ExpiredRemembered,
    NoAccess,
    Invalid,
    Unavailable,
}
impl SessionState {
    pub fn label(self) -> &'static str {
        #[cfg(target_os = "macos")]
        {
            match self {
                Self::SignedOut => "Signed out",
                Self::Temporary => "Session only · until Koma closes",
                Self::Remembered => "Remembered · on this Mac",
                Self::ExpiredTemporary => "Expired · Session only",
                Self::ExpiredRemembered => "Expired · on this Mac",
                Self::NoAccess => "Signed in · ExHentai doesn't open for this account",
                Self::Invalid => "Invalid session · sign in again",
                Self::Unavailable => "Cannot read the saved sign-ins",
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            match self {
                Self::SignedOut => "Signed out",
                Self::Temporary => "Session only · until Koma closes",
                Self::Remembered => "Remembered · Windows Credential Manager",
                Self::ExpiredTemporary => "Expired · Session only",
                Self::ExpiredRemembered => "Expired · Windows Credential Manager",
                Self::NoAccess => "Signed in · ExHentai doesn't open for this account",
                Self::Invalid => "Invalid session · sign in again",
                Self::Unavailable => "Cannot read Windows credentials",
            }
        }
    }
    pub fn valid(self) -> bool {
        matches!(self, Self::Temporary | Self::Remembered)
    }
    pub fn signed_in(self) -> bool {
        self.valid() || self == Self::NoAccess
    }
}
pub fn status(site: Site) -> SessionState {
    let Ok((key, state)) = account(site) else {
        return SessionState::Unavailable;
    };
    let value = match state.load(key) {
        Ok(value) => value,
        Err(e) if e.is::<Damaged>() => return SessionState::Invalid,
        Err(_) => return SessionState::Unavailable,
    };
    if value.is_null() {
        return SessionState::SignedOut;
    }
    let temporary = state.temporary.is_some();
    if state.expired || past_deadline(&value) {
        if temporary {
            SessionState::ExpiredTemporary
        } else {
            SessionState::ExpiredRemembered
        }
    } else if validate(site, &value).is_err() {
        SessionState::Invalid
    } else if state.closed {
        SessionState::NoAccess
    } else if temporary {
        SessionState::Temporary
    } else {
        SessionState::Remembered
    }
}

#[cfg(not(test))]
fn send(req: Request<Vec<u8>>) -> Result<ureq::http::Response<Body>, ureq::Error> {
    if req.body().is_empty() {
        agent().run(req.map(|_| ()))
    } else {
        agent().run(req)
    }
}

#[cfg(test)]
use tests::send;

fn call(mut req: Request<Vec<u8>>) -> Result<Option<Body>> {
    for name in ["authorization", "cookie", "x-refresh-token"] {
        if let Some(value) = req.headers_mut().get_mut(name) {
            value.set_sensitive(true);
        }
    }
    let exhentai = req.uri().host() == Some(Site::Ex.host());
    let response = match send(req) {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(401)) => return Ok(None),
        Err(ureq::Error::StatusCode(403)) => bail!("Access denied by the provider"),
        Err(ureq::Error::Timeout(_)) => bail!("Account request timed out. Try again."),
        Err(_) => bail!("Cannot reach the provider. Try again."),
    };
    if response.status().is_redirection()
        && (exhentai
            || response
                .headers()
                .get("location")
                .and_then(|s| s.to_str().ok())
                .is_some_and(|s| {
                    matches!(
                        s.split('?').next(),
                        Some("https://e-hentai.org/bounce_login.php" | "/bounce_login.php")
                    )
                }))
    {
        return Ok(None);
    }
    ensure!(
        response.status() == 200,
        "Access not confirmed by the provider"
    );
    Ok(Some(response.into_body()))
}

fn ask(site: Site, value: &Value, url: &str) -> Result<Option<Body>> {
    validate(site, value)?;
    let (name, secret) = header(site, value).context(INVALID)?;
    let mut request = Request::get(url).header(name, secret);
    if site == Site::Nh {
        request = request.header(
            "x-refresh-token",
            value["refresh_token"].as_str().context(INVALID)?,
        );
    }
    call(request.body(Vec::new())?)
}

fn page(mut body: Body) -> Result<String> {
    body.with_config()
        .limit(6_000_000)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|_| anyhow!("Could not verify gallery access"))
}

fn nhentai_signed_in(value: &Value) -> Result<bool> {
    let url = "https://nhentai.net/api/v2/auth/sessions";
    let Some(mut body) = ask(Site::Nh, value, url)? else {
        return Ok(false);
    };
    let sessions: Vec<Value> = body
        .with_config()
        .limit(1_000_000)
        .read_json()
        .map_err(|_| anyhow!("Could not verify nhentai access"))?;
    Ok(sessions.iter().any(|item| item["current"] == true))
}

pub(crate) fn closed(html: &str) -> bool {
    html.trim().is_empty() || html.starts_with("GIF8")
}

fn exhentai_opens(value: &Value) -> Result<bool> {
    let Some(body) = ask(Site::Ex, value, "https://exhentai.org/")? else {
        return Ok(false);
    };
    let html = page(body)?;
    if closed(&html) {
        return Ok(false);
    }
    ensure!(
        html.contains("f_search") || html.contains("class=\"glink\""),
        "Could not verify ExHentai access. Try again."
    );
    Ok(true)
}

fn forum_signed_in(value: &Value) -> Result<bool> {
    let Some(body) = ask(Site::Ex, value, "https://e-hentai.org/home.php")? else {
        return Ok(false);
    };
    let html = page(body)?;
    ensure!(
        html.contains("Image Limits") || html.contains("<title>My Home"),
        "E-Hentai sign-in not confirmed"
    );
    Ok(true)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Open,
    Closed,
    SignedOut,
}

fn access(site: Site, value: &Value) -> Result<Access> {
    if site == Site::Nh {
        return Ok(if nhentai_signed_in(value)? {
            Access::Open
        } else {
            Access::SignedOut
        });
    }
    Ok(if exhentai_opens(value)? {
        Access::Open
    } else if forum_signed_in(value)? {
        Access::Closed
    } else {
        Access::SignedOut
    })
}

pub(crate) fn lose_access(value: &Value) -> Result<()> {
    let (key, mut state) = account(Site::Ex)?;
    if state.load(key)? == *value {
        state.closed = true;
    }
    Ok(())
}

fn expired<T>(site: Site, old: &Value) -> Result<T> {
    let (key, mut state) = account(site)?;
    if state.load(key)? == *old {
        state.expired = true;
    }
    bail!(EXPIRED)
}

fn post(url: &str, value: &Value, authorize: bool) -> Result<Option<Body>> {
    let mut request = Request::post(url).header("Content-Type", "application/json");
    if authorize {
        let (key, text) = header(Site::Nh, value).context(INVALID)?;
        request = request.header(key, text);
    }
    let body = serde_json::to_vec(&json!({"refresh_token":value["refresh_token"]}))?;
    call(request.body(body)?)
}

pub fn refresh(old: Value) -> Result<()> {
    let _rotation = ROTATION.lock().map_err(|_| anyhow!(BUSY))?;
    let current = stored(Site::Nh)?;
    ensure!(!current.is_null(), "Signed out");
    if current != old {
        return Ok(());
    }
    let Some(mut body) = post("https://nhentai.net/api/v2/auth/refresh", &current, false)? else {
        return expired(Site::Nh, &current);
    };
    let data: Value = body
        .with_config()
        .limit(64_000)
        .read_json()
        .map_err(|_| anyhow!(INVALID))?;
    let next = json!({"access_token":data["access_token"],"refresh_token":data["refresh_token"]});
    validate(Site::Nh, &next)?;
    ensure!(next["refresh_token"] != current["refresh_token"], INVALID);
    let (key, mut state) = account(Site::Nh)?;
    let latest = state.load(key)?;
    ensure!(!latest.is_null(), "Signed out");
    if latest != current {
        return Ok(());
    }
    if state.temporary.is_some() {
        state.temporary = Some(next);
    } else {
        state.replace(key, next, true)?;
    }
    Ok(())
}

pub fn check(site: Site) -> Result<()> {
    confirm(site, stored(site)?)?;
    ensure!(status(site) != SessionState::NoAccess, NO_ACCESS);
    Ok(())
}

fn confirm(site: Site, mut value: Value) -> Result<Value> {
    ensure!(!value.is_null(), "Signed out");
    let mut found = access(site, &value)?;
    if site == Site::Nh && found == Access::SignedOut {
        refresh(value)?;
        value = stored(site)?;
        ensure!(!value.is_null(), "Signed out");
        found = access(site, &value)?;
    }
    if found == Access::SignedOut {
        return expired(site, &value);
    }
    let (key, mut state) = account(site)?;
    ensure!(
        state.load(key)? == value && !state.expired,
        "Account changed. Try again."
    );
    state.closed = found == Access::Closed;
    if state.temporary.is_none() {
        state.verified = Some(value.clone());
    }
    Ok(value)
}

pub fn sign_in(site: Site, remember: bool, dark: bool, cancel: &AtomicBool) -> Result<()> {
    let _prompt = PROMPT.try_lock().map_err(|_| anyhow!(BUSY))?;
    ensure!(site != Site::Local, "Local books need no account");
    ensure!(!cancel.load(Ordering::Acquire), "Sign-in canceled");
    let (code, bytes) = desktop::prompt(site, remember, dark, cancel)?;
    ensure!(!cancel.load(Ordering::Acquire), "Sign-in canceled");
    match code {
        0 if !bytes.is_empty() => (),
        0 | 1 => bail!("Sign-in canceled"),
        #[cfg(target_os = "macos")]
        2 => bail!("Private WebKit sign-in is unavailable. Reopen Koma and try again."),
        #[cfg(not(target_os = "macos"))]
        2 => bail!("Install or update Microsoft Edge WebView2 Runtime, then try again."),
        3 => bail!("Sign-in timed out. Try again."),
        _ => bail!("Sign-in failed. Reopen the private window and try again."),
    }
    let mut data: Value = serde_json::from_slice(&bytes).map_err(|_| anyhow!(INVALID))?;
    data.as_object_mut().context(INVALID)?.retain(|name, _| {
        if site == Site::Nh {
            matches!(name.as_str(), "access_token" | "refresh_token")
        } else {
            matches!(name.as_str(), "cookie" | "expires_at")
        }
    });
    let found = access(site, &data)?;
    ensure!(
        found != Access::SignedOut,
        "Sign-in denied or expired. Try again."
    );
    let (key, mut state) = account(site)?;
    ensure!(!cancel.load(Ordering::Acquire), "Sign-in canceled");
    state.replace(key, data, remember)?;
    state.closed = found == Access::Closed;
    Ok(())
}

pub fn remember(site: Site, remember: bool) -> Result<()> {
    let _prompt = PROMPT.try_lock().map_err(|_| anyhow!(BUSY))?;
    let (key, mut state) = account(site)?;
    let value = state.load(key)?;
    ensure!(!value.is_null(), "Signed out");
    let (expired, closed) = (state.expired, state.closed);
    state.replace(key, value, remember)?;
    state.expired = expired;
    state.closed = closed;
    Ok(())
}

pub fn forget(site: Site) -> Result<()> {
    let _prompt = PROMPT.try_lock().map_err(|_| anyhow!(BUSY))?;
    let (key, mut state) = account(site)?;
    let previous = state.load(key);
    desktop::write(key, None)?;
    *state = Account::EMPTY;
    drop(state);
    if site == Site::Nh {
        let value = previous.map_err(|_| anyhow!(UNCONFIRMED))?;
        if !value.is_null() {
            validate(site, &value).map_err(|_| anyhow!(UNCONFIRMED))?;
            let confirmed = post("https://nhentai.net/api/v2/auth/logout", &value, true)
                .ok()
                .flatten()
                .and_then(|mut body| body.with_config().limit(64_000).read_json::<Value>().ok())
                .is_some_and(|v| v["success"] == true);
            ensure!(confirmed, UNCONFIRMED);
        }
    }
    Ok(())
}

#[cfg(all(not(test), not(any(windows, target_os = "macos"))))]
mod desktop {
    use super::*;
    pub(super) fn read(_: Site) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    pub(super) fn write(_: Site, _: Option<&[u8]>) -> Result<()> {
        bail!("Accounts require Windows or macOS")
    }
    pub(super) fn prompt(_: Site, _: bool, _: bool, _: &AtomicBool) -> Result<(i32, Vec<u8>)> {
        bail!("Sign-in requires Windows or macOS")
    }
}

#[cfg(all(not(test), any(windows, target_os = "macos")))]
mod desktop {
    use super::*;
    use std::io::Read;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    #[cfg(windows)]
    const VAULT: &str = "Cannot access Windows Credential Manager";
    #[cfg(windows)]
    const HELPER: &str = "Cannot open the sign-in window. Repair Koma and check WebView2 Runtime.";
    #[cfg(target_os = "macos")]
    const HELPER: &str = "Cannot open the sign-in window. Reinstall Koma and try again.";

    fn helper_path() -> Result<PathBuf> {
        let exe = std::env::current_exe().map_err(|_| anyhow!(HELPER))?;
        #[cfg(windows)]
        {
            Ok(exe.with_file_name("login").join("SignIn.exe"))
        }
        #[cfg(target_os = "macos")]
        {
            let bundled = exe.with_file_name("KomaSignIn");
            if bundled.is_file() {
                return Ok(bundled);
            }
            Ok(exe.with_file_name("login").join("SignIn"))
        }
    }

    #[cfg(target_os = "macos")]
    fn name(site: Site) -> String {
        format!("site {}", site.host())
    }
    #[cfg(target_os = "macos")]
    pub(super) fn read(site: Site) -> Result<Option<Vec<u8>>> {
        use crate::vault::{Fault, SignIns};
        match SignIns::default().get(&name(site)) {
            Ok(found) => Ok(found.map(|secret| secret.as_bytes().to_vec())),
            Err(Fault::Damaged) => Err(Damaged.into()),
            Err(Fault::Unavailable) => bail!("Cannot read the saved sign-ins"),
        }
    }
    #[cfg(target_os = "macos")]
    pub(super) fn write(site: Site, value: Option<&[u8]>) -> Result<()> {
        let secret = value.map(std::str::from_utf8).transpose()?;
        crate::vault::SignIns::default()
            .set(&name(site), secret)
            .map_err(|_| {
                anyhow!(if secret.is_some() {
                    "Could not save the session on this Mac"
                } else {
                    "Could not remove the session from this Mac"
                })
            })
    }

    #[cfg(windows)]
    fn store(site: Site) -> Result<keyring::Entry> {
        keyring::Entry::new("Koma", site.host()).map_err(|_| anyhow!(VAULT))
    }
    #[cfg(windows)]
    pub(super) fn read(site: Site) -> Result<Option<Vec<u8>>> {
        match store(site)?.get_secret() {
            Ok(bytes) => Ok(Some(bytes)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => bail!(VAULT),
        }
    }
    #[cfg(windows)]
    pub(super) fn write(site: Site, value: Option<&[u8]>) -> Result<()> {
        let store = store(site)?;
        if let Some(bytes) = value {
            return store
                .set_secret(bytes)
                .map_err(|_| anyhow!("Could not save the session in Windows Credential Manager"));
        }
        match store.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => bail!("Could not remove the session from Windows Credential Manager"),
        }
    }
    pub(super) fn prompt(
        site: Site,
        remember: bool,
        dark: bool,
        cancel: &AtomicBool,
    ) -> Result<(i32, Vec<u8>)> {
        let exe = helper_path()?;
        let mut child = Command::new(exe)
            .arg(if site == Site::Nh { "nhentai" } else { "forum" })
            .arg(if remember { "remember" } else { "once" })
            .arg(if dark { "dark" } else { "light" })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| anyhow!(HELPER))?;
        let mut output = child.stdout.take().context(HELPER)?.take(8193);
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            output.read_to_end(&mut bytes).map(|_| bytes)
        });
        let started = Instant::now();
        let code = loop {
            match child.try_wait() {
                Ok(Some(exit)) => break exit.code().unwrap_or(4),
                Ok(None) if cancel.load(Ordering::Acquire) => {
                    drop(child.stdin.take());
                    let _ = child.kill();
                    let _ = child.wait();
                    break 1;
                }
                Ok(None) if started.elapsed() < Duration::from_secs(600) => {
                    std::thread::sleep(Duration::from_millis(150))
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break if result.is_err() { 4 } else { 3 };
                }
            }
        };
        let bytes = reader.join().ok().and_then(Result::ok).context(HELPER)?;
        ensure!(bytes.len() <= 8192, INVALID);
        Ok((code, bytes))
    }
}

#[cfg(test)]
mod tests;
