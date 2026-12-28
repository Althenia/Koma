use anyhow::Result;
use koma_domain::*;
use koma_provider::{Feed, advanced::*};

#[test]
fn eh_and_ex_single_language_and_auto_f_sfl_without_duplicates() -> Result<()> {
    for site in [Site::Eh, Site::Ex] {
        let filters = Advanced {
            languages: vec!["english".into()],
            ..Default::default()
        };
        let req = compile(site, Feed::Newest, &Query::default(), &filters)?;
        assert_eq!(req.query.compile(site), "language:english$");
        assert_eq!(req.params.iter().filter(|(k, _)| k == "f_sfl").count(), 1);
        assert!(req.params.contains(&("f_sfl".into(), "on".into())));

        let dedup = Advanced {
            languages: vec!["english".into()],
            ignore_language: true,
            ..Default::default()
        };
        let req_dedup = compile(site, Feed::Newest, &Query::default(), &dedup)?;
        assert_eq!(
            req_dedup
                .params
                .iter()
                .filter(|(k, _)| k == "f_sfl")
                .count(),
            1
        );

        let textless = Advanced {
            languages: vec!["speechless".into()],
            ..Default::default()
        };
        let req_tl = compile(site, Feed::Newest, &Query::default(), &textless)?;
        assert_eq!(
            req_tl.query.compile(site),
            r#"language:"textless narrative$""#
        );
        assert!(req_tl.params.contains(&("f_sfl".into(), "on".into())));

        let fav_req = compile(site, Feed::Favorites, &Query::default(), &filters)?;
        assert!(!fav_req.params.iter().any(|(k, _)| k == "f_sfl"));
        assert!(fav_req.params.contains(&("st".into(), "on".into())));
    }
    Ok(())
}

#[test]
fn eh_and_ex_multi_language_or_respects_five_inclusion_budget() -> Result<()> {
    let multi = Advanced {
        languages: vec!["english".into(), "chinese".into()],
        ..Default::default()
    };
    let req = compile(Site::Eh, Feed::Newest, &Query::default(), &multi)?;
    assert!(req.query.chips.is_empty());
    assert_eq!(
        req.query.compile(Site::Eh),
        "~language:english$ ~language:chinese$"
    );
    assert!(req.params.contains(&("f_sfl".into(), "on".into())));

    let multi_space = Advanced {
        languages: vec!["english".into(), "textless narrative".into()],
        ..Default::default()
    };
    let req_space = compile(Site::Ex, Feed::Newest, &Query::default(), &multi_space)?;
    assert_eq!(
        req_space.query.compile(Site::Ex),
        r#"~language:english$ ~language:"textless narrative$""#
    );

    let mut heavy = Query::default();
    for i in 1..=4 {
        heavy.add(Tag::new("female", &format!("tag{i}")), false);
    }
    let over_budget = compile(Site::Eh, Feed::Newest, &heavy, &multi)?;
    assert!(over_budget.query.text.is_empty());
    assert_eq!(over_budget.query.chips.len(), 4);
    assert!(over_budget.params.contains(&("f_sfl".into(), "on".into())));

    let mut at_budget = Query::default();
    for i in 1..=3 {
        at_budget.add(Tag::new("female", &format!("tag{i}")), false);
    }
    let fits = compile(Site::Eh, Feed::Newest, &at_budget, &multi)?;
    assert_eq!(fits.query.text, "~language:english$ ~language:chinese$");
    Ok(())
}

#[test]
fn eh_and_ex_language_status_and_pure_exclusion_guard() -> Result<()> {
    let jp_orig = Advanced {
        languages: vec!["japanese".into()],
        language_status: LanguageStatus::Original,
        ..Default::default()
    };
    let req = compile(Site::Eh, Feed::Newest, &Query::default(), &jp_orig)?;
    assert_eq!(
        req.query.compile(Site::Eh),
        "language:japanese$ -language:translated$"
    );
    assert!(req.params.contains(&("f_sfl".into(), "on".into())));

    let pure_orig = Advanced {
        language_status: LanguageStatus::Original,
        ..Default::default()
    };
    let pure_req = compile(Site::Eh, Feed::Newest, &Query::default(), &pure_orig)?;
    assert_eq!(pure_req.query.compile(Site::Eh), "");
    assert!(pure_req.params.contains(&("f_sfl".into(), "on".into())));

    let with_term = Query {
        text: "harbor".into(),
        ..Default::default()
    };
    let orig_with_term = compile(Site::Ex, Feed::Newest, &with_term, &pure_orig)?;
    assert_eq!(
        orig_with_term.query.compile(Site::Ex),
        "harbor -language:translated$"
    );

    let translated = Advanced {
        languages: vec!["english".into()],
        language_status: LanguageStatus::Translated,
        ..Default::default()
    };
    assert_eq!(
        compile(Site::Eh, Feed::Newest, &Query::default(), &translated)?
            .query
            .compile(Site::Eh),
        "language:english$ language:translated$"
    );

    let rewrite = Advanced {
        languages: vec!["english".into()],
        language_status: LanguageStatus::Rewrite,
        ..Default::default()
    };
    assert_eq!(
        compile(Site::Ex, Feed::Newest, &Query::default(), &rewrite)?
            .query
            .compile(Site::Ex),
        "language:english$ language:rewrite$"
    );
    Ok(())
}

#[test]
fn nhentai_single_multi_language_mapping_and_rewrite_rejection() -> Result<()> {
    let textless = Advanced {
        languages: vec!["textless narrative".into()],
        ..Default::default()
    };
    let req = compile(Site::Nh, Feed::Newest, &Query::default(), &textless)?;
    assert_eq!(req.query.compile(Site::Nh), "language:speechless");
    assert!(req.params.is_empty());

    let multi = Advanced {
        languages: vec!["english".into(), "japanese".into()],
        language_status: LanguageStatus::Translated,
        ..Default::default()
    };
    let req_multi = compile(Site::Nh, Feed::Newest, &Query::default(), &multi)?;
    assert_eq!(req_multi.query.compile(Site::Nh), "language:translated");

    let multi_orig = Advanced {
        languages: vec!["english".into(), "japanese".into()],
        language_status: LanguageStatus::Original,
        ..Default::default()
    };
    let req_orig = compile(Site::Nh, Feed::Newest, &Query::default(), &multi_orig)?;
    assert_eq!(req_orig.query.compile(Site::Nh), "-language:translated");

    let rewrite = Advanced {
        language_status: LanguageStatus::Rewrite,
        ..Default::default()
    };
    let err = compile(Site::Nh, Feed::Newest, &Query::default(), &rewrite)
        .unwrap_err()
        .to_string();
    assert_eq!(err, "nhentai does not support Rewrite language status.");

    let bad = Advanced {
        languages: vec!["english123".into()],
        ..Default::default()
    };
    assert!(compile(Site::Eh, Feed::Newest, &Query::default(), &bad).is_err());
    Ok(())
}
