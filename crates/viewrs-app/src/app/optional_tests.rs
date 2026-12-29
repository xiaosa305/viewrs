use super::{egui, scan, tests::Album};
use std::fs;
use viewrs_core::CancelToken;

#[cfg(feature = "raw")]
#[path = "../../../viewrs-codec/src/test_dng.rs"]
mod test_dng;

#[test]
fn directory_scan_only_lists_enabled_formats() {
    let album = Album::new();
    let base = album.image("1.pbm");
    let raw = album.image("2.DnG");
    let heif = album.image("3.HeIf");
    album.image("4.xyz");
    let index = scan::index(&album.0, Some(&base), &CancelToken::new()).unwrap();
    let mut expected = vec![base];
    if cfg!(feature = "raw") {
        expected.push(raw);
    }
    if cfg!(feature = "heic") {
        expected.push(heif);
    }
    assert_eq!(index.entries(), expected);
}

#[cfg(not(all(feature = "heic", feature = "raw")))]
#[test]
fn explicit_optional_files_reach_the_decoder_even_when_excluded_from_scan() {
    use super::{Key, Viewrs, tests::frame};
    use std::time::{Duration, Instant};
    let album = Album::new();
    let ctx = egui::Context::default();
    for (extensions, bytes, expected) in [
        #[cfg(not(feature = "heic"))]
        (
            &["heic", "HeIf", "hif"][..],
            &b"\0\0\0\x10ftypheic0000"[..],
            Key::HeicDisabled,
        ),
        #[cfg(not(feature = "raw"))]
        (
            &["dng", "CR2", "nef", "arw"][..],
            &b"II*\0\x08\0\0\0"[..],
            Key::RawDisabled,
        ),
    ] {
        for ext in extensions {
            let path = album.0.join(format!("sample.{ext}"));
            fs::write(&path, bytes).unwrap();
            let mut app =
                Viewrs::new(Default::default(), true, vec![path], ctx.clone(), 8192).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.viewer.error.is_none() {
                frame(&ctx, &mut app, None, false);
                assert!(Instant::now() < deadline, "{ext}");
                std::thread::yield_now();
            }
            assert_eq!(app.viewer.error, Some(expected), "{ext}");
            assert!(app.session().is_none());
        }
    }
}

#[cfg(feature = "raw")]
#[test]
fn camera_dng_opens_from_a_directory_with_oriented_pixels() {
    let album = Album::new();
    let path = album.0.join("sample.DNG");
    fs::write(&path, test_dng::dng()).unwrap();
    let ctx = egui::Context::default();
    let app = super::tests::loaded_media(&ctx, album.0.clone());
    let source = &app.session().unwrap().source;
    assert_eq!(source.format(), viewrs_codec::ImageFormat::Raw);
    assert_eq!((source.size().width, source.size().height), (8, 16));
    let pixels = source.as_rgba_buffer().unwrap().as_bytes();
    assert_eq!(&pixels[..4], &[0, 0, 0, 255]);
    assert_eq!(&pixels[15 * 8 * 4..][..4], &[255; 4]);
    assert_eq!(
        app.viewer.directory().unwrap().current(),
        Some(path.as_path())
    );
}
