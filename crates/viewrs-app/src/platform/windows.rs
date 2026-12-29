use std::{
    env, fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use eframe::egui::{self, FontData, FontDefinitions, FontId, text::Fonts};
use viewrs_core::RgbaBuffer;

use super::{FONT_NAME, Instance, Platform};
use interprocess::{
    ConnectWaitMode,
    os::windows::named_pipe::{DuplexPipeStream, PipeListenerOptions, pipe_mode::Bytes},
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    sync::atomic::{AtomicBool, Ordering},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub struct System;

impl System {
    #[allow(unsafe_code)]
    pub(crate) fn file_identity(file: &fs::File) -> io::Result<super::FileIdentity> {
        use ::windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{
                FILE_BASIC_INFO, FILE_ID_INFO, FILE_STANDARD_INFO, FileBasicInfo, FileIdInfo,
                FileStandardInfo, GetFileInformationByHandleEx,
            },
        };
        use std::os::windows::io::AsRawHandle;

        let handle = HANDLE(file.as_raw_handle());
        let mut id = FILE_ID_INFO::default();
        let mut status = FILE_STANDARD_INFO::default();
        let mut times = FILE_BASIC_INFO::default();
        // SAFETY: file keeps the borrowed handle alive. Each synchronous call
        // uses the exact writable structure and byte size for its info class.
        unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                (&raw mut id).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )?;
            GetFileInformationByHandleEx(
                handle,
                FileStandardInfo,
                (&raw mut status).cast(),
                size_of::<FILE_STANDARD_INFO>() as u32,
            )?;
            GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                (&raw mut times).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )?;
        }
        if id.FileId.Identifier == [0; 16] || status.DeletePending || status.Directory {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(super::FileIdentity {
            id: super::FileId(id.VolumeSerialNumber, id.FileId.Identifier),
            links: status.NumberOfLinks,
            changed: times.ChangeTime,
        })
    }

    pub(crate) fn pin_directory(path: &Path) -> io::Result<fs::File> {
        use ::windows::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
    }

    pub(crate) fn create_staging(path: &Path) -> io::Result<fs::File> {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(path)
    }

    pub(crate) fn protected_reader(path: &Path) -> io::Result<fs::File> {
        use ::windows::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
    }

    pub(crate) fn reparse(metadata: &fs::Metadata) -> bool {
        use ::windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    }

    pub(crate) fn allowed_root(path: &Path) -> bool {
        use std::path::{Component, Prefix};
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return false;
        };
        match prefix.kind() {
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => true,
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                server.to_str().is_some_and(viewrs_core::valid_name)
                    && share.to_str().is_some_and(|name| {
                        viewrs_core::valid_name(name)
                            && !name.eq_ignore_ascii_case("pipe")
                            && !name.eq_ignore_ascii_case("mailslot")
                    })
            }
            _ => false,
        }
    }
}

fn release_body(mut response: ureq::http::Response<ureq::Body>) -> io::Result<Vec<u8>> {
    if response.status() != ureq::http::StatusCode::OK {
        return Err(io::ErrorKind::InvalidData.into());
    }
    response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(io::Error::other)
}

impl Platform for System {
    fn fetch_latest_release() -> io::Result<Vec<u8>> {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        let response = agent
            .get("https://api.github.com/repos/xiaosa305/viewrs/releases/latest")
            .header("User-Agent", concat!("viewrs/", env!("CARGO_PKG_VERSION")))
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(io::Error::other)?;
        release_body(response)
    }

    fn open_default_apps_settings() -> io::Result<()> {
        std::process::Command::new("explorer.exe")
            .arg("ms-settings:defaultapps")
            .spawn()
            .map(|_| ())
    }

    fn open_external_url(url: &str) -> io::Result<()> {
        if !super::valid_project_url(url) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        std::process::Command::new("explorer.exe")
            .arg(url)
            .spawn()
            .map(|_| ())
    }

