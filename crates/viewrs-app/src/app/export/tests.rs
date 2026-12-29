use super::*;
use crate::app::tests::Album;
use std::fs;

#[test]
fn format_defaults_and_suffixes_track_export_options() {
    let source = Path::new("photo.v2.invalid");
    for format in [ImageFormat::Gif, ImageFormat::Pnm, ImageFormat::Ico] {
        let dialog = ExportDialog::new(source, format);
        assert_eq!(dialog.options(), ExportOptions::default());
        assert!(dialog.path != source && dialog.path.extension().unwrap() == "png");
    }
    let mut dialog = ExportDialog::new(Path::new("photo.v2.JPEG"), ImageFormat::Jpeg);
    assert_eq!(dialog.options().format, ExportFormat::Jpeg { quality: 90 });
    assert_eq!(dialog.options().alpha_flatten, AlphaFlattenColor([255; 3]));
    assert_eq!(dialog.options().exif_policy, ExifPolicy::Strip);
    let initial = dialog.path.clone();
    dialog.picked(None);
    assert_eq!(dialog.path, initial);
    dialog.picked(Some(PathBuf::from("another")));
    assert_eq!(dialog.path, Path::new("another.jpg"));
    dialog.encoding.quality = 37;
    dialog.encoding.black = true;
    dialog.encoding.preserve = true;
    for (i, expected) in [
        ExportFormat::Png,
        ExportFormat::Jpeg { quality: 37 },
        ExportFormat::WebPLossless,
        ExportFormat::Bmp,
        ExportFormat::Tiff,
        ExportFormat::Qoi,
        ExportFormat::Tga,
    ]
    .into_iter()
    .enumerate()
    {
        dialog.encoding.format = i;
        dialog.sync_extension();
        let options = dialog.options();
        assert_eq!(options.format, expected);
        assert_eq!(options.exif_policy, ExifPolicy::PreserveNormalized);
        let background = if matches!(expected, ExportFormat::Bmp | ExportFormat::Jpeg { .. }) {
            0
        } else {
            255
        };
        assert_eq!(options.alpha_flatten, AlphaFlattenColor([background; 3]));
        assert!(matches_format(&dialog.path, FORMATS[i].0));
    }
    assert!(matches_format(Path::new("A.JPEG"), ImageFormat::Jpeg));
    assert!(matches_format(Path::new("A.tif"), ImageFormat::Tiff));
    assert!(!matches_format(Path::new("A.tif"), ImageFormat::Png));
}

#[test]
fn all_exif_outcomes_have_distinct_localized_messages() {
    use ExifWriteStatus::*;
    let keys = [
        Stripped,
        PreservedNormalized,
        SkippedUnsupportedFormat,
        FallbackStrippedMalformed,
        FallbackStrippedTooLarge,
        NoSourceExif,
    ]
    .map(exif_message);
    for (i, key) in keys.iter().enumerate() {
        assert!(Key::ALL.contains(key));
        for lang in [Language::ZhCn, Language::EnUs] {
            assert!(keys[..i].iter().all(|&k| text(lang, k) != text(lang, *key)));
        }
    }
}

fn png(path: PathBuf) -> ExportRequest {
    ExportRequest::new(path, ExportOptions::default())
}

#[test]
fn checks_original_aliases_missing_parents_and_newly_created_targets() {
    let album = Album::new();
    let source = album.image("Original.png");
    let sub = album.0.join("sub");
    fs::create_dir(&sub).unwrap();
    let mut alias = png(sub.join("..").join("Original.png"));
    assert!(check_target(&source, &mut alias).unwrap());
    assert!(alias.original);
    #[cfg(windows)]
    {
        let mut upper = png(album.0.join("ORIGINAL.PNG"));
        assert!(check_target(&source, &mut upper).unwrap() && upper.original);
    }
    let mut dest = png(sub.join("..").join("new.png"));
    assert!(!check_target(&source, &mut dest).unwrap());
    assert_eq!(
        dest.path,
        fs::canonicalize(&album.0).unwrap().join("new.png")
    );
    fs::write(&dest.path, b"other").unwrap();
    assert!(check_target(&source, &mut dest).unwrap());
    assert!(!dest.original);
    assert!(check_target(&source, &mut png(album.0.join("missing").join("new.png"))).is_err());
    assert!(check_target(&source, &mut png(sub)).is_err());
    let mut bare = png(PathBuf::from("viewrs-test-no-parent.png"));
    assert!(!check_target(&source, &mut bare).unwrap());
    assert_eq!(bare.path.parent().unwrap(), fs::canonicalize(".").unwrap());
    assert_eq!(fs::read(dest.path).unwrap(), b"other");
}

