use super::*;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::Mutex;
use ureq::{
    Body,
    http::{Request, Response},
};

#[test]
fn only_complete_provider_headers_reach_their_own_origins() {
    let pair = "ipb_member_id=42; ipb_pass_hash=sample";
    {
        let site = Site::Ex;
        assert_eq!(
            header(site, &json!({"cookie":pair})),
            Some(("Cookie", pair.into()))
        );
        for bad in [
            "ipb_member_id=42; igneous=sample",
            "ipb_pass_hash=sample",
            "ipb_member_id=0; ipb_pass_hash=sample",
            "ipb_member_id=42; ipb_pass_hash=",
            "ipb_member_id=42; ipb_pass_hash=sample; ipb_member_id=1",
            "ipb_member_id=42; ipb_pass_hash=sample; other=bad",
            "ipb_member_id=42; ipb_pass_hash=sample\r\n",
            "ipb_member_id=42; ipb_pass_hash=a,b",
        ] {
            assert!(header(site, &json!({"cookie":bad})).is_none());
        }
        assert!(header(site, &json!({"cookie":pair, "expires_at":1})).is_none());
    }
    for bad in [
        " ",
        "not a token",
        "one\ttwo",
        "\u{7f}",
        "日本語",
        "sample,other",
    ] {
        assert!(header(Site::Nh, &json!({"access_token":bad})).is_none());
    }
    assert!(header(Site::Local, &json!({"cookie":pair,"access_token":"sample"})).is_none());
    assert!(session(Site::Local).unwrap().is_null());
    assert!(check(Site::Local).is_err());
}

static STORED: Mutex<Vec<(Site, Vec<u8>)>> = Mutex::new(Vec::new());
static PROMPTS: Mutex<VecDeque<(i32, Vec<u8>)>> = Mutex::new(VecDeque::new());
static RESPONSES: Mutex<VecDeque<(&str, u16, &str)>> = Mutex::new(VecDeque::new());

pub(super) fn read(site: Site) -> Result<Option<Vec<u8>>> {
    Ok(STORED
        .lock()
        .unwrap()
        .iter()
        .find(|(s, _)| *s == site)
        .map(|(_, v)| v.clone()))
}

pub(super) fn write(site: Site, bytes: Option<&[u8]>) -> Result<()> {
    let mut store = STORED.lock().unwrap();
    store.retain(|(s, _)| *s != site);
    if let Some(value) = bytes {
        store.push((site, value.to_vec()));
    }
    Ok(())
}

pub(super) fn prompt(_: Site, _: bool, _: bool, _: &AtomicBool) -> Result<(i32, Vec<u8>)> {
    assert!(
        sign_in(Site::Nh, true, true, &AtomicBool::new(false))
            .unwrap_err()
            .to_string()
            .contains("in progress")
    );
    Ok(PROMPTS
        .lock()
        .unwrap()
        .pop_front()
        .expect("Unexpected sign-in"))
}

pub(super) fn send(req: Request<Vec<u8>>) -> Result<Response<Body>, ureq::Error> {
    let (url, code, data) = RESPONSES
        .lock()
        .unwrap()
        .pop_front()
        .expect("Unexpected provider call");
    assert!(req.uri() == url);
    let nh = req.uri().host() == Some("nhentai.net");
    assert_eq!(req.headers().contains_key("cookie"), !nh);
    assert_eq!(
        req.headers().contains_key("x-refresh-token"),
        url.ends_with("/sessions")
    );
    for name in ["authorization", "cookie", "x-refresh-token"] {
        if let Some(value) = req.headers().get(name) {
            assert!(value.is_sensitive());
        }
    }
    assert_eq!(
        req.headers().contains_key("authorization"),
        nh && !url.ends_with("/refresh")
    );
    if code >= 400 {
        return Err(ureq::Error::StatusCode(code));
    }
    let mut response = Response::builder().status(code);
    if code == 302 {
        response = response.header("Location", data);
    }
    Ok(response.body(Body::builder().data(data)).unwrap())
}

