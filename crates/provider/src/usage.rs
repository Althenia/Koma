use super::{account, connection, css, request, transport};
use anyhow::{Context, Result, bail, ensure};
use koma_domain::Site;
use scraper::{ElementRef, Html};
use serde_json::Value;
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

fn text(el: ElementRef<'_>) -> String {
    el.text()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn member_id(cookie: &str) -> Option<u64> {
    cookie
        .split(';')
        .find_map(|item| item.trim().strip_prefix("ipb_member_id=")?.parse().ok())
        .filter(|v| *v > 0)
}

fn native_form(form: ElementRef<'_>, site: Site, path: &str) -> bool {
    let same = form.attr("action").is_none_or(|v| {
        v.is_empty()
            || v == path
            || v == &path[1..]
            || v == format!("https://{}{path}", transport::host(site, path))
    });
    let unexpected = if path == "/home.php" {
        "[formaction],[formmethod],input[type=hidden],fieldset[disabled]"
    } else {
        "[formaction],[formmethod],input[type=hidden]:not([name=profile_action]):not([name=profile_set]),fieldset[disabled]"
    };
    same && form
        .attr("method")
        .is_some_and(|v| v.eq_ignore_ascii_case("post"))
        && form.select(&css(unexpected)).next().is_none()
}

#[derive(Default)]
struct Permission {
    issued: Option<Instant>,
    claimed: Arc<AtomicBool>,
}
impl Permission {
    fn new(advertised: bool) -> Self {
        Self {
            issued: advertised.then(Instant::now),
            ..Default::default()
        }
    }
}

pub struct Profiles {
    pub site: Site,
    pub names: Vec<(u32, String)>,
    pub active: u32,
    pub layout: Option<String>,
    pub japanese: Option<bool>,
    pub thumbnail: Option<String>,
    pub rows: Option<u16>,
    scope: Option<u64>,
    create: Permission,
}

impl Profiles {
    pub fn parse(site: Site, raw: &str) -> Result<Self> {
        ensure!(
            site == Site::Ex,
            "This provider does not offer display profiles."
        );
        let doc = Html::parse_document(raw);
        let mut selected = None;
        let mut ids = HashSet::new();
        let mut names = Vec::new();
        for el in doc.select(&css("#profile_form select option")) {
            let id = el
                .attr("value")
                .and_then(|s| s.parse::<u32>().ok())
                .context("Invalid profile identifier")?;
            let name = text(el);
            ensure!(
                ids.insert(id) && !name.is_empty(),
                "Invalid provider profiles"
            );
            if el.attr("selected").is_some() {
                ensure!(
                    selected.replace(id).is_none(),
                    "Conflicting provider profiles"
                );
            }
            names.push((id, name));
        }
        let create = Permission::new(
            doc.select(&css("form#profile_form")).any(|form| {
                native_form(form, site, "/uconfig.php")
                    && [
                        "[name=profile_action][value=create]:not([disabled])",
                        "input[name=profile_name]:not([disabled])",
                        "select[name=profile_set]:not([disabled])",
                    ]
                    .into_iter()
                    .all(|sel| form.select(&css(sel)).next().is_some())
            }) && !names
                .iter()
                .any(|(_, name)| name.eq_ignore_ascii_case("Koma")),
        );
        let active =
            selected.context("Active profile unavailable. Check sign-in and site access.")?;
        let checked_label = |selector: &str| {
            doc.select(&css(selector))
                .next()
                .and_then(|e| ElementRef::wrap(e.parent()?))
                .map(text)
        };
        let layout = doc
            .select(&css(".optouter label > input[checked]"))
            .filter_map(|el| ElementRef::wrap(el.parent()?))
            .map(text)
            .find(|s| {
                matches!(
                    s.as_str(),
                    "Minimal" | "Minimal+" | "Compact" | "Extended" | "Thumbnail"
                )
            });
        let japanese = doc
            .select(&css("#tl_1"))
            .next()
            .map(|e| e.attr("checked").is_some());
        let thumbnail = checked_label("#tssel label > input[checked]");
        let rows = checked_label("#trsel label > input[checked]").and_then(|s| s.parse().ok());
        Ok(Self {
            site,
            names,
            active,
            layout,
            japanese,
            thumbnail,
            rows,
            scope: None,
            create,
        })
    }
}

#[derive(Default)]
pub struct ProfileChoices(Vec<(Site, u64, u32)>);
impl ProfileChoices {
    pub fn select(&mut self, profiles: &Profiles, member: u64, id: u32) -> Result<()> {
        ensure!(
            member > 0 && profiles.names.iter().any(|(n, _)| *n == id),
            "Choose an available profile."
        );
        self.0.retain(|(site, _, _)| *site != profiles.site);
        self.0.push((profiles.site, member, id));
        Ok(())
    }
    pub fn cookie(&self, site: Site, mut cookie: String) -> String {
        if let Some(member) = member_id(&cookie)
            && let Some((_, _, id)) = self
                .0
                .iter()
                .find(|(host, uid, _)| *host == site && *uid == member)
        {
            cookie.push_str(&format!("; sp={id}"));
        }
        cookie
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
}
static CHOICES: Mutex<ProfileChoices> = Mutex::new(ProfileChoices(Vec::new()));
pub fn profile_cookie(site: Site, cookie: String) -> String {
    CHOICES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .cookie(site, cookie)
}
pub fn clear_profiles() {
    CHOICES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn amount(s: &str) -> Option<u64> {
    let mut parts = s.trim().split(',');
    let first = parts.next()?;
    if first.is_empty()
        || !first.bytes().all(|b| b.is_ascii_digit())
        || s.contains(',') && first.len() > 3
        || !parts.all(|part| part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    s.trim().replace(',', "").parse().ok()
}

pub struct Quota {
    scope: Option<u64>,
    reset: Permission,
    pub used: u64,
    pub limit: u64,
    pub reset_gp: Option<u64>,
}
impl Quota {
    pub fn parse(raw: &str) -> Result<Self> {
        let doc = Html::parse_document(raw);
        for section in doc.select(&css(".stuffbox > .homebox")) {
            let reset = section
                .select(&css("form input[value='Reset Quota']:not([disabled])"))
                .next()
                .is_some();
            if !reset && !text(section).to_ascii_lowercase().contains("image") {
                continue;
            }
            let forms = section
                .select(&css("form"))
                .filter(|form| {
                    native_form(*form, Site::Ex, "/home.php")
                        && form
                            .select(&css(
                                "input[name=reset_imagelimit][value='Reset Quota']:not([disabled])",
                            ))
                            .count()
                            == 1
                })
                .count();
            let mut prices = 0;
            let mut usage = None;
            let mut reset_gp = None;
            for p in section.select(&css("p")) {
                let values = p.select(&css("strong")).map(text).collect::<Vec<_>>();
                let label = text(p).to_ascii_lowercase();
                if values.len() == 2 && !label.contains("reset") {
                    let used = amount(&values[0]).context("Invalid image usage")?;
                    let limit = amount(&values[1])
                        .filter(|v| *v > 0)
                        .context("Invalid image quota")?;
                    ensure!(
                        usage.replace((used, limit)).is_none(),
                        "Ambiguous image usage"
                    );
                } else if reset && values.len() == 1 && label.contains("gp") {
                    prices += 1;
                    if label.contains("reset")
                        && label
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .windows(2)
                            .any(|pair| {
                                pair[0] == values[0] && pair[1].trim_end_matches(['.', ',']) == "gp"
                            })
                    {
                        reset_gp = amount(&values[0]);
                    }
                }
            }
            if let Some((used, limit)) = usage {
                if prices != 1 {
                    reset_gp = None;
                }
                return Ok(Self {
                    scope: None,
                    reset: Permission::new(forms == 1 && used > 0),
                    used,
                    limit,
                    reset_gp,
                });
            }
        }
        bail!("Image limits unavailable. Check sign-in and quota privileges on E-Hentai.")
    }
    pub fn remaining(&self) -> u64 {
        self.limit.saturating_sub(self.used)
    }
}

fn quantity(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let digits = trimmed
        .strip_suffix(['k', 'K'])
        .unwrap_or(trimmed)
        .trim_end();
    let integer = if let Some((whole, fraction)) = digits.split_once('.') {
        if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        whole
    } else {
        digits
    };
    amount(integer)?;
    Some(trimmed.to_owned())
}

pub struct Balances {
    pub credits: Option<String>,
    pub gp: Option<String>,
}
impl Balances {
    pub fn parse(raw: &str) -> Result<Self> {
        let doc = Html::parse_document(raw);
        let balance = |selector: &str, unit: &str| -> Option<String> {
            let sibling = doc
                .select(&css(selector))
                .next()?
                .parent()?
                .next_siblings()
                .find_map(ElementRef::wrap)?;
            let value = text(sibling);
            let prefix = value.split_once(unit)?.0.trim_end();
            let token = prefix
                .rsplit(|ch: char| {
                    !ch.is_ascii_digit() && !matches!(ch, ',' | '.' | 'k' | 'K' | ' ')
                })
                .next()?;
            quantity(token)
        };
        let credits = balance("#buyform", "Credits");
        let gp = balance("#sellform", "GP");
        ensure!(
            credits.is_some() || gp.is_some(),
            "Balances unavailable. Check exchange access."
        );
        Ok(Self { credits, gp })
    }
}

pub fn hath(raw: &str) -> Result<String> {
    Html::parse_document(raw)
        .select(&css(".stuffbox > div > p"))
        .find_map(|p| {
            let line = text(p);
            quantity(
                line.split_once("You currently have ")?
                    .1
                    .split_once(" Hath")?
                    .0,
            )
        })
        .context("Hath balance unavailable. Check access to Hath Perks.")
}

pub fn nh_profile(raw: &str) -> Result<String> {
    nh_name(&serde_json::from_str(raw).context("Invalid nhentai profile")?)
}

fn nh_name(data: &Value) -> Result<String> {
    ensure!(
        data["id"].as_u64().is_some_and(|v| v > 0),
        "Sign in to nhentai to see this profile."
    );
    let name = data["username"]
        .as_str()
        .filter(|s| safe_name(s))
        .context("Username unavailable")?;
    Ok(match data["theme"].as_str() {
        Some(theme @ ("black" | "white" | "dark" | "light")) => {
            format!("{name} · {theme}")
        }
        _ => name.to_owned(),
    })
}

pub struct Events {
    pub dawn: Option<String>,
    pub encounter: Option<String>,
    member: u64,
}
impl Events {
    pub fn parse(raw: &str) -> Result<Self> {
        let doc = Html::parse_document(raw);
        let mut news = Self {
            dawn: None,
            encounter: None,
            member: 0,
        };
        let Some(pane) = doc.select(&css("#eventpane")).next() else {
            ensure!(
                doc.select(&css("#news,#news_outer,#nb,.stuffbox"))
                    .next()
                    .is_some(),
                "News unavailable. Check your E-Hentai sign-in."
            );
            return Ok(news);
        };
        news.dawn = pane
            .select(&css("div > p:nth-child(2)"))
            .map(text)
            .find(|s| !s.is_empty());
        news.encounter = pane.select(&css("div > a[href]")).find_map(|link| {
            let url = transport::https(link.attr("href")?).ok()?;
            matches!(
                url.host_str(),
                Some("hentaiverse.org" | "www.hentaiverse.org" | "alt.hentaiverse.org")
            )
            .then(|| url.to_string())
        });
        Ok(news)
    }
    pub fn reminders(
        &self,
        day: u64,
        enabled: (bool, bool),
        previous: (u64, u64),
    ) -> (Option<&'static str>, (u64, u64)) {
        let key = |kind: &str, text: &str| {
            let mut hasher = DefaultHasher::new();
            (self.member, day, kind, text).hash(&mut hasher);
            hasher.finish().max(1)
        };
        let mut next = previous;
        if enabled.0 && self.dawn.is_some() {
            next.0 = key("dawn", "");
        }
        if enabled.1
            && let Some(url) = &self.encounter
        {
            next.1 = key("encounter", url);
        }
        let message = match (previous.0 != next.0, previous.1 != next.1) {
            (true, true) => Some("Dawn of a new day · HentaiVerse encounter available"),
            (true, false) => Some("Dawn of a new day"),
            (false, true) => Some("HentaiVerse encounter available"),
            (false, false) => None,
        };
        (message, next)
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub enum Section {
    Profile(Site),
    Identity,
    Quota,
    Exchange,
    Hath,
    Events,
}
pub enum Report {
    Profiles(Profiles),
    Identity {
        name: String,
        avatar: Option<Vec<u8>>,
    },
    Quota(Quota),
    Exchange(Balances),
    Hath(String),
    Events(Events),
}

pub fn load(section: Section, no_images: bool) -> Result<Report> {
    let site = match section {
        Section::Profile(host) => host,
        _ => Site::Ex,
    };
    ensure!(site != Site::Local, "Local books have no provider account.");
    let scope = transport::scope(site)?;
    let session = account::session(site)?;
    ensure!(
        account::header(site, &session).is_some(),
        "Sign in to {} first.",
        site.name()
    );
    let report = match section {
        Section::Profile(Site::Nh) => {
            let raw = request(site, "/api/v2/user")?;
            let info: Value = serde_json::from_str(&raw).context("Invalid nhentai profile")?;
            let name = nh_name(&info)?;
            let url = info["avatar_url"]
                .as_str()
                .and_then(|v| avatar_url(site, v));
            identity_report(site, scope, name, url, no_images)?
        }
        Section::Identity => {
            let (_, cookie) =
                account::header(site, &session).context("Sign in to E-Hentai first.")?;
            let member = member_id(&cookie).context("Sign in to E-Hentai first.")?;
            let cookie = cookie
                .split(';')
                .map(str::trim)
                .filter(|v| v.starts_with("ipb_"))
                .collect::<Vec<_>>()
                .join("; ");
            let mut response = connection::snapshot()?
                .0
                .get(format!(
                    "https://forums.e-hentai.org/index.php?showuser={member}"
                ))
                .header("Cookie", account::confidential(&cookie)?)
                .call()
                .map_err(|_| anyhow::anyhow!("Forum profile unavailable."))?;
            ensure!(
                response.status().is_success(),
                "Forum sign-in not confirmed."
            );
            let raw = response
                .body_mut()
                .with_config()
                .limit(2_000_000)
                .read_to_string()
                .context("Cannot read forum profile.")?;
            let (name, url) = forum_identity(&raw, member)?;
            identity_report(site, scope, name, url, no_images)?
        }
        Section::Profile(_) => {
            let mut profiles = Profiles::parse(site, &request(site, "/uconfig.php")?)?;
            profiles.scope = Some(scope);
            Report::Profiles(profiles)
        }
        Section::Quota => {
            let mut q = Quota::parse(&request(site, "/home.php")?)?;
            q.scope = Some(scope);
            Report::Quota(q)
        }
        Section::Exchange => {
            Report::Exchange(Balances::parse(&request(site, "/exchange.php?t=gp")?)?)
        }
        Section::Hath => Report::Hath(hath(&request(site, "/hathperks.php")?)?),
        Section::Events => {
            let mut news = Events::parse(&request(site, "/news.php")?)?;
            news.member = session["cookie"]
                .as_str()
                .and_then(member_id)
                .context("Sign in to E-Hentai first.")?;
            Report::Events(news)
        }
    };
    ensure!(
        scope == transport::scope(site)?,
        "Account or profile changed. Refresh to see the latest information."
    );
    Ok(report)
}

pub fn select_profile(profiles: &Profiles, id: u32) -> Result<Report> {
    let site = profiles.site;
    let session = account::session(site)?;
    let member = session["cookie"]
        .as_str()
        .and_then(member_id)
        .context("Sign in first.")?;
    ensure!(
        Some(transport::scope(site)?) == profiles.scope,
        "Account changed. Refresh profiles first."
    );
    let previous = {
        let mut choices = CHOICES.lock().unwrap_or_else(|e| e.into_inner());
        let previous = choices
            .0
            .iter()
            .find(|(s, uid, _)| *s == site && *uid == member)
            .copied();
        choices.select(profiles, member, id)?;
        previous
    };
    let result = load(Section::Profile(site), true);
    if matches!(&result, Ok(Report::Profiles(new)) if new.active == id) {
        return result;
    }
    let mut choices = CHOICES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = choices
        .0
        .iter()
        .position(|entry| *entry == (site, member, id))
    {
        choices.0.swap_remove(i);
        choices.0.extend(previous);
    }
    result?;
    bail!("Profile change not confirmed. Refresh the site profiles.")
}

fn safe_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 128
        && !name.chars().any(char::is_control)
        && !name.contains(['@', '=', ':', ';', '/', '\\'])
}

fn avatar_url(site: Site, raw: &str) -> Option<String> {
    let host = match site {
        Site::Nh => "nhentai.net",
        Site::Ex => "forums.e-hentai.org",
        _ => return None,
    };
    let base = url::Url::parse(&format!("https://{host}/")).ok()?;
    let url = transport::https(base.join(raw).ok()?.as_str()).ok()?;
    let name = url.host_str()?;
    let allowed = match site {
        Site::Nh => {
            (name == host || name.ends_with(".nhentai.net"))
                && ["/avatars/", "/media/avatars/"]
                    .iter()
                    .any(|p| url.path().starts_with(p))
        }
        Site::Ex => {
            (name == host || name == "ehgt.org" || name.ends_with(".ehgt.org"))
                && ["/uploads/", "/avatars/", "/forums/"]
                    .iter()
                    .any(|p| url.path().starts_with(p))
        }
        _ => false,
    };
    (allowed
        && url.query().is_none()
        && url.fragment().is_none()
        && !raw.contains(['\\', '%'])
        && !raw.starts_with("//"))
    .then(|| url.to_string())
}

fn forum_identity(raw: &str, member: u64) -> Result<(String, Option<String>)> {
    let doc = Html::parse_document(raw);
    let link = doc
        .select(&css(".home > b > a[href]"))
        .next()
        .context("Forum sign-in not confirmed.")?;
    let base = url::Url::parse("https://forums.e-hentai.org/index.php")?;
    let url = base.join(link.attr("href").unwrap_or_default())?;
    let name = text(link);
    ensure!(
        member > 0
            && url.origin() == base.origin()
            && url.path() == base.path()
            && url.query() == Some(format!("showuser={member}").as_str())
            && safe_name(&name)
            && doc.select(&css("#profilename")).next().is_some(),
        "Forum identity did not match this account."
    );
    let avatar = doc
        .select(&css("#profilename + * + * img[src]"))
        .next()
        .and_then(|img| avatar_url(Site::Ex, img.attr("src")?));
    Ok((name, avatar))
}

fn avatar_png(url: &str) -> Result<Vec<u8>> {
    let data = transport::media(url)?;
    ensure!(data.len() <= 4_000_000, "Avatar too large");
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let mut bytes = std::io::Cursor::new(Vec::new());
    reader
        .decode()?
        .thumbnail(96, 96)
        .write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

fn avatar_bytes(
    url: Option<&str>,
    no_images: bool,
    load: impl FnOnce(&str) -> Result<Vec<u8>>,
) -> Option<Vec<u8>> {
    if no_images {
        return None;
    }
    load(url?).ok()
}

fn identity_report(
    site: Site,
    scope: u64,
    name: String,
    url: Option<String>,
    no_images: bool,
) -> Result<Report> {
    ensure!(
        scope == transport::scope(site)?,
        "Account changed. Refresh the profile."
    );
    let avatar = avatar_bytes(url.as_deref(), no_images, avatar_png);
    Ok(Report::Identity { name, avatar })
}

pub const INTERVALS: [u16; 4] = [5, 15, 30, 60];
pub fn next_notice(now: u64, last: u64, minutes: Option<u16>) -> Option<u64> {
    let seconds = u64::from(minutes.filter(|n| INTERVALS.contains(n))?) * 60;
    Some(if last == 0 {
        0
    } else {
        seconds.saturating_sub(now.saturating_sub(last))
    })
}

#[derive(PartialEq, Eq)]
enum Change {
    Reset {
        used: u64,
        limit: u64,
        price: u64,
    },
    Create {
        active: u32,
        names: Vec<(u32, String)>,
    },
}

pub struct Review {
    site: Site,
    scope: u64,
    issued: Instant,
    claimed: Arc<AtomicBool>,
    change: Change,
}

impl Report {
    pub fn review(&self) -> Option<Review> {
        let (site, scope, permission, change) = match self {
            Self::Quota(q) => (
                Site::Ex,
                q.scope?,
                &q.reset,
                Change::Reset {
                    used: q.used,
                    limit: q.limit,
                    price: q.reset_gp?,
                },
            ),
            Self::Profiles(p) => (
                p.site,
                p.scope?,
                &p.create,
                Change::Create {
                    active: p.active,
                    names: p.names.clone(),
                },
            ),
            _ => return None,
        };
        Some(Review {
            site,
            scope,
            issued: permission.issued?,
            claimed: permission.claimed.clone(),
            change,
        })
    }
}

impl Review {
    pub fn description(&self) -> String {
        match &self.change {
            Change::Reset { price, used, limit } => format!(
                "Reset E-Hentai image use ({used} of {limit}) for {price} GP? This cannot be undone."
            ),
            Change::Create { .. } => format!(
                "Create a Koma display profile on {} for this account?",
                self.site.name()
            ),
        }
    }
    pub fn confirm(self) -> Result<Report> {
        let site = self.site;
        let expected = self.scope;
        let generation = connection::snapshot()?.2;
        self.execute(
            Instant::now(),
            || transport::scope(site),
            |site, path, body| {
                let Some(body) = body else {
                    return request(site, path);
                };
                let session = account::session(site)?;
                let (header, cookie) = account::header(site, &session).context("Sign in first.")?;
                let (client, _, current) = connection::snapshot()?;
                ensure!(generation == current, "Connection changed. Refresh first.");
                ensure!(
                    session == account::session(site)?
                        && expected == transport::scope(site)?
                        && account::header(site, &session).is_some_and(|(_, v)| v == cookie),
                    "Account changed. Refresh first."
                );
                let response = client
                    .post(format!("https://{}{path}", transport::host(site, path)))
                    .header(header, account::confidential(&cookie)?)
                    .header("Content-Type", "application/x-www-form-urlencoded")
                    .send(body.as_bytes())
                    .map_err(|_| {
                        anyhow::anyhow!(
                            "Change not confirmed. Check the provider before trying again."
                        )
                    })?;
                ensure!(
                    response.status().is_success()
                        || matches!(response.status().as_u16(), 302 | 303),
                    "Change not confirmed. Check the provider first."
                );
                Ok(String::new())
            },
        )
    }
    fn execute(
        self,
        now: Instant,
        scope: impl Fn() -> Result<u64>,
        mut exchange: impl FnMut(Site, &str, Option<&str>) -> Result<String>,
    ) -> Result<Report> {
        ensure!(
            !self.claimed.swap(true, Ordering::AcqRel),
            "Already submitted. Refresh first."
        );
        let valid =
            |time: Instant| time.saturating_duration_since(self.issued) < Duration::from_secs(120);
        ensure!(
            valid(now) && self.scope == scope()?,
            "Account changed or approval expired. Refresh first."
        );
        let (path, body) = match self.change {
            Change::Reset { .. } => ("/home.php", "reset_imagelimit=Reset+Quota"),
            Change::Create { .. } => (
                "/uconfig.php",
                "profile_action=create&profile_name=Koma&profile_set=616",
            ),
        };
        let parse = |raw: &str| -> Result<Report> {
            match self.change {
                Change::Reset { .. } => {
                    let mut q = Quota::parse(raw)?;
                    q.scope = Some(self.scope);
                    Ok(Report::Quota(q))
                }
                Change::Create { .. } => {
                    let mut p = Profiles::parse(self.site, raw)?;
                    p.scope = Some(self.scope);
                    Ok(Report::Profiles(p))
                }
            }
        };
        let latest = parse(&exchange(self.site, path, None)?)?;
        ensure!(
            latest.review().is_some_and(|r| r.change == self.change)
                && valid(Instant::now())
                && scope()? == self.scope,
            "Quote, permission or account changed. Refresh and review again."
        );
        exchange(self.site, path, Some(body))?;
        ensure!(
            self.scope == scope()?,
            "Account changed. Check the provider for confirmation."
        );
        let current = exchange(self.site, path, None)
            .and_then(|raw| parse(&raw))
            .context("Change not confirmed. Check the provider before trying again.")?;
        let confirmed = match (&self.change, &current) {
            (Change::Reset { used, limit, .. }, Report::Quota(q)) => {
                q.limit == *limit && q.used == 0 && *used > 0
            }
            (Change::Create { names, .. }, Report::Profiles(p)) => p
                .names
                .iter()
                .any(|(id, n)| n == "Koma" && !names.iter().any(|(old, _)| old == id)),
            _ => false,
        };
        ensure!(
            confirmed && self.scope == scope()?,
            "Change not confirmed. Check the provider before trying again."
        );
        Ok(current)
    }
}

pub struct FavoriteNames {
    pub names: Vec<String>,
    fields: Vec<(String, String)>,
    scope: u64,
}

impl FavoriteNames {
    pub fn parse(raw: &str) -> Result<Self> {
        let doc = Html::parse_document(raw);
        let form = doc
            .select(&css("form"))
            .find(|form| form.select(&css("[name=favorite_0]")).next().is_some())
            .context("Favorite list names unavailable. Check sign-in and site access.")?;
        let mut fields = Vec::new();
        for el in form.select(&css("input[name], select[name], textarea[name]")) {
            if el.attr("disabled").is_some() {
                continue;
            }
            let name = el.attr("name").unwrap_or_default().to_owned();
            let value: String = match el.value().name() {
                "textarea" => el.text().collect(),
                "select" => {
                    let options: Vec<_> = el.select(&css("option")).collect();
                    let Some(chosen) = options
                        .iter()
                        .find(|o| o.attr("selected").is_some())
                        .or(options.first())
                    else {
                        continue;
                    };
                    chosen
                        .attr("value")
                        .map_or_else(|| text(*chosen), str::to_owned)
                }
                _ => match el.attr("type").unwrap_or("text") {
                    "button" | "reset" | "file" | "image" => continue,
                    "checkbox" | "radio" if el.attr("checked").is_none() => continue,
                    "checkbox" | "radio" => el.attr("value").unwrap_or("on").to_owned(),
                    _ => el.attr("value").unwrap_or_default().to_owned(),
                },
            };
            fields.push((name, value));
        }
        let names: Vec<String> = (0..10)
            .filter_map(|at| {
                let key = format!("favorite_{at}");
                fields
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| value.clone())
            })
            .collect();
        ensure!(names.len() == 10, "Favorite list names unavailable.");
        Ok(Self {
            names,
            fields,
            scope: 0,
        })
    }

    pub fn body(&self, names: &[String]) -> Result<String> {
        ensure!(
            names.len() == 10
                && names
                    .iter()
                    .all(|name| !name.trim().is_empty() && name.chars().count() <= 20),
            "Give every list a name of 1 to 20 characters."
        );
        let mut body = url::form_urlencoded::Serializer::new(String::new());
        for (name, value) in &self.fields {
            let renamed = name
                .strip_prefix("favorite_")
                .and_then(|at| names.get(at.parse::<usize>().ok()?));
            body.append_pair(name, renamed.map_or(value.as_str(), |new| new.trim()));
        }
        Ok(body.finish())
    }

    pub fn load() -> Result<Self> {
        let scope = transport::scope(Site::Ex)?;
        let mut found = Self::parse(&request(Site::Ex, "/uconfig.php")?)?;
        found.scope = scope;
        Ok(found)
    }

    pub fn save(&self, names: &[String]) -> Result<Vec<String>> {
        let body = self.body(names)?;
        let site = Site::Ex;
        ensure!(
            self.scope == transport::scope(site)?,
            "Account changed. Load the names again."
        );
        let session = account::session(site)?;
        let (header, cookie) = account::header(site, &session).context("Sign in first.")?;
        let response = connection::snapshot()?
            .0
            .post(format!(
                "https://{}/uconfig.php",
                transport::host(site, "/uconfig.php")
            ))
            .header(header, account::confidential(&cookie)?)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(body.as_bytes())
            .map_err(|_| anyhow::anyhow!("Names not confirmed. Load them again."))?;
        ensure!(
            response.status().is_success() || matches!(response.status().as_u16(), 302 | 303),
            "Names not confirmed. Load them again."
        );
        let current = Self::parse(&request(site, "/uconfig.php")?)?.names;
        ensure!(
            current
                .iter()
                .zip(names)
                .all(|(now, new)| now == new.trim()),
            "Names not confirmed. Load them again."
        );
        Ok(current)
    }
}

#[cfg(test)]
mod tests;
