use anyhow::Result;
use koma_domain::*;
use koma_provider::{Feed, advanced::*};
use std::io::Write;

fn coast() -> Query {
    Query {
        text: "North Coast".into(),
        chips: vec![
            (Tag::new("tag", "full color"), false),
            (Tag::new("language", "japanese"), true),
        ],
        source: None,
    }
}

#[test]
fn simple_search_keeps_the_original_query_and_language_exclusions() -> Result<()> {
    for (site, expected) in [
        (
            Site::Ex,
            r#"North Coast other:"full color$" -language:japanese$"#,
        ),
        (
            Site::Nh,
            r#"North Coast tag:"full color" -language:japanese"#,
        ),
    ] {
        let request = compile(site, Feed::Newest, &coast(), &Advanced::default())?;
        assert_eq!(request.query.compile(site), expected);
        assert!(request.params.is_empty());
    }
    Ok(())
}

#[test]
fn language_aliases_are_exact_and_cannot_overwrite_an_exclusion() -> Result<()> {
    let filters = Advanced {
        language: "EN".into(),
        ..Default::default()
    };
    let mut q = coast();
    q.add(Tag::new("language", "english"), false);
    for site in Site::ALL {
        let req = compile(site, Feed::Newest, &q, &filters)?;
        assert_eq!(req.query, q);
        let conflict = Advanced {
            language: "jp".into(),
            ..Default::default()
        };
        assert!(compile(site, Feed::Newest, &q, &conflict).is_err());
    }
    Ok(())
}

#[test]
fn watched_search_preserves_all_ten_category_bits_and_independent_overrides() -> Result<()> {
    for (name, bit) in [
        ("Misc", 1),
        ("Doujinshi", 2),
        ("Manga", 4),
        ("Artist CG", 8),
        ("Game CG", 16),
        ("Image Set", 32),
        ("Cosplay", 64),
        ("Asian Porn", 128),
        ("Non-H", 256),
        ("Western", 512),
    ] {
        let category = CATEGORIES.iter().find(|(n, _)| *n == name).unwrap();
        let filters = Advanced {
            excluded: category.1,
            ..Default::default()
        };
        assert_eq!(
            compile(Site::Eh, Feed::Watched, &coast(), &filters)?.params,
            [("f_cats".into(), bit.to_string())]
        );
    }
    let filters = Advanced {
        min_pages: Some(10),
        max_pages: Some(10),
        rating: Some(5),
        torrent: true,
        expunged: true,
        ignore_language: true,
        ignore_tags: true,
        ignore_uploader: true,
        ..Default::default()
    };
    let request = compile(Site::Ex, Feed::Newest, &coast(), &filters)?;
    for (key, value) in [
        ("f_spf", "10"),
        ("f_spt", "10"),
        ("f_srdd", "5"),
        ("f_sto", "on"),
        ("f_sh", "on"),
        ("f_sfl", "on"),
        ("f_sfu", "on"),
        ("f_sft", "on"),
    ] {
        assert!(request.params.contains(&(key.into(), value.into())));
    }
    assert!(compile(Site::Nh, Feed::Newest, &coast(), &filters).is_err());
    Ok(())
}

