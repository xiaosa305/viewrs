use std::{
    io,
    thread::{self, JoinHandle},
    time::Duration,
};

use eframe::egui;
use viewrs_core::{AppVersion, CancelToken};

use crate::platform::{Platform, System, valid_project_url};

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
}

#[derive(Default, Debug, PartialEq)]
pub(super) enum Status {
    #[default]
    Idle,
    Checking,
    Current,
    NoStableRelease,
    Available {
        version: AppVersion,
        url: String,
    },
    Failed,
}

fn parse(body: &[u8], current: &str) -> io::Result<Status> {
    let release: Release = serde_json::from_slice(body)?;
    if release.draft || release.prerelease {
        return Ok(Status::NoStableRelease);
    }
    if !valid_project_url(&release.html_url) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let version: AppVersion = release.tag_name.parse().map_err(io::Error::other)?;
    let current = current.parse().map_err(io::Error::other)?;
    if version.is_newer_than(&current) {
        Ok(Status::Available {
            version,
            url: release.html_url,
        })
    } else {
        Ok(Status::Current)
    }
}

#[derive(Default)]
pub(super) struct Updates {
    startup_enabled: Option<bool>,
    generation: u64,
    cancel: CancelToken,
    worker: Option<JoinHandle<(u64, Status)>>,
    pub(super) status: Status,
}

impl Updates {
    pub(super) fn should_check_on_startup(&mut self, first_frame: bool, enabled: bool) -> bool {
        let initial = self.startup_enabled.get_or_insert(enabled);
        !first_frame && std::mem::take(initial) && enabled && self.generation == 0
    }

    pub(super) fn check(&mut self, ctx: &egui::Context) {
        self.start(ctx, System::fetch_latest_release);
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        fetch: impl FnOnce() -> io::Result<Vec<u8>> + Send + 'static,
    ) {
        if self.worker.is_some() {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.cancel = CancelToken::new();
        let cancel = self.cancel.clone();
        let repaint = ctx.clone();
        let worker = thread::Builder::new()
            .name("viewrs-update".into())
            .spawn(move || {
                let status = if cancel.is_cancelled() {
                    Status::Idle
                } else {
                    fetch()
                        .and_then(|body| {
                            if cancel.is_cancelled() {
                                return Ok(Status::Idle);
                            }
                            parse(&body, env!("CARGO_PKG_VERSION"))
                        })
                        .unwrap_or(Status::Failed)
                };
                repaint.request_repaint();
                (generation, status)
            });
        self.status = match worker {
            Ok(worker) => {
                self.worker = Some(worker);
                Status::Checking
            }
            Err(_) => Status::Failed,
        };
        ctx.request_repaint();
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            // The worker can wake the UI just before its thread returns.
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if let Some(worker) = self.worker.take() {
            match worker.join() {
                Ok((generation, status))
                    if generation == self.generation && !self.cancel.is_cancelled() =>
                {
                    self.status = status;
                }
                Ok(_) => {}
                Err(_) => self.status = Status::Failed,
            }
        }
    }
}

impl Drop for Updates {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Instant};
    use viewrs_core::AppConfig;

    fn release(tag: &str) -> serde_json::Value {
        serde_json::json!({
            "tag_name": tag,
            "html_url": "https://github.com/xiaosa305/viewrs/releases/tag/v0.10.0",
            "draft": false,
            "prerelease": false
        })
    }

    #[test]
    fn stable_release_compares_numeric_versions_and_validates_url() {
        let check = |value: serde_json::Value| parse(&serde_json::to_vec(&value).unwrap(), "0.3.0");
        assert_eq!(
            check(release("v0.10.0")).unwrap(),
            Status::Available {
                version: "0.10.0".parse().unwrap(),
                url: "https://github.com/xiaosa305/viewrs/releases/tag/v0.10.0".into()
            }
        );
        for tag in ["0.3.0", "v0.2.9"] {
            assert_eq!(check(release(tag)).unwrap(), Status::Current);
        }
        for tag in ["v1.2.3-beta", "v01.0.1", "v1"] {
            assert!(check(release(tag)).is_err());
        }
        let mut invalid = release("v1.0.0");
        invalid["html_url"] = "https://github.com/xiaosa305/viewrs/../another".into();
        assert!(check(invalid).is_err());
        assert!(check(serde_json::json!({})).is_err());
    }

    #[test]
    fn drafts_and_prereleases_do_not_offer_downloads() {
        for flag in ["draft", "prerelease"] {
            let mut data = release("v0.10.0-beta");
            data[flag] = true.into();
            assert_eq!(
                parse(&serde_json::to_vec(&data).unwrap(), "0.3.0").unwrap(),
                Status::NoStableRelease
            );
        }
    }

    #[test]
    fn startup_requires_saved_opt_in_and_waits_until_after_first_frame() {
        let mut updates = Updates::default();
        let enabled = AppConfig::default().check_updates_on_startup;
        assert!(!enabled);
        assert!(!updates.should_check_on_startup(true, enabled));
        assert!(!updates.should_check_on_startup(false, true));
        assert!(updates.worker.is_none());
        let mut enabled = Updates::default();
        assert!(!enabled.should_check_on_startup(true, true));
        assert!(enabled.should_check_on_startup(false, true));
        assert!(!enabled.should_check_on_startup(false, true));
    }

    fn settle(updates: &mut Updates, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while updates.worker.is_some() {
            assert!(Instant::now() < deadline);
            updates.poll(ctx);
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn background_check_rejects_reentry_then_allows_retry_after_failure() {
        let ctx = egui::Context::default();
        let mut updates = Updates::default();
        let (release_worker, wait) = mpsc::channel();
        updates.start(&ctx, move || {
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            Err(io::ErrorKind::TimedOut.into())
        });
        assert_eq!(updates.status, Status::Checking);
        let generation = updates.generation;
        updates.start(&ctx, || Ok(vec![]));
        assert_eq!(generation, updates.generation);
        release_worker.send(()).unwrap();
        settle(&mut updates, &ctx);
        assert_eq!(updates.status, Status::Failed);
        updates.start(&ctx, || {
            Ok(serde_json::to_vec(&release("v900.0.0")).unwrap())
        });
        settle(&mut updates, &ctx);
        assert!(matches!(updates.status, Status::Available { .. }));
    }

    #[test]
    fn stale_and_cancelled_responses_do_not_replace_current_result() {
        let ctx = egui::Context::default();
        let mut updates = Updates::default();
        for cancel in [false, true] {
            updates.start(&ctx, || Err(io::ErrorKind::TimedOut.into()));
            if cancel {
                updates.cancel.cancel();
            } else {
                updates.generation += 1;
            }
            updates.status = Status::Current;
            settle(&mut updates, &ctx);
            assert_eq!(updates.status, Status::Current);
        }
    }
}
