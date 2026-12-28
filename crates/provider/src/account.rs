use super::*;
use std::sync::Mutex;
#[cfg(windows)]
static TEMP: Mutex<Vec<(Site, Value)>> = Mutex::new(Vec::new());
static ROTATION: Mutex<()> = Mutex::new(());
#[cfg(windows)]
fn store(site: Site) -> Result<keyring::Entry> {
    Ok(keyring::Entry::new("Folio", site.host())?)
}
#[cfg(windows)]
pub fn session(site: Site) -> Result<Value> {
    if site == Site::Eh {
        return Ok(Value::Null);
    }
    if let Some((_, v)) = TEMP.lock().unwrap().iter().find(|(s, _)| *s == site) {
        return Ok(v.clone());
    }
    match store(site)?.get_secret() {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(keyring::Error::NoEntry) => Ok(Value::Null),
        Err(e) => Err(e.into()),
    }
}
#[cfg(not(windows))]
pub fn session(_: Site) -> Result<Value> {
    Ok(Value::Null)
}
fn save(site: Site, value: &Value) -> Result<()> {
    #[cfg(windows)]
    {
        if let Some((_, v)) = TEMP.lock().unwrap().iter_mut().find(|(s, _)| *s == site) {
            *v = value.clone();
            return Ok(());
        }
        store(site)?.set_secret(&serde_json::to_vec(value)?)?;
    }
    #[cfg(not(windows))]
    {
        let _ = (site, value);
        anyhow::bail!("Windows only")
    }
    #[cfg(windows)]
    Ok(())
}
pub fn header(site: Site, value: &Value) -> Option<(&'static str, String)> {
    match site {
        Site::Nh => Some((
            "Authorization",
            format!("User {}", value["access_token"].as_str()?),
        )),
        Site::Ex => Some(("Cookie", value["cookie"].as_str()?.into())),
        Site::Eh => None,
    }
}
pub fn refresh(old: Value) -> Result<()> {
    let _guard = ROTATION.lock().unwrap();
    if old != session(Site::Nh)? {
        return Ok(());
    }
    let v: Value = agent()
        .post("https://nhentai.net/api/v2/auth/refresh")
        .send_json(serde_json::json!({"refresh_token":old["refresh_token"]}))?
        .body_mut()
        .read_json()?;
    ensure!(
        v["access_token"].is_string() && v["refresh_token"].is_string(),
        "Invalid session"
    );
    save(
        Site::Nh,
        &serde_json::json!({"access_token":v["access_token"],"refresh_token":v["refresh_token"]}),
    )
}
pub fn check(site: Site) -> Result<()> {
    ensure!(!session(site)?.is_null(), "Signed out");
    let data = request(
        site,
        if site == Site::Nh {
            "/api/v2/auth/sessions"
        } else {
            "/"
        },
    )?;
    ensure!(
        site == Site::Nh || data.contains("f_search"),
        "No gallery access"
    );
    Ok(())
}
#[cfg(windows)]
pub fn login(site: Site) -> Result<()> {
    sign_in(site, true)
}
#[cfg(windows)]
pub fn once(site: Site) -> Result<()> {
    sign_in(site, false)
}
#[cfg(windows)]
fn sign_in(site: Site, remember: bool) -> Result<()> {
    let exe = std::env::current_exe()?
        .with_file_name("login")
        .join("SignIn.exe");
    let output = std::process::Command::new(exe)
        .arg(if site == Site::Nh {
            "nhentai"
        } else {
            "ExHentai"
        })
        .output()?;
    ensure!(
        output.status.success() && !output.stdout.is_empty(),
        "Login canceled or unavailable"
    );
    let data: Value = serde_json::from_slice(&output.stdout)?;
    let (k, v) = header(site, &data).context("Missing session")?;
    let path = if site == Site::Nh {
        "/api/v2/auth/sessions"
    } else {
        "/"
    };
    let mut r = agent()
        .get(format!("https://{}{path}", site.host()))
        .header(k, v)
        .call()?;
    ensure!(
        r.status().is_success()
            && (site == Site::Nh || r.body_mut().read_to_string()?.contains("f_search")),
        "Access denied"
    );
    let _guard = ROTATION.lock().unwrap();
    if remember {
        store(site)?.set_secret(&serde_json::to_vec(&data)?)?;
        TEMP.lock().unwrap().retain(|(s, _)| *s != site);
    } else {
        remove(site)?;
        TEMP.lock().unwrap().push((site, data));
    }
    Ok(())
}
#[cfg(windows)]
pub fn forget(site: Site) -> Result<()> {
    let _guard = ROTATION.lock().unwrap();
    let previous = session(site).ok();
    remove(site)?;
    if site == Site::Nh
        && let Some(v) = previous
        && let Some((k, t)) = header(site, &v)
    {
        agent()
            .post("https://nhentai.net/api/v2/auth/logout")
            .header(k, t)
            .send_json(serde_json::json!({"refresh_token":v["refresh_token"]}))?;
    }
    Ok(())
}
#[cfg(windows)]
fn remove(site: Site) -> Result<()> {
    TEMP.lock().unwrap().retain(|(s, _)| *s != site);
    match store(site)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}
