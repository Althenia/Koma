use anyhow::Result;
use koma_domain::{ConnectionOptions, Library, ProxyMode};
use koma_provider::connection;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::atomic::AtomicBool,
    thread,
    time::Duration,
};

#[test]
fn saved_preferences_omit_secrets_and_ignore_a_disabled_proxy() -> Result<()> {
    let library: Library = serde_json::from_str("{}")?;
    assert_eq!(library.connection.proxy, ProxyMode::Direct);
    assert_eq!(
        library.connection.connect_seconds + library.connection.receive_seconds,
        25
    );
    let mut policy = ConnectionOptions {
        endpoint: "proxy.example.org:8443".into(),
        proxy: ProxyMode::Https,
        authenticate: true,
        ..Default::default()
    };
    let json = serde_json::to_string(&policy)?;
    assert_eq!(serde_json::from_str::<ConnectionOptions>(&json)?, policy);
    for invalid in [
        "user:example@host:80",
        "http://host:80",
        "host:0",
        "host:65536",
        "host:80/route",
        "host:443\r\nCookie:x",
        "bad host:8080",
        "host",
        "127.0.0.999:443",
    ] {
        policy.endpoint = invalid.into();
        let err = connection::validate(&policy).unwrap_err().to_string();
        assert!(!err.contains(invalid));
        assert!(!serde_json::to_string(&policy)?.contains("example@"));
    }
    policy.proxy = ProxyMode::Direct;
    connection::validate(&policy)?;
    policy.endpoint = "[::1]:3128".into();
    for protocol in [ProxyMode::Http, ProxyMode::Socks4, ProxyMode::Socks5] {
        policy.proxy = protocol;
        assert!(connection::validate(&policy).is_err());
        policy.authenticate = false;
        connection::validate(&policy)?;
        policy.authenticate = true;
    }
    Ok(())
}

#[test]
fn host_overrides_and_budget_edges_are_validated_before_use() -> Result<()> {
    let mut p = ConnectionOptions::default();
    p.hosts.insert("nhentai.net".into(), "8.8.8.8".parse()?);
    connection::validate(&p)?;
    for ip in [
        "127.0.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "::1",
        "::ffff:127.0.0.1",
        "fc00::1",
        "0.0.0.0",
        "224.0.0.1",
    ] {
        let mut bad = p.clone();
        bad.hosts.insert("nhentai.net".into(), ip.parse()?);
        assert!(connection::validate(&bad).is_err());
    }
    p.hosts
        .insert("nhentai.net.invalid".into(), "8.8.8.8".parse()?);
    assert!(connection::validate(&p).is_err());
    p.hosts.clear();
    p.connect_seconds = 0;
    assert!(connection::validate(&p).is_err());
    p.connect_seconds = 1;
    p.receive_seconds = 121;
    assert!(connection::validate(&p).is_err());
    p.receive_seconds = 120;
    p.retries = 3;
    assert!(connection::validate(&p).is_err());
    p.retries = 2;
    p.page_minutes = 0;
    p.image_minutes = 1;
    connection::validate(&p)?;
    p.image_minutes = 0;
    assert!(connection::validate(&p).is_err());
    Ok(())
}

#[test]
fn manual_route_is_atomic_and_an_invalid_restored_route_cannot_send() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let p = ConnectionOptions {
        proxy: ProxyMode::Http,
        endpoint: listener.local_addr()?.to_string(),
        retries: 0,
        connect_seconds: 1,
        receive_seconds: 1,
        ..Default::default()
    };
    connection::apply(&p)?;
    assert!(
        connection::check(&AtomicBool::new(true))
            .unwrap_err()
            .to_string()
            .contains("canceled")
    );
    let invalid = ConnectionOptions {
        endpoint: "".into(),
        ..p.clone()
    };
    assert!(connection::apply(&invalid).is_err());
    let handle = thread::spawn(move || -> Result<()> {
        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut input = BufReader::new(stream.try_clone()?);
        let mut request = String::new();
        while !request.ends_with("\r\n\r\n") && input.read_line(&mut request)? > 0 {}
        assert!(request.starts_with("CONNECT nhentai.net:443 HTTP/1.1\r\n"));
        assert!(!request.to_lowercase().contains("authorization"));
        assert!(!request.to_lowercase().contains("cookie"));
        stream.write_all(
            b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n",
        )?;
        Ok(())
    });
    let err = connection::check(&AtomicBool::new(false))
        .unwrap_err()
        .to_string();
    assert!(err.to_lowercase().contains("proxy"));
    handle.join().unwrap()?;
    assert!(connection::restore(&invalid).is_err());
    assert!(
        connection::check(&AtomicBool::new(false))
            .unwrap_err()
            .to_string()
            .contains("Settings")
    );
    connection::apply(&ConnectionOptions::default())?;
    Ok(())
}

