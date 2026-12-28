use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyMode {
    #[default]
    Direct,
    System,
    Http,
    Https,
    Socks4,
    Socks5,
}

impl ProxyMode {
    pub fn manual(self) -> bool {
        !matches!(self, Self::Direct | Self::System)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "Direct",
            Self::System => "Windows",
            Self::Http => "HTTP",
            Self::Https => "HTTPS",
            Self::Socks4 => "SOCKS4",
            Self::Socks5 => "SOCKS5",
        }
    }
}

pub fn proxy_address(raw: &str) -> Option<(&str, u16)> {
    let (host, port) = raw.rsplit_once(':')?;
    if !port.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let port = port.parse::<u16>().ok().filter(|n| *n > 0)?;
    let valid = if let Some(literal) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        literal.parse::<Ipv6Addr>().is_ok()
    } else if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        host.parse::<Ipv4Addr>().is_ok()
    } else {
        host.len() <= 253
            && host.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
    };
    valid.then_some((host, port))
}

fn save_address<S: Serializer>(address: &str, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(if proxy_address(address).is_some() {
        address
    } else {
        ""
    })
}

fn read_address<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let address = String::deserialize(d)?;
    Ok(if proxy_address(&address).is_some() {
        address
    } else {
        String::new()
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostSource {
    Dns,
    #[default]
    Manual,
    LocalFile,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionOptions {
    pub proxy: ProxyMode,
    #[serde(serialize_with = "save_address", deserialize_with = "read_address")]
    pub endpoint: String,
    pub authenticate: bool,
    #[serde(default)]
    pub host_source: HostSource,
    pub hosts: BTreeMap<String, IpAddr>,
    pub connect_seconds: u16,
    pub receive_seconds: u16,
    pub retries: u8,
    pub page_minutes: u16,
    pub image_minutes: u16,
}

impl Default for ConnectionOptions {
    fn default() -> Self {
        Self {
            proxy: ProxyMode::Direct,
            endpoint: String::new(),
            authenticate: false,
            host_source: HostSource::Manual,
            hosts: BTreeMap::new(),
            connect_seconds: 5,
            receive_seconds: 20,
            retries: 1,
            page_minutes: 5,
            image_minutes: 30,
        }
    }
}

impl ConnectionOptions {
    pub fn mapping_source(&self) -> HostSource {
        if self.host_source == HostSource::Manual && self.hosts.is_empty() {
            HostSource::Dns
        } else {
            self.host_source
        }
    }
}
