use crate::ui::{theme::GlassTheme, widgets::delayed_tooltip};
mod form;
mod target;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_worker;
mod worker;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

use super::{Key, PendingAction, Viewrs, egui, text};
use crate::platform::{Platform, System};
use form::{Action, Form};
use viewrs_core::{BatchConflictPolicy, CancelToken, Language};
use worker::{Item, Prepared};

pub(super) struct Dialog {
    form: Form,
    task: Option<Task>,
    page: Page,
    error: Option<Key>,
    progress: Arc<Mutex<Progress>>,
    pub(super) closing: bool,
}

enum Page {
    Settings,
    Confirm {
        plan: Box<Prepared>,
        focus_cancel: bool,
    },
    Finished(Key),
}

struct Task {
    cancel: CancelToken,
    handle: JoinHandle<Result<Outcome, Key>>,
    picker: bool,
}

enum Outcome {
    Folder(Option<PathBuf>),
    Image(Option<PathBuf>),
    Confirm(Box<Prepared>),
    Finished,
}

#[derive(Default)]
struct Progress {
    total: usize,
    running: bool,
    done: usize,
    skipped: usize,
    errors: Vec<(PathBuf, Key)>,
    warnings: Vec<(PathBuf, Key)>,
}

impl Progress {
    fn processed(&self) -> usize {
        self.done + self.skipped + self.errors.len()
    }

    fn record(&mut self, path: &Path, item: Item) {
        match item {
            Item::Done => self.done += 1,
            Item::Skipped => self.skipped += 1,
            Item::Failed(error) => self.errors.push((path.to_owned(), error)),
            Item::Warning(reason) => {
                self.done += 1;
                self.warnings.push((path.to_owned(), reason));
            }
        }
    }
}