#[test]
fn local_hosts_are_a_validated_snapshot_and_dns_never_uses_an_override() -> Result<()> {
    use koma_domain::HostSource;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("mapping.txt");
    std::fs::write(
        &path,
        "\u{feff}# provider addresses\r\n8.8.8.8 NHENTAI.NET # one\r\n2606:4700:4700::1111 e-hentai.org\n",
    )?;
    let hosts = connection::read_hosts(&path)?;
    assert_eq!(hosts.len(), 2);
    assert_eq!(hosts["nhentai.net"].to_string(), "8.8.8.8");
    let mut p = ConnectionOptions {
        host_source: HostSource::LocalFile,
        hosts,
        ..Default::default()
    };
    connection::validate(&p)?;
    let saved = serde_json::to_string(&p)?;
    assert!(!saved.contains("mapping.txt"));
    std::fs::remove_file(&path)?;
    let copy: ConnectionOptions = serde_json::from_str(&saved)?;
    assert_eq!(copy, p);
    assert_eq!(copy.mapping_source(), HostSource::LocalFile);
    let legacy: ConnectionOptions =
        serde_json::from_str(r#"{"hosts":{"exhentai.org":"8.8.4.4"}}"#)?;
    assert_eq!(legacy.mapping_source(), HostSource::Manual);
    assert_eq!(
        ConnectionOptions::default().mapping_source(),
        HostSource::Dns
    );
    p.proxy = ProxyMode::System;
    assert!(connection::validate(&p).is_err());
    p.proxy = ProxyMode::Direct;
    p.host_source = HostSource::Dns;
    assert!(connection::validate(&p).is_err());
    p.host_source = HostSource::LocalFile;
    p.hosts.clear();
    assert!(connection::validate(&p).is_err());
    for bad in [
        "",
        "# only comments",
        "8.8.8.8 nhentai.net example.org",
        "8.8.8.8 foreign.invalid",
        "127.0.0.1 exhentai.org",
        "8.8.8.8 nhentai.net\n1.1.1.1 NHENTAI.NET",
        "10.0.0.2 e-hentai.org\n8.8.8.8 nhentai.net",
        "https://user:secret@foreign.invalid",
        "192.88.99.1 nhentai.net",
        "2001:2::1 e-hentai.org",
        "3fff::1 nhentai.net",
    ] {
        std::fs::write(&path, bad)?;
        let err = connection::read_hosts(&path).unwrap_err().to_string();
        assert!(!err.contains("secret"));
    }
    std::fs::write(&path, [0xff, 0xfe])?;
    assert!(connection::read_hosts(&path).is_err());
    std::fs::write(
        &path,
        format!(
            "8.8.8.8 nhentai.net #{}",
            "x".repeat(65536 - "8.8.8.8 nhentai.net #".len())
        ),
    )?;
    assert_eq!(connection::read_hosts(&path)?.len(), 1);
    std::fs::write(&path, vec![b' '; 65537])?;
    assert!(connection::read_hosts(&path).is_err());
    assert!(connection::read_hosts(dir.path()).is_err());
    assert!(connection::read_hosts(std::path::Path::new("https://foreign.invalid/hosts")).is_err());
    Ok(())
}
