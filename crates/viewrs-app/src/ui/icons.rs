use super::theme::{ICON_GLYPH, ICON_STROKE};
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Minimize,
    Maximize,
    Restore,
    Close,

    Gallery,
    Compare,
    NewTab,
    Previous,
    Next,
    ZoomIn,
    ZoomOut,
    Fit,
    ActualSize,
    Star,
    StarFilled,
    Pause,
    Stop,
    Back,
    Filter,
    Select,
    Reset,
    Confirm,
    Speed,
    Filmstrip,
    Slideshow,
    Fullscreen,

    Undo,
    Redo,
    Original,
    Copy,
    Export,
    Info,
    More,

    Edit,
    Annotate,
    Adjust,
    Eyedropper,

    Crop,
    RotateLeft,
    RotateRight,
    FlipHorizontal,
    FlipVertical,
    Resize,
    Mosaic,
    Blur,

    Rectangle,
    RoundedRect,
    Ellipse,
    Line,
    Arrow,
    Freehand,
    Highlighter,
    TextBox,
    Callout,
    LayerUp,
    LayerDown,
    LayerTop,
    LayerBottom,
    Delete,
}

impl Icon {
    pub(crate) fn paint(self, painter: &Painter, center: Pos2, color: Color32) {
        use Icon::*;

        let origin = center - egui::Vec2::splat(ICON_GLYPH / 2.0);
        let stroke = Stroke::new(ICON_STROKE, color);
        let point = |(x, y): (i8, i8)| {
            let (x, y) = match self {
                Next | Redo | RotateRight => (18 - x, y),
                FlipVertical => (y, x),
                LayerDown | LayerBottom => (x, 18 - y),
                _ => (x, y),
            };
            origin + vec2(f32::from(x), f32::from(y))
        };
        let line = |a, b| {
            painter.line_segment([point(a), point(b)], stroke);
        };
        let path = |points: &[(i8, i8)]| {
            painter.line(points.iter().copied().map(point).collect(), stroke);
        };
        let curve = |points: [(i8, i8); 4]| {
            painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                points.map(point),
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
        };
        let frame = |a, b, radius: u8| {
            painter.rect_stroke(
                Rect::from_two_pos(point(a), point(b)),
                radius,
                stroke,
                StrokeKind::Middle,
            );
        };
        let dot = |p| {
            painter.circle_filled(point(p), 1.25, color);
        };

        match self {
            LayerUp | LayerDown | LayerTop | LayerBottom => {
                if matches!(self, LayerTop | LayerBottom) {
                    line((3, 2), (15, 2));
                }
                path(&[(4, 10), (9, 5), (14, 10)]);
                line((9, 5), (9, 16));
            }
            Delete => {
                line((2, 5), (16, 5));
                path(&[(6, 5), (6, 2), (12, 2), (12, 5)]);
                path(&[(4, 5), (5, 16), (13, 16), (14, 5)]);
                line((8, 8), (8, 13));
                line((10, 8), (10, 13));
            }
            Minimize => line((3, 10), (15, 10)),
            Maximize => frame((3, 3), (15, 15), 1),
            Restore => {
                frame((2, 6), (12, 16), 1);
                path(&[(6, 4), (6, 2), (16, 2), (16, 12), (14, 12)]);
            }
            Close => {
                line((3, 3), (15, 15));
                line((3, 15), (15, 3));
            }
            Gallery => {
                for x in [2, 11] {
                    for y in [2, 11] {
                        frame((x, y), (x + 5, y + 5), 1);
                    }
                }
            }
            Compare => {
                frame((2, 3), (7, 15), 1);
                frame((11, 3), (16, 15), 1);
            }
            NewTab => {
                line((9, 2), (9, 16));
                line((2, 9), (16, 9));
            }
            Previous | Next => path(&[(12, 2), (5, 9), (12, 16)]),
            ZoomIn | ZoomOut => {
                painter.circle_stroke(point((7, 7)), 5.5, stroke);
                line((11, 11), (16, 16));
                line((4, 7), (10, 7));
                if self == ZoomIn {
                    line((7, 4), (7, 10));
                }
            }
            Fit | Fullscreen => {
                for (x, dx) in [(2, 4), (16, -4)] {
                    for (y, dy) in [(2, 4), (16, -4)] {
                        path(&[(x + dx, y), (x, y), (x, y + dy)]);
                    }
                }
                if self == Fit {
                    frame((5, 6), (13, 12), 1);
                }
            }
            ActualSize => {
                for x in [4, 14] {
                    path(&[(x - 2, 6), (x, 4), (x, 14)]);
                    line((x - 2, 14), (x + 2, 14));
                }
                dot((9, 7));
                dot((9, 11));
            }
            Star | StarFilled => {
                let points = [
                    (9, 2),
                    (11, 7),
                    (16, 7),
                    (12, 11),
                    (13, 16),
                    (9, 13),
                    (5, 16),
                    (6, 11),
                    (2, 7),
                    (7, 7),
                ];
                let vertices = points.map(point);
                if self == StarFilled {
                    let mut mesh = egui::Mesh::default();
                    mesh.colored_vertex(center, color);
                    for vertex in vertices {
                        mesh.colored_vertex(vertex, color);
                    }
                    for i in 0..10 {
                        mesh.add_triangle(0, i + 1, (i + 1) % 10 + 1);
                    }
                    painter.add(mesh);
                }
                painter.add(Shape::closed_line(vertices.to_vec(), stroke));
            }
            Pause => {
                line((6, 3), (6, 15));
                line((12, 3), (12, 15));
            }
            Stop => frame((4, 4), (14, 14), 1),
            Back => {
                path(&[(8, 3), (2, 9), (8, 15)]);
                line((2, 9), (16, 9));
            }
            Filter => path(&[(2, 3), (16, 3), (11, 9), (11, 14), (7, 16), (7, 9), (2, 3)]),
            Select => path(&[
                (3, 2),
                (15, 9),
                (10, 10),
                (13, 15),
                (10, 16),
                (7, 11),
                (4, 14),
                (3, 2),
            ]),
            Reset => {
                path(&[(2, 3), (2, 8), (7, 8)]);
                curve([(2, 8), (5, 2), (16, 2), (16, 9)]);
                curve([(16, 9), (16, 16), (7, 16), (3, 12)]);
            }
            Confirm => path(&[(2, 9), (7, 14), (16, 4)]),
            Speed => {
                curve([(3, 14), (2, 2), (16, 2), (15, 14)]);
                line((9, 12), (12, 8));
                dot((9, 12));
            }
            Filmstrip => {
                frame((2, 3), (16, 15), 1);
                for y in [6, 12] {
                    line((2, y), (16, y));
                }
                for x in [6, 12] {
                    line((x, 3), (x, 6));
                    line((x, 12), (x, 15));
                }
            }
            Slideshow => {
                frame((2, 3), (16, 15), 2);
                path(&[(7, 6), (12, 9), (7, 12), (7, 6)]);
            }
            Undo | Redo => {
                path(&[(6, 2), (2, 6), (6, 10)]);
                line((2, 6), (10, 6));
                curve([(10, 6), (14, 6), (16, 9), (16, 14)]);
            }
            Original => {
                curve([(2, 9), (5, 2), (13, 2), (16, 9)]);
                curve([(2, 9), (5, 16), (13, 16), (16, 9)]);
                painter.circle_stroke(center, 2.5, stroke);
            }
            Copy => {
                frame((6, 6), (16, 16), 2);
                path(&[(4, 12), (2, 12), (2, 2), (12, 2), (12, 4)]);
            }
            Export => {
                path(&[(2, 10), (2, 16), (16, 16), (16, 10)]);
                line((9, 2), (9, 12));
                path(&[(5, 6), (9, 2), (13, 6)]);
            }
            Info | Callout => {
                painter.circle_stroke(center, 7.0, stroke);
                if self == Info {
                    dot((9, 6));
                    line((9, 9), (9, 13));
                } else {
                    path(&[(7, 7), (9, 5), (9, 13)]);
                    line((7, 13), (11, 13));
                }
            }
            More => {
                for x in [3, 9, 15] {
                    dot((x, 9));
                }
            }
            Edit => {
                path(&[(2, 16), (3, 12), (13, 2), (16, 5), (6, 15), (2, 16)]);
                line((10, 5), (13, 8));
            }
            Annotate => {
                path(&[
                    (2, 3),
                    (16, 3),
                    (16, 13),
                    (9, 13),
                    (5, 16),
                    (5, 13),
                    (2, 13),
                    (2, 3),
                ]);
                line((5, 7), (13, 7));
                line((5, 10), (10, 10));
            }
            Adjust => {
                for (x, y) in [(4, 6), (9, 12), (14, 7)] {
                    line((x, 2), (x, y - 2));
                    painter.circle_stroke(point((x, y)), 1.75, stroke);
                    line((x, y + 2), (x, 16));
                }
            }
            Eyedropper => {
                path(&[(7, 7), (3, 11), (2, 16), (7, 15), (11, 11)]);
                line((6, 6), (12, 12));
                path(&[(8, 8), (14, 2), (16, 4), (10, 10)]);
            }
            Crop => {
                path(&[(5, 2), (5, 13), (16, 13)]);
                path(&[(2, 5), (13, 5), (13, 16)]);
            }
            RotateLeft | RotateRight => {
                path(&[(2, 2), (2, 7), (7, 7)]);
                curve([(2, 7), (5, 1), (15, 1), (16, 8)]);
                curve([(16, 8), (17, 15), (8, 17), (4, 14)]);
            }
            FlipHorizontal | FlipVertical => {
                for (x, dx) in [(6, -4), (12, 4)] {
                    path(&[(x, 4), (x + dx, 14), (x, 14), (x, 4)]);
                }
                for y in [2, 8, 14] {
                    line((9, y), (9, y + 2));
                }
            }
            Resize => {
                path(&[(2, 10), (2, 16), (8, 16)]);
                path(&[(10, 2), (16, 2), (16, 8)]);
                line((2, 16), (16, 2));
            }
            Mosaic => {
                frame((2, 2), (16, 16), 1);
                for p in [7, 11] {
                    line((2, p), (16, p));
                    line((p, 2), (p, 16));
                }
                for (x, y, side) in [
                    (2, 2, 5.0),
                    (11, 2, 5.0),
                    (7, 7, 4.0),
                    (2, 11, 5.0),
                    (11, 11, 5.0),
                ] {
                    painter.rect_filled(
                        Rect::from_min_size(point((x, y)), egui::Vec2::splat(side)),
                        1,
                        color,
                    );
                }
            }
            Blur => {
                curve([(9, 2), (6, 6), (3, 8), (3, 11)]);
                curve([(9, 2), (12, 6), (15, 8), (15, 11)]);
                curve([(3, 11), (3, 17), (15, 17), (15, 11)]);
                curve([(6, 11), (6, 12), (7, 13), (8, 13)]);
            }
            Rectangle | RoundedRect => {
                frame((2, 4), (16, 14), if self == Rectangle { 0 } else { 4 })
            }
            Ellipse => {
                painter.add(Shape::ellipse_stroke(center, vec2(7.0, 5.0), stroke));
            }
            Line | Arrow => {
                line((3, 15), (15, 3));
                if self == Arrow {
                    path(&[(7, 3), (15, 3), (15, 11)]);
                }
            }
            Freehand => {
                curve([(2, 13), (3, 6), (9, 1), (8, 7)]);
                curve([(8, 7), (5, 17), (12, 13), (16, 7)]);
            }
            Highlighter => {
                path(&[
                    (3, 12),
                    (6, 9),
                    (6, 7),
                    (11, 2),
                    (16, 7),
                    (11, 12),
                    (9, 12),
                    (8, 13),
                    (3, 13),
                    (3, 12),
                ]);
                line((6, 7), (11, 12));
                line((2, 16), (16, 16));
            }
            TextBox => {
                path(&[(3, 6), (3, 3), (15, 3), (15, 6)]);
                line((9, 3), (9, 15));
                line((6, 15), (12, 15));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::theme::GlassTheme;
    use super::*;

    #[test]
    fn every_icon_paints_foreground_inside_its_grid_at_both_dpis() {
        use Icon::*;
        let icons = [
            Minimize,
            Maximize,
            Restore,
            Close,
            Gallery,
            Compare,
            NewTab,
            Previous,
            Next,
            ZoomIn,
            ZoomOut,
            Fit,
            ActualSize,
            Star,
            StarFilled,
            Pause,
            Stop,
            Back,
            Filter,
            Select,
            Reset,
            Confirm,
            Speed,
            Filmstrip,
            Slideshow,
            Fullscreen,
            Undo,
            Redo,
            Original,
            Copy,
            Export,
            Info,
            More,
            Edit,
            Annotate,
            Adjust,
            Eyedropper,
            Crop,
            RotateLeft,
            RotateRight,
            FlipHorizontal,
            FlipVertical,
            Resize,
            Mosaic,
            Blur,
            Rectangle,
            RoundedRect,
            Ellipse,
            Line,
            Arrow,
            Freehand,
            Highlighter,
            TextBox,
            Callout,
            LayerUp,
            LayerDown,
            LayerTop,
            LayerBottom,
            Delete,
        ];
        let center = egui::pos2(32.0, 24.0);
        let grid = Rect::from_center_size(center, egui::Vec2::splat(ICON_GLYPH));
        for scale in [1.0, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            for theme in [GlassTheme::dark(), GlassTheme::light()] {
                for icon in icons {
                    let mut output = ctx.run_ui(Default::default(), |ui| {
                        icon.paint(ui.painter(), center, theme.foreground);
                    });
                    output.textures_delta.clear();
                    assert_eq!(output.pixels_per_point, scale);
                    assert!(!output.shapes.is_empty(), "{icon:?}");
                    for item in &output.shapes {
                        let bounds = item.shape.visual_bounding_rect();
                        assert!(grid.contains_rect(bounds), "{icon:?}: {bounds:?}");
                    }
                    let primitives = ctx.tessellate(output.shapes, scale);
                    assert!(primitives.iter().any(|item| {
                        matches!(&item.primitive, egui::epaint::Primitive::Mesh(mesh)
                           if !mesh.indices.is_empty() && mesh.vertices.iter().any(|v| v.color == theme.foreground))
                    }), "{icon:?} at {scale}x");
                }
            }
        }
    }
}