    fn chinese_font(labels: &[&str]) -> Option<FontData> {
        let root = PathBuf::from(env::var_os("SystemRoot")?).join("Fonts");
        select_font(
            |name| fs::read(root.join(name)).ok(),
            |font| {
                let mut probe = probe_fonts(font, FontDefinitions::default());
                let id = FontId::default();
                labels.iter().all(|s| probe.has_glyphs(&id, s))
            },
        )
    }

    fn move_to_trash(path: &Path) -> io::Result<()> {
        trash::delete(path).map_err(io::Error::other)
    }

    fn pick_folder(initial: Option<&Path>) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new();
        if let Some(folder) = initial {
            dialog = dialog.set_directory(folder);
        }
        dialog.pick_folder()
    }

    #[allow(unsafe_code)]
    fn move_no_replace(source: &Path, target: &Path) -> io::Result<()> {
        use ::windows::{
            Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW},
            core::PCWSTR,
        };
        use std::os::windows::ffi::OsStrExt;

        fn wide(path: &Path) -> io::Result<Vec<u16>> {
            let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
            if units.contains(&0) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            units.push(0);
            Ok(units)
        }
        let from = wide(source)?;
        let to = wide(target)?;
        // SAFETY: 两个以 NUL 结尾的 UTF-16 缓冲区在同步调用期间有效，零标志禁止覆盖和跨卷复制。
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVE_FILE_FLAGS(0),
            )
        }
        .map_err(|error| io::Error::from_raw_os_error(error.code().0 & 0xffff))
    }

    fn pick_open_path() -> Option<PathBuf> {
        rfd::FileDialog::new().pick_file()
    }
    fn pick_save_path(suggested: &Path, extension: &str) -> Option<PathBuf> {
        let mut dialog =
            rfd::FileDialog::new().add_filter(extension.to_ascii_uppercase(), &[extension]);
        if let Some(directory) = suggested
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            dialog = dialog.set_directory(directory);
        }
        if let Some(name) = suggested.file_name().and_then(|name| name.to_str()) {
            dialog = dialog.set_file_name(name);
        }
        dialog.save_file()
    }

    fn copy_text_to_clipboard(text: &str) -> io::Result<()> {
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_text(text))
            .map_err(io::Error::other)
    }

    fn copy_rgba_to_clipboard(pixels: &RgbaBuffer) -> io::Result<()> {
        let image = arboard::ImageData {
            width: pixels.width() as usize,
            height: pixels.height() as usize,
            bytes: pixels.as_bytes().into(),
        };
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_image(image))
            .map_err(io::Error::other)
    }
}

type Pipe = DuplexPipeStream<Bytes>;
const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_PAYLOAD: usize = 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    paths: Vec<PathBuf>,
}

impl System {
    pub(crate) fn start_instance(
        config: Option<&Path>,
        paths: &[PathBuf],
    ) -> io::Result<Option<Instance>> {
        let mut hash = DefaultHasher::new();
        for key in ["USERDOMAIN", "USERNAME", "SESSIONNAME"] {
            env::var_os(key).hash(&mut hash);
        }
        config.hash(&mut hash);
        start_pipe(
            &format!(r"\\.\pipe\viewrs-ipc-{:016x}", hash.finish()),
            paths,
        )
    }
}

