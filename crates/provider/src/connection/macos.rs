use super::*;
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

fn parse_scutil(output: &str) -> Result<Option<Proxy>> {
    let mut https_enabled = false;
    let mut https_host = String::new();
    let mut https_port = String::new();
    let mut pac = false;
    let mut auto = false;
    let mut in_exceptions = false;
    let mut bypass = Vec::new();
    for raw in output.lines() {
        let line = raw.trim();
        if line == "}" {
            in_exceptions = false;
            continue;
        }
        if in_exceptions {
            if let Some((_, value)) = line.split_once(':') {
                let entry = value.trim();
                if !entry.is_empty() && !entry.eq_ignore_ascii_case("<local>") {
                    bypass.push(entry.to_owned());
                }
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "HTTPSEnable" => https_enabled = value == "1",
            "HTTPSProxy" => https_host = value.to_owned(),
            "HTTPSPort" => https_port = value.to_owned(),
            "ProxyAutoConfigEnable" => pac = value == "1",
            "ProxyAutoDiscoveryEnable" => auto = value == "1",
            "ExceptionsList" if value.contains('{') => in_exceptions = true,
            _ => {}
        }
    }
    ensure!(
        !pac && (!auto || https_enabled),
        "Automatic proxy scripts and discovery are not supported. Set a manual proxy."
    );
    if !https_enabled {
        return Ok(None);
    }
    let combined = format!("{https_host}:{https_port}");
    let (host, port) =
        proxy_address(&combined).context("macOS proxy must specify host and port.")?;
    let mut proxy = Proxy::builder(ProxyProtocol::Http).host(host).port(port);
    for entry in bypass {
        proxy = proxy.no_proxy(&entry);
    }
    proxy
        .build()
        .map(Some)
        .map_err(|_| anyhow!("Invalid macOS proxy settings."))
}

pub(super) fn system() -> Result<Option<Proxy>> {
    let output = Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .context("macOS could not read proxy settings.")?;
    ensure!(
        output.status.success(),
        "macOS could not read proxy settings."
    );
    let text = std::str::from_utf8(&output.stdout).context("Unreadable macOS proxy settings.")?;
    parse_scutil(text)
}

fn store(endpoint: &str) -> Result<keyring::Entry> {
    keyring::Entry::new("Koma.Proxy", &endpoint.to_ascii_lowercase())
        .map_err(|_| anyhow!("macOS Keychain unavailable."))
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
        Err(_) => bail!("Cannot remove this proxy sign-in from macOS Keychain."),
    }
}

fn dialog(message: &str, hidden: bool) -> Result<Zeroizing<String>> {
    let script = if hidden {
        "on run argv\n\
         text returned of (display dialog (item 1 of argv) default answer \"\" with title \"Koma proxy sign-in\" with hidden answer)\n\
         end run"
    } else {
        "on run argv\n\
         text returned of (display dialog (item 1 of argv) default answer \"\" with title \"Koma proxy sign-in\")\n\
         end run"
    };
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", script, "--", message])
        .stdin(Stdio::null())
        .output()
        .context("macOS could not open proxy sign-in.")?;
    ensure!(output.status.success(), "Proxy sign-in canceled.");
    let raw = Zeroizing::new(String::from_utf8(output.stdout).context("Invalid proxy sign-in.")?);
    let trimmed = Zeroizing::new(raw.trim_end_matches(['\r', '\n']).to_owned());
    ensure!(
        !trimmed.is_empty() && !trimmed.chars().any(char::is_control),
        "Enter both proxy username and password."
    );
    Ok(trimmed)
}

pub(super) fn prompt(endpoint: &str) -> Result<()> {
    let name = dialog(
        &format!("Username for HTTPS proxy {endpoint}. Koma saves this sign-in in macOS Keychain."),
        false,
    )?;
    ensure!(
        !name.contains(':'),
        "A proxy username cannot contain a colon."
    );
    let password = dialog(
        &format!("Password for HTTPS proxy {endpoint}. Koma saves this sign-in in macOS Keychain."),
        true,
    )?;
    let mut combined = Zeroizing::new(String::with_capacity(name.len() + password.len() + 1));
    combined.push_str(&name);
    combined.push(':');
    combined.push_str(&password);
    store(endpoint)?
        .set_password(&combined)
        .map_err(|_| anyhow!("Cannot save proxy sign-in in macOS Keychain."))
}

#[cfg(test)]
mod tests {
    use super::parse_scutil;

    #[test]
    fn scutil_parses_direct_https_and_rejects_pac() {
        let direct = "<dictionary> {\n  HTTPEnable : 0\n  HTTPSEnable : 0\n}\n";
        assert!(parse_scutil(direct).unwrap().is_none());

        let manual = "<dictionary> {\n  ExceptionsList : <array> {\n    0 : *.local\n    1 : 169.254/16\n  }\n  HTTPSEnable : 1\n  HTTPSPort : 8443\n  HTTPSProxy : proxy.example.com\n}\n";
        assert!(parse_scutil(manual).unwrap().is_some());

        let pac = "<dictionary> {\n  ProxyAutoConfigEnable : 1\n  HTTPSEnable : 0\n}\n";
        assert!(parse_scutil(pac).is_err());

        let wpad = "<dictionary> {\n  ProxyAutoDiscoveryEnable : 1\n  HTTPSEnable : 0\n}\n";
        assert!(parse_scutil(wpad).is_err());

        let bad =
            "<dictionary> {\n  HTTPSEnable : 1\n  HTTPSProxy : bad host\n  HTTPSPort : 0\n}\n";
        assert!(parse_scutil(bad).is_err());
    }
}
