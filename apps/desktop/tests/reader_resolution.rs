use anyhow::Result;
use koma_desktop::resolution::{Enhancement, Model, Variant, auto_enhance, enhanced_size};
use koma_domain::Library;
use std::fs;

#[test]
fn import_never_executes_or_overwrites_unknown_models() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("super-resolution-10.onnx");
    assert!(Model::open(&path).is_err());
    for data in [
        b"version https://git-lfs.github.com/spec/v1".to_vec(),
        vec![0; 240_078],
        vec![0; 240_079],
    ] {
        fs::write(&path, &data)?;
        assert!(Model::open(&path).is_err());
        assert_eq!(fs::read(&path)?, data);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    }
    Ok(())
}

#[test]
fn model_scale_is_exact_even_for_partial_tiles_and_rejects_oversized_output() {
    assert_eq!(enhanced_size(1, 1), Some((3, 3)));
    assert_eq!(enhanced_size(225, 447), Some((675, 1341)));
    assert_eq!(enhanced_size(1024, 1536), Some((3072, 4608)));
    assert_eq!(enhanced_size(0, 1), None);
    assert_eq!(enhanced_size(1920, 1920), None);
    assert_eq!(enhanced_size(12, u32::MAX), None);
}

#[test]
fn canceling_processing_preserves_the_last_complete_image_and_rejects_late_results() {
    let mut pages = Enhancement::default();
    let first = pages.start(17).unwrap();
    assert!(pages.start(17).is_none());
    assert_eq!(pages.finish(&first, Some(vec![1])), None);
    assert_eq!(pages.processed(17), Some(&vec![1]));
    assert_eq!(pages.processed(18), None);
    let next = pages.start(18).unwrap();
    pages.cancel();
    assert!(next.canceled());
    pages.finish(&next, Some(vec![2]));
    assert_eq!(pages.processed(18), None);
    let retry = pages.start(18).unwrap();
    pages.finish(&next, Some(vec![2]));
    assert!(pages.start(19).is_none());
    pages.finish(&retry, None);
    assert_eq!(pages.processed(17), Some(&vec![1]));
    let done = pages.start(18).unwrap();
    assert_eq!(pages.finish(&done, Some(vec![3])), Some(vec![1]));
    assert_eq!(pages.processed(17), None);
    assert_eq!(pages.remove(), Some(vec![3]));
    assert_eq!(pages.remove(), None);
    assert_eq!(pages.processed(18), None);
}

#[test]
fn reader_device_menu_and_input_preferences_survive_restart_without_a_model_path() -> Result<()> {
    let mut lib: Library = serde_json::from_str("{}")?;
    assert!(!lib.reader.direct_x);
    lib.reader.direct_x = true;
    lib.reader.bottom_menu = true;
    lib.reader.invert_wheel = true;
    lib.reader.side_buttons = false;
    lib.reader.letter_turns = true;
    lib.reader.auto_next = true;
    let saved = serde_json::to_string(&lib)?;
    assert!(!saved.contains(".onnx"));
    let restored: Library = serde_json::from_str(&saved)?;
    assert!(
        restored.reader.direct_x && restored.reader.bottom_menu && restored.reader.invert_wheel
    );
    assert!(!restored.reader.side_buttons);
    assert!(restored.reader.letter_turns && restored.reader.auto_next);
    Ok(())
}

#[test]
fn approved_weights_have_distinct_pinned_sources_sizes_and_scales() {
    for (variant, filename, size, revision, hash, native) in [
        (
            Variant::Subpixel,
            "super-resolution-10.onnx",
            240078,
            "c5cae0f1942c8d7727372c7b1f6b485aa39e4421",
            "85f36ff88cc504a24af5e0602148bc56a8aa09a58eca8c0da2756f3e8186035e",
            3,
        ),
        (
            Variant::X4Plus,
            "RealESRGAN_x4plus.onnx",
            67051650,
            "107475e49b7d46412cc966481efccc3500955801",
            "4851ec156207d271f5328605d0582eeb851e656227da8aca093ced9e60789291",
            4,
        ),
        (
            Variant::Anime,
            "RealESRGAN_x4plus_anime_6B.onnx",
            17939975,
            "c001be50fae1c7a2bae8b2b4dec5e6fcbdbcca96",
            "9a029dae374b2cd4c3eb2dbbed857e22e6d785687c767aa12828e7356b9fb378",
            4,
        ),
    ] {
        let spec = variant.spec();
        assert_eq!(spec.filename, filename);
        assert_eq!(spec.bytes, size);
        assert_eq!(spec.sha256, hash);
        assert!(spec.url.starts_with("https://") && spec.url.contains(revision));
        assert!(spec.source.contains(revision));
        assert_eq!(variant.scale(0), native);
        assert_eq!(variant.scale(5), native);
        assert_eq!(variant.scale(2), 2);
        assert_eq!(variant.scale(3), 3);
        assert_eq!(variant.size(513, 1000, 2), Some((1026, 2000)));
        assert_eq!(variant.size(2500, 2000, 2), Some((5000, 4000)));
        assert_eq!(variant.size(2500, 2000, 0), None);
        assert_eq!(variant.size(u32::MAX, 1, 2), None);
    }
    assert_eq!(Variant::Anime.size(101, 197, 4), Some((404, 788)));
    assert_eq!(Variant::Subpixel.scale(4), 3);
    assert!(Variant::selected("https://example.invalid/arbitrary.onnx").is_none());
}

#[test]
fn missing_model_wrong_download_and_cancellation_leave_the_directory_untouched() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let folder = dir.path().join("モデル");
    fs::create_dir(&folder)?;
    let variant = Variant::Subpixel;
    assert!(variant.in_directory(&folder).is_err());
    let mut reads = 0;
    for invalid in [vec![0; 240078], vec![0; 240079], b"bad gateway".to_vec()] {
        assert!(
            variant
                .install(&folder, invalid.as_slice(), |_| {
                    reads += 1;
                    true
                })
                .is_err()
        );
        assert_eq!(fs::read_dir(&folder)?.count(), 0);
    }
    assert!(reads > 0);
    let error = variant
        .install(&folder, std::io::repeat(0), |_| false)
        .err()
        .unwrap();
    assert!(error.to_string().contains("Canceled"));
    assert_eq!(fs::read_dir(&folder)?.count(), 0);
    let path = folder.join(variant.spec().filename);
    fs::write(&path, b"do not overwrite")?;
    assert!(
        variant
            .install(&folder, std::io::empty(), |_| true)
            .is_err()
    );
    assert_eq!(fs::read(&path)?, b"do not overwrite");
    assert_eq!(fs::read_dir(&folder)?.count(), 1);
    Ok(())
}

#[test]
fn automatic_enhancement_is_opt_in_and_rejects_unknown_variants() -> Result<()> {
    let mut lib = Library::default();
    for (online, offline) in [(false, false), (true, false), (false, true), (true, true)] {
        lib.reader.enhance_online = online;
        lib.reader.enhance_offline = offline;
        lib.reader.model_variant = "anime".into();
        lib.reader.model_scale = 2;
        let restored: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
        assert_eq!(auto_enhance(&restored.reader, false), online);
        assert_eq!(auto_enhance(&restored.reader, true), offline);
        assert_eq!(
            Variant::selected(&restored.reader.model_variant),
            Some(Variant::Anime)
        );
        assert_eq!(restored.reader.model_scale, 2);
    }
    lib.reader.model_variant = "untrusted".into();
    assert!(!auto_enhance(&lib.reader, true));
    assert!(!auto_enhance(&lib.reader, false));
    Ok(())
}
