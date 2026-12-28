use super::*;
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    EhArBot,
    ArchiveAtHome,
}
impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Self::EhArBot => "EH-ArBot",
            Self::ArchiveAtHome => "Archive-at-Home",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BotRoute(pub bool);

#[derive(Clone)]
pub struct Bot {
    protocol: Protocol,
    endpoint: Url,
    proxy: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CheckIn {
    Received { reward: u64, balance: u64 },
    Already,
}

enum Operation<'a> {
    Balance,
    CheckIn,
    Resolve(u64, &'a str),
}

impl Bot {
    pub fn new(protocol: Protocol, endpoint: &str, proxy: bool) -> Result<Self> {
        let raw = endpoint.trim().trim_end_matches('/');
        let mut url = https(raw)?;
        let host = url.domain().context("Use a public bot DNS name.")?;
        ensure!(
            raw.len() <= 240
                && raw.is_ascii()
                && raw == url.as_str().trim_end_matches('/')
                && url.query().is_none()
                && url.fragment().is_none()
                && host.contains('.')
                && !host.ends_with('.')
                && ![
                    "localhost",
                    "local",
                    "internal",
                    "e-hentai.org",
                    "exhentai.org",
                    "nhentai.net",
                    "hath.network",
                    "ehtracker.org"
                ]
                .iter()
                .any(|s| host == *s || host.ends_with(&format!(".{s}")))
                && url
                    .path()
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_')),
            "Enter a dedicated HTTPS bot address without credentials, parameters or a port."
        );
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Invalid bot address"))?
            .pop_if_empty()
            .push("");
        Ok(Self {
            protocol,
            endpoint: url,
            proxy,
        })
    }

    pub fn label(&self) -> String {
        format!("{} · {}", self.protocol.name(), self.endpoint)
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn store(&self) -> Result<keyring::Entry> {
        let label = self.label();
        use std::fmt::Write;
        let mut target = String::from("Koma.ArchiveBot:");
        for byte in label.bytes() {
            write!(&mut target, "{byte:02x}")?;
        }
        #[cfg(windows)]
        {
            keyring::Entry::new_with_target(&target, "Koma.ArchiveBot", self.protocol.name())
                .map_err(|_| anyhow::anyhow!("Windows Credential Manager is unavailable."))
        }
        #[cfg(target_os = "macos")]
        {
            keyring::Entry::new("Koma.ArchiveBot", &target)
                .map_err(|_| anyhow::anyhow!("macOS Keychain is unavailable."))
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    pub fn forget(&self) -> Result<()> {
        match self.store()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => {
                #[cfg(windows)]
                bail!("Could not remove this bot key from Windows Credential Manager.");
                #[cfg(target_os = "macos")]
                bail!("Could not remove this bot key from macOS Keychain.");
            }
        }
    }
    #[cfg(target_os = "macos")]
    pub fn prompt(&self) -> Result<()> {
        use std::process::{Command, Stdio};
        use zeroize::Zeroizing;
        let label = self.label();
        let message = format!(
            "{label}\nEnter your authorized API key. macOS Keychain saves it for this endpoint only. Do not enter a gallery password."
        );
        let script = "on run argv\n\
            text returned of (display dialog (item 1 of argv) default answer \"\" with title \"Koma archive bot key\" with hidden answer)\n\
            end run";
        let output = Command::new("/usr/bin/osascript")
            .args(["-e", script, "--", &message])
            .stdin(Stdio::null())
            .output()
            .context("macOS could not open the bot key prompt.")?;
        ensure!(output.status.success(), "Bot key entry canceled.");
        let raw = Zeroizing::new(String::from_utf8(output.stdout).context("Invalid bot key.")?);
        let value = Zeroizing::new(raw.trim_end_matches(['\r', '\n']).to_owned());
        ensure!(
            !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic()),
            "Enter a bot key without spaces."
        );
        self.store()?
            .set_password(&value)
            .map_err(|_| anyhow::anyhow!("macOS could not save the bot key."))
    }
    #[cfg(windows)]
    pub fn prompt(&self) -> Result<()> {
        use windows_sys::Win32::{
            Foundation::{ERROR_CANCELLED, ERROR_SUCCESS},
            Security::Credentials::*,
        };
        use zeroize::Zeroizing;
        let label = self.label();
        let target = format!("Koma.ArchiveBot:{label}\0")
            .encode_utf16()
            .collect::<Vec<_>>();
        let message=format!("{label}\nEnter your authorized API key in Password. Windows Credential Manager saves it for this endpoint only. Do not enter a gallery password.\0").encode_utf16().collect::<Vec<_>>();
        let info = CREDUI_INFOW {
            cbSize: std::mem::size_of::<CREDUI_INFOW>() as u32,
            pszMessageText: message.as_ptr(),
            pszCaptionText: windows_sys::core::w!("Koma archive bot key"),
            ..Default::default()
        };
        let mut user = Zeroizing::new(vec![0u16; CREDUI_MAX_USERNAME_LENGTH as usize + 1]);
        for (dest, src) in user.iter_mut().zip(self.protocol.name().encode_utf16()) {
            *dest = src;
        }
        let mut key = Zeroizing::new(vec![0u16; 513]);
        let mut save = 0;
        let status = unsafe {
            CredUIPromptForCredentialsW(
                &info,
                target.as_ptr(),
                std::ptr::null(),
                0,
                user.as_mut_ptr(),
                user.len() as u32,
                key.as_mut_ptr(),
                key.len() as u32,
                &mut save,
                CREDUI_FLAGS_GENERIC_CREDENTIALS
                    | CREDUI_FLAGS_ALWAYS_SHOW_UI
                    | CREDUI_FLAGS_DO_NOT_PERSIST
                    | CREDUI_FLAGS_KEEP_USERNAME,
            )
        };
        ensure!(status != ERROR_CANCELLED, "Bot key entry canceled.");
        ensure!(
            status == ERROR_SUCCESS,
            "Windows could not open the bot key prompt."
        );
        let n = key.iter().position(|v| *v == 0).context("Key too long.")?;
        let value = Zeroizing::new(String::from_utf16(&key[..n]).context("Invalid bot key.")?);
        ensure!(
            !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic()),
            "Enter a bot key without spaces."
        );
        self.store()?
            .set_password(&value)
            .map_err(|_| anyhow::anyhow!("Windows could not save the bot key."))
    }
    #[cfg(all(any(windows, target_os = "macos"), not(test)))]
    fn key(&self) -> Result<zeroize::Zeroizing<String>> {
        self.store()?
            .get_password()
            .map(zeroize::Zeroizing::new)
            .map_err(|_| {
                #[cfg(windows)]
                {
                    anyhow::anyhow!("Save the bot key in Windows Credential Manager first.")
                }
                #[cfg(target_os = "macos")]
                {
                    anyhow::anyhow!("Save the bot key in macOS Keychain first.")
                }
            })
    }
    #[cfg(all(not(any(windows, target_os = "macos")), not(test)))]
    fn key(&self) -> Result<String> {
        bail!("Bot credentials require Windows Credential Manager or macOS Keychain.")
    }
    #[cfg(test)]
    fn key(&self) -> Result<String> {
        Ok("synthetic".into())
    }

