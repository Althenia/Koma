use koma_provider::gallery_link;

#[test]
fn forum_links_open_on_exhentai_and_every_other_link_keeps_its_site() {
    for (link, opened) in [
        (
            "https://e-hentai.org/g/123/abcd1234/?p=4#c7",
            "https://exhentai.org/g/123/abcd1234/",
        ),
        (
            "https://e-hentai.org/s/abc/80-2",
            "https://exhentai.org/s/abc/80-2",
        ),
        (
            "https://exhentai.org/g/123/abcd1234/",
            "https://exhentai.org/g/123/abcd1234/",
        ),
        ("https://nhentai.net/g/33/6/", "https://nhentai.net/g/33/6/"),
    ] {
        assert_eq!(gallery_link(link).unwrap(), opened);
    }
    for bad in [
        "https://exhentai.org.invalid/g/42/hidden/",
        "https://user@exhentai.org/g/42/test/",
        "http://e-hentai.org/s/abcd/1-1",
        "https://nhentai.net:4430/g/31/",
        "file:///C:/shelf",
        "https://e-hentai.org/uconfig.php",
        "https://forums.e-hentai.org/g/123/abcd1234/",
    ] {
        assert!(gallery_link(bad).is_err(), "{bad}");
    }
}
