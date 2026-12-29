use koma_desktop::resolution::{SHARPENS, graphics_chip};

#[test]
fn a_system_that_cannot_sharpen_offers_no_graphics_chip() {
    assert!(SHARPENS || !graphics_chip());
}