    fn request(&self, key: &str, op: Operation<'_>) -> Result<Option<Value>> {
        use Operation::*;
        let home = self.protocol == Protocol::ArchiveAtHome;
        let path = match (home, &op) {
            (false, Balance) => "balance",
            (false, CheckIn) => "checkin",
            (false, Resolve(..)) => "resolve",
            (true, Balance) => "api/v1/me/balance",
            (true, CheckIn) => "api/v1/me/checkin",
            (true, Resolve(..)) => "api/v1/parse",
        };
        let url = self.endpoint.join(path)?;
        let mut req = Request::builder()
            .uri(url.as_str())
            .extension(BotRoute(self.proxy))
            .header("Content-Type", "application/json");
        if !(home && matches!(op, Balance)) {
            req = req.method("POST");
        }
        let data = if home {
            let mut header = ureq::http::HeaderValue::from_str(&format!("Bearer {key}"))
                .context("Invalid bot key")?;
            header.set_sensitive(true);
            req = req
                .header("Authorization", header)
                .header("X-Client", "app/koma");
            if let Resolve(gid, token) = op {
                serde_json::to_vec(
                    &json!({"gallery_id":gid.to_string(),"gallery_key":token,"force":false}),
                )?
            } else {
                vec![]
            }
        } else {
            let mut payload = json!({"apikey":key});
            if let Resolve(gid, token) = op {
                payload["gid"] = gid.into();
                payload["token"] = token.into();
                payload["force_resolve"] = false.into();
            }
            serde_json::to_vec(&payload)?
        };
        let mut response = send(req.body(data)?).map_err(|_| {
            anyhow::anyhow!("Bot service unreachable. Check its status before trying again.")
        })?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(64 * 1024)
            .read_to_vec()
            .context("Unreadable bot response.")?;
        let answer: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        match answer["code"].as_i64() {
            Some(0) if status == 200 && answer["data"].is_object() => {
                Ok(Some(answer["data"].clone()))
            }
            Some(1) => bail!("Invalid bot input."),
            Some(2) => bail!("Bot credential rejected."),
            Some(3) => bail!("Bot account banned."),
            Some(4) => bail!("Bot could not find the gallery."),
            Some(5) => bail!("Insufficient bot funds."),
            Some(6) => bail!("Bot could not resolve the archive."),
            Some(7) if matches!(op, CheckIn) && status == 200 => Ok(None),
            _ if matches!(status, 401 | 403) => bail!("Bot credential rejected or access denied."),
            _ => bail!(
                "Bot service failed or returned an unknown response. Verify status before retrying."
            ),
        }
    }
    fn amount(&self, data: &Value) -> Result<u64> {
        data[if self.protocol == Protocol::EhArBot {
            "current_GP"
        } else {
            "balance"
        }]
        .as_u64()
        .context("Bot balance unavailable.")
    }
    fn funds(&self, key: &str) -> Result<u64> {
        self.amount(
            &self
                .request(key, Operation::Balance)?
                .context("Missing bot balance.")?,
        )
    }
    pub fn balance(&self) -> Result<u64> {
        self.funds(&self.key()?)
    }
    pub fn reserve_check_in(&self, days: &mut std::collections::HashMap<String, u64>) -> bool {
        let today = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            / 86400;
        let label = self.label();
        if days.get(&label).is_some_and(|date| *date >= today) {
            return false;
        }
        days.insert(label, today);
        true
    }
    pub fn check_in(&self) -> Result<CheckIn> {
        let Some(data) = self.request(&self.key()?, Operation::CheckIn)? else {
            return Ok(CheckIn::Already);
        };
        let reward = data[if self.protocol == Protocol::EhArBot {
            "get_GP"
        } else {
            "reward"
        }]
        .as_u64()
        .context("Check-in result unknown. Verify your balance.")?;
        Ok(CheckIn::Received {
            reward,
            balance: self.amount(&data)?,
        })
    }
    pub fn preview(&self, book: &Gallery) -> Result<Listing> {
        ensure!(
            matches!(book.site, Site::Eh | Site::Ex),
            "Bots only support E-Hentai and ExHentai."
        );
        let key = self.key()?;
        let (scope, cost) = quote(book, &key)?;
        let funds = self.funds(&key)?;
        ensure!(
            funds >= cost,
            "Insufficient bot funds: {funds} GP available, estimated {cost} GP needed."
        );
        let offer = Offer::new(
            format!("Original archive · {}", self.label()),
            format!(
                "Estimated {cost} GP · Not a guaranteed price. Resolution shares this gallery ID and key with the bot."
            ),
            Action::Bot(cost),
        );
        Ok(Listing {
            book: book.clone(),
            endpoint: self.endpoint.clone(),
            scope,
            bot: Some(self.clone()),
            loaded: Instant::now(),
            balance: format!("Bot balance: {funds} GP"),
            offers: vec![offer],
        })
    }
    pub(super) fn current_scope(&self, site: Site) -> Result<u64> {
        Ok(KEYS.hash_one((self.key()?.as_str(), auth(site)?.0)))
    }
    pub(super) fn resolve(&self, list: &Listing, expected: u64, stop: &AtomicBool) -> Result<Url> {
        let key = self.key()?;
        let (scope, cost) = quote(&list.book, &key)?;
        ensure!(
            scope == list.scope,
            "Bot key or gallery account changed. Review again."
        );
        let funds = self.funds(&key)?;
        ensure!(
            expected == cost && funds >= cost && format!("Bot balance: {funds} GP") == list.balance,
            "Bot estimate or balance changed. Review again."
        );
        let (gid, token) = identity(&list.book)?;
        ensure!(
            self.current_scope(list.book.site)? == list.scope,
            "Gallery account changed. Review again."
        );
        check(stop)?;
        let data = self
            .request(&key, Operation::Resolve(gid, &token))?
            .context("Bot resolution unconfirmed.")?;
        file_url(
            list.book.site,
            data["archive_url"]
                .as_str()
                .context("Missing bot download link.")?,
            false,
        )
    }
}

fn quote(book: &Gallery, key: &str) -> Result<(u64, u64)> {
    let (id, token) = identity(book)?;
    let (account, header) = auth(book.site)?;
    let host = if book.site == Site::Eh {
        "api.e-hentai.org"
    } else {
        book.site.host()
    };
    let mut req =
        Request::post(format!("https://{host}/api.php")).header("Content-Type", "application/json");
    if let Some((name, value)) = header {
        req = req.header(name, account::confidential(&value)?);
    }
    let payload = json!({"method":"gdata","gidlist":[[id,token]],"namespace":1});
    let res = send(req.body(serde_json::to_vec(&payload)?)?)?;
    ensure!(
        res.status() == 200,
        "Gallery metadata unavailable. Check access."
    );
    let data: Value =
        serde_json::from_str(&text(res.into_body())?).context("Cannot quote this gallery.")?;
    let g = &data["gmetadata"][0];
    ensure!(
        g["gid"] == id && g["token"] == token && g.get("error").is_none(),
        "Cannot quote this gallery. Check access."
    );
    let number = |v: &Value| {
        v.as_u64()
            .or_else(|| v.as_str()?.parse().ok())
            .filter(|n| *n > 0)
            .context("Missing cost metadata.")
    };
    let bytes = number(&g["filesize"])?;
    let posted = number(&g["posted"])?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    ensure!(now >= posted, "Invalid gallery age.");
    let cost = (bytes / 50_000 + 1) * if now - posted > 31_536_000 { 3 } else { 1 };
    Ok((KEYS.hash_one((key, account)), cost))
}
