use super::{Key, Viewrs, egui, persistence};
use std::{
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::Duration,
};
use viewrs_core::StarStore;

pub(super) enum Change {
    Add(PathBuf),
    Remove(PathBuf),
    Rename(PathBuf, PathBuf),
}

fn read_store(bytes: Option<&[u8]>) -> Result<StarStore, Key> {
    match bytes {
        Some(data) => serde_json::from_slice(data).map_err(|_| Key::StarsFailed),
        None => Ok(StarStore::default()),
    }
}

fn update(path: &Path, change: Change) -> Result<StarStore, Key> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| Key::StarsFailed)?;
    }
    // A separate lock survives replacement of the JSON file.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|_| Key::StarsFailed)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(20))
            }
            Err(_) => return Err(Key::StarsFailed),
        }
    }
    let previous = persistence::read(path).map_err(|_| Key::StarsFailed)?;
    let mut store = read_store(previous.as_deref())?;
    match change {
        Change::Add(file) if !store.is_starred(&file) => {
            store.toggle(&file).map_err(|_| Key::StarsLimit)?;
        }
        Change::Add(_) => {}
        Change::Remove(file) => store.on_removed(&file),
        Change::Rename(old, new) => store.on_renamed(&old, &new),
    }
    let mut bytes = serde_json::to_vec(&store).map_err(|_| Key::StarsFailed)?;
    bytes.push(b'\n');
    persistence::replace_file(path, &bytes, previous.as_deref()).map_err(|_| Key::StarsFailed)?;
    Ok(store)
}

#[derive(Default)]
pub(super) struct Stars {
    path: Option<PathBuf>,
    pub data: StarStore,
    pub error: Option<Key>,
    initialized: bool,
    file_change: bool,
    worker: Option<JoinHandle<Result<StarStore, Key>>>,
}

impl Stars {
    pub fn loading(&self) -> bool {
        !self.initialized && self.worker.is_some()
    }

    pub fn file_change(&mut self, ctx: &egui::Context, change: Change) {
        self.change(ctx, change);
        self.file_change = self.writing();
    }

    pub fn ready(&self) -> bool {
        self.initialized && self.worker.is_none()
    }
    pub fn writing(&self) -> bool {
        self.initialized && self.worker.is_some()
    }

    fn start(&mut self, ctx: &egui::Context, change: Option<Change>) {
        let Some(path) = self.path.clone() else {
            self.error = Some(Key::StarsFailed);
            return;
        };
        if self.worker.is_some() || (change.is_some() && !self.initialized) {
            return;
        }
        self.error = None;
        match thread::Builder::new()
            .name("viewrs-stars".into())
            .spawn(move || match change {
                None => read_store(
                    persistence::read(&path)
                        .map_err(|_| Key::StarsFailed)?
                        .as_deref(),
                ),
                Some(change) => update(&path, change),
            }) {
            Ok(worker) => self.worker = Some(worker),
            Err(_) => self.error = Some(Key::StarsFailed),
        }
        ctx.request_repaint();
    }

    pub fn change(&mut self, ctx: &egui::Context, change: Change) {
        self.start(ctx, Some(change));
    }

    fn poll(&mut self, ctx: &egui::Context) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };
        if !worker.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(20));
            return false;
        }
        if let Some(worker) = self.worker.take() {
            match worker.join().unwrap_or(Err(Key::StarsFailed)) {
                Ok(data) => {
                    self.data = data;
                    self.initialized = true;
                    self.error = None;
                }
                Err(error) => {
                    self.error = Some(error);
                }
            }
        }
        true
    }
}
impl Drop for Stars {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Viewrs {
    pub(crate) fn attach_stars(&mut self, ctx: &egui::Context, config: Option<PathBuf>) {
        self.stars.path = config.map(|path| path.with_file_name("stars.json"));
        self.stars.start(ctx, None);
    }

