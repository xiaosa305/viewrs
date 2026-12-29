use std::ops::Range;

use eframe::egui::{self, Color32, Rect, Vec2, pos2, vec2};
use viewrs_core::{DirectoryIndex, Language, StarStore};

use super::{Key, filmstrip::Filmstrip, text};

pub(super) const GRID_TEXTURE_CAPACITY: usize = 160;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    Open(usize),
    Star(usize),
    File(usize, super::file_host::Operation),
}

pub(super) struct Gallery {
    pub open: bool,
    pub selected: Option<usize>,
    generation: Option<u64>,
    edge: u32,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            open: false,
            selected: None,
            generation: None,
            edge: 160,
        }
    }
}

struct Grid {
    columns: usize,
    cell: Vec2,
}

impl Grid {
    fn new(view: Vec2, edge: f32) -> Self {
        // 最多一行部分可见的额外卡片，加上前后各两行预取，均须容纳于 LRU。
        let height = (edge + 40.).max(view.y / (GRID_TEXTURE_CAPACITY - 6) as f32);
        let rows = (view.y / height).ceil() as usize + 5;
        let columns =
            ((view.x / (edge + 16.)).floor() as usize).clamp(1, GRID_TEXTURE_CAPACITY / rows);
        Self {
            columns,
            cell: vec2(view.x / columns as f32, height),
        }
    }

    fn visible(&self, viewport: Rect, count: usize) -> Range<usize> {
        let first = (viewport.top() / self.cell.y).floor() as usize;
        let end = (viewport.bottom() / self.cell.y).ceil() as usize;
        first.saturating_mul(self.columns).min(count)..end.saturating_mul(self.columns).min(count)
    }

    fn card(&self, origin: egui::Pos2, index: usize) -> Rect {
        let column = index % self.columns;
        let row = index / self.columns;
        Rect::from_min_size(
            origin + vec2(column as f32 * self.cell.x, row as f32 * self.cell.y),
            self.cell,
        )
        .shrink(4.)
    }
}

impl Gallery {
    pub(super) fn clear(&mut self, strip: &mut Filmstrip) {
        self.generation = None;
        self.selected = None;
        strip.clear();
    }

    pub(super) fn close(&mut self, strip: &mut Filmstrip) {
        self.open = false;
        self.clear(strip);
    }