#[test]
fn scoped_terms_and_partial_tags_do_not_weaken_exact_chips() -> Result<()> {
    for (scope, term) in [
        (SearchScope::Title, "title"),
        (SearchScope::Description, "comment"),
        (SearchScope::Tags, "tag"),
        (SearchScope::Uploader, "uploader"),
    ] {
        let filters = Advanced {
            scope,
            ..Default::default()
        };
        let request = compile(Site::Eh, Feed::Newest, &coast(), &filters)?;
        assert_eq!(
            request.query.compile(Site::Eh),
            format!(r#"{term}:"North Coast" other:"full color$" -language:japanese$"#)
        );
    }
    let mut filters = Advanced {
        scope: SearchScope::Tags,
        namespace: "artist".into(),
        exclude: true,
        ..Default::default()
    };
    assert_eq!(
        compile(Site::Ex, Feed::Newest, &coast(), &filters)?
            .query
            .text,
        r#"-artist:"North Coast""#
    );
    filters.exact = true;
    assert_eq!(
        compile(Site::Ex, Feed::Newest, &coast(), &filters)?
            .query
            .text,
        r#"-artist:"North Coast$""#
    );
    filters.namespace = "artist:malformed".into();
    assert!(compile(Site::Eh, Feed::Newest, &coast(), &filters).is_err());
    Ok(())
}

#[test]
fn weak_and_downvoted_tags_are_not_ordinary_searches() -> Result<()> {
    let mut filters = Advanced {
        scope: SearchScope::Tags,
        power: TagPower::Weak,
        ..Default::default()
    };
    let request = compile(Site::Eh, Feed::Newest, &coast(), &filters)?;
    assert_eq!(request.query.text, r#"weak:tag:"North Coast""#);
    filters.exclude = true;
    assert!(compile(Site::Eh, Feed::Newest, &coast(), &filters).is_err());
    filters.exclude = false;
    filters.power = TagPower::Downvoted;
    assert!(
        compile(Site::Eh, Feed::Newest, &coast(), &filters)?
            .params
            .contains(&("f_sdt2".into(), "on".into()))
    );
    assert!(compile(Site::Nh, Feed::Newest, &coast(), &filters).is_err());
    Ok(())
}

#[test]
fn remote_notes_stay_with_the_chosen_favorite_source() -> Result<()> {
    let filters = Advanced {
        scope: SearchScope::Notes,
        favorite_category: Some(0),
        order: SearchOrder::Favorited,
        ..Default::default()
    };
    let mut q = coast();
    assert!(compile(Site::Eh, Feed::Newest, &q, &filters).is_err());
    assert!(compile(Site::Nh, Feed::Favorites, &q, &filters).is_err());
    assert!(compile(Site::Eh, Feed::Favorites, &q, &filters).is_err());
    q.source = Some(Site::Ex);
    assert!(compile(Site::Eh, Feed::Favorites, &q, &filters).is_err());
    let req = compile(Site::Ex, Feed::Favorites, &q, &filters)?;
    assert_eq!(req.query.text, r#"favnote:"North Coast""#);
    assert!(req.params.contains(&("favcat".into(), "0".into())));
    assert!(req.params.contains(&("inline_set".into(), "fs_f".into())));
    Ok(())
}

#[test]
fn numeric_date_and_sort_use_the_nhentai_v2_vocabulary() -> Result<()> {
    for (order, value) in [
        (SearchOrder::Published, "date"),
        (SearchOrder::Popular, "popular"),
        (SearchOrder::Today, "popular-today"),
        (SearchOrder::Week, "popular-week"),
        (SearchOrder::Month, "popular-month"),
    ] {
        let filters = Advanced {
            order,
            min_pages: Some(10),
            max_pages: Some(25),
            min_favorites: Some(100),
            max_favorites: Some(500),
            newer: "7d".into(),
            older: "1d".into(),
            ..Default::default()
        };
        let req = compile(Site::Nh, Feed::Newest, &coast(), &filters)?;
        assert_eq!(
            req.query.text,
            "North Coast pages:>=10 pages:<=25 favorites:>=100 favorites:<=500 uploaded:<7d uploaded:>1d"
        );
        assert_eq!(req.params, [("sort".into(), value.into())]);
        assert!(compile(Site::Eh, Feed::Newest, &coast(), &filters).is_err());
    }
    Ok(())
}

#[test]
fn malformed_and_inverted_filters_fail_before_network_access() {
    for filters in [
        Advanced {
            excluded: 1023,
            ..Default::default()
        },
        Advanced {
            rating: Some(6),
            ..Default::default()
        },
        Advanced {
            min_pages: Some(11),
            max_pages: Some(10),
            ..Default::default()
        },
        Advanced {
            max_pages: Some(0),
            ..Default::default()
        },
        Advanced {
            newer: "1d&sort=popular".into(),
            ..Default::default()
        },
        Advanced {
            newer: "1d".into(),
            older: "7d".into(),
            ..Default::default()
        },
        Advanced {
            min_favorites: Some(8),
            max_favorites: Some(7),
            ..Default::default()
        },
    ] {
        for site in Site::ALL {
            assert!(compile(site, Feed::Newest, &coast(), &filters).is_err());
        }
    }
    assert!(
        compile(
            Site::Eh,
            Feed::Popular,
            &Query::default(),
            &Advanced {
                min_pages: Some(2),
                ..Default::default()
            }
        )
        .is_err()
    );
}

#[test]
fn exact_file_lookup_sends_only_a_digest() -> Result<()> {
    let mut f = tempfile::NamedTempFile::new()?;
    assert!(file_hash(f.path()).is_err());
    f.write_all(b"abc")?;
    let mut filters = Advanced {
        hash: file_hash(f.path())?,
        ..Default::default()
    };
    let q = Query::default();
    let req = compile(Site::Eh, Feed::Newest, &q, &filters)?;
    assert_eq!(
        req.params,
        [(
            "f_shash".into(),
            "a9993e364706816aba3e25717850c26c9cd0d89d".into()
        )]
    );
    assert!(compile(Site::Nh, Feed::Newest, &q, &filters).is_err());
    assert!(compile(Site::Eh, Feed::Watched, &q, &filters).is_err());
    filters.hash.push('!');
    assert!(compile(Site::Eh, Feed::Newest, &q, &filters).is_err());
    Ok(())
}

#[test]
fn image_lookup_keeps_only_the_hash_and_search_flags_from_a_same_source_redirect() -> Result<()> {
    let digest = "a9993e364706816aba3e25717850c26c9cd0d89d";
    let next = format!("https://exhentai.org/?f_shash={digest}&fs_similar=on&fs_exp=on");
    let filters = Advanced {
        hash: image_lookup_result(Site::Ex, &next)?,
        similar: Some(Site::Ex),
        ..Default::default()
    };
    let q = Query {
        source: Some(Site::Ex),
        ..Default::default()
    };
    let req = compile(Site::Ex, Feed::Newest, &q, &filters)?;
    assert!(req.params.contains(&("fs_similar".into(), "on".into())));
    assert!(req.params.contains(&("f_shash".into(), digest.into())));
    assert!(
        compile(
            Site::Eh,
            Feed::Newest,
            &Query {
                source: Some(Site::Eh),
                ..Default::default()
            },
            &filters
        )
        .is_err()
    );
    assert!(image_lookup_result(Site::Eh, &next).is_err());
    assert!(image_lookup_result(Site::Ex, &next.replace("https:", "http:")).is_err());
    assert!(image_lookup_result(Site::Ex, &format!("{next}&f_shash={digest}")).is_err());
    assert!(image_lookup_result(Site::Ex, "https://exhentai.org/?f_shash=invalid").is_err());
    Ok(())
}

#[test]
fn named_tabs_survive_reorder_update_rejection_and_deletion() -> Result<()> {
    let mut lib: Library =
        serde_json::from_str(r#"{"searches":[{"source":null,"chips":[],"text":"Existing"}]}"#)?;
    let mut first = QuickSearch {
        name: "  Coast  ".into(),
        query: coast(),
        filters: Advanced {
            min_pages: Some(7),
            ..Default::default()
        },
        tab: true,
        ..Default::default()
    };
    lib.store_quick(None, first.clone()).unwrap();
    first.name = "Other".into();
    assert!(lib.store_quick(None, first.clone()).is_err());
    first.filters.min_pages = Some(8);
    lib.store_quick(None, first.clone()).unwrap();
    first.name = " coast ".into();
    assert!(lib.store_quick(Some(1), first.clone()).is_err());
    first.name = "  ".into();
    assert!(lib.store_quick(Some(1), first.clone()).is_err());
    first.name = "Updated".into();
    lib.store_quick(Some(1), first.clone()).unwrap();
    assert_eq!(lib.quick_searches[0].name, "Coast");
    lib.quick_searches.swap(0, 1);
    let mut restored: Library = serde_json::from_str(&serde_json::to_string(&lib)?)?;
    assert_eq!(restored.quick_searches.remove(0), first);
    assert_eq!(restored.quick_searches[0].filters.min_pages, Some(7));
    assert_eq!(restored.searches[0].text, "Existing");
    Ok(())
}

#[test]
fn translation_update_keeps_namespaces_and_last_good_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("tags.json");
    let data = r#"{"data":[{"namespace":"artist","data":{"harbor":{"name":"<span>港口</span>"}}},{"namespace":"group","data":{"port":{"name":"港"}}}]}"#;
    let dict = Translations::install(&path, data.as_bytes())?;
    let mut q = Query {
        text: "港".into(),
        ..Default::default()
    };
    assert_eq!(
        dict.suggest(&q, true),
        [Tag::new("group", "port"), Tag::new("artist", "harbor")]
    );
    q.text = "artist:港".into();
    assert_eq!(dict.suggest(&q, true), [Tag::new("artist", "harbor")]);
    q.add(Tag::new("artist", "harbor"), false);
    assert!(dict.suggest(&q, true).is_empty());
    assert!(Translations::install(&path, br#"{"data":[]}"#).is_err());
    assert_eq!(
        Translations::load(&path)?.label(&Tag::new("artist", "harbor")),
        Some("港口")
    );
    Ok(())
}

#[test]
fn ex_keyword_categories_use_the_exclusion_mask_alongside_file_and_advanced_search() -> Result<()> {
    let q = Query {
        source: Some(Site::Ex),
        text: "Coast".into(),
        ..Default::default()
    };
    let mut filters = Advanced {
        excluded: 516,
        min_pages: Some(8),
        hash: "a".repeat(40),
        ..Default::default()
    };
    let request = compile(Site::Ex, Feed::Newest, &q, &filters)?;
    assert_eq!(request.query, q);
    assert_eq!(
        request.params,
        [
            ("f_cats".into(), "516".into()),
            ("f_spf".into(), "8".into()),
            ("f_shash".into(), "a".repeat(40))
        ]
    );
    assert!(compile(Site::Eh, Feed::Newest, &q, &filters).is_err());
    assert!(compile(Site::Ex, Feed::Watched, &q, &filters).is_err());
    assert!(compile(Site::Nh, Feed::Newest, &Query::default(), &filters).is_err());
    filters.hash.clear();
    assert!(compile(Site::Ex, Feed::Favorites, &q, &filters).is_err());
    assert!(compile(Site::Nh, Feed::Newest, &q, &filters).is_err());
    let shared = compile(Site::Nh, Feed::Newest, &Query::default(), &filters)?;
    assert_eq!(shared.query.text, "pages:>=8");
    assert!(shared.query.chips.is_empty() && shared.params.is_empty());
    let empty = Query {
        source: Some(Site::Ex),
        ..Default::default()
    };
    for feed in [Feed::Newest, Feed::Watched] {
        assert!(
            compile(Site::Ex, feed, &empty, &Advanced::default())?
                .params
                .is_empty()
        );
        let only_manga = Advanced {
            excluded: 1019,
            ..Default::default()
        };
        assert_eq!(
            compile(Site::Ex, feed, &empty, &only_manga)?.params,
            [("f_cats".into(), "1019".into())]
        );
        assert!(
            compile(
                Site::Ex,
                feed,
                &empty,
                &Advanced {
                    excluded: 1023,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
    Ok(())
}
