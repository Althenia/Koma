//! Some networks answer "no such name" for the sites Koma reads, while the sites
//! themselves still answer. When the system's name server fails for one of them,
//! and Koma connects directly, the name is asked of a public DNS-over-HTTPS server
//! reached by its address, so the lookup needs no name server of its own.
use super::*;
use std::time::{Duration, Instant};

/// Public resolvers with a JSON answer, reached by address. Tried in order.
const SERVERS: [(&str, &str); 2] = [
    ("https://1.1.1.1/dns-query", "application/dns-json"),
    ("https://8.8.8.8/resolve", "application/json"),
];
/// Answers are kept for their own time to live, within these bounds.
const KEEP: (u32, u32) = (60, 3600);
const WAIT: Duration = Duration::from_secs(6);

pub(super) type Lookup = fn(&str) -> Vec<IpAddr>;

type Kept = BTreeMap<String, (Vec<IpAddr>, Instant)>;
static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);

/// The addresses for one provider, from the kept answer while it lasts.
pub(super) fn public(host: &str) -> Vec<IpAddr> {
    kept(&KEPT, host, Instant::now(), ask)
}

fn kept(
    kept: &Mutex<Kept>,
    host: &str,
    now: Instant,
    ask: impl Fn(&str) -> Vec<(IpAddr, u32)>,
) -> Vec<IpAddr> {
    if let Some((found, until)) = kept.lock().unwrap_or_else(|e| e.into_inner()).get(host)
        && *until > now
    {
        return found.clone();
    }
    let answers = ask(host);
    let Some(ttl) = answers.iter().map(|(_, ttl)| *ttl).min() else {
        return Vec::new();
    };
    let found: Vec<IpAddr> = answers.into_iter().map(|(ip, _)| ip).collect();
    let until = now + Duration::from_secs(u64::from(ttl.clamp(KEEP.0, KEEP.1)));
    kept.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(host.to_owned(), (found.clone(), until));
    found
}

fn ask(host: &str) -> Vec<(IpAddr, u32)> {
    let agent: Agent = Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(WAIT))
        .tls_config(tls())
        .build()
        .into();
    for (server, accept) in SERVERS {
        for kind in ["A", "AAAA"] {
            let body = agent
                .get(server)
                .query("name", host)
                .query("type", kind)
                .header("accept", accept)
                .call()
                .and_then(|mut answer| {
                    answer
                        .body_mut()
                        .with_config()
                        .limit(64 * 1024)
                        .read_to_string()
                });
            if let Ok(body) = body {
                let found = answers(&body);
                if !found.is_empty() {
                    return found;
                }
            }
        }
    }
    Vec::new()
}

/// Public A and AAAA records of a JSON DNS answer with their time to live.
/// A failed answer, a private address or an alias yields nothing.
pub(super) fn answers(body: &str) -> Vec<(IpAddr, u32)> {
    let Ok(answer) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    if answer["Status"].as_u64() != Some(0) {
        return Vec::new();
    }
    answer["Answer"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|record| matches!(record["type"].as_u64(), Some(1 | 28)))
        .filter_map(|record| {
            let ip: IpAddr = record["data"].as_str()?.parse().ok()?;
            let ttl = record["TTL"]
                .as_u64()
                .and_then(|ttl| u32::try_from(ttl).ok())?;
            routable(ip).then_some((ip, ttl))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const FOUND: &str = r#"{"Status":0,"Answer":[{"name":"nhentai.net","type":5,"TTL":30,"data":"alias.example."},{"name":"nhentai.net","type":1,"TTL":20,"data":"104.26.4.188"},{"name":"nhentai.net","type":1,"TTL":300,"data":"172.67.74.203"},{"name":"nhentai.net","type":1,"TTL":300,"data":"192.168.31.1"}]}"#;

    #[test]
    fn an_answer_gives_its_public_addresses_only() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        assert_eq!(
            answers(FOUND),
            [(ip("104.26.4.188"), 20), (ip("172.67.74.203"), 300)]
        );
        assert!(answers(r#"{"Status":3,"Authority":[]}"#).is_empty());
        assert!(answers(r#"{"Status":0}"#).is_empty());
        assert!(answers("<html>").is_empty());
        assert!(answers("").is_empty());
    }

    #[test]
    fn an_answer_is_kept_for_its_time_to_live_within_bounds() {
        let store = Mutex::default();
        let asked = Cell::new(0);
        let ask = |_: &str| {
            asked.set(asked.get() + 1);
            answers(FOUND)
        };
        let start = Instant::now();
        let first = kept(&store, "nhentai.net", start, ask);
        assert_eq!(first.len(), 2);
        // The shortest record lives 20 s, which is kept for the 60 s minimum.
        for later in [1, 30, 59] {
            let again = kept(
                &store,
                "nhentai.net",
                start + Duration::from_secs(later),
                ask,
            );
            assert_eq!(again, first);
        }
        assert_eq!(asked.get(), 1);
        kept(&store, "nhentai.net", start + Duration::from_secs(61), ask);
        assert_eq!(asked.get(), 2);
    }

    fn routes(fallback: Option<Lookup>) -> Routes {
        Routes {
            hosts: BTreeMap::new(),
            blocked: false,
            fallback,
        }
    }

    fn found(_: &str) -> Vec<IpAddr> {
        vec!["104.26.4.188".parse().unwrap()]
    }

    fn nothing(_: &str) -> Vec<IpAddr> {
        Vec::new()
    }

    #[test]
    fn a_provider_the_system_cannot_find_is_asked_of_the_public_resolver() {
        let out = routes(Some(found))
            .recover(Some("nhentai.net"), 443, ureq::Error::HostNotFound)
            .unwrap();
        assert_eq!(&out[..], ["104.26.4.188:443".parse().unwrap()]);
    }

    #[test]
    fn other_names_a_proxy_and_an_empty_answer_keep_the_system_error() {
        let kept = |routes: Routes, host: Option<&str>| {
            matches!(
                routes.recover(host, 443, ureq::Error::HostNotFound),
                Err(ureq::Error::HostNotFound)
            )
        };
        assert!(kept(routes(Some(found)), Some("example.com")));
        assert!(kept(routes(Some(found)), None));
        assert!(kept(routes(None), Some("nhentai.net")));
        assert!(kept(routes(Some(nothing)), Some("nhentai.net")));
    }

    #[test]
    fn a_failed_lookup_is_asked_again_next_time() {
        let store = Mutex::default();
        let asked = Cell::new(0);
        let ask = |_: &str| {
            asked.set(asked.get() + 1);
            Vec::new()
        };
        let now = Instant::now();
        assert!(kept(&store, "nhentai.net", now, ask).is_empty());
        assert!(kept(&store, "nhentai.net", now, ask).is_empty());
        assert_eq!(asked.get(), 2);
    }
}
