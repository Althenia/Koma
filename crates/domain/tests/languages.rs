use koma_domain::*;

#[test]
fn language_catalog_labels_codes_and_normalization_cover_all_21_entries() {
    assert_eq!(LANGUAGES.len(), 21);
    let expected_codes = [
        ("english", "English", "EN"),
        ("japanese", "Japanese", "JP"),
        ("chinese", "Chinese", "ZH"),
        ("korean", "Korean", "KR"),
        ("spanish", "Spanish", "ES"),
        ("french", "French", "FR"),
        ("german", "German", "DE"),
        ("russian", "Russian", "RU"),
        ("italian", "Italian", "IT"),
        ("portuguese", "Portuguese", "PT"),
        ("thai", "Thai", "TH"),
        ("vietnamese", "Vietnamese", "VI"),
        ("indonesian", "Indonesian", "ID"),
        ("polish", "Polish", "PL"),
        ("turkish", "Turkish", "TR"),
        ("dutch", "Dutch", "NL"),
        ("czech", "Czech", "CS"),
        ("hungarian", "Hungarian", "HU"),
        ("arabic", "Arabic", "AR"),
        ("textless narrative", "Textless / Speechless", "N/A"),
        ("text cleaned", "Text Cleaned", "CLN"),
    ];
    for ((slug, label), (exp_slug, exp_label, exp_code)) in
        LANGUAGES.iter().zip(expected_codes.iter())
    {
        assert_eq!(slug, exp_slug);
        assert_eq!(label, exp_label);
        assert_eq!(language_label(slug), *exp_label);
        assert_eq!(language_code(slug), *exp_code);
    }
    assert_eq!(language_code("klingon"), "");
    assert_eq!(language_label("klingon"), "klingon");

    for (raw, canonical) in [
        ("EN", "english"),
        (" eng ", "english"),
        ("JP", "japanese"),
        ("jpn", "japanese"),
        ("Ja", "japanese"),
        ("ZH", "chinese"),
        ("cn", "chinese"),
        ("KR", "korean"),
        ("ko", "korean"),
        ("ES", "spanish"),
        ("Speechless", "textless narrative"),
        ("  Text   Cleaned ", "text cleaned"),
    ] {
        assert_eq!(normalize_language(raw), canonical);
    }
    assert_eq!(language_code("speechless"), "N/A");
    assert_eq!(language_label("en"), "English");
}

#[test]
fn namespaces_presets_and_eh_page_range_guard_follow_source_rules() {
    let nh: Vec<&str> = namespaces_for(Some(Site::Nh))
        .iter()
        .map(|(s, _)| *s)
        .collect();
    assert_eq!(
        nh,
        [
            "tag",
            "artist",
            "group",
            "parody",
            "character",
            "language",
            "category"
        ]
    );
    let eh: Vec<&str> = namespaces_for(Some(Site::Eh))
        .iter()
        .map(|(s, _)| *s)
        .collect();
    let ex: Vec<&str> = namespaces_for(Some(Site::Ex))
        .iter()
        .map(|(s, _)| *s)
        .collect();
    assert_eq!(eh, ex);
    assert_eq!(
        eh,
        [
            "artist",
            "group",
            "parody",
            "character",
            "female",
            "male",
            "mixed",
            "other",
            "cosplayer",
            "location",
            "reclass",
            "uploader",
            "language",
            "temp"
        ]
    );
    assert_eq!(namespaces_for(None), namespaces_for(Some(Site::Local)));
    assert!(namespaces_for(None).iter().any(|(s, _)| *s == "tag"));
    assert!(namespaces_for(None).iter().any(|(s, _)| *s == "female"));
    assert!(namespaces_for(None).iter().any(|(s, _)| *s == "category"));

    assert_eq!(PAGE_PRESETS.len(), 5);
    assert_eq!(FAVORITE_PRESETS.len(), 6);
    assert_eq!(UPLOAD_AGE_PRESETS.len(), 6);

    assert!(valid_eh_page_range(None, None));
    assert!(valid_eh_page_range(Some(30), None));
    assert!(valid_eh_page_range(None, Some(30)));
    assert!(valid_eh_page_range(Some(30), Some(100)));
    assert!(valid_eh_page_range(Some(80), Some(100)));
    assert!(valid_eh_page_range(Some(5), Some(10)));
    assert!(!valid_eh_page_range(Some(50), Some(30)));
    assert!(!valid_eh_page_range(Some(10), Some(10)));
    assert!(!valid_eh_page_range(Some(90), Some(100)));
}

#[test]
fn advanced_language_methods_and_serde_backwards_compatibility() {
    assert_eq!(
        LanguageStatus::ALL.map(LanguageStatus::label),
        ["Any", "Original", "Translated", "Rewrite"]
    );
    let legacy_json = r#"{"language":"EN","min_pages":30}"#;
    let mut a: Advanced = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(a.language_status, LanguageStatus::Any);
    assert!(a.languages.is_empty());
    assert_eq!(a.effective_languages(), ["english"]);
    assert!(a.has_language("en"));
    assert!(a.has_language("english"));
    assert!(!a.has_language("japanese"));
    assert!(a.has_language_filter());
    assert_eq!(a.active_filter_count(), 2);

    a.toggle_language("jp");
    assert!(a.language.is_empty());
    assert_eq!(a.effective_languages(), ["english", "japanese"]);
    a.toggle_language("EN");
    assert_eq!(a.effective_languages(), ["japanese"]);
    a.language_status = LanguageStatus::Original;
    assert_eq!(a.active_filter_count(), 2);

    a.clear_languages();
    assert!(!a.has_language_filter());
    assert_eq!(a.language_status, LanguageStatus::Any);
    assert_eq!(a.active_filter_count(), 1);
}

