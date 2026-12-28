#[path = "../src/ui/provider_view/destination.rs"]
mod destination;

use destination::Destination;

#[test]
fn approved_provider_pages_use_only_the_private_input_pipe() {
    for url in [
        "https://e-hentai.org/uconfig.php",
        "https://exhentai.org/uconfig.php",
        "https://e-hentai.org/home.php",
        "https://nhentai.net/g/42/",
        "https://hentaiverse.org/?s=Battle&encounter=3",
        "https://alt.hentaiverse.org/?s=Battle&encounter=42",
        "https://www.hentaiverse.org/",
    ] {
        let page = Destination::new(url).unwrap();
        for dark in [false, true] {
            let command = page.command("login/SignIn.exe", dark);
            assert_eq!(
                command
                    .get_args()
                    .map(|arg| arg.to_str().unwrap())
                    .collect::<Vec<_>>(),
                ["view", "isolated", if dark { "dark" } else { "light" }]
            );
            assert!(!format!("{command:?}").contains(url));
        }
        let mut stdin = vec![];
        page.write(&mut stdin).unwrap();
        assert_eq!(stdin, format!("{url}\n").as_bytes());
        assert!(page.write(&mut [0; 2].as_mut_slice()).is_err());
    }
}

#[test]
fn unapproved_routes_and_credentials_never_start_a_view() {
    for url in [
        "",
        "file:///C:/local",
        "javascript:alert(1)",
        "http://e-hentai.org/home.php",
        "https://nhentai.net.evil/g/42/",
        "https://nhentai.net:8000/g/42/",
        "https://guest@nhentai.net/g/42/",
        "https://nhentai.net/g/0/",
        "https://nhentai.net/g/42/?draft=example",
        "https://nhentai.net/g/42/#example",
        "https://nhentai.net/g/42/\nhttps://nhentai.net/g/43/",
        "https://exhentai.org/uconfig.php?apply=1",
        "https://e-hentai.org/home.php?reset=1",
        "https://e-hentai.org/../home.php",
        "https://forums.e-hentai.org/index.php?act=Login",
        "https://hentaiverse.org@other.invalid/",
        "https://hentaiverse.org/\\other.invalid",
        "https://hentaiverse.org/?token=do-not-send",
        "https://hentaiverse.org/?s=Battle&encounter=4&submit=1",
        "https://hentaiverse.org/?s=Battle&encounter=4%0A",
    ] {
        assert!(Destination::new(url).is_none());
    }
}

#[test]
fn canceled_views_return_without_changing_account_state_and_missing_runtime_is_distinct() {
    assert!(destination::outcome(Some(0)).is_ok());
    assert!(destination::outcome(Some(1)).is_ok());
    #[cfg(target_os = "macos")]
    assert!(
        destination::outcome(Some(2))
            .unwrap_err()
            .contains("WebKit")
    );
    #[cfg(not(target_os = "macos"))]
    assert!(
        destination::outcome(Some(2))
            .unwrap_err()
            .contains("WebView2")
    );
    for code in [None, Some(4), Some(99)] {
        assert!(destination::outcome(code).is_err());
    }
}