impl Viewrs {
    pub(super) fn batch_button(&mut self, ui: &mut egui::Ui) {
        let ready = self.editable()
            && !self.color.open
            && !self.comparing
            && self.config_ready()
            && !self.annotation.editing();
        if ui
            .add_enabled(ready, egui::Button::new(text(self.language(), Key::Batch)))
            .clicked()
        {
            self.stop_slideshow();
            self.annotation.cancel_drag();
            self.pixel.cancel_drag();
            self.batch = Some(Dialog {
                form: Form::new(self),
                task: None,
                page: Page::Settings,
                error: None,
                progress: Default::default(),
                closing: false,
            });
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn batch_dialog(&mut self, ctx: &egui::Context) {
        if let Some(mut dialog) = self.batch.take() {
            if dialog.show(ctx, self) {
                self.batch = Some(dialog);
            } else {
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn close_batch(&mut self, ctx: &egui::Context) {
        if let Some(dialog) = &mut self.batch {
            dialog.closing = true;
            if let Some(task) = &dialog.task {
                task.cancel.cancel();
            }
            dialog.poll(ctx);
            if dialog.task.is_some() {
                return;
            }
        }
        self.batch = None;
        self.request(ctx, PendingAction::Close);
        ctx.request_repaint();
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.cancel.cancel();
            let _ = task.handle.join();
        }
    }
}

impl Dialog {
    fn spawn(
        &mut self,
        ctx: &egui::Context,
        picker: bool,
        work: impl FnOnce(&CancelToken, &egui::Context) -> Result<Outcome, Key> + Send + 'static,
    ) {
        self.error = None;
        let cancel = CancelToken::new();
        let token = cancel.clone();
        let wake = ctx.clone();
        match thread::Builder::new()
            .name("viewrs-batch".into())
            .spawn(move || {
                let result = work(&token, &wake);
                wake.request_repaint();
                result
            }) {
            Ok(handle) => {
                self.task = Some(Task {
                    cancel,
                    handle,
                    picker,
                })
            }
            Err(_) => self.error = Some(Key::BatchWorkerError),
        }
        ctx.request_repaint();
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(task) = self.task.take() else { return };
        if !task.handle.is_finished() {
            self.task = Some(task);
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        let cancelled = task.cancel.is_cancelled();
        match task.handle.join() {
            Err(_) => self.page = Page::Finished(Key::BatchWorkerError),
            Ok(Err(error)) => self.error = Some(error),
            Ok(Ok(Outcome::Finished)) => {
                let p = self
                    .progress
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                self.page = Page::Finished(if cancelled && p.processed() < p.total {
                    Key::Cancelled
                } else {
                    Key::BatchFinished
                });
            }
            Ok(Ok(_)) if cancelled => self.error = Some(Key::Cancelled),
            Ok(Ok(Outcome::Confirm(plan))) => {
                self.page = Page::Confirm {
                    plan,
                    focus_cancel: true,
                };
            }
            Ok(Ok(Outcome::Folder(Some(path)))) => self.form.folder = Some(path),
            Ok(Ok(Outcome::Image(Some(path)))) => self.form.image = Some(path),
            Ok(Ok(Outcome::Image(None) | Outcome::Folder(None))) => {}
        }
        ctx.request_repaint();
    }

    fn start(&mut self, ctx: &egui::Context, app: &Viewrs) {
        let job = match self.form.job(ctx, app) {
            Ok(job) => job,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        self.progress = Arc::new(Mutex::new(Progress {
            total: job.inputs.len(),
            ..Default::default()
        }));
        let progress = self.progress.clone();
        self.spawn(ctx, false, move |cancel, ctx| {
            let confirm = job.spec.conflict == BatchConflictPolicy::Overwrite;
            let plan = worker::preflight(job, cancel)?;
            if confirm {
                Ok(Outcome::Confirm(Box::new(plan)))
            } else {
                run(plan, cancel, ctx, &progress)
            }
        });
    }

    fn show(&mut self, ctx: &egui::Context, app: &Viewrs) -> bool {
        if ctx.current_pass_index() == 0 && !self.closing {
            self.poll(ctx);
        }
        let lang = app.language();
        let label = |key| text(lang, key);
        if self.task.is_some() || matches!(self.page, Page::Finished(_)) {
            return self.status(ctx, lang);
        }
        if let Page::Confirm { plan, focus_cancel } = &mut self.page {
            let first = std::mem::take(focus_cancel);
            let mut approve = false;
            let mut cancel = false;
            let response = egui::Modal::new(egui::Id::unique("batch-confirm")).show(ctx, |ui| {
                dialog_width(ui);
                let paths = plan.overwrite_paths();
                ui.heading(format!("{}  {}", label(Key::BatchExisting), paths.len()));
                egui::ScrollArea::vertical()
                    .max_height(body_height(ctx))
                    .show(ui, |ui| {
                        ui.label(label(Key::BatchConfirm));
                        if let Some(folder) = paths.first().and_then(|path| path.parent()) {
                            ui.label(folder.to_string_lossy());
                        }
                        path_list(ui, paths, 180.);
                    });
                ui.horizontal(|ui| {
                    let button = ui.button(label(Key::Cancel));
                    if first {
                        button.request_focus();
                    }
                    cancel = button.clicked();
                    approve = ui.button(label(Key::BatchOverwrite)).clicked();
                });
            });
            if cancel || response.should_close() {
                self.page = Page::Settings;
            } else if !first
                && approve
                && ctx.current_pass_index() == 0
                && let Page::Confirm { plan, .. } =
                    std::mem::replace(&mut self.page, Page::Settings)
            {
                let progress = self.progress.clone();
                self.spawn(ctx, false, move |cancel, ctx| {
                    run(*plan, cancel, ctx, &progress)
                });
            }
            return true;
        }
        match self.form.show(ctx, app, self.error) {
            Action::Close => return false,
            Action::Start => self.start(ctx, app),
            Action::Folder(initial) => self.spawn(ctx, true, move |_, _| {
                Ok(Outcome::Folder(System::pick_folder(initial.as_deref())))
            }),
            Action::Image => self.spawn(ctx, true, |_, _| {
                Ok(Outcome::Image(System::pick_open_path()))
            }),
            Action::None => {}
        }
        true
    }

    fn status(&self, ctx: &egui::Context, lang: Language) -> bool {
        let label = |key| text(lang, key);
        let mut clicked = false;
        let picker = self.task.as_ref().is_some_and(|task| task.picker);
        let response = egui::Modal::new(egui::Id::unique("batch-status")).show(ctx, |ui| {
            dialog_width(ui);
            let Ok(p) = self.progress.try_lock() else {
                ctx.request_repaint();
                return;
            };
            let heading = match self.page {
                Page::Finished(key) => key,
                _ if picker => Key::BatchPicking,
                _ if self
                    .task
                    .as_ref()
                    .is_some_and(|task| task.cancel.is_cancelled()) =>
                {
                    Key::BatchCancelling
                }
                _ if p.running => Key::BatchRunning,
                _ => Key::BatchCheck,
            };
            ui.heading(label(heading));
            if !picker {
                ui.horizontal_wrapped(|ui| {
                    for (key, count) in [
                        (Key::BatchDone, p.done),
                        (Key::BatchSkipped, p.skipped),
                        (Key::BatchFailed, p.errors.len()),
                        (Key::BatchTotal, p.total),
                    ] {
                        ui.label(format!("{} {count}", label(key)));
                    }
                    if !p.warnings.is_empty() {
                        ui.label(format!(
                            "{} {}",
                            label(Key::BatchWarnings),
                            p.warnings.len()
                        ));
                    }
                });
                let processed = p.processed();
                ui.add(egui::ProgressBar::new(
                    processed as f32 / p.total.max(1) as f32,
                ));
                let details = p.errors.len() + p.warnings.len();
                if details != 0 {
                    let height = (ctx.content_rect().height() - 154.).clamp(36., 260.);
                    let row = ui.text_style_height(&egui::TextStyle::Body);
                    egui::ScrollArea::vertical().max_height(height).show_rows(
                        ui,
                        row,
                        details,
                        |ui, rows| {
                            for index in rows {
                                let (path, reason) = p
                                    .errors
                                    .get(index)
                                    .unwrap_or_else(|| &p.warnings[index - p.errors.len()]);
                                let name = path.file_name().unwrap_or_default().to_string_lossy();
                                let message = format!("{}  {}", name, label(*reason));
                                let row = ui.add(egui::Label::new(message).truncate());
                                let details = format!("{}\n{}", path.display(), label(*reason));
                                delayed_tooltip(&row, &GlassTheme::from_ui(ui), &details, None);
                            }
                        },
                    );
                }
                clicked = ui
                    .button(label(if self.task.is_some() {
                        Key::Cancel
                    } else {
                        Key::Close
                    }))
                    .clicked();
            }
        });
        if !picker && (clicked || response.should_close()) {
            if let Some(task) = &self.task {
                task.cancel.cancel();
            } else {
                return false;
            }
        }
        true
    }
}

fn run(
    plan: Prepared,
    cancel: &CancelToken,
    ctx: &egui::Context,
    progress: &Mutex<Progress>,
) -> Result<Outcome, Key> {
    let lock = || {
        progress
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    lock().running = true;
    ctx.request_repaint();
    worker::run(plan, cancel, |path, item| {
        lock().record(path, item);
        ctx.request_repaint();
    });
    Ok(Outcome::Finished)
}

fn dialog_width(ui: &mut egui::Ui) {
    ui.set_width((ui.ctx().content_rect().width() - 40.).clamp(160., 560.));
}

fn body_height(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().height() - 104.).clamp(68., 660.)
}

fn path_list(ui: &mut egui::Ui, paths: &[PathBuf], height: f32) {
    let row = ui.text_style_height(&egui::TextStyle::Body);
    egui::ScrollArea::vertical()
        .id_salt("batch-paths")
        .max_height(height)
        .show_rows(ui, row, paths.len(), |ui, rows| {
            for path in &paths[rows] {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let row = ui.add(egui::Label::new(name).truncate());
                delayed_tooltip(
                    &row,
                    &GlassTheme::from_ui(ui),
                    &path.to_string_lossy(),
                    None,
                );
            }
        });
}