#[test]
fn tag_namespace_ranking_labels_and_hints() {
    let order = [
        ("language", 0, "Language"),
        ("category", 1, "Category"),
        ("parody", 2, "Parody"),
        ("character", 3, "Character"),
        ("group", 4, "Group"),
        ("artist", 5, "Artist"),
        ("female", 6, "Female"),
        ("male", 7, "Male"),
        ("mixed", 8, "Mixed"),
        ("cosplayer", 9, "Cosplayer"),
        ("location", 10, "Location"),
        ("reclass", 11, "Reclass"),
        ("uploader", 12, "Uploader"),
        ("tag", 13, "Tag"),
        ("temp", 14, "Temp"),
        ("custom", 15, "Tag"),
    ];
    for (kind, rank, label) in order {
        let tag = Tag {
            kind: kind.into(),
            name: "sample".into(),
        };
        assert_eq!(tag.namespace_rank(), rank);
        assert_eq!(tag.namespace_label(), label);
    }
    let other_raw = Tag {
        kind: "other".into(),
        name: "full color".into(),
    };
    assert_eq!(other_raw.namespace_rank(), 13);
    assert_eq!(other_raw.namespace_label(), "Other");

    for name in [
        "full color",
        "story arc",
        "webtoon",
        "rough translation",
        "multi-work series",
        "sole female",
        "sole male",
        "uncensored",
        "translated",
        "rewrite",
        "textless narrative",
        "speechless",
        "text cleaned",
        "english",
        "japanese",
        "chinese",
        "korean",
        "spanish",
        "anthology",
        "tankoubon",
        "oneshot",
        "mosaic censorship",
        "full censorship",
    ] {
        let hint = Tag::new("tag", name).hint_text();
        assert!(
            hint.is_some_and(|h| !h.is_empty()),
            "missing hint for {name}"
        );
    }
    assert_eq!(Tag::new("artist", "unknown creator").hint_text(), None);
}

fn gallery(site: Site, tags: &[(&str, &str)]) -> Gallery {
    Gallery {
        site,
        url: format!("https://example.com/{site:?}"),
        title: "Sample".into(),
        cover: String::new(),
        pages: 24,
        tags: tags.iter().map(|(k, v)| Tag::new(k, v)).collect(),
    }
}

#[test]
fn gallery_language_detection_matching_and_curated_tags() {
    let eh_legacy_jp = gallery(Site::Eh, &[("artist", "koma")]);
    assert_eq!(eh_legacy_jp.effective_language(), Some("japanese"));
    assert_eq!(eh_legacy_jp.language_code(), "JP");
    assert!(!eh_legacy_jp.is_translated());
    assert!(eh_legacy_jp.matches_languages(&["japanese".into()], LanguageStatus::Original));
    assert!(!eh_legacy_jp.matches_languages(&["japanese".into()], LanguageStatus::Translated));
    assert!(!eh_legacy_jp.matches_languages(&["english".into()], LanguageStatus::Any));

    let ex_en_tl = gallery(
        Site::Ex,
        &[("language", "translated"), ("language", "english")],
    );
    assert_eq!(ex_en_tl.effective_language(), Some("english"));
    assert_eq!(ex_en_tl.language_code(), "EN");
    assert!(ex_en_tl.is_translated());
    assert!(ex_en_tl.matches_languages(&["english".into()], LanguageStatus::Translated));
    assert!(ex_en_tl.matches_languages(
        &["chinese".into(), "english".into()],
        LanguageStatus::Translated
    ));
    assert!(!ex_en_tl.matches_languages(&["english".into()], LanguageStatus::Original));

    let ex_rewrite = gallery(
        Site::Ex,
        &[("language", "english"), ("language", "rewrite")],
    );
    assert!(ex_rewrite.matches_languages(&["english".into()], LanguageStatus::Rewrite));
    assert!(!ex_rewrite.matches_languages(&["english".into()], LanguageStatus::Original));

    let nh_speechless = gallery(Site::Nh, &[("language", "speechless")]);
    assert_eq!(
        nh_speechless.effective_language(),
        Some("textless narrative")
    );
    assert_eq!(nh_speechless.language_code(), "N/A");
    assert!(
        nh_speechless.matches_languages(&["textless narrative".into()], LanguageStatus::Original)
    );

    let local_untagged = gallery(Site::Local, &[("artist", "local artist")]);
    assert_eq!(local_untagged.effective_language(), None);
    assert_eq!(local_untagged.language_code(), "");
    assert!(local_untagged.matches_languages(&[], LanguageStatus::Original));
    assert!(!local_untagged.matches_languages(&["japanese".into()], LanguageStatus::Any));

    let local_bilingual = gallery(
        Site::Local,
        &[("language", "japanese"), ("language", "english")],
    );
    assert!(local_bilingual.matches_languages(&["english".into()], LanguageStatus::Any));
    assert!(local_bilingual.matches_languages(&["japanese".into()], LanguageStatus::Any));
    assert!(!local_bilingual.matches_languages(&["korean".into()], LanguageStatus::Any));

    let rich = gallery(
        Site::Eh,
        &[
            ("language", "english"),
            ("category", "doujinshi"),
            ("uploader", "alice"),
            ("parody", "original"),
            ("tag", "full color"),
            ("female", "sole female"),
            ("artist", "mio arai"),
            ("parody", "touhou project"),
            ("character", "reimu"),
        ],
    );
    let (top3, hidden) = rich.curated_tags(3);
    assert_eq!(
        top3.iter()
            .map(|t| (t.kind.as_str(), t.name.as_str()))
            .collect::<Vec<_>>(),
        [
            ("parody", "touhou project"),
            ("artist", "mio arai"),
            ("female", "sole female"),
        ]
    );
    assert_eq!(hidden, 2);
}
