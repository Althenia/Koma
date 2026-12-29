use koma_domain::{Gallery, Library, Site, Tag};
use koma_provider::{
    community::{Favorite, TagSet},
    gallery::{Details, original_bytes, original_link, original_page, unavailable},
};
use serde_json::json;

fn book(site: Site) -> Gallery {
    Gallery {
        site,
        url: format!(
            "https://{}/g/42/{}",
            site.host(),
            if site == Site::Nh { "" } else { "abc/" }
        ),
        title: "Original".into(),
        pages: 9,
        cover: String::new(),
        tags: vec![Tag::new("local", "Notes")],
    }
}

#[test]
fn versions_follow_only_gallery_links_from_the_selected_provider() {
    let g = book(Site::Ex);
    let html = r#"<h1 id=gn>Original &amp; Ink</h1><h1 id=gj>墨</h1><div id=gdc><div class=cs>Manga</div></div><div id=gdn><a>A &amp; B</a></div><div id=gdd><table><tr><td>Posted:</td><td class=gdt2>2023-03-04 12:50</td></tr><tr><td>Parent:</td><td class=gdt2><a href='/g/37/start/'>37</a></td></tr></table></div><div id=gnd><a href='/g/88/end/'>Last</a><a href='/g/64/later/'>Middle</a></div><span id=rating_count>999</span><span id=favcount>1,012 times</span>"#;
    let d = Details::forum(&g, html).unwrap();
    assert_eq!(d.title, "Original & Ink");
    assert_eq!(d.japanese, "墨");
    assert_eq!(d.uploader, "A & B");
    assert_eq!(d.published, "2023-03-04 12:50");
    assert_eq!(d.category, "Manga");
    assert_eq!(d.favorites, Some(1012));
    assert_eq!(d.ratings, Some(999));
    assert_eq!(
        d.parent.as_deref(),
        Some("https://exhentai.org/g/37/start/")
    );
    assert_eq!(d.newer.as_deref(), Some("https://exhentai.org/g/88/end/"));
    assert_eq!(g.url, "https://exhentai.org/g/42/abc/");
    assert_eq!(g.tags, [Tag::new("local", "Notes")]);
    for forged in [
        "https://e-hentai.org/g/97/x/",
        "//example.org/g/97/abc/",
        "/g/42/abc/",
        "/g/97/x/?do=save",
    ] {
        assert!(Details::forum(&g, &html.replace("/g/88/end/", forged)).is_err());
    }
    assert!(
        Details::forum(
            &g,
            &format!("<link rel=canonical href='/g/50/wrong/'>{html}")
        )
        .is_err()
    );
    assert!(Details::forum(&g, "<h1>Please sign in</h1>").is_err());
}

#[test]
fn the_file_size_row_gives_the_size_in_bytes_and_nothing_else_does() {
    let page = |size: &str| {
        format!(
            r#"<h1 id="gn">Original</h1><div id="gdd"><table><tr><td class="gdt1">Posted:</td><td class="gdt2">2026-12-27 10:00</td></tr><tr><td class="gdt1">Language:</td><td class="gdt2">Japanese &nbsp;</td></tr><tr><td class="gdt1">File Size:</td><td class="gdt2">{size}</td></tr><tr><td class="gdt1">Length:</td><td class="gdt2">39 pages</td></tr></table></div>"#
        )
    };
    let size = |html: &str| Details::forum(&book(Site::Ex), html).unwrap().size;
    assert_eq!(size(&page("84.32 MiB")), Some(88_415_928));
    assert_eq!(size(&page("1.50 GiB")), Some(1_610_612_736));
    assert_eq!(size(&page("512 KiB")), Some(524_288));
    for unread in ["", "84.32", "MiB", "84.32 pages"] {
        assert_eq!(size(&page(unread)), None, "{unread}");
    }
    assert_eq!(
        size(&page("84 MiB").replace("File Size:", "Favorited:")),
        None
    );
    let nh = Details::nh(&book(Site::Nh), &json!({"id":42,"title":{"english":"One"}}));
    assert_eq!(nh.unwrap().size, None);
}

