use koma_restore::*;

fn page() -> PageId {
    PageId::new("book-1", 3, "004.jpg")
}

fn revisions() -> Revisions {
    let mut r = Revisions {
        runtime: "runtime-1".into(),
        ..Default::default()
    };
    r.models.insert(Op::Reconstruct, "moss-v2".into());
    r.models.insert(Op::Upscale, "cugan-1".into());
    r
}

#[test]
fn steps_run_in_fixed_order_and_disabled_ones_are_skipped() {
    let mut r = Recipe::auto();
    r.deblur = Some(DeblurSettings::default());
    r.upscale = Some(UpscaleSettings { scale: Scale::X4 });
    assert_eq!(
        r.ops(),
        vec![Op::Detect, Op::Reconstruct, Op::Deblur, Op::Upscale]
    );
    r.reconstruct = None;
    assert_eq!(r.ops(), vec![Op::Detect, Op::Deblur, Op::Upscale]);
    r.deblur = Some(DeblurSettings {
        strength: 0.0,
        ..Default::default()
    });
    assert_eq!(
        r.ops(),
        vec![Op::Detect, Op::Upscale],
        "zero strength deblur is off"
    );
    assert!(Recipe::none().is_noop());
    assert!(!Recipe::detect_only().makes_pixels());
    assert_eq!(Recipe::detect_only().ops(), vec![Op::Detect]);
}

#[test]
fn auto_preset_detects_and_reconstructs_and_leaves_deblur_and_upscaling_off() {
    // No published quality model gates deblur yet, so Auto never deblurs: a sharp page
    // under Auto keeps every byte outside the accepted mask.
    let r = Recipe::auto();
    assert_eq!(r.preset, Preset::Auto);
    assert_eq!(r.ops(), vec![Op::Detect, Op::Reconstruct]);
    assert!(r.deblur.is_none());
    assert!(r.upscale.is_none());
    assert!(r.validate().is_ok());
}

#[test]
fn out_of_range_settings_are_refused() {
    let mut r = Recipe::auto();
    r.deblur = Some(DeblurSettings {
        strength: 1.5,
        ..Default::default()
    });
    assert!(r.validate().is_err());
    let mut r = Recipe::auto();
    r.detect = Some(DetectSettings {
        auto: 0.4,
        review: 0.6,
    });
    assert!(r.validate().is_err());
    let mut r = Recipe::auto();
    r.reconstruct = Some(ReconstructSettings {
        steps: 0,
        ..Default::default()
    });
    assert!(r.validate().is_err());
}

#[test]
fn keys_change_with_everything_that_changes_pixels() {
    let r = Recipe::auto();
    let mask = Mask::from_rect(100, 100, Rect::new(10, 10, 10, 10));
    let base = VariantKey::new("aa", &page(), &r, Some(&mask), &revisions()).id();
    assert_eq!(base.len(), 64);
    assert_eq!(
        base,
        VariantKey::new("aa", &page(), &r, Some(&mask), &revisions()).id(),
        "stable"
    );

    assert_ne!(
        base,
        VariantKey::new("bb", &page(), &r, Some(&mask), &revisions()).id(),
        "source"
    );
    assert_ne!(
        base,
        VariantKey::new(
            "aa",
            &PageId::new("book-1", 4, "005.jpg"),
            &r,
            Some(&mask),
            &revisions()
        )
        .id(),
        "page"
    );
    let other = Mask::from_rect(100, 100, Rect::new(10, 10, 11, 10));
    assert_ne!(
        base,
        VariantKey::new("aa", &page(), &r, Some(&other), &revisions()).id(),
        "mask"
    );
    assert_ne!(
        base,
        VariantKey::new("aa", &page(), &r.with_seed(7), Some(&mask), &revisions()).id(),
        "seed"
    );
    let mut deblur = r.clone();
    deblur.deblur = Some(DeblurSettings {
        strength: 0.5,
        ..Default::default()
    });
    assert_ne!(
        base,
        VariantKey::new("aa", &page(), &deblur, Some(&mask), &revisions()).id(),
        "settings"
    );
    let mut moss = revisions();
    moss.models.insert(Op::Reconstruct, "moss-v3".into());
    assert_ne!(
        base,
        VariantKey::new("aa", &page(), &r, Some(&mask), &moss).id(),
        "model revision"
    );
    let mut runtime = revisions();
    runtime.runtime = "runtime-2".into();
    assert_ne!(
        base,
        VariantKey::new("aa", &page(), &r, Some(&mask), &runtime).id(),
        "runtime revision"
    );
}

#[test]
fn keys_ignore_what_does_not_change_pixels() {
    let r = Recipe::auto();
    let mask = Mask::from_rect(100, 100, Rect::new(10, 10, 10, 10));
    let base = VariantKey::new("aa", &page(), &r, Some(&mask), &revisions()).id();
    // The upscale model is not used by this recipe.
    let mut up = revisions();
    up.models.insert(Op::Upscale, "cugan-2".into());
    assert_eq!(
        base,
        VariantKey::new("aa", &page(), &r, Some(&mask), &up).id()
    );
    // The preset label is not a setting.
    let mut custom = r.clone();
    custom.preset = Preset::Custom;
    assert_eq!(
        base,
        VariantKey::new("aa", &page(), &custom, Some(&mask), &revisions()).id()
    );
    // Without reconstruction neither the mask nor the seed matter, while the runtime revision
    // still enters the key for model-backed steps like deblur.
    let mut plain = Recipe::none();
    plain.deblur = Some(DeblurSettings::default());
    let a = VariantKey::new("aa", &page(), &plain, Some(&mask), &revisions()).id();
    assert_eq!(
        a,
        VariantKey::new("aa", &page(), &plain, None, &revisions()).id()
    );
    let mut rt = revisions();
    rt.runtime = "runtime-9".into();
    assert_ne!(a, VariantKey::new("aa", &page(), &plain, None, &rt).id());
    let mut deblur_rev = revisions();
    deblur_rev
        .models
        .insert(Op::Deblur, "restormer-motion:abc".into());
    assert_ne!(
        a,
        VariantKey::new("aa", &page(), &plain, None, &deblur_rev).id()
    );
}

#[test]
fn book_overrides_win_over_the_default_and_can_be_cleared() {
    let mut d = Defaults::default();
    assert_eq!(d.for_book("b"), &Recipe::auto());
    let mut r = Recipe::detect_only();
    r.upscale = Some(UpscaleSettings { scale: Scale::X2 });
    d.set_book("b", r.clone());
    assert_eq!(d.for_book("b"), &r);
    assert_eq!(d.for_book("c"), &Recipe::auto());
    let back: Defaults = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
    d.clear_book("b");
    assert_eq!(d.for_book("b"), &Recipe::auto());
    d.set_book("b", Recipe::auto());
    assert!(
        d.books.is_empty(),
        "an override equal to the default is not stored"
    );
}
