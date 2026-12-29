use koma_desktop::profile::Profile;
use serde_json::{Value, json};
use std::fs;

#[test]
fn reopening_keeps_the_chosen_screen_and_private_display_options() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("library.json");
    let options = json!({"schema":2,"dark":true,"manual_theme":true,"dark_accent":2229350,"light_accent":4346416,"no_images":true,"whole_covers":true,"show_sensitive":false,"window_size":[960,720],"window_position":[-1010,190],"display_uuid":"c380040a-1a0a-11e8-9e4e-cb1e33bbd133","fullscreen":true,"edge_swipe":true,"confirm_exit":true});
    fs::write(&file, options.to_string()).unwrap();
    let saved = Profile::load(&file).unwrap();
    Profile::save(&file, &saved).unwrap();
    let read: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for (key, expected) in options.as_object().unwrap() {
        assert_eq!(&read[key], expected, "{key}");
    }
}

#[test]
fn legacy_color_is_an_explicit_override_and_unset_profiles_follow_windows() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("library.json");
    for dark in [Some(true), Some(false), None] {
        let value = dark.map_or_else(|| json!({}), |v| json!({"dark":v}));
        fs::write(&file, value.to_string()).unwrap();
        let saved = Profile::load(&file).unwrap();
        assert_eq!(saved.dark, dark.unwrap_or(false));
        Profile::save(&file, &saved).unwrap();
        let read: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(read["manual_theme"], dark.is_some());
        assert_eq!(read["show_sensitive"], false);
    }
}

#[test]
fn restore_keeps_the_window_inside_the_current_work_area() {
    use koma_desktop::theme::placement;
    let area = (-1440, 40, 1440, 860);
    assert_eq!(
        placement(Some((-1300, 90)), (960, 710), area),
        (-1300, 90, 960, 710)
    );
    assert_eq!(
        placement(Some((2200, -180)), (960, 710), area),
        (-960, 40, 960, 710)
    );
    assert_eq!(placement(None, (800, 440), area), (-1120, 250, 800, 440));
    assert_eq!(
        placement(Some((i32::MIN, i32::MAX)), (u32::MAX, 0), area),
        (-1440, 540, 1440, 360)
    );
    assert_eq!(
        placement(None, (1200, 820), (0, 0, 600, 320)),
        (0, 0, 600, 320)
    );
}

#[test]
fn masked_images_require_a_deliberate_choice_and_no_images_has_priority() {
    use koma_domain::{Gallery, ImageAccess, Library, Site, Tag};
    let mut lib = Library::default();
    let mut book = Gallery {
        title: "A field guide".into(),
        site: Site::Ex,
        url: "https://exhentai.org/g/1/bb/".into(),
        cover: String::new(),
        pages: 8,
        tags: vec![Tag::new("artist", "gore")],
    };
    assert_eq!(lib.image_access(&book, 0, false), ImageAccess::Open);
    book.tags.push(Tag::new("other", "gore"));
    assert_eq!(lib.image_access(&book, 0, false), ImageAccess::Warn);
    assert_eq!(lib.image_access(&book, 3, false), ImageAccess::Warn);
    assert_eq!(lib.image_access(&book, 3, true), ImageAccess::Open);
    lib.show_sensitive = true;
    assert_eq!(lib.image_access(&book, 4, false), ImageAccess::Open);
    lib.hide_covers = true;
    assert_eq!(lib.image_access(&book, 0, true), ImageAccess::Hidden);
    assert_eq!(lib.image_access(&book, 4, false), ImageAccess::Open);
    lib.no_images = true;
    assert_eq!(lib.image_access(&book, 4, true), ImageAccess::Hidden);
}

#[test]
fn only_control_labels_change_with_the_language() {
    use koma_desktop::{caption::Caption, locale::Locale};
    let data = "Home".to_string();
    assert_eq!("Home".in_language(Locale::SimplifiedChinese), "首页");
    assert_eq!((&data).in_language(Locale::SimplifiedChinese), "Home");
    assert_eq!(data.in_language(Locale::SimplifiedChinese), "Home");
    assert_eq!("Unknown".in_language(Locale::Russian), "Unknown");
}

#[test]
fn local_and_connected_enhancement_are_independent_and_default_off() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("library.json");
    let mut lib = Profile::load(&path).unwrap();
    assert!(!lib.reader.enhance_offline && !lib.reader.enhance_online);
    lib.reader.enhance_offline = true;
    lib.reader.model_variant = "anime".into();
    lib.reader.model_scale = 4;
    lib.reader.model_directory = "D:\\Models".into();
    Profile::save(&path, &lib).unwrap();
    let options = Profile::load(&path).unwrap().reader;
    assert!(!options.enhance_online && options.enhance_offline);
    assert_eq!(
        (
            options.model_variant.as_str(),
            options.model_scale,
            options.model_directory.as_str()
        ),
        ("anime", 4, "D:\\Models")
    );
}
