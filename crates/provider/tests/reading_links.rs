use koma_domain::Site;
use koma_provider::gallery_link;

#[test]
fn a_link_preference_changes_only_the_selected_forum_hosts() {
    let original = "https://e-hentai.org/g/123/abcd1234/?p=4#c7";
    assert_eq!(
        gallery_link(original, None).unwrap(),
        "https://e-hentai.org/g/123/abcd1234/"
    );
    assert_eq!(
        gallery_link(original, Some(Site::Ex)).unwrap(),
        "https://exhentai.org/g/123/abcd1234/"
    );
    assert_eq!(
        gallery_link("https://exhentai.org/s/abc/80-2", Some(Site::Eh)).unwrap(),
        "https://e-hentai.org/s/abc/80-2"
    );
    assert_eq!(
        gallery_link("https://nhentai.net/g/33/6/", Some(Site::Ex)).unwrap(),
        "https://nhentai.net/g/33/6/"
    );
    for bad in [
        "https://exhentai.org.invalid/g/42/hidden/",
        "https://user@exhentai.org/g/42/test/",
        "http://e-hentai.org/s/abcd/1-1",
        "https://nhentai.net:4430/g/31/",
        "file:///C:/shelf",
        "https://e-hentai.org/uconfig.php",
    ] {
        assert!(gallery_link(bad, Some(Site::Eh)).is_err());
    }
}
