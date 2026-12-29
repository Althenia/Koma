use koma_domain::{Advanced, CATEGORIES, Library, Query, QuickSearch, Site};

#[test]
fn all_is_unrestricted_and_each_category_can_be_selected_alone() {
    let categories = [
        ("Doujinshi", 2, "doujinshi"),
        ("Manga", 4, "MANGA"),
        ("Artist CG", 8, "artistcg"),
        ("Game CG", 16, "game-cg"),
        ("Western", 512, "western"),
        ("Non-H", 256, "non_h"),
        ("Image Set", 32, "imageset"),
        ("Cosplay", 64, "cosplay"),
        ("Asian Porn", 128, "asian porn"),
        ("Misc", 1, "misc"),
    ];
    assert_eq!(CATEGORIES, categories.map(|(name, bit, _)| (name, bit)));
    let mut filters = Advanced::default();
    for (name, bit, variant) in categories {
        assert!(filters.matches_category(""));
        assert!(filters.matches_category("unlisted"));
        assert!(!filters.category_selected(bit));
        filters.toggle_category(bit);
        assert!(filters.matches_category(name));
        assert!(filters.matches_category(variant));
        assert!(!filters.matches_category(""));
        assert!(!filters.matches_category("unlisted"));
        assert!(!filters.matches_category(&format!("{name} extra")));
        for (other, other_bit, _) in categories {
            assert_eq!(filters.category_selected(other_bit), other == name);
            assert_eq!(filters.matches_category(other), other == name);
        }
        filters.toggle_category(bit);
        assert_eq!(filters, Advanced::default());
    }
}

#[test]
fn category_union_survives_a_saved_search_and_resets_without_losing_filters() {
    let query = Query {
        text: "North Shore".into(),
        source: Some(Site::Ex),
        ..Default::default()
    };
    let mut filters = Advanced {
        min_pages: Some(3),
        ..Default::default()
    };
    for bit in [4, 2, 4, 4] {
        filters.toggle_category(bit);
    }
    let mut library = Library::default();
    library
        .store_quick(
            None,
            QuickSearch {
                name: "Coast".into(),
                query: query.clone(),
                filters,
                ..Default::default()
            },
        )
        .unwrap();
    let mut restored: Library =
        serde_json::from_slice(&serde_json::to_vec(&library).unwrap()).unwrap();
    let search = &mut restored.quick_searches[0];
    assert_eq!(search.query, query);
    assert_eq!(search.filters.excluded, 1017);
    assert!(search.filters.matches_category("Manga"));
    assert!(search.filters.matches_category("doujinshi"));
    assert!(!search.filters.matches_category("Cosplay"));
    for bit in [0, 3, 1024] {
        search.filters.toggle_category(bit);
        assert_eq!(search.filters.excluded, 1017);
    }
    for bit in [8, 16, 512, 256, 32, 64, 128, 1] {
        search.filters.toggle_category(bit);
    }
    assert_eq!(search.filters.excluded, 0);
    assert_eq!(search.filters.min_pages, Some(3));
    assert!(search.filters.matches_category("unlisted"));
}

#[test]
fn gallery_size_is_independent_of_book_length_and_site() {
    let mut old: Library = serde_json::from_str(r#"{"discovery":{"hide_history":true}}"#).unwrap();
    assert_eq!(old.discovery.books_per_page(Site::Ex), 25);
    assert_eq!(old.discovery.books_per_page(Site::Nh), 25);
    old.discovery.set_books_per_page(Site::Ex, 100);
    old.discovery.set_books_per_page(Site::Nh, 50);
    old.discovery.set_books_per_page(Site::Nh, 0);
    let saved: Library = serde_json::from_value(serde_json::to_value(old).unwrap()).unwrap();
    assert_eq!(saved.discovery.books_per_page(Site::Ex), 100);
    assert_eq!(saved.discovery.books_per_page(Site::Nh), 50);
    assert!(saved.discovery.hide_history);
}

#[test]
fn following_a_real_nhentai_tag_does_not_inherit_a_legacy_kind() {
    use koma_domain::{Inherit, Tag};
    let tag = Tag::new("category", "manga");
    let filters = Advanced {
        excluded: 1019,
        min_pages: Some(8),
        ..Default::default()
    };
    let (q, kept) = Inherit::All.follow(&Query::default(), &filters, Site::Nh, tag.clone());
    assert_eq!(q.chips, [(tag, false)]);
    assert_eq!(kept.excluded, 0);
    assert_eq!(kept.min_pages, Some(8));
}