fn frame(
    ctx: &egui::Context,
    dialog: &mut ExportDialog,
    events: Vec<egui::Event>,
) -> (Option<ExportAction>, egui::FullOutput) {
    let mut action = None;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(320.0, 240.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            if let Some(request) = dialog.show(ui.ctx(), Language::EnUs) {
                assert!(action.is_none());
                action = Some(request);
            }
        },
    );
    output.textures_delta.clear();
    (action, output)
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        pressed: true,
        repeat: false,
        physical_key: None,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn overwrite_defaults_to_cancel_and_requires_explicit_approval_bound_to_path_and_format() {
    let album = Album::new();
    let source = album.image("original.png");
    let ctx = egui::Context::default();
    let mut dialog = ExportDialog::new(&source, ImageFormat::Png);
    let mut request = png(source.clone());
    assert!(check_target(&source, &mut request).unwrap());
    dialog.confirm(request);
    assert!(frame(&ctx, &mut dialog, vec![]).0.is_none());
    assert!(frame(&ctx, &mut dialog, vec![]).0.is_none());
    assert!(ctx.memory(|mem| mem.focused()).is_some());
    assert!(
        frame(&ctx, &mut dialog, vec![key(egui::Key::Enter)])
            .0
            .is_none()
    );
    assert!(dialog.confirmation.is_none());
    let mut request = png(source.clone());
    assert!(check_target(&source, &mut request).unwrap());
    dialog.confirm(request);
    frame(&ctx, &mut dialog, vec![]);
    let (_, out) = frame(&ctx, &mut dialog, vec![]);
    let pos = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == text(Language::EnUs, Key::Replace) => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .unwrap();
    let click = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    assert!(
        frame(
            &ctx,
            &mut dialog,
            vec![egui::Event::PointerMoved(pos), click(true)]
        )
        .0
        .is_none()
    );
    let Some(ExportAction::Write(mut request)) = frame(&ctx, &mut dialog, vec![click(false)]).0
    else {
        panic!()
    };
    assert!(!check_target(&source, &mut request).unwrap());
    request.options.format = ExportFormat::Bmp;
    assert!(check_target(&source, &mut request).is_err());
    request.options.format = ExportFormat::Png;
    request.path = album.image("other.png");
    assert!(check_target(&source, &mut request).is_err());
    assert_eq!(fs::read(&source).unwrap(), b"P1\n1 1\n0\n");
}

#[test]
fn settings_fit_small_window_and_escape_never_approves_an_overwrite() {
    let ctx = egui::Context::default();
    let mut dialog = ExportDialog::new(Path::new("original.jpg"), ImageFormat::Jpeg);
    frame(&ctx, &mut dialog, vec![]);
    let (_, out) = frame(&ctx, &mut dialog, vec![]);
    for key in [Key::Export, Key::Cancel] {
        let rect = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == text(Language::EnUs, key) => {
                    Some(t.visual_bounding_rect())
                }
                _ => None,
            })
            .unwrap();
        assert!(
            rect.min.x >= 0.0 && rect.min.y >= 0.0 && rect.max.x <= 320.0 && rect.max.y <= 240.0
        );
    }
    let mut request = ExportRequest::new(dialog.source.clone(), dialog.options());
    request.original = true;
    dialog.confirm(request);
    assert!(
        frame(&ctx, &mut dialog, vec![key(egui::Key::Enter)])
            .0
            .is_none()
    );
    frame(&ctx, &mut dialog, vec![]);
    assert!(
        frame(&ctx, &mut dialog, vec![key(egui::Key::Escape)])
            .0
            .is_none()
    );
    assert!(dialog.confirmation.is_none());
    frame(&ctx, &mut dialog, vec![]);
    assert!(matches!(
        frame(&ctx, &mut dialog, vec![key(egui::Key::Escape)]).0,
        Some(ExportAction::Cancel)
    ));
}

#[test]
fn default_english_layout_keeps_formats_together_and_omits_webp_quality() {
    let ctx = egui::Context::default();
    let mut dialog = ExportDialog::new(Path::new("original.webp"), ImageFormat::WebP);
    let mut render = || {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(880.0, 560.0),
                )),
                ..Default::default()
            },
            |ui| {
                assert!(dialog.show(ui.ctx(), Language::EnUs).is_none());
            },
        );
        out.textures_delta.clear();
        out
    };
    render();
    let output = render();
    let locate = |key| {
        output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == text(Language::EnUs, key) => {
                Some(t.visual_bounding_rect().center().y)
            }
            _ => None,
        })
    };
    assert!(locate(Key::Quality).is_none() && locate(Key::Flatten).is_none());
    let line = locate(Key::Png).unwrap();
    for (_, _, key) in FORMATS {
        assert!((locate(key).unwrap() - line).abs() < 2.0, "{key:?}");
    }
}

#[test]
fn strip_only_ignores_preserve_choice_after_format_changes() {
    let mut dialog = ExportDialog::new(Path::new("frame.webp"), ImageFormat::WebP);
    dialog.encoding.preserve = true;
    dialog.strip_only = true;
    for i in 0..FORMATS.len() {
        dialog.encoding.format = i;
        dialog.sync_extension();
        assert_eq!(dialog.options().exif_policy, ExifPolicy::Strip);
    }
}
