use koma_restore::*;

fn region(id: u32, rect: Rect, review: Review) -> Region {
    Region {
        id,
        class: "mosaic".into(),
        bounds: rect,
        score: 0.9,
        cell: 12.0,
        mask: Mask::from_rect(200, 100, rect),
        review,
    }
}

#[test]
fn a_region_saved_without_a_class_reads_back_as_a_mosaic() {
    // Results saved before regions carried a class hold mosaics only.
    let saved = region(0, Rect::new(10, 10, 30, 20), Review::Auto);
    let mut value: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    assert!(value.get("class").is_some(), "the class is saved");
    value.as_object_mut().unwrap().remove("class");
    let back: Region = serde_json::from_value(value).unwrap();
    assert_eq!(back.class, "mosaic");
    assert_eq!(back.censor(), Some(Censor::Mosaic));
    assert_eq!(back, saved);
}

#[test]
fn an_unrecognised_class_is_kept_and_not_guessed() {
    let mut r = region(0, Rect::new(10, 10, 30, 20), Review::Auto);
    r.class = "whiteout".into();
    assert_eq!(r.censor(), None);
    let back: Region = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
    assert_eq!(back.class, "whiteout");
    assert_eq!(back.censor(), None);
}

#[test]
fn masks_round_trip_through_json_with_the_same_pixels() {
    let mut m = Mask::from_rect(200, 100, Rect::new(10, 10, 30, 20));
    m.paint(
        &Shape::Brush {
            points: vec![(100, 50), (140, 60)],
            radius: 6,
        },
        true,
    );
    m.paint(&Shape::Rect(Rect::new(15, 15, 5, 5)), false);
    let back: Mask = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
    assert_eq!(back, m);
    assert_eq!(back.digest(), m.digest());
    assert!(!back.get(16, 16) && back.get(10, 10) && back.get(120, 55));
}

#[test]
fn digest_depends_on_pixels_not_on_storage() {
    let a = Mask::from_rect(200, 100, Rect::new(10, 10, 30, 20));
    let mut b = Mask::from_rect(200, 100, Rect::new(0, 0, 200, 100));
    b.paint(&Shape::Rect(Rect::new(0, 0, 200, 100)), false);
    b.union_with(&a);
    assert_eq!(a.digest(), b.digest());
    let mut c = a.clone();
    c.paint(&Shape::Rect(Rect::new(39, 29, 1, 1)), false);
    assert_ne!(a.digest(), c.digest());
}

#[test]
fn empty_masks_have_no_bounds_and_agree() {
    let m = Mask::empty(50, 50);
    assert!(m.is_empty());
    assert_eq!(m.bounds(), None);
    assert_eq!(m.area(), 0);
    assert_eq!(m.iou(&Mask::empty(50, 50)), 1.0);
}

#[test]
fn dilate_grows_by_euclidean_distance_inside_the_page() {
    let mut m = Mask::from_rect(100, 100, Rect::new(50, 50, 1, 1));
    m.dilate(5);
    assert!(m.get(55, 50) && m.get(50, 45) && m.get(53, 54));
    assert!(!m.get(56, 50) && !m.get(55, 55));
    let mut edge = Mask::from_rect(100, 100, Rect::new(0, 0, 3, 3));
    edge.dilate(4);
    assert_eq!(edge.bounds(), Some(Rect::new(0, 0, 7, 7)));
}

#[test]
fn edits_apply_in_order_and_undo_and_redo() {
    let detected = vec![
        region(1, Rect::new(10, 10, 20, 20), Review::Auto),
        region(2, Rect::new(100, 10, 20, 20), Review::Pending),
    ];
    let mut pm = PageMasks::new(200, 100, detected);
    assert_eq!(
        pm.accepted().area(),
        400,
        "only the confident region at first"
    );
    assert_eq!(pm.pending().len(), 1);

    assert!(pm.edit(MaskEdit::Include(2)));
    assert_eq!(pm.accepted().area(), 800);
    assert!(pm.pending().is_empty());

    assert!(pm.edit(MaskEdit::Erase(Shape::Rect(Rect::new(10, 10, 10, 20)))));
    assert_eq!(pm.accepted().area(), 600);

    assert!(pm.edit(MaskEdit::Add(Shape::Rect(Rect::new(150, 60, 10, 10)))));
    assert_eq!(pm.accepted().area(), 700);

    assert!(pm.edit(MaskEdit::Exclude(1)));
    assert_eq!(pm.accepted().area(), 500);
    assert_eq!(pm.regions()[0].review, Review::Rejected);

    assert!(pm.edit(MaskEdit::Expand(1)));
    assert!(pm.accepted().area() > 500);

    assert!(pm.undo());
    assert_eq!(pm.accepted().area(), 500);
    assert!(pm.undo());
    assert_eq!(pm.accepted().area(), 700);
    assert!(pm.redo());
    assert_eq!(pm.accepted().area(), 500);
    // A new edit drops the redo history.
    assert!(pm.edit(MaskEdit::Erase(Shape::Rect(Rect::new(150, 60, 10, 10)))));
    assert!(!pm.can_redo());
    while pm.undo() {}
    assert_eq!(
        pm.accepted().area(),
        400,
        "undoing everything returns to detection"
    );
    assert!(!pm.undo(), "nothing more to undo");
}

#[test]
fn edits_naming_unknown_regions_are_refused() {
    let mut pm = PageMasks::new(200, 100, vec![]);
    assert!(!pm.edit(MaskEdit::Exclude(9)));
    assert!(!pm.edit(MaskEdit::Include(9)));
    assert!(!pm.can_undo());
    assert!(pm.nothing_accepted());
}

#[test]
fn page_masks_persist_with_their_edits() {
    let mut pm = PageMasks::new(
        200,
        100,
        vec![region(1, Rect::new(10, 10, 20, 20), Review::Pending)],
    );
    pm.edit(MaskEdit::Include(1));
    pm.edit(MaskEdit::Add(Shape::Brush {
        points: vec![(80, 80)],
        radius: 3,
    }));
    let back: PageMasks = serde_json::from_str(&serde_json::to_string(&pm).unwrap()).unwrap();
    assert_eq!(back.accepted(), pm.accepted());
    assert_eq!(back.edits.len(), 2);
}

#[test]
fn excluding_every_region_leaves_nothing_to_reconstruct() {
    let mut pm = PageMasks::new(
        200,
        100,
        vec![region(1, Rect::new(10, 10, 20, 20), Review::Auto)],
    );
    assert!(!pm.nothing_accepted());
    pm.edit(MaskEdit::Exclude(1));
    assert!(pm.nothing_accepted());
}