    pub(super) fn size_control(&mut self, ui: &mut egui::Ui, language: Language) {
        ui.add(
            egui::Slider::new(&mut self.edge, 96..=256).text(text(language, Key::ThumbnailSize)),
        );
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        strip: &mut Filmstrip,
        dir: &DirectoryIndex,
        generation: u64,
        (stars, ready): (&StarStore, bool),
        language: Language,
    ) -> Option<Action> {
        if dir.is_empty() {
            self.clear(strip);
            return None;
        }
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("gallery")
            .auto_shrink([false, false]);
        let edge = self.edge as f32;
        if self.generation != Some(generation) {
            self.clear(strip);
            self.generation = Some(generation);
            let selected = dir.current_index().unwrap_or_default();
            self.selected = Some(selected);
            let view = ui.available_size();
            let grid = Grid::new(view, edge);
            let row = selected / grid.columns;
            let offset = (row as f32 + 0.5) * grid.cell.y - view.y * 0.5;
            scroll = scroll.vertical_scroll_offset(offset.max(0.));
        }
        scroll
            .show_viewport(ui, |ui, viewport| {
                let grid = Grid::new(viewport.size(), edge);
                let height = dir.len().div_ceil(grid.columns) as f32 * grid.cell.y;
                ui.set_min_height(height);
                let visible = grid.visible(viewport, dir.len());
                strip.update_grid(ui.ctx(), dir, generation, visible.clone(), grid.columns);
                let mut action = None;
                for index in visible {
                    let rect = grid.card(ui.min_rect().min, index);
                    if !rect.is_positive() {
                        continue;
                    }
                    let path = &dir.entries()[index];
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let id = ui.scope_id().with((generation, index));
                    let selected = self.selected == Some(index);
                    let card = ui.interact(rect, id, egui::Sense::click());
                    card.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            ui.is_enabled(),
                            selected,
                            name.as_ref(),
                        )
                    });
                    let style = ui.style().interact_selectable(&card, selected);
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(rect, 6., style.bg_fill);
                    let color = style.text_color();
                    let image =
                        Rect::from_min_max(rect.min + vec2(4., 4.), rect.max - vec2(4., 28.));
                    if let Some(texture) = strip.texture(index) {
                        let size = texture.resolution_vec2();
                        let scale = (image.width().min(edge) / size.x)
                            .min(image.height().min(edge) / size.y);
                        if scale > 0. {
                            painter.image(
                                texture.id(),
                                Rect::from_center_size(image.center(), size * scale),
                                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                                Color32::WHITE,
                            );
                        }
                    } else if strip.failed(index) {
                        let error = painter.layout(
                            text(language, Key::ThumbnailFailed).into(),
                            egui::FontId::proportional(12.),
                            color,
                            image.width().max(1.),
                        );
                        painter.galley(image.center() - error.size() * 0.5, error, color);
                    }
                    let mut label = egui::text::LayoutJob::simple_singleline(
                        name.to_string(),
                        egui::FontId::proportional(13.),
                        color,
                    );
                    label.wrap.max_rows = 1;
                    label.wrap.break_anywhere = true;
                    label.wrap.max_width = (rect.width() - 12.).max(1.);
                    let galley = painter.layout_job(label);
                    painter.galley(
                        rect.center_bottom() - vec2(galley.size().x * 0.5, 22.),
                        galley,
                        color,
                    );

                    let starred = stars.is_starred(path);
                    let toggle = text(language, if starred { Key::Unstar } else { Key::Star });
                    let star_rect = Rect::from_center_size(
                        rect.right_top() + vec2(-16., 16.),
                        Vec2::splat(26.),
                    );
                    let badge = ui.interact(star_rect, id.with("star"), egui::Sense::click());
                    badge.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            ui.is_enabled() && ready,
                            starred,
                            toggle,
                        )
                    });
                    paint_star(
                        &painter,
                        star_rect.center(),
                        starred,
                        badge.hovered() && ready,
                    );
                    if ui.is_enabled() {
                        card.context_menu(|ui| {
                            if let Some(operation) = super::file_host::menu(ui, language) {
                                action = Some(Action::File(index, operation));
                            }
                        });
                        if card.secondary_clicked() {
                            self.selected = Some(index);
                        } else if badge.clicked() && ready {
                            action = Some(Action::Star(index));
                        } else if card.clicked() {
                            self.selected = Some(index);
                            if card.double_clicked() {
                                action = Some(Action::Open(index));
                            }
                        }
                    }
                    badge.on_hover_text(toggle);
                    card.on_hover_text(name);
                }
                action
            })
            .inner
    }
}

fn paint_star(painter: &egui::Painter, center: egui::Pos2, starred: bool, hovered: bool) {
    painter.circle_filled(
        center,
        13.,
        Color32::from_black_alpha(if hovered { 220 } else { 160 }),
    );
    let points: Vec<_> = (0..10)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::PI / 5. - std::f32::consts::FRAC_PI_2;
            center + Vec2::angled(angle) * if i % 2 == 0 { 9. } else { 4.5 }
        })
        .collect();
    if starred {
        let mut mesh = egui::Mesh::default();
        let gold = Color32::from_rgb(255, 204, 60);
        mesh.colored_vertex(center, gold);
        for point in points {
            mesh.colored_vertex(point, gold);
        }
        for i in 0..10 {
            mesh.add_triangle(0, i + 1, (i + 1) % 10 + 1);
        }
        painter.add(mesh);
    } else {
        painter.add(egui::Shape::closed_line(points, (1.5, Color32::WHITE)));
    }
}

#[cfg(test)]
mod tests;
