use koma_desktop::restore::Feature;
use koma_desktop::restore_plan::{
    Step, TYPICAL, Target, detect_only, effective, estimate, export_name, features, installable,
    runnable, seed, set_local, set_scale, set_seed, set_strength, strength, toggle,
};
use koma_restore::{Op, Preset, Recipe, Scale, Scope};

#[test]
fn a_target_names_pages_inside_the_book_in_reading_order() {
    assert_eq!(Target::Page(3).pages(10), vec![3]);
    assert!(Target::Page(0).pages(10).is_empty());
    assert!(Target::Page(11).pages(10).is_empty());
    assert_eq!(Target::Range(12, 9).pages(10), vec![9, 10]);
    assert_eq!(Target::Range(0, 2).pages(10), vec![1, 2]);
    assert_eq!(Target::Book.pages(4), vec![1, 2, 3, 4]);
    assert_eq!(Target::Books(vec!["a".into()]).pages(2), vec![1, 2]);
    assert!(Target::Book.pages(0).is_empty());
    assert_eq!(Target::Range(18, 12).settled(39), Target::Range(12, 18));
    assert_eq!(Target::Range(7, 7).settled(39), Target::Page(7));
    assert_eq!(Target::Range(30, 90).settled(39), Target::Range(30, 39));
}

#[test]
fn auto_is_one_recipe_and_any_change_makes_it_custom_until_it_matches_again() {
    let auto = Recipe::auto();
    assert_eq!(auto.preset, Preset::Auto);
    let enlarged = toggle(&auto, Step::Upscale, true);
    assert_eq!(enlarged.preset, Preset::Custom);
    assert!(enlarged.enabled(Op::Upscale));
    let back = toggle(&enlarged, Step::Upscale, false);
    assert_eq!(back, auto, "turning the change back is Auto again");
}

#[test]
fn rebuilding_needs_mosaics_found_and_finding_alone_changes_no_pixels() {
    let nothing = Recipe::none();
    let rebuild = toggle(&nothing, Step::Reconstruct, true);
    assert!(
        rebuild.enabled(Op::Detect),
        "rebuilding switches finding on"
    );
    let stopped = toggle(&rebuild, Step::Detect, false);
    assert!(
        !stopped.enabled(Op::Reconstruct),
        "no finding, no rebuilding"
    );
    let only = toggle(&nothing, Step::Detect, true);
    assert!(detect_only(&only));
    assert!(!detect_only(&Recipe::auto()));
    assert!(!detect_only(&nothing));
    let deblur_only = toggle(&nothing, Step::Deblur, true);
    assert_eq!(
        deblur_only.ops(),
        vec![Op::Deblur],
        "deblur stays independent"
    );
    let upscale_only = toggle(&nothing, Step::Upscale, true);
    assert_eq!(
        upscale_only.ops(),
        vec![Op::Upscale],
        "upscale stays independent"
    );
}

#[test]
fn the_effective_recipe_lists_steps_in_their_fixed_order() {
    let all = set_scale(
        &toggle(
            &toggle(&Recipe::auto(), Step::Deblur, true),
            Step::Upscale,
            true,
        ),
        Scale::X4,
    );
    assert_eq!(
        effective(&all),
        vec!["Find", "Rebuild", "Deblur", "Enlarge 4×"]
    );
    assert_eq!(effective(&Recipe::auto()), vec!["Find", "Rebuild"]);
    assert!(effective(&Recipe::none()).is_empty());
}

#[test]
fn deblur_strength_and_scope_and_seed_are_kept_within_range() {
    let r = set_strength(&Recipe::auto(), 30);
    assert_eq!(strength(&r), 10);
    let r = set_strength(&r, -4);
    assert_eq!(strength(&r), 1);
    assert_eq!(set_local(&r, false).deblur.unwrap().scope, Scope::Global);
    assert_eq!(set_local(&r, true).deblur.unwrap().scope, Scope::Local);
    assert_eq!(set_seed(&r, 2207).seed(), 2207);
    assert_eq!(seed(" 2207 "), Some(2207));
    assert_eq!(seed("dice"), None);
    assert_eq!(seed(""), None);
    // A disabled deblur switched back on gets a visible strength again.
    let mut off = toggle(&Recipe::auto(), Step::Deblur, true);
    off.deblur.as_mut().unwrap().strength = 0.;
    assert!(toggle(&off, Step::Deblur, true).enabled(Op::Deblur));
}

#[test]
fn storage_grows_with_the_square_of_the_scale_and_detection_alone_needs_none() {
    let pages = [(1000, 1500), (1000, 1500)];
    let plain = estimate(&Recipe::auto(), pages);
    assert_eq!(plain, 3_000_000);
    let x2 = estimate(&toggle(&Recipe::auto(), Step::Upscale, true), pages);
    assert_eq!(x2, 4 * plain);
    let x4 = estimate(&set_scale(&Recipe::auto(), Scale::X4), pages);
    assert_eq!(x4, 16 * plain);
    assert_eq!(estimate(&Recipe::detect_only(), pages), 0);
    assert_eq!(estimate(&Recipe::auto(), []), 0);
    assert!(estimate(&Recipe::auto(), [TYPICAL]) > 2_000_000);
}

#[test]
fn an_export_is_named_after_the_book_without_characters_disks_refuse() {
    assert_eq!(export_name("Night Train"), "Night Train");
    assert_eq!(
        export_name("Paper: Cranes / Vol. 2?"),
        "Paper Cranes Vol. 2"
    );
    assert_eq!(export_name("  ..Low\tTide..  "), "Low Tide");
    assert_eq!(export_name("<>|*"), "Book");
    assert_eq!(export_name(""), "Book");
    assert_eq!(export_name(&"a".repeat(200)).chars().count(), 80);
}

#[test]
fn a_computer_that_cannot_rebuild_still_finds_mosaics_and_never_installs_the_rebuilder() {
    let auto = Recipe::auto();
    assert_eq!(features(&auto), vec![Feature::Detect, Feature::Decensor]);
    let here = runnable(&auto, false);
    assert!(here.enabled(Op::Detect) && !here.enabled(Op::Reconstruct));
    assert_eq!(here.enabled(Op::Deblur), auto.enabled(Op::Deblur));
    assert_eq!(features(&here), vec![Feature::Detect]);
    assert_eq!(runnable(&auto, true), auto);

    let deblur_only = toggle(&Recipe::none(), Step::Deblur, true);
    assert_eq!(features(&deblur_only), vec![Feature::Deblur]);
    let upscale_only = toggle(&Recipe::none(), Step::Upscale, true);
    assert_eq!(features(&upscale_only), vec![Feature::Upscale]);

    let all = [
        Feature::Detect,
        Feature::Decensor,
        Feature::Deblur,
        Feature::Upscale,
    ];
    assert_eq!(
        installable(&all, false),
        vec![Feature::Detect, Feature::Deblur, Feature::Upscale]
    );
    assert_eq!(installable(&all, true), all.to_vec());
    assert!(installable(&[Feature::Decensor], false).is_empty());
    let only = Recipe::detect_only();
    assert_eq!(runnable(&only, false), only);
}