fn reply(url: &'static str, code: u16, body: &'static str) {
    RESPONSES.lock().unwrap().push_back((url, code, body));
}

#[test]
fn sign_in_proves_exhentai_opens_and_sessions_live_independently() -> Result<()> {
    const EH: &str = "https://e-hentai.org/home.php";
    const EX: &str = "https://exhentai.org/";
    const NH: &str = "https://nhentai.net/api/v2/auth/sessions";
    const REFRESH: &str = "https://nhentai.net/api/v2/auth/refresh";
    const LOGOUT: &str = "https://nhentai.net/api/v2/auth/logout";
    const ACTIVE: &str =
        r#"[{"id":"synthetic","created_at":1,"expires_at":4102444800,"current":true}]"#;
    let old = json!({"cookie":"ipb_member_id=42; ipb_pass_hash=sample; igneous=sample"});
    let next = json!({"cookie":"ipb_member_id=24; ipb_pass_hash=example"});
    let nh = json!({"access_token":"sample-a", "refresh_token":"sample-b"});
    const OPEN: &str = "<input name='f_search'>";
    const HOME: &str = "<title>My Home - E-Hentai Galleries</title>";
    const BOUNCE: &str = "https://e-hentai.org/bounce_login.php";
    write(Site::Ex, Some(&serde_json::to_vec(&old)?))?;
    assert_eq!(status(Site::Ex), SessionState::Remembered);
    reply(EX, 503, "");
    assert!(session(Site::Ex).is_err());
    assert_eq!(status(Site::Ex), SessionState::Remembered);
    reply(EX, 200, OPEN);
    assert!(session(Site::Ex)? == old && session(Site::Ex)? == old);
    assert!(status(Site::Ex).label().contains("Remembered"));
    let cancel = AtomicBool::new(true);
    assert!(
        sign_in(Site::Ex, false, false, &cancel)
            .unwrap_err()
            .to_string()
            .contains("canceled")
    );
    reply(EX, 403, "");
    assert!(check(Site::Ex).unwrap_err().to_string().contains("denied"));
    assert_eq!(status(Site::Ex), SessionState::Remembered);
    assert_eq!(session(Site::Ex)?, old);
    for (code, outcome) in [
        (1, "canceled"),
        #[cfg(target_os = "macos")]
        (2, "WebKit"),
        #[cfg(not(target_os = "macos"))]
        (2, "WebView2"),
        (3, "timed out"),
        (0, "invalid"),
    ] {
        PROMPTS
            .lock()
            .unwrap()
            .push_back((code, b"synthetic-private-value".to_vec()));
        let problem = sign_in(Site::Ex, false, false, &AtomicBool::new(false))
            .unwrap_err()
            .to_string();
        assert!(problem.to_lowercase().contains(&outcome.to_lowercase()));
        assert!(!problem.contains("synthetic-private-value"));
        assert!(session(Site::Ex)? == old);
    }
    let enter = |value: &Value| {
        PROMPTS
            .lock()
            .unwrap()
            .push_back((0, serde_json::to_vec(value).unwrap()))
    };
    enter(&next);
    reply(EX, 200, "<p>Maintenance</p>");
    assert!(sign_in(Site::Ex, false, false, &AtomicBool::new(false)).is_err());
    enter(&next);
    reply(EX, 200, "");
    reply(EH, 302, BOUNCE);
    assert!(sign_in(Site::Ex, false, false, &AtomicBool::new(false)).is_err());
    assert!(session(Site::Ex)? == old);
    enter(&next);
    reply(EX, 200, "");
    reply(EH, 200, HOME);
    sign_in(Site::Ex, false, false, &AtomicBool::new(false))?;
    assert_eq!(status(Site::Ex), SessionState::NoAccess);
    assert!(status(Site::Ex).signed_in() && !status(Site::Ex).valid());
    assert!(read(Site::Ex)?.is_none());
    assert!(session(Site::Ex)? == next);
    reply(EX, 200, "");
    reply(EH, 200, HOME);
    assert!(
        check(Site::Ex)
            .unwrap_err()
            .to_string()
            .contains("doesn't open")
    );
    reply(EX, 200, OPEN);
    check(Site::Ex)?;
    assert_eq!(status(Site::Ex), SessionState::Temporary);
    assert!(status(Site::Ex).label().contains("Session only"));
    enter(&json!({"access_token":"sample-a","refresh_token":"sample-b","unrelated":"discard"}));
    reply(NH, 200, ACTIVE);
    sign_in(Site::Nh, true, true, &AtomicBool::new(false))?;
    reply(EX, 200, "");
    reply(EH, 302, BOUNCE);
    assert!(check(Site::Ex).unwrap_err().to_string().contains("expired"));
    assert!(status(Site::Ex).label().contains("Expired"));
    forget(Site::Ex)?;
    assert!(session(Site::Ex)?.is_null());
    assert_eq!(status(Site::Ex), SessionState::SignedOut);
    assert!(session(Site::Nh)? == nh);
    reply(NH, 401, "");
    reply(
        REFRESH,
        200,
        r#"{"access_token":"rotated-a","refresh_token":"rotated-b","user":{"name":"unused"}}"#,
    );
    reply(NH, 200, ACTIVE);
    check(Site::Nh)?;
    refresh(nh.clone())?;
    let rotated = session(Site::Nh)?;
    assert!(rotated == json!({"access_token":"rotated-a","refresh_token":"rotated-b"}));
    assert!(status(Site::Nh).label().contains("Remembered"));
    reply(LOGOUT, 503, "");
    assert!(
        forget(Site::Nh)
            .unwrap_err()
            .to_string()
            .contains("locally")
    );
    assert_eq!(status(Site::Nh), SessionState::SignedOut);
    assert_eq!(status(Site::Nh).label(), "Signed out");
    assert!(refresh(rotated).is_err());
    assert!(session(Site::Nh)?.is_null());
    forget(Site::Nh)?;
    enter(&nh);
    reply(NH, 200, ACTIVE);
    sign_in(Site::Nh, false, false, &AtomicBool::new(false))?;
    reply(
        REFRESH,
        200,
        r#"{"access_token":"test-c","refresh_token":"test-d"}"#,
    );
    refresh(nh)?;
    assert!(read(Site::Nh)?.is_none() && status(Site::Nh).label().contains("Session only"));
    reply(NH, 401, "");
    reply(REFRESH, 401, "");
    assert!(check(Site::Nh).unwrap_err().to_string().contains("expired"));
    assert!(status(Site::Nh).label().contains("Expired"));
    reply(LOGOUT, 200, r#"{"success":true}"#);
    forget(Site::Nh)?;
    write(
        Site::Nh,
        Some(&serde_json::to_vec(
            &json!({"access_token":"expired","refresh_token":"first"}),
        )?),
    )?;
    reply(NH, 401, "");
    reply(
        REFRESH,
        200,
        r#"{"access_token":"renewed","refresh_token":"next"}"#,
    );
    reply(NH, 200, ACTIVE);
    assert_eq!(session(Site::Nh)?["access_token"], "renewed");
    assert_eq!(session(Site::Nh)?["refresh_token"], "next");
    reply(LOGOUT, 200, r#"{"success":true}"#);
    forget(Site::Nh)?;
    write(Site::Ex, Some(b"{ damaged"))?;
    assert_eq!(status(Site::Ex), SessionState::Invalid);
    assert!(session(Site::Ex)?.is_null());
    assert_eq!(read(Site::Ex)?.as_deref(), Some(b"{ damaged".as_slice()));
    enter(&next);
    reply(EX, 200, OPEN);
    sign_in(Site::Ex, true, false, &AtomicBool::new(false))?;
    assert_eq!(status(Site::Ex), SessionState::Remembered);
    assert!(session(Site::Ex)? == next);
    forget(Site::Ex)?;
    assert!(RESPONSES.lock().unwrap().is_empty());
    Ok(())
}
