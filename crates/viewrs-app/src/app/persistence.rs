use std::{
    fs::{self, File},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
};

use eframe::egui;
use viewrs_core::AppConfig;

#[derive(Default)]
struct State {
    ctx: Option<egui::Context>,
    loaded: Option<AppConfig>,
    pending: Option<AppConfig>,
    failed: bool,
    closing: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn publish(&self, loaded: Option<AppConfig>, failed: bool) {
        let mut state = self.lock();
        if loaded.is_some() {
            state.loaded = loaded;
        }
        state.failed |= failed;
        let ctx = state.ctx.clone();
        drop(state);
        self.changed.notify_all();
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }

    fn next(&self) -> Option<AppConfig> {
        let mut state = self
            .changed
            .wait_while(self.lock(), |state| {
                state.pending.is_none() && !state.closing
            })
            .unwrap_or_else(PoisonError::into_inner);
        state.pending.take()
    }
}

pub(crate) struct Persistence {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    ready: bool,
}

impl Persistence {
    pub(crate) fn start(resolve: impl FnOnce() -> io::Result<PathBuf> + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        let tasks = shared.clone();
        let worker = thread::Builder::new()
            .name("viewrs-config".into())
            .spawn(move || {
                let Ok((mut store, config)) = resolve().and_then(Store::load) else {
                    tasks.publish(Some(AppConfig::default()), true);
                    return;
                };
                tasks.publish(Some(config), store.corrupt);
                while let Some(config) = tasks.next() {
                    if store.save(&config).is_err() {
                        tasks.publish(None, true);
                    }
                }
            });
        if worker.is_err() {
            shared.publish(Some(AppConfig::default()), true);
        }
        Self {
            shared,
            worker: worker.ok(),
            ready: false,
        }
    }

