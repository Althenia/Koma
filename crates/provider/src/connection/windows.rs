use super::*;
use windows_sys::Win32::{
    Foundation::{ERROR_CANCELLED, ERROR_SUCCESS, GlobalFree},
    Networking::WinHttp::{
        WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WinHttpGetIEProxyConfigForCurrentUser,
    },
    Security::Credentials::*,
};
use zeroize::Zeroizing;

struct Settings(WINHTTP_CURRENT_USER_IE_PROXY_CONFIG);
impl Drop for Settings {
    fn drop(&mut self) {
        for field in [
            self.0.lpszAutoConfigUrl,
            self.0.lpszProxy,
            self.0.lpszProxyBypass,
        ] {
            if !field.is_null() {
                unsafe {
                    GlobalFree(field.cast());
                }
            }
        }
    }
}

fn wide(ptr: *const u16) -> Result<String> {
    if ptr.is_null() {
        return Ok(String::new());
    }
    let mut len = 0;
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16(std::slice::from_raw_parts(ptr, len))
            .context("Unreadable Windows proxy settings.")
    }
}

pub(super) fn system() -> Result<Option<Proxy>> {
    let mut settings = Settings(Default::default());
    ensure!(
        unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut settings.0) } != 0,
        "Windows could not read proxy settings."
    );
    let cfg = &settings.0;
    let raw = wide(cfg.lpszProxy)?;
    ensure!(
        cfg.lpszAutoConfigUrl.is_null() && (cfg.fAutoDetect == 0 || !raw.is_empty()),
        "Automatic proxy scripts and discovery are not supported. Set a manual proxy."
    );
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let list = raw.to_ascii_lowercase();
    let address = if list.contains('=') {
        list.split(';')
            .find_map(|s| s.trim().strip_prefix("https="))
            .context("No Windows proxy configured for HTTPS. Select a manual proxy or Direct.")?
    } else {
        list.trim()
    };
    let (scheme, raw) = if let Some(server) = address.strip_prefix("https://") {
        (ProxyProtocol::Https, server)
    } else {
        (
            ProxyProtocol::Http,
            address.strip_prefix("http://").unwrap_or(address),
        )
    };
    let (host, port) = proxy_address(raw).context("Windows proxy must specify host and port.")?;
    let mut proxy = Proxy::builder(scheme).host(host).port(port);
    for bypass in wide(cfg.lpszProxyBypass)?.split(';').map(str::trim) {
        if !bypass.is_empty() && !bypass.eq_ignore_ascii_case("<local>") {
            proxy = proxy.no_proxy(bypass);
        }
    }
    proxy
        .build()
        .map(Some)
        .map_err(|_| anyhow!("Invalid Windows proxy settings."))
}

fn store(endpoint: &str) -> Result<keyring::Entry> {
    keyring::Entry::new("Koma.Proxy", &endpoint.to_ascii_lowercase())
        .map_err(|_| anyhow!("Windows Credential Manager unavailable."))
}

pub(super) fn authenticated(endpoint: &str, host: &str, port: u16) -> Result<Proxy> {
    let secret = Zeroizing::new(
        store(endpoint)?
            .get_password()
            .map_err(|_| anyhow!("Sign in to the proxy in Settings."))?,
    );
    let (name, pass) = secret
        .split_once(':')
        .context("Invalid proxy sign-in. Sign in again.")?;
    Proxy::builder(ProxyProtocol::Https)
        .host(host)
        .port(port)
        .username(name)
        .password(pass)
        .build()
        .map_err(|_| anyhow!("Invalid HTTPS proxy settings."))
}

pub(super) fn forget(endpoint: &str) -> Result<()> {
    match store(endpoint)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => bail!("Cannot remove this proxy sign-in from Windows Credential Manager."),
    }
}

pub(super) fn prompt(endpoint: &str) -> Result<()> {
    let target = format!("Koma.Proxy:{endpoint}\0")
        .encode_utf16()
        .collect::<Vec<_>>();
    let message=format!("Sign in to the HTTPS proxy {endpoint}. Koma saves this sign-in in Windows Credential Manager.\0").encode_utf16().collect::<Vec<_>>();
    let ui = CREDUI_INFOW {
        cbSize: std::mem::size_of::<CREDUI_INFOW>() as u32,
        pszMessageText: message.as_ptr(),
        pszCaptionText: windows_sys::core::w!("Koma proxy sign-in"),
        ..Default::default()
    };
    let mut user = Zeroizing::new(vec![0u16; CREDUI_MAX_USERNAME_LENGTH as usize + 1]);
    let mut pass = Zeroizing::new(vec![0u16; 513]);
    let mut save = 0;
    let status = unsafe {
        CredUIPromptForCredentialsW(
            &ui,
            target.as_ptr(),
            std::ptr::null(),
            0,
            user.as_mut_ptr(),
            user.len() as u32,
            pass.as_mut_ptr(),
            pass.len() as u32,
            &mut save,
            CREDUI_FLAGS_GENERIC_CREDENTIALS
                | CREDUI_FLAGS_ALWAYS_SHOW_UI
                | CREDUI_FLAGS_DO_NOT_PERSIST,
        )
    };
    ensure!(status != ERROR_CANCELLED, "Proxy sign-in canceled.");
    ensure!(
        status == ERROR_SUCCESS,
        "Windows could not open proxy sign-in."
    );
    let value = |buf: &[u16]| -> Result<Zeroizing<String>> {
        let n = buf
            .iter()
            .position(|v| *v == 0)
            .context("Proxy sign-in too long.")?;
        let text = Zeroizing::new(String::from_utf16(&buf[..n]).context("Invalid proxy sign-in.")?);
        ensure!(
            !text.is_empty() && !text.chars().any(char::is_control),
            "Enter both proxy username and password."
        );
        Ok(text)
    };
    let name = value(&user)?;
    ensure!(
        !name.contains(':'),
        "A proxy username cannot contain a colon."
    );
    let mut combined = Zeroizing::new(String::with_capacity(user.len() * 4 + pass.len() * 4 + 1));
    combined.push_str(&name);
    combined.push(':');
    let password = value(&pass)?;
    combined.push_str(&password);
    store(endpoint)?
        .set_password(&combined)
        .map_err(|_| anyhow!("Cannot save proxy sign-in in Windows Credential Manager."))
}
