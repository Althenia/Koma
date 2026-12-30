use koma_restore::tile::{Blender, TilePlan, upscale};
use koma_restore::*;

fn nearest(r: &Raster, k: u32) -> Raster {
    let mut out = Raster::new(r.width * k, r.height * k, r.layout);
    for y in 0..out.height {
        for x in 0..out.width {
            out.pixel_mut(x, y).copy_from_slice(r.pixel(x / k, y / k));
        }
    }
    out
}

#[test]
fn tiles_cover_the_page_with_the_requested_overlap() {
    let p = TilePlan::new(1000, 700, 256, 32).unwrap();
    let mut covered = vec![false; 1000 * 700];
    for t in &p.tiles {
        assert!(t.right() <= 1000 && t.bottom() <= 700 && t.width <= 256 && t.height <= 256);
        for y in t.y..t.bottom() {
            for x in t.x..t.right() {
                covered[(y * 1000 + x) as usize] = true;
            }
        }
    }
    assert!(covered.iter().all(|c| *c));
    assert!(
        TilePlan::new(100, 100, 64, 40).is_err(),
        "overlap must stay under half a tile"
    );
    assert_eq!(
        TilePlan::new(50, 40, 256, 32).unwrap().tiles,
        vec![Rect::new(0, 0, 50, 40)]
    );
}

#[test]
fn tiled_output_equals_whole_page_output_for_both_scales() {
    let page = synth::page(3, 700, 520, true)
        .canvas
        .to_raster(Layout::Rgba);
    for k in [2, 4] {
        let tiled = upscale(&page, k, 192, 24, |t| Ok(nearest(t, k))).unwrap();
        assert_eq!(
            tiled,
            nearest(&page, k),
            "{k}×: blending identical overlaps is exact"
        );
    }
}

#[test]
fn overlaps_blend_without_a_visible_seam() {
    // Each tile is offset by its own brightness, like a model reacting to different context.
    let page = Raster::filled(600, 300, Layout::Gray, &[100]);
    let mut i = 0u8;
    let out = upscale(&page, 2, 200, 40, |t| {
        i += 1;
        let mut o = nearest(t, 2);
        o.data.iter_mut().for_each(|v| *v = v.saturating_add(i * 6));
        Ok(o)
    })
    .unwrap();
    let row = 150u32;
    let max_step = (1..out.width)
        .map(|x| (out.pixel(x, row)[0] as i32 - out.pixel(x - 1, row)[0] as i32).abs())
        .max()
        .unwrap();
    assert!(
        max_step <= 1,
        "largest step between neighbours is {max_step}"
    );
}

#[test]
fn tiles_must_arrive_in_order_and_at_the_right_size() {
    let plan = TilePlan::new(300, 300, 128, 16).unwrap();
    let mut b = Blender::new(&plan, 2, Layout::Gray).unwrap();
    let t0 = Raster::new(
        plan.tiles[0].width * 2,
        plan.tiles[0].height * 2,
        Layout::Gray,
    );
    assert!(b.add(1, &t0).is_err());
    assert!(b.add(0, &Raster::new(10, 10, Layout::Gray)).is_err());
    assert!(b.add(0, &t0).is_ok());
    assert!(b.finish().is_err(), "an unfinished blend is not a result");
}

#[test]
fn blending_memory_is_bounded_by_one_band_of_tiles() {
    let plan = TilePlan::new(2400, 3400, 512, 32).unwrap();
    let band = plan.band_samples(4, 1);
    let page = (2400 * 4) as usize * (3400 * 4) as usize;
    assert!(band * 5 < page, "band {band} vs page {page}");
}