#[test]
fn no_access_is_not_a_deleted_book_or_an_empty_result() {
    for (body, expected) in [
        ("This gallery has been removed.", "removed"),
        (
            "This gallery is unavailable due to a copyright claim by X.",
            "copyright",
        ),
        ("Access denied", "Access denied"),
        ("Temporary problem", "unavailable"),
    ] {
        let html = format!("<div class=d><p>{body}</p></div>");
        let message = unavailable(&html).to_string();
        assert!(message.contains(expected), "{message}");
        assert_eq!(message.contains("removed"), expected == "removed");
        assert!(Details::forum(&book(Site::Ex), &html).is_err());
    }
}

#[test]
fn multilingual_metadata_requires_the_same_nh_gallery_and_never_fabricates_ratings() {
    let g = book(Site::Nh);
    let mut raw = json!({"id":42,"title":{"english":"One","pretty":"Short","japanese":"一"},"upload_date":1704067200,"num_favorites":0,"tags":[{"type":"category","name":"illustration"}]});
    let d = Details::nh(&g, &raw).unwrap();
    assert_eq!(
        (d.title.as_str(), d.japanese.as_str(), d.pretty.as_str()),
        ("One", "一", "Short")
    );
    assert_eq!(d.category, "illustration");
    assert!(d.published.contains("2024"));
    assert_eq!((d.favorites, d.ratings), (Some(0), None));
    raw["id"] = json!(43);
    assert!(Details::nh(&g, &raw).is_err());
}

#[test]
fn original_links_cannot_change_identity_spend_points_or_fall_back_to_a_preview() {
    let g = book(Site::Ex);
    let html = |url: &str| {
        format!(
            "<img id=img src='https://ehgt.org/small.jpg'><div id=i6><a href='{url}'>Download original</a></div>"
        )
    };
    let path = "/fullimg.php?gid=42&page=2&key=key1";
    assert_eq!(
        original_link(&g, 2, &html(path)).unwrap(),
        format!("https://exhentai.org{path}")
    );
    for invalid in [
        "/fullimg.php?gid=42&page=2&key=a&gp=1",
        "/fullimg.php?gid=43&page=2&key=a",
        "/fullimg.php?gid=42&page=3&key=a",
        "https://bad.invalid/fullimg.php?gid=42&page=2&key=a",
        "/foo",
    ] {
        assert!(original_link(&g, 2, &html(invalid)).is_err());
    }
    assert!(original_page(&g, 0).is_err());
    assert!(original_page(&g, 10).is_err());
    for (body, reason) in [
        ("", "empty"),
        (
            "Downloading original files of this gallery during peak hours requires GP, and you do not have enough.",
            "peak hours",
        ),
        (
            "Downloading original files of this gallery requires GP, and you do not have enough.",
            "requires GP",
        ),
        (
            "You have reached the image limit, and do not have sufficient GP to buy a download quota.",
            "quota",
        ),
        ("Invalid token", "expired"),
        ("<script>private</script>", "unavailable"),
    ] {
        let message = original_bytes(body.as_bytes().to_vec())
            .unwrap_err()
            .to_string();
        assert!(
            message.contains(reason) && !message.contains("private"),
            "{message}"
        );
    }
}