    pub(super) fn poll_stars(&mut self, ctx: &egui::Context) {
        let writing = self.stars.writing();
        if !self.stars.poll(ctx) {
            return;
        }
        let file_change = std::mem::take(&mut self.stars.file_change);
        if let Some(error) = self.stars.error {
            let error = if file_change {
                Key::FileStarsFailed
            } else {
                error
            };
            self.stars.error = Some(error);
            self.viewer.error = Some(error);
            if writing && matches!(self.pending, Some(super::PendingAction::Close)) {
                self.pending = None;
            }
        } else if writing {
            if matches!(self.viewer.error, Some(Key::StarsFailed | Key::StarsLimit)) {
                self.viewer.error = None;
            }
            if self.star_filter() {
                self.refresh_filter(ctx, true);
            }
        }
        if writing {
            self.resume_pending(ctx);
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::Album;
    use std::{sync::Arc, time::Instant};

    fn finish(stars: &mut Stars, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(6);
        while !stars.poll(ctx) {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    }

    #[test]
    fn stars_load_and_save_only_after_initialization_and_keep_damaged_data() {
        let temp = Album::new();
        let path = temp.0.join("stars.json");
        let photo = temp.image("photo.pbm");
        let ctx = egui::Context::default();
        let mut stars = Stars::default();
        stars.path = Some(path.clone());
        stars.start(&ctx, None);
        assert!(!stars.ready());
        stars.change(&ctx, Change::Add(photo.clone()));
        finish(&mut stars, &ctx);
        assert!(stars.data.is_empty() && !path.exists());
        stars.change(&ctx, Change::Add(photo.clone()));
        finish(&mut stars, &ctx);
        assert!(stars.ready() && stars.data.is_starred(&photo));
        assert!(
            serde_json::from_slice::<StarStore>(&fs::read(&path).unwrap())
                .unwrap()
                .is_starred(&photo)
        );
        fs::write(&path, b"[broken").unwrap();
        stars.change(&ctx, Change::Remove(photo.clone()));
        finish(&mut stars, &ctx);
        assert_eq!(stars.error, Some(Key::StarsFailed));
        assert!(stars.data.is_starred(&photo));
        let mut fresh = Stars::default();
        fresh.path = Some(path.clone());
        fresh.start(&ctx, None);
        finish(&mut fresh, &ctx);
        assert!(!fresh.ready() && fresh.error == Some(Key::StarsFailed));
        fresh.change(&ctx, Change::Add(photo));
        assert!(fresh.worker.is_none());
        assert_eq!(fs::read(path).unwrap(), b"[broken");
    }

    #[test]
    fn stars_merge_explicit_changes_from_concurrent_instances_without_lost_updates() {
        let temp = Album::new();
        let path = temp.0.join("stars.json");
        let a = temp.image("a.pbm");
        let b = temp.image("b.pbm");
        let gate = Arc::new(std::sync::Barrier::new(3));
        let workers = [a.clone(), b.clone()].map(|photo| {
            let path = path.clone();
            let gate = gate.clone();
            thread::spawn(move || {
                gate.wait();
                update(&path, Change::Add(photo))
            })
        });
        gate.wait();
        for worker in workers {
            worker.join().unwrap().unwrap();
        }
        let merged = update(&path, Change::Add(a.clone())).unwrap();
        assert_eq!(merged.len(), 2);
        assert!(merged.is_starred(&a) && merged.is_starred(&b));
        update(&path, Change::Remove(a.clone())).unwrap();
        let result = update(&path, Change::Remove(a.clone())).unwrap();
        assert!(!result.is_starred(&a) && result.is_starred(&b));
        assert!(
            fs::read_dir(&temp.0)
                .unwrap()
                .all(|file| file.unwrap().path().extension().unwrap() != "tmp")
        );
    }

    #[test]
    fn stars_capacity_and_locked_file_report_errors_without_replacing_existing_data() {
        let temp = Album::new();
        let path = temp.0.join("stars.json");
        let entries = (0..viewrs_core::MAX_STARS)
            .map(|n| n.to_string())
            .collect::<Vec<_>>();
        let bytes = serde_json::to_vec(&entries).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(
            update(&path, Change::Add("extra".into())).unwrap_err(),
            Key::StarsLimit
        );
        let lock = fs::File::create(path.with_extension("lock")).unwrap();
        lock.lock().unwrap();
        assert_eq!(
            update(&path, Change::Remove("1".into())).unwrap_err(),
            Key::StarsFailed
        );
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}