fn connect(name: &str) -> io::Result<Pipe> {
    let pipe = Pipe::connect_by_path_with_wait_mode(name, ConnectWaitMode::Timeout(TIMEOUT))?;
    pipe.set_nonblocking(true)?;
    if pipe.client_session_id()? != pipe.server_session_id()? {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(pipe)
}

fn listen(name: &str) -> io::Result<Instance> {
    let server = PipeListenerOptions::new()
        .path(name)
        .accept_remote(false)
        .nonblocking(true)
        .input_buffer_size_hint(65536)
        .create_duplex::<Bytes>()?;
    let sender = Instance::default();
    let inbox = sender.inbox.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let closing = stop.clone();
    let worker = thread::Builder::new()
        .name("viewrs-ipc".into())
        .spawn(move || {
            while !closing.load(Ordering::Acquire) {
                match server.accept() {
                    Ok(pipe) => {
                        let exchange = Exchange::new(pipe, &closing);
                        let accepted = exchange.receive(&sender).is_ok();
                        // Retain the server handle until the client has read the reply.
                        if exchange.write(&[u8::from(accepted)]).is_ok() {
                            let _ = exchange.read(&mut [0]);
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::park_timeout(Duration::from_millis(30))
                    }
                    Err(_) => {
                        sender.listener_failed();
                        break;
                    }
                }
            }
        })?;
    Ok(Instance {
        inbox,
        _listener: Some(Listener {
            stop,
            worker: Some(worker),
        }),
    })
}

fn start_pipe(name: &str, paths: &[PathBuf]) -> io::Result<Option<Instance>> {
    let pipe = match connect(name) {
        Ok(pipe) => pipe,
        Err(error) if error.kind() == io::ErrorKind::NotFound => match listen(name) {
            Ok(instance) => return Ok(Some(instance)),
            // Another process may have won FILE_FLAG_FIRST_PIPE_INSTANCE after our initial probe.
            Err(_) => connect(name)?,
        },
        Err(error) => return Err(error),
    };
    let paths = paths
        .iter()
        .map(std::path::absolute)
        .collect::<io::Result<_>>()?;
    let body = serde_json::to_vec(&Request { paths })?;
    if body.len() > MAX_PAYLOAD {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let stop = AtomicBool::new(false);
    let exchange = Exchange::new(pipe, &stop);
    exchange.write(&(body.len() as u32).to_le_bytes())?;
    exchange.write(&body)?;
    let mut ack = [0; 1];
    exchange.read(&mut ack)?;
    let _ = exchange.write(&[1]);
    if ack != [1] {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(None)
}

pub(super) struct Listener {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

struct Exchange<'a> {
    pipe: Pipe,
    stop: &'a AtomicBool,
    deadline: Instant,
}

impl Drop for Exchange<'_> {
    fn drop(&mut self) {
        // Never delegate an unbounded FlushFileBuffers to interprocess's limbo thread.
        self.pipe.assume_flushed();
    }
}

impl<'a> Exchange<'a> {
    fn new(pipe: Pipe, stop: &'a AtomicBool) -> Self {
        Self {
            pipe,
            stop,
            deadline: Instant::now() + TIMEOUT,
        }
    }

    fn progress(&self, mut operation: impl FnMut() -> io::Result<usize>) -> io::Result<usize> {
        while !self.stop.load(Ordering::Acquire) && Instant::now() < self.deadline {
            match operation() {
                // PIPE_NOWAIT: interprocess can convert ERROR_NO_DATA (232) to Ok(0).
                Err(e)
                    if e.raw_os_error() == Some(232) || e.kind() == io::ErrorKind::WouldBlock => {}
                Ok(0) => {}
                result => return result,
            }
            thread::sleep(Duration::from_millis(2));
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    fn read(&self, mut bytes: &mut [u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let n = self.progress(|| (&self.pipe).read(bytes))?;
            bytes = &mut bytes[n..];
        }
        Ok(())
    }

    fn write(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let n = self.progress(|| (&self.pipe).write(bytes))?;
            bytes = &bytes[n..];
        }
        Ok(())
    }

    fn receive(&self, sender: &Instance) -> io::Result<()> {
        if self.pipe.client_session_id()? != self.pipe.server_session_id()? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut header = [0; 4];
        self.read(&mut header)?;
        let len = u32::from_le_bytes(header) as usize;
        if len > MAX_PAYLOAD {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut body = vec![0; len];
        self.read(&mut body)?;
        let request: Request = serde_json::from_slice(&body)?;
        if request
            .paths
            .iter()
            .any(|p| !p.is_absolute() || p.as_os_str().as_encoded_bytes().contains(&0))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        sender.enqueue(request.paths)
    }
}

#[test]
fn update_response_rejects_redirects_errors_and_oversized_content() {
    let response = |status, size| {
        ureq::http::Response::builder()
            .status(status)
            .body(ureq::Body::builder().reader(std::io::repeat(0).take(size)))
            .unwrap()
    };
    let limit = 1024 * 1024;
    assert_eq!(
        release_body(response(200, limit)).unwrap().len(),
        limit as usize
    );
    assert!(release_body(response(200, limit + 1)).is_err());
    assert!(release_body(response(302, 1)).is_err());
    assert!(release_body(response(404, 1)).is_err());
}

#[cfg(test)]
mod pipe_tests {
    use super::*;

    fn pipe_name(label: &str) -> String {
        format!(r"\\.\pipe\viewrs-test-{}-{label}", std::process::id())
    }

    #[test]
    fn pipe_forwards_unicode_and_empty_focus_then_releases_name() {
        let name = pipe_name("roundtrip");
        let instance = start_pipe(&name, &[]).unwrap().unwrap();
        let paths = [PathBuf::from("文件夹/照片🌿.png"), PathBuf::from("abc.png")];
        assert!(start_pipe(&name, &paths).unwrap().is_none());
        assert!(instance.take_focus());
        assert_eq!(
            instance.next_paths().unwrap(),
            paths.map(|p| std::path::absolute(p).unwrap())
        );
        assert!(start_pipe(&name, &[]).unwrap().is_none());
        assert!(instance.take_focus());
        assert!(instance.next_paths().is_none());
        drop(instance);
        assert!(start_pipe(&name, &[]).unwrap().is_some());
    }

    #[test]
    fn pipe_rejects_invalid_frames_and_recovers() {
        let name = pipe_name("invalid");
        let instance = start_pipe(&name, &[]).unwrap().unwrap();
        let stop = AtomicBool::new(false);
        for body in [b"invalid".as_slice(), br#"{"paths":["relative"]}"#, b""] {
            let exchange = Exchange::new(connect(&name).unwrap(), &stop);
            let len = if body.is_empty() {
                MAX_PAYLOAD + 1
            } else {
                body.len()
            };
            exchange.write(&(len as u32).to_le_bytes()).unwrap();
            exchange.write(body).unwrap();
            let mut reply = [1];
            exchange.read(&mut reply).unwrap();
            assert_eq!(reply, [0]);
            exchange.write(&[1]).unwrap();
            assert!(!instance.take_focus());
        }
        assert!(start_pipe(&name, &[]).unwrap().is_none());
        assert!(instance.take_focus());
    }

    #[test]
    fn racing_instances_elect_one_server_and_forward_once() {
        let name = pipe_name("race");
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let workers = ["a.png", "b.png"].map(|file| {
            let barrier = barrier.clone();
            let name = name.clone();
            thread::spawn(move || {
                barrier.wait();
                start_pipe(&name, &[PathBuf::from(file)]).unwrap()
            })
        });
        let [a, b] = workers.map(|worker| worker.join().unwrap());
        assert_ne!(a.is_some(), b.is_some());
        let forwarded = if a.is_some() { "b.png" } else { "a.png" };
        let server = a.or(b).unwrap();
        assert!(server.take_focus());
        assert_eq!(
            server.next_paths().unwrap(),
            [std::path::absolute(forwarded).unwrap()]
        );
        assert!(server.next_paths().is_none());
    }

    #[test]
    fn full_queue_refuses_new_opens_without_losing_accepted_paths() {
        let name = pipe_name("capacity");
        let instance = listen(&name).unwrap();
        for i in 0..32 {
            instance
                .enqueue(vec![PathBuf::from(format!("{i}.png"))])
                .unwrap();
        }
        assert!(start_pipe(&name, &["overflow.png".into()]).is_err());
        assert!(start_pipe(&name, &[]).unwrap().is_none());
        assert!(instance.take_focus());
        for i in 0..32 {
            assert_eq!(
                instance.next_paths().unwrap(),
                [PathBuf::from(format!("{i}.png"))]
            );
        }
        assert!(instance.next_paths().is_none());
        assert!(instance.begin_close());
        assert!(start_pipe(&name, &[]).is_err());
    }

    #[test]
    fn no_ack_times_out_without_sending_again() {
        let name = pipe_name("no-ack");
        let server = PipeListenerOptions::new()
            .path(name.as_str())
            .nonblocking(true)
            .create_duplex::<Bytes>()
            .unwrap();
        let start = Instant::now();
        assert!(matches!(start_pipe(&name, &[]), Err(e) if e.kind() == io::ErrorKind::TimedOut));
        assert!(start.elapsed() < TIMEOUT + Duration::from_secs(2));
        drop(server);
    }

    #[test]
    fn pipe_shutdown_interrupts_stalled_client() {
        let name = pipe_name("shutdown");
        let instance = start_pipe(&name, &[]).unwrap().unwrap();
        let _peer = connect(&name).unwrap();
        thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        drop(instance);
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}

fn select_font(
    mut read: impl FnMut(&str) -> Option<Vec<u8>>,
    mut supports: impl FnMut(&FontData) -> bool,
) -> Option<FontData> {
    for (file, count) in [
        ("msyh.ttc", 2),
        ("Deng.ttf", 1),
        ("simhei.ttf", 1),
        ("simsun.ttc", 2),
    ] {
        let Some(bytes) = read(file) else {
            continue;
        };
        let blob = Arc::new(bytes);
        for index in 0..count {
            let font = FontData::from_blob(blob.clone(), index);
            if supports(&font) {
                return Some(font);
            }
        }
    }
    None
}

fn probe_fonts(font: &FontData, defaults: FontDefinitions) -> Fonts {
    let data = font.clone();
    Fonts::new(Default::default(), defaults).with_font_providers(vec![Arc::new(
        move |_: &egui::FallbackRequest<'_>| {
            Some(egui::FontInsert::new(FONT_NAME, data.clone(), vec![]))
        },
    )])
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::FontFamily;

    #[test]
    fn each_file_is_read_once_and_search_stops_at_first_matching_face() {
        let mut files = Vec::new();
        let mut faces = Vec::new();
        let font = select_font(
            |file| {
                files.push(file.to_owned());
                Some(vec![files.len() as u8])
            },
            |font| {
                faces.push((font.bytes()[0], font.index));
                font.index == 1
            },
        )
        .unwrap();
        assert_eq!(files, ["msyh.ttc"]);
        assert_eq!(faces, [(1, 0), (1, 1)]);
        let definitions = super::super::definitions(font);
        assert_eq!(definitions.font_data[FONT_NAME].index, 1);
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            assert_eq!(definitions.families[&family].last().unwrap(), FONT_NAME);
        }
    }

    #[test]
    fn unreadable_and_invalid_fonts_fall_through() {
        let mut files = Vec::new();
        let font = select_font(
            |file| {
                files.push(file.to_owned());
                (file != "Deng.ttf").then(|| vec![0; 32])
            },
            |font| {
                probe_fonts(font, FontDefinitions::default()).has_glyphs(&FontId::default(), "图")
            },
        );
        assert!(font.is_none());
        assert_eq!(files, ["msyh.ttc", "Deng.ttf", "simhei.ttf", "simsun.ttc"]);
    }

    #[test]
    fn probe_requires_a_valid_face_with_matching_glyphs() {
        let defaults = FontDefinitions::default();
        let mut data = (*defaults.font_data["Hack"]).clone();
        let id = FontId::default();
        let mut probe = probe_fonts(&data, FontDefinitions::empty());
        assert!(probe.has_glyphs(&id, "viewrs"));
        assert!(!probe.has_glyphs(&id, "图"));
        data.index = 1;
        let mut invalid = probe_fonts(&data, FontDefinitions::empty());
        assert!(!invalid.has_glyphs(&id, "viewrs"));
    }
}