#[test]
fn tag_set_search_and_colors_respect_namespace_visibility_and_the_selected_set() {
    let html = "<div id=tagset_outer><select><option value=3 selected>Books</option></select></div><input id=tagset_enable checked><input id=tagcolor value=FF123456><div id=usertags_outer><div id=usertag_11><div id=tagpreview_11 title='artist:ink'></div><input id=tagwatch_11 checked><input id=tagweight_11 value=10><input id=tagcolor_11 value=00ff00></div><div id=usertag_12><div id=tagpreview_12 title='group:ink'></div><input id=tagwatch_12 checked><input id=tagweight_12 value=10></div></div>";
    let set = TagSet::parse(html).unwrap();
    assert_eq!(set.search("ink").len(), 2);
    assert_eq!(set.search("ARTIST:ink")[0].id, 11);
    assert_eq!(set.search("group:").len(), 1);
    assert_eq!(set.search("").len(), 2);
    assert_eq!(
        set.highlights().get(&Tag::new("artist", "ink")),
        Some(&0x00ff00)
    );
    assert_eq!(
        set.highlights().get(&Tag::new("group", "ink")),
        Some(&0x123456)
    );
    assert!(
        TagSet::parse(&html.replace("tagset_enable checked", "tagset_enable"))
            .unwrap()
            .highlights()
            .is_empty()
    );
    assert!(
        !TagSet::parse(&html.replace("tagwatch_11", "taghide_11"))
            .unwrap()
            .highlights()
            .contains_key(&Tag::new("artist", "ink"))
    );
    assert!(TagSet::parse(&html.replace("usertag_12", "usertag_11")).is_err());
}

#[test]
fn preferences_round_trip_without_changing_local_shelves_or_progress() {
    let mut lib: Library = serde_json::from_str("{}").unwrap();
    let g = book(Site::Ex);
    lib.read(&g, 5);
    lib.details.columns = 6;
    lib.details.japanese = true;
    lib.details.favorite_category = Some(0);
    lib.details.tag_set = Some(3);
    lib.details.published_first = Some(false);
    assert_eq!(lib.details.preview(9, "9"), Some(9));
    for bad in ["", "0", "-2", "10", "1.1"] {
        assert_eq!(lib.details.preview(9, bad), None);
    }
    let saved: Library = serde_json::from_str(&serde_json::to_string(&lib).unwrap()).unwrap();
    assert_eq!(saved.details, lib.details);
    assert_eq!(saved.progress[&g.url], 5);
    assert_eq!(saved.history, [g.url]);
    assert!(saved.favorites.is_empty());
    assert_eq!(
        Favorite::published_first(
            "<div class=searchnav><div><select><option selected>Favorited Time</option></select></div></div>"
        ),
        Some(false)
    );
    assert!(Favorite::published_first("<option>Published Time</option>").is_none());
}

#[test]
fn creation_uses_only_an_empty_provider_slot_and_does_not_repurpose_an_existing_set() {
    let raw = "<div id=tagset_outer><select><option value=1>Library</option><option value=2 selected>Set 2</option></select></div><div id=usertags_outer></div>";
    let set = TagSet::parse(raw).unwrap();
    assert_eq!(set.activation_name("  New  ").unwrap(), "New");
    assert!(set.activation_name("library").is_err());
    assert!(set.activation_name("").is_err());
    let enabled = TagSet::parse(&format!("{raw}<input id=tagset_enable checked>")).unwrap();
    assert!(enabled.activation_name("New").is_err());
}

#[test]
fn scoped_detail_search_starts_fresh_and_keeps_uploader_names_intact() {
    let (q, a) =
        koma_domain::detail_search(Site::Ex, "[Author] Blue Ink [English]", false).unwrap();
    assert_eq!(q.text, "Blue Ink");
    assert_eq!(q.source, Some(Site::Ex));
    assert!(q.chips.is_empty());
    assert_eq!(a.scope, koma_domain::SearchScope::Title);
    let (q, a) = koma_domain::detail_search(Site::Ex, "[Artist] Publisher", true).unwrap();
    assert_eq!(q.text, "[Artist] Publisher");
    assert_eq!(a.scope, koma_domain::SearchScope::Uploader);
    assert_eq!(
        koma_provider::advanced::compile(Site::Ex, koma_provider::Feed::Newest, &q, &a)
            .unwrap()
            .query
            .text,
        r#"uploader:"[Artist] Publisher""#
    );
    assert!(koma_domain::detail_search(Site::Ex, "local:notes", false).is_none());
    assert!(koma_domain::detail_search(Site::Local, "Book", false).is_none());
    assert!(koma_domain::detail_search(Site::Nh, "", false).is_none());
}
