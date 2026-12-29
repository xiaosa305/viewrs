use std::path::PathBuf;

use super::*;

#[test]
fn partial_rows_and_large_displays_stay_inside_the_texture_budget() {
    let grid = Grid::new(vec2(720., 520.), 160.);
    let viewport = Rect::from_min_size(pos2(0., 20_150.), vec2(720., 520.));
    assert_eq!(grid.columns, 4);
    assert_eq!(grid.visible(viewport, 2_000), 400..416);
    for size in [
        vec2(320., 240.),
        vec2(3840., 2160.),
        vec2(7680., 4320.),
        vec2(320., 30_000.),
    ] {
        for edge in [96., 160., 256.] {
            let grid = Grid::new(size, edge);
            for top in [0., 310., 17053., 28413.] {
                let viewport = Rect::from_min_size(pos2(0., top), size);
                let range = grid.visible(viewport, 50_000);
                assert!(!range.is_empty());
                assert!(range.len() + 4 * grid.columns <= GRID_TEXTURE_CAPACITY);
            }
        }
    }
}

#[test]
fn single_click_selects_double_click_opens_and_star_does_not_open_a_card() {
    let ctx = egui::Context::default();
    let dir = DirectoryIndex::from_paths(
        (0..2000).map(|i| PathBuf::from(format!("missing/{i}.png"))),
        None,
    );
    let mut strip = Filmstrip::new(ctx.clone()).unwrap();
    let mut gallery = Gallery {
        open: true,
        ..Default::default()
    };
    let stars = StarStore::default();
    let mut frame = |pos: Option<egui::Pos2>, time: f64, disabled: bool| {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(800., 520.))),
            time: Some(time),
            ..Default::default()
        };
        if let Some(pos) = pos {
            input.events.push(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                input.events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        let mut result = None;
        let mut output = ctx.run_ui(input, |ui| {
            if disabled {
                ui.disable();
            }
            result = gallery.show(ui, &mut strip, &dir, 4, (&stars, true), Language::EnUs);
        });
        output.textures_delta.clear();
        let names = output
            .shapes
            .iter()
            .filter(|shape| {
                matches!(&shape.shape,
            egui::Shape::Text(t) if t.galley.text().ends_with(".png"))
            })
            .count();
        assert!(names > 0 && names <= 12);
        (result, gallery.selected)
    };
    assert_eq!(frame(None, 0., false), (None, Some(0)));
    let second = Some(pos2(300., 110.));
    assert_eq!(frame(second, 1., false), (None, Some(1)));
    assert_eq!(frame(second, 1.15, false), (Some(Action::Open(1)), Some(1)));
    assert_eq!(
        frame(Some(pos2(180., 20.)), 2., false),
        (Some(Action::Star(0)), Some(1))
    );
    assert_eq!(frame(Some(pos2(100., 100.)), 3., true), (None, Some(1)));
}