    pub(crate) fn wait_initial(&mut self) -> AppConfig {
        let state = self
            .shared
            .changed
            .wait_while(self.shared.lock(), |state| state.loaded.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        drop(state);
        self.initial()
    }

    pub(crate) fn initial(&mut self) -> AppConfig {
        let loaded = self.shared.lock().loaded.take();
        self.ready |= loaded.is_some();
        loaded.unwrap_or_default()
    }

    pub(crate) fn attach(&self, ctx: egui::Context) {
        self.shared.lock().ctx = Some(ctx);
    }

    pub(super) fn ready(&self) -> bool {
        self.ready
    }

    pub(super) fn poll(&mut self, config: &mut AppConfig) -> bool {
        let mut state = self.shared.lock();
        if let Some(loaded) = state.loaded.take() {
            *config = loaded;
            self.ready = true;
        }
        std::mem::take(&mut state.failed)
    }

    pub(super) fn save(&self, config: &AppConfig) {
        let mut state = self.shared.lock();
        if !self.ready || self.worker.as_ref().is_none_or(JoinHandle::is_finished) {
            drop(state);
            self.shared.publish(None, true);
            return;
        }
        state.pending = Some(AppConfig {
            language: config.language,
            theme: config.theme,
            instance_mode: config.instance_mode,
            check_updates_on_startup: config.check_updates_on_startup,
            input: config.input.clone(),
        });
        self.shared.changed.notify_one();
    }
}

impl Drop for Persistence {
    fn drop(&mut self) {
        self.shared.lock().closing = true;
        self.shared.changed.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Store {
    path: PathBuf,
    previous: Option<Vec<u8>>,
    corrupt: bool,
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

impl Store {
    fn load(path: PathBuf) -> io::Result<(Self, AppConfig)> {
        let previous = read(&path)?;
        let parsed = previous
            .as_deref()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| AppConfig::from_json_str(text).ok());
        let corrupt = previous.is_some() && parsed.is_none();
        Ok((
            Self {
                path,
                previous,
                corrupt,
            },
            parsed.unwrap_or_default(),
        ))
    }

    fn save(&mut self, config: &AppConfig) -> io::Result<()> {
        let mut bytes = config
            .to_json_pretty()
            .map_err(io::Error::other)?
            .into_bytes();
        bytes.push(b'\n');
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        if self.corrupt
            && let Some(original) = &self.previous
        {
            let backup = self.path.with_extension("json.bak");
            let mut file = File::create_new(backup)?;
            file.write_all(original)?;
            file.sync_all()?;
            self.corrupt = false;
        }
        let temp = self
            .path
            .with_extension(format!("json.{}.tmp", std::process::id()));
        let mut file = File::create_new(&temp)?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            match fs::symlink_metadata(&self.path) {
                Ok(meta) if !meta.is_file() || meta.permissions().readonly() => {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                Err(err) if err.kind() != ErrorKind::NotFound => return Err(err),
                _ => {}
            }
            if read(&self.path)? != self.previous {
                return Err(io::Error::other("configuration changed on disk"));
            }
            fs::rename(&temp, &self.path)
        })();
        if result.is_err() {
            fs::remove_file(temp)?;
        }
        result?;
        self.previous = Some(bytes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use viewrs_core::{Language, ThemeMode};

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "viewrs-config-{}-{:?}",
                std::process::id(),
                thread::current().id()
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir.join("config.json"))
        }

        fn load(&self) -> Persistence {
            let path = self.0.clone();
            let p = Persistence::start(move || Ok(path));
            let (state, timeout) = p
                .shared
                .changed
                .wait_timeout_while(p.shared.lock(), Duration::from_secs(5), |s| {
                    s.loaded.is_none()
                })
                .unwrap();
            assert!(!timeout.timed_out());
            drop(state);
            p
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn pending_load_returns_defaults_and_blocks_early_writes() {
        let temp = Temp::new();
        let saved = AppConfig {
            language: Language::EnUs,
            ..AppConfig::default()
        };
        let original = saved.to_json_pretty().unwrap();
        fs::write(&temp.0, &original).unwrap();
        let (release, wait) = std::sync::mpsc::channel();
        let path = temp.0.clone();
        let mut p = Persistence::start(move || {
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(path)
        });
        let mut config = p.initial();
        assert!(!p.ready());
        assert_eq!(config, AppConfig::default());
        p.save(&config);
        assert!(p.poll(&mut config));
        release.send(()).unwrap();
        let (state, timeout) = p
            .shared
            .changed
            .wait_timeout_while(p.shared.lock(), Duration::from_secs(5), |s| {
                s.loaded.is_none()
            })
            .unwrap();
        assert!(!timeout.timed_out());
        drop(state);
        assert!(!p.poll(&mut config));
        assert!(p.ready());
        assert_eq!(config, saved);
        drop(p);
        assert_eq!(fs::read_to_string(&temp.0).unwrap(), original);
    }

    #[test]
    fn background_writes_flush_last_snapshot_and_leave_no_temporary_files() {
        let temp = Temp::new();
        let mut p = temp.load();
        let mut config = p.initial();
        assert_eq!(config, AppConfig::default());
        assert!(p.ready());
        config.language = Language::EnUs;
        p.save(&config);
        config.theme = ThemeMode::Light;
        p.save(&config);
        drop(p);
        let mut p = temp.load();
        assert_eq!(p.initial(), config);
        config.theme = ThemeMode::System;
        p.save(&config);
        drop(p);
        assert_eq!(temp.load().initial(), config);
        assert!(fs::read(&temp.0).unwrap().ends_with(b"}\n"));
        assert_eq!(fs::read_dir(temp.0.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn damaged_config_is_backed_up_only_after_user_changes_settings() {
        let temp = Temp::new();
        let damaged = b"\xffinvalid";
        fs::write(&temp.0, damaged).unwrap();
        let mut p = temp.load();
        let mut config = AppConfig::default();
        assert!(p.poll(&mut config));
        assert_eq!(config, AppConfig::default());
        let backup = temp.0.with_extension("json.bak");
        assert!(!backup.exists());
        assert_eq!(fs::read(&temp.0).unwrap(), damaged);
        config.theme = ThemeMode::Light;
        p.save(&config);
        drop(p);
        assert_eq!(fs::read(backup).unwrap(), damaged);
        assert_eq!(temp.load().initial(), config);
    }

    #[test]
    fn failed_backup_read_only_and_external_changes_preserve_original() {
        let temp = Temp::new();
        fs::write(&temp.0, b"broken").unwrap();
        fs::write(temp.0.with_extension("json.bak"), b"older").unwrap();
        let (mut store, config) = Store::load(temp.0.clone()).unwrap();
        assert!(store.save(&config).is_err());
        assert_eq!(fs::read(&temp.0).unwrap(), b"broken");
        fs::write(&temp.0, config.to_json_pretty().unwrap()).unwrap();
        let (mut store, _) = Store::load(temp.0.clone()).unwrap();
        let permissions = fs::metadata(&temp.0).unwrap().permissions();
        let mut readonly = permissions.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&temp.0, readonly).unwrap();
        let result = store.save(&config);
        fs::set_permissions(&temp.0, permissions).unwrap();
        assert!(result.is_err());
        fs::write(&temp.0, b"other").unwrap();
        assert!(store.save(&config).is_err());
        assert_eq!(fs::read(&temp.0).unwrap(), b"other");
    }
}
