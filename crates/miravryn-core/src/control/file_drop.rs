use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TrySendError};
use miravryn_adb::{AdbCliFallback, AdbClient, AdbError};
use miravryn_protocol::{ControlMsg, control::SCAN_FILE_PATH_MAX_LEN};
use miravryn_render::{
    TransferItemView, TransferPhaseView, TransferUiHooks, format_bytes, format_eta, format_speed,
};
use tracing::{debug, info, warn};

use super::channel::ControlSender;

const FILE_DROP_QUEUE_CAP: usize = 16;
const COMPLETED_DISMISS_AFTER: Duration = Duration::from_secs(12);
const FAILED_DISMISS_AFTER: Duration = Duration::from_secs(18);
const HOVER_RESUME_GRACE: Duration = Duration::from_secs(3);
const WAKE_THROTTLE: Duration = Duration::from_millis(35);
const ANDROID_NOTIF_THROTTLE: Duration = Duration::from_millis(1500);
const REMOTE_NOTIFIER_JAR_PATH: &str = "/data/local/tmp/miravryn-notifier.jar";
const ANDROID_NOTIFIER_CMD: &str = "CLASSPATH=/data/local/tmp/miravryn-notifier.jar app_process / com.miravryn.server.TransferNotifier --unlink-jar /data/local/tmp/miravryn-notifier.jar";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DroppedPathKind {
    ApkInstall,
    FilePush { remote_path: String },
}

#[derive(Debug, Clone, Default)]
pub struct FileDropStats {
    pub files_dropped: Arc<AtomicU64>,
    pub apks_installed: Arc<AtomicU64>,
    pub files_pushed: Arc<AtomicU64>,
    pub failures: Arc<AtomicU64>,
}

impl FileDropStats {
    pub fn total_processed(&self) -> u64 {
        self.files_dropped.load(Ordering::Relaxed)
    }
}

struct TransferRecord {
    id: u64,
    file_name: String,
    is_apk: bool,
    bytes_transferred: u64,
    total_bytes: u64,
    bytes_per_sec: f64,
    eta_seconds: Option<u64>,
    phase: TransferPhaseView,
    cancel: Arc<AtomicBool>,
    last_sample_at: Instant,
    last_sample_bytes: u64,
    last_wake_at: Instant,
    last_wake_pct: u8,
    finished_at: Option<Instant>,
}

impl TransferRecord {
    fn to_view(
        &self,
        now: Instant,
        hover_paused: bool,
        paused_since: Option<Instant>,
    ) -> TransferItemView {
        let (remaining_dismiss_ratio, dismiss_paused) = match (&self.phase, self.finished_at) {
            (p, Some(done)) if p.is_terminal() => {
                let total = if matches!(p, TransferPhaseView::Failed { .. }) {
                    FAILED_DISMISS_AFTER
                } else {
                    COMPLETED_DISMISS_AFTER
                };
                let effective_now = if hover_paused {
                    paused_since.unwrap_or(now)
                } else {
                    now
                };
                let elapsed = effective_now.saturating_duration_since(done);
                let rem = total.saturating_sub(elapsed);
                let ratio = (rem.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0);
                (Some(ratio), hover_paused)
            }
            _ => (None, false),
        };
        TransferItemView {
            id: self.id,
            file_name: self.file_name.clone(),
            is_apk: self.is_apk,
            bytes_transferred: self.bytes_transferred,
            total_bytes: self.total_bytes,
            bytes_per_sec: self.bytes_per_sec,
            eta_seconds: self.eta_seconds,
            phase: self.phase.clone(),
            remaining_dismiss_ratio,
            dismiss_paused,
        }
    }
}

#[derive(Default)]
struct RegistryInner {
    next_id: u64,
    records: Vec<TransferRecord>,
    wake_cb: Option<Arc<dyn Fn() + Send + Sync>>,
    hover_paused: bool,
    hover_paused_since: Option<Instant>,
}

/// Shared registry tracking live drag-and-drop transfers, installations, progress, and cancellations.
#[derive(Default)]
pub struct TransferRegistry {
    inner: Mutex<RegistryInner>,
}

impl std::fmt::Debug for TransferRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let len = self.inner.lock().map(|g| g.records.len()).unwrap_or(0);
        f.debug_struct("TransferRegistry")
            .field("records", &len)
            .finish()
    }
}

impl TransferRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn set_wake_callback(&self, cb: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut g) = self.inner.lock() {
            g.wake_cb = cb;
        }
    }

    pub fn enqueue_item(
        &self,
        file_name: String,
        is_apk: bool,
        total_bytes: u64,
    ) -> (u64, Arc<AtomicBool>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let now = Instant::now();
        let (id, wake) = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            g.next_id = g.next_id.saturating_add(1).max(1);
            let id = g.next_id;
            g.records.push(TransferRecord {
                id,
                file_name,
                is_apk,
                bytes_transferred: 0,
                total_bytes,
                bytes_per_sec: 0.0,
                eta_seconds: None,
                phase: TransferPhaseView::Queued,
                cancel: Arc::clone(&cancel),
                last_sample_at: now,
                last_sample_bytes: 0,
                last_wake_at: now - WAKE_THROTTLE,
                last_wake_pct: 0,
                finished_at: None,
            });
            (id, g.wake_cb.clone())
        };
        if let Some(cb) = wake {
            cb();
        }
        (id, cancel)
    }

    pub fn mark_immediate_failure(&self, file_name: String, is_apk: bool, error: String) -> u64 {
        let cancel = Arc::new(AtomicBool::new(false));
        let now = Instant::now();
        let (id, wake) = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            g.next_id = g.next_id.saturating_add(1).max(1);
            let id = g.next_id;
            g.records.push(TransferRecord {
                id,
                file_name,
                is_apk,
                bytes_transferred: 0,
                total_bytes: 0,
                bytes_per_sec: 0.0,
                eta_seconds: None,
                phase: TransferPhaseView::Failed { error },
                cancel,
                last_sample_at: now,
                last_sample_bytes: 0,
                last_wake_at: now,
                last_wake_pct: 0,
                finished_at: Some(now),
            });
            (id, g.wake_cb.clone())
        };
        if let Some(cb) = wake {
            cb();
        }
        id
    }

    pub fn mark_transferring(&self, id: u64, total_bytes: u64) {
        let now = Instant::now();
        let wake = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            if let Some(rec) = g.records.iter_mut().find(|r| r.id == id) {
                rec.total_bytes = total_bytes;
                rec.bytes_transferred = 0;
                rec.bytes_per_sec = 0.0;
                rec.eta_seconds = None;
                rec.phase = TransferPhaseView::Transferring;
                rec.last_sample_at = now;
                rec.last_sample_bytes = 0;
                rec.last_wake_at = now;
                rec.last_wake_pct = 0;
                rec.finished_at = None;
            }
            g.wake_cb.clone()
        };
        if let Some(cb) = wake {
            cb();
        }
    }

    pub fn update_progress(&self, id: u64, bytes_transferred: u64) {
        let now = Instant::now();
        let wake = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            let mut should_wake = false;
            if let Some(rec) = g.records.iter_mut().find(|r| r.id == id) {
                if !matches!(rec.phase, TransferPhaseView::Transferring) {
                    return;
                }
                rec.bytes_transferred =
                    bytes_transferred.min(rec.total_bytes.max(bytes_transferred));
                let dt = now.duration_since(rec.last_sample_at).as_secs_f64();
                if dt >= 0.04 || rec.bytes_transferred >= rec.total_bytes {
                    let delta_bytes = rec.bytes_transferred.saturating_sub(rec.last_sample_bytes);
                    if dt > 0.001 && delta_bytes > 0 {
                        let inst = (delta_bytes as f64) / dt;
                        rec.bytes_per_sec = if rec.bytes_per_sec <= 1.0 {
                            inst
                        } else {
                            0.35 * inst + 0.65 * rec.bytes_per_sec
                        };
                    }
                    rec.last_sample_at = now;
                    rec.last_sample_bytes = rec.bytes_transferred;
                }
                rec.eta_seconds =
                    if rec.bytes_per_sec > 1.0 && rec.total_bytes > rec.bytes_transferred {
                        let rem = (rec.total_bytes - rec.bytes_transferred) as f64;
                        Some((rem / rec.bytes_per_sec).ceil() as u64)
                    } else {
                        None
                    };

                let pct = ((rec.bytes_transferred as f64 / rec.total_bytes.max(1) as f64)
                    .clamp(0.0, 1.0)
                    * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as u8;
                if pct != rec.last_wake_pct
                    || rec.bytes_transferred >= rec.total_bytes
                    || now.duration_since(rec.last_wake_at) >= WAKE_THROTTLE
                {
                    rec.last_wake_pct = pct;
                    rec.last_wake_at = now;
                    should_wake = true;
                }
            }
            if should_wake { g.wake_cb.clone() } else { None }
        };
        if let Some(cb) = wake {
            cb();
        }
    }

    pub fn mark_installing(&self, id: u64) {
        let wake = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            if let Some(rec) = g.records.iter_mut().find(|r| r.id == id) {
                rec.phase = TransferPhaseView::Installing;
                rec.eta_seconds = None;
                rec.finished_at = None;
            }
            g.wake_cb.clone()
        };
        if let Some(cb) = wake {
            cb();
        }
    }

    pub fn mark_completed(&self, id: u64, detail: String) {
        let now = Instant::now();
        let wake = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            if let Some(rec) = g.records.iter_mut().find(|r| r.id == id) {
                if rec.total_bytes > 0 {
                    rec.bytes_transferred = rec.total_bytes;
                }
                rec.eta_seconds = Some(0);
                rec.phase = TransferPhaseView::Completed { detail };
                rec.finished_at = Some(now);
            }
            g.wake_cb.clone()
        };
        if let Some(cb) = wake {
            cb();
        }
    }

    pub fn mark_cancelled(&self, id: u64) {
        let now = Instant::now();
        let wake = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            if let Some(rec) = g.records.iter_mut().find(|r| r.id == id) {
                rec.eta_seconds = None;
                rec.phase = TransferPhaseView::Cancelled;
                rec.finished_at = Some(now);
            }
            g.wake_cb.clone()
        };
        if let Some(cb) = wake {
            cb();
        }
    }

    pub fn mark_failed(&self, id: u64, error: String) {
        let now = Instant::now();
        let wake = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            if let Some(rec) = g.records.iter_mut().find(|r| r.id == id) {
                rec.eta_seconds = None;
                rec.phase = TransferPhaseView::Failed { error };
                rec.finished_at = Some(now);
            }
            g.wake_cb.clone()
        };
        if let Some(cb) = wake {
            cb();
        }
    }

    pub fn cancel(&self, id: u64) {
        let now = Instant::now();
        let wake = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            if let Some(rec) = g.records.iter_mut().find(|r| r.id == id) {
                rec.cancel.store(true, Ordering::Release);
                if matches!(rec.phase, TransferPhaseView::Queued) {
                    rec.phase = TransferPhaseView::Cancelled;
                    rec.finished_at = Some(now);
                }
            }
            g.wake_cb.clone()
        };
        if let Some(cb) = wake {
            cb();
        }
    }

    pub fn dismiss(&self, id: u64) {
        let wake = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            g.records.retain(|r| r.id != id);
            g.wake_cb.clone()
        };
        if let Some(cb) = wake {
            cb();
        }
    }

    pub fn set_hover_paused(&self, paused: bool) {
        let now = Instant::now();
        let wake = {
            let mut g = self.inner.lock().expect("transfer registry poisoned");
            if paused == g.hover_paused {
                return;
            }
            if paused {
                g.hover_paused = true;
                g.hover_paused_since = Some(now);
            } else {
                g.hover_paused = false;
                if let Some(t0) = g.hover_paused_since.take() {
                    let paused_dur = now.saturating_duration_since(t0);
                    for rec in &mut g.records {
                        if rec.phase.is_terminal()
                            && let Some(done) = rec.finished_at
                        {
                            let total = if matches!(rec.phase, TransferPhaseView::Failed { .. }) {
                                FAILED_DISMISS_AFTER
                            } else {
                                COMPLETED_DISMISS_AFTER
                            };
                            let mut shifted = done + paused_dur;
                            let elapsed_after = now.saturating_duration_since(shifted);
                            if total.saturating_sub(elapsed_after) < HOVER_RESUME_GRACE {
                                shifted = now
                                    .checked_sub(total.saturating_sub(HOVER_RESUME_GRACE))
                                    .unwrap_or(now);
                            }
                            rec.finished_at = Some(shifted);
                        }
                    }
                }
            }
            g.wake_cb.clone()
        };
        if let Some(cb) = wake {
            cb();
        }
    }

    /// Prunes expired terminal notifications (`12s` for Completed/Cancelled, `18s` for Failed,
    /// paused while hovered) and returns ordered item views for rendering.
    pub fn snapshot(&self) -> Vec<TransferItemView> {
        let now = Instant::now();
        let mut g = self.inner.lock().expect("transfer registry poisoned");
        let paused = g.hover_paused;
        let paused_since = g.hover_paused_since;
        if !paused {
            g.records.retain(|rec| match (&rec.phase, rec.finished_at) {
                (TransferPhaseView::Failed { .. }, Some(done)) => {
                    now.duration_since(done) < FAILED_DISMISS_AFTER
                }
                (p, Some(done)) if p.is_terminal() => {
                    now.duration_since(done) < COMPLETED_DISMISS_AFTER
                }
                _ => true,
            });
        }
        g.records
            .iter()
            .map(|r| r.to_view(now, paused, paused_since))
            .collect()
    }

    pub fn ui_hooks(self: &Arc<Self>) -> TransferUiHooks {
        let reg_snap = Arc::clone(self);
        let reg_cancel = Arc::clone(self);
        let reg_dismiss = Arc::clone(self);
        let reg_wake = Arc::clone(self);
        let reg_hover = Arc::clone(self);
        TransferUiHooks {
            snapshot: Arc::new(move || reg_snap.snapshot()),
            cancel: Arc::new(move |id| reg_cancel.cancel(id)),
            dismiss: Arc::new(move |id| reg_dismiss.dismiss(id)),
            set_wake_callback: Arc::new(move |cb| reg_wake.set_wake_callback(cb)),
            set_hover_paused: Arc::new(move |paused| reg_hover.set_hover_paused(paused)),
        }
    }
}

pub fn sanitize_remote_filename(name: &str) -> Result<String, String> {
    if name.is_empty() || name == "." || name == ".." {
        return Err("invalid empty or relative filename".to_owned());
    }
    if name.contains(['/', '\\', '\0']) {
        return Err(format!(
            "filename '{name}' contains forbidden path separators"
        ));
    }
    Ok(name.to_owned())
}

pub fn classify_dropped_path(path: &Path, push_target: &str) -> Result<DroppedPathKind, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if ext.as_deref() == Some("apk") {
        return Ok(DroppedPathKind::ApkInstall);
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "dropped path has no valid UTF-8 filename".to_owned())?;
    let clean_name = sanitize_remote_filename(file_name)?;
    let trimmed_target = push_target.trim_end_matches('/');
    let dir = if trimmed_target.is_empty() {
        "/sdcard/Download"
    } else {
        trimmed_target
    };
    Ok(DroppedPathKind::FilePush {
        remote_path: format!("{dir}/{clean_name}"),
    })
}

struct DropJob {
    id: u64,
    path: PathBuf,
    kind: DroppedPathKind,
    total_bytes: u64,
    cancel: Arc<AtomicBool>,
}

pub struct FileDropWorker {
    tx: Option<Sender<DropJob>>,
    stats: FileDropStats,
    registry: Arc<TransferRegistry>,
    push_target: String,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for FileDropWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileDropWorker")
            .field("active", &self.tx.is_some())
            .field("files_dropped", &self.stats.total_processed())
            .finish()
    }
}

impl FileDropWorker {
    pub fn spawn(
        adb: AdbClient,
        serial: String,
        push_target: String,
        control_sender: Option<ControlSender>,
    ) -> std::io::Result<Self> {
        let server_jar = crate::server_locator::resolve_server_jar(None).ok();
        Self::spawn_with_server_jar(adb, serial, push_target, control_sender, server_jar)
    }

    pub fn spawn_with_server_jar(
        adb: AdbClient,
        serial: String,
        push_target: String,
        control_sender: Option<ControlSender>,
        server_jar_path: Option<PathBuf>,
    ) -> std::io::Result<Self> {
        let (tx, rx): (Sender<DropJob>, Receiver<DropJob>) =
            crossbeam_channel::bounded(FILE_DROP_QUEUE_CAP);
        let stats = FileDropStats::default();
        let stats_c = stats.clone();
        let registry = TransferRegistry::new();
        let reg_c = Arc::clone(&registry);

        let thread = std::thread::Builder::new()
            .name("miravryn-file-drop".to_owned())
            .spawn(move || {
                let fallback = AdbCliFallback::resolve();
                let mut notifier = AndroidTransferNotifier::new(
                    adb.clone(),
                    serial.clone(),
                    server_jar_path,
                    Arc::clone(&reg_c),
                );
                while let Ok(job) = rx.recv() {
                    process_one_job(
                        &adb,
                        Some(&fallback),
                        &serial,
                        control_sender.as_ref(),
                        &stats_c,
                        &reg_c,
                        &mut notifier,
                        job,
                    );
                }
                notifier.shutdown();
            })?;

        Ok(Self {
            tx: Some(tx),
            stats,
            registry,
            push_target,
            thread: Some(thread),
        })
    }

    pub fn transfer_ui_hooks(&self) -> TransferUiHooks {
        self.registry.ui_hooks()
    }

    pub fn registry(&self) -> Arc<TransferRegistry> {
        Arc::clone(&self.registry)
    }

    pub fn enqueue_fn(&self) -> Option<Arc<dyn Fn(PathBuf) + Send + Sync>> {
        let tx = self.tx.clone()?;
        let stats = self.stats.clone();
        let registry = Arc::clone(&self.registry);
        let push_target = self.push_target.clone();
        Some(Arc::new(move |path: PathBuf| {
            enqueue_with_parts(&tx, &stats, &registry, &push_target, path);
        }))
    }

    pub fn enqueue(&self, path: PathBuf) {
        let Some(ref tx) = self.tx else {
            return;
        };
        enqueue_with_parts(tx, &self.stats, &self.registry, &self.push_target, path);
    }

    pub fn stats(&self) -> FileDropStats {
        self.stats.clone()
    }

    pub fn shutdown(mut self) {
        self.tx.take();
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

fn enqueue_with_parts(
    tx: &Sender<DropJob>,
    stats: &FileDropStats,
    registry: &TransferRegistry,
    push_target: &str,
    path: PathBuf,
) {
    let display_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("dropped-item")
        .to_owned();
    let is_apk = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("apk"));

    let meta = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(e) => {
            stats.failures.fetch_add(1, Ordering::Relaxed);
            warn!("Dropped path unreadable: {e}");
            registry.mark_immediate_failure(display_name, is_apk, format!("Unreadable file: {e}"));
            return;
        }
    };
    if !meta.is_file() {
        stats.failures.fetch_add(1, Ordering::Relaxed);
        warn!("Ignoring non-regular dropped path (directories are not pushed)");
        registry.mark_immediate_failure(
            display_name,
            is_apk,
            "Folders cannot be dropped; select individual files".to_owned(),
        );
        return;
    }

    let kind = match classify_dropped_path(&path, push_target) {
        Ok(k) => k,
        Err(e) => {
            stats.failures.fetch_add(1, Ordering::Relaxed);
            warn!("Rejected dropped path: {e}");
            registry.mark_immediate_failure(display_name, is_apk, e);
            return;
        }
    };

    let total_bytes = meta.len();
    let (id, cancel) = registry.enqueue_item(
        display_name,
        matches!(kind, DroppedPathKind::ApkInstall),
        total_bytes,
    );

    match tx.try_send(DropJob {
        id,
        path,
        kind,
        total_bytes,
        cancel,
    }) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            stats.failures.fetch_add(1, Ordering::Relaxed);
            warn!("File drop queue full ({FILE_DROP_QUEUE_CAP}); ignoring extra drop");
            registry.mark_failed(
                id,
                format!("Transfer queue full (max {FILE_DROP_QUEUE_CAP} items)"),
            );
        }
        Err(TrySendError::Disconnected(_)) => {
            registry.mark_failed(id, "File transfer worker disconnected".to_owned());
        }
    }
}

fn sanitize_ipc_field(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\t' | '\r' | '\n' => ' ',
            other => other,
        })
        .collect()
}

struct AndroidTransferNotifier {
    adb: AdbClient,
    serial: String,
    server_jar_path: Option<PathBuf>,
    registry: Arc<TransferRegistry>,
    stream: Option<TcpStream>,
    rx_thread: Option<JoinHandle<()>>,
    last_progress: HashMap<u64, Instant>,
}

impl AndroidTransferNotifier {
    fn new(
        adb: AdbClient,
        serial: String,
        server_jar_path: Option<PathBuf>,
        registry: Arc<TransferRegistry>,
    ) -> Self {
        Self {
            adb,
            serial,
            server_jar_path,
            registry,
            stream: None,
            rx_thread: None,
            last_progress: HashMap::new(),
        }
    }

    fn push_notifier_jar(&self) -> bool {
        let Some(ref jar_path) = self.server_jar_path else {
            warn!("Android TransferNotifier skipped: server JAR path unavailable");
            return false;
        };
        let bytes = match std::fs::read(jar_path) {
            Ok(b) => b,
            Err(e) => {
                warn!(
                    "Failed to read server JAR ({}) for Android TransferNotifier: {e}",
                    jar_path.display()
                );
                return false;
            }
        };
        if let Err(e) = self
            .adb
            .push_bytes(&self.serial, REMOTE_NOTIFIER_JAR_PATH, &bytes)
        {
            warn!("Failed to deploy Android TransferNotifier JAR: {e}");
            return false;
        }
        true
    }

    fn spawn_cancel_reader(&mut self, sock: &TcpStream) {
        if let Some(prev) = self.rx_thread.take() {
            let _ = prev.join();
        }
        let Ok(rx_sock) = sock.try_clone() else {
            return;
        };
        let reg = Arc::clone(&self.registry);
        self.rx_thread = std::thread::Builder::new()
            .name("miravryn-notifier-rx".to_owned())
            .spawn(move || {
                let _ = rx_sock.set_read_timeout(None);
                let reader = BufReader::new(rx_sock);
                for line in reader.lines().map_while(Result::ok) {
                    if let Some(rest) = line.strip_prefix("CANCEL_REQ\t")
                        && let Ok(id) = rest.trim().parse::<u64>()
                    {
                        info!("Transfer #{id} cancelled from Android notification");
                        reg.cancel(id);
                    }
                }
            })
            .ok();
    }

    fn send_line(&mut self, line: &str) {
        let payload = format!("{line}\n");
        for attempt in 0..2 {
            if self.stream.is_none() {
                if !self.push_notifier_jar() {
                    return;
                }
                match self.adb.open_shell(&self.serial, ANDROID_NOTIFIER_CMD) {
                    Ok(s) => {
                        let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
                        self.spawn_cancel_reader(&s);
                        self.stream = Some(s);
                    }
                    Err(e) => {
                        warn!("Android TransferNotifier open_shell failed: {e}");
                        return;
                    }
                }
            }
            if let Some(ref mut s) = self.stream {
                if s.write_all(payload.as_bytes()).is_ok() && s.flush().is_ok() {
                    return;
                }
                let _ = s.shutdown(Shutdown::Both);
                self.stream = None;
                if attempt == 0 {
                    debug!("Reopening Android TransferNotifier stream after write failure");
                }
            }
        }
    }

    fn notify_progress(
        &mut self,
        id: u64,
        pct: u8,
        indeterminate: bool,
        file_name: &str,
        metrics: &str,
        force: bool,
    ) {
        let now = Instant::now();
        if !force
            && let Some(&prev_t) = self.last_progress.get(&id)
            && now.duration_since(prev_t) < ANDROID_NOTIF_THROTTLE
        {
            return;
        }
        self.last_progress.insert(id, now);
        let line = format!(
            "PROGRESS\t{id}\t{}\t{}\t{}\t{}",
            pct.min(100),
            u8::from(indeterminate),
            sanitize_ipc_field(file_name),
            sanitize_ipc_field(metrics),
        );
        self.send_line(&line);
    }

    fn notify_complete(
        &mut self,
        id: u64,
        is_apk: bool,
        file_name: &str,
        detail: &str,
        dest_path: &str,
    ) {
        self.last_progress.remove(&id);
        let line = format!(
            "COMPLETE\t{id}\t{}\t{}\t{}\t{}",
            u8::from(is_apk),
            sanitize_ipc_field(file_name),
            sanitize_ipc_field(detail),
            sanitize_ipc_field(dest_path),
        );
        self.send_line(&line);
    }

    fn notify_failed(&mut self, id: u64, file_name: &str, error_text: &str) {
        self.last_progress.remove(&id);
        let line = format!(
            "FAILED\t{id}\t{}\t{}",
            sanitize_ipc_field(file_name),
            sanitize_ipc_field(error_text),
        );
        self.send_line(&line);
    }

    fn notify_cancelled(&mut self, id: u64, file_name: &str) {
        self.last_progress.remove(&id);
        let line = format!("CANCEL\t{id}\t{}", sanitize_ipc_field(file_name));
        self.send_line(&line);
    }

    fn shutdown(&mut self) {
        if let Some(mut s) = self.stream.take() {
            let _ = s.write_all(b"QUIT\n");
            let _ = s.flush();
            let _ = s.shutdown(Shutdown::Write);
            if let Some(rx) = self.rx_thread.take() {
                let _ = rx.join();
            } else {
                let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
                let mut drain = [0u8; 256];
                while let Ok(n) = s.read(&mut drain) {
                    if n == 0 {
                        break;
                    }
                }
            }
            let _ = s.shutdown(Shutdown::Both);
        } else if let Some(rx) = self.rx_thread.take() {
            let _ = rx.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_one_job(
    adb: &AdbClient,
    fallback: Option<&AdbCliFallback>,
    serial: &str,
    control_sender: Option<&ControlSender>,
    stats: &FileDropStats,
    registry: &TransferRegistry,
    notifier: &mut AndroidTransferNotifier,
    job: DropJob,
) {
    let file_name = job
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_owned();

    if job.cancel.load(Ordering::Acquire) {
        registry.mark_cancelled(job.id);
        notifier.notify_cancelled(job.id, &file_name);
        return;
    }

    stats.files_dropped.fetch_add(1, Ordering::Relaxed);

    match job.kind {
        DroppedPathKind::ApkInstall => {
            let Some(cli) = fallback else {
                stats.failures.fetch_add(1, Ordering::Relaxed);
                warn!("ADB CLI fallback unavailable for APK installation");
                let err_msg = "ADB executable unavailable for APK install".to_owned();
                registry.mark_failed(job.id, err_msg.clone());
                notifier.notify_failed(job.id, &file_name, &err_msg);
                return;
            };
            registry.mark_installing(job.id);
            notifier.notify_progress(
                job.id,
                0,
                true,
                &file_name,
                &format!("Installing APK ({})", format_bytes(job.total_bytes)),
                true,
            );
            info!("Installing dropped APK...");
            match cli.install_apk_cancellable(serial, &job.path, &job.cancel) {
                Ok(msg) => {
                    stats.apks_installed.fetch_add(1, Ordering::Relaxed);
                    info!("APK installed: {msg}");
                    registry.mark_completed(job.id, format!("Installed {file_name}"));
                    notifier.notify_complete(
                        job.id,
                        true,
                        &file_name,
                        "Installed via Miravryn. Tap to view Apps.",
                        "",
                    );
                }
                Err(AdbError::Cancelled) => {
                    info!("APK install cancelled by user");
                    registry.mark_cancelled(job.id);
                    notifier.notify_cancelled(job.id, &file_name);
                }
                Err(e) => {
                    stats.failures.fetch_add(1, Ordering::Relaxed);
                    warn!("APK installation failed: {e}");
                    let err_msg = format!("{e}");
                    registry.mark_failed(job.id, err_msg.clone());
                    notifier.notify_failed(job.id, &file_name, &err_msg);
                }
            }
        }
        DroppedPathKind::FilePush { remote_path } => {
            // Stream into a temporary hidden part file in the same directory and only atomically
            // move onto `remote_path` after ADB `OKAY`. This ensures mid-transfer cancellation or
            // Android adbd's broken-SEND unlink never deletes or corrupts a pre-existing user file.
            let parent_dir = remote_path
                .rsplit_once('/')
                .map(|(d, _)| if d.is_empty() { "/" } else { d })
                .unwrap_or("/sdcard/Download");
            let staging_path = format!("{parent_dir}/.miravryn_part_{}", job.id);
            let esc_stage = staging_path.replace('\'', "'\\''");
            registry.mark_transferring(job.id, job.total_bytes);
            notifier.notify_progress(
                job.id,
                0,
                false,
                &file_name,
                &format!("0 B / {}", format_bytes(job.total_bytes)),
                true,
            );
            info!(
                "Pushing dropped file ({} bytes) to {remote_path}",
                job.total_bytes
            );
            let start_t = Instant::now();
            let push_res = adb.push_file_streaming_cancellable(
                serial,
                &job.path,
                &staging_path,
                0o644,
                &job.cancel,
                |sent| {
                    registry.update_progress(job.id, sent);
                    if job.total_bytes > 0 && sent >= job.total_bytes {
                        return;
                    }
                    let pct = if job.total_bytes > 0 {
                        (((sent as f64 / job.total_bytes as f64).clamp(0.0, 1.0) * 100.0).floor()
                            as u8)
                            .min(99)
                    } else {
                        99
                    };
                    let dt = start_t.elapsed().as_secs_f64();
                    let speed_bps = if dt > 0.05 && sent > 0 {
                        sent as f64 / dt
                    } else {
                        0.0
                    };
                    let speed_txt = format_speed(speed_bps);
                    let mut detail =
                        format!("{} / {}", format_bytes(sent), format_bytes(job.total_bytes));
                    if speed_txt != "--" {
                        detail.push_str(" · ");
                        detail.push_str(&speed_txt);
                        if job.total_bytes > sent && speed_bps > 1.0 {
                            let eta_secs =
                                ((job.total_bytes - sent) as f64 / speed_bps).ceil() as u64;
                            let eta = format_eta(Some(eta_secs));
                            if !eta.is_empty() {
                                detail.push_str(" · ");
                                detail.push_str(&eta);
                            }
                        }
                    }
                    notifier.notify_progress(job.id, pct, false, &file_name, &detail, false);
                },
            );
            match push_res {
                Ok(_bytes) => {
                    let esc_dest = remote_path.replace('\'', "'\\''");
                    let mv_res = adb.shell(serial, &format!("mv -f -- '{esc_stage}' '{esc_dest}'"));
                    let moved = match &mv_res {
                        Ok(out) if out.trim().is_empty() => true,
                        Ok(_) => adb
                            .stat_remote_exists(serial, &remote_path)
                            .unwrap_or(false),
                        Err(_) => false,
                    };
                    if !moved {
                        let _ = adb.shell(serial, &format!("rm -f -- '{esc_stage}'"));
                        stats.failures.fetch_add(1, Ordering::Relaxed);
                        let err_msg = match mv_res {
                            Ok(out) if !out.trim().is_empty() => out.trim().to_owned(),
                            Err(e) => format!("{e}"),
                            _ => format!("failed finalizing destination {remote_path}"),
                        };
                        warn!("Staging rename failed for {remote_path}: {err_msg}");
                        registry.mark_failed(job.id, err_msg.clone());
                        notifier.notify_failed(job.id, &file_name, &err_msg);
                        return;
                    }
                    stats.files_pushed.fetch_add(1, Ordering::Relaxed);
                    info!("File pushed to {remote_path}");
                    if let Some(sender) = control_sender {
                        if remote_path.len() <= SCAN_FILE_PATH_MAX_LEN {
                            let _ = sender.send_priority(ControlMsg::ScanFile {
                                path: remote_path.clone(),
                            });
                        } else {
                            warn!(
                                "Skipped ScanFile because remote path exceeds {} bytes",
                                SCAN_FILE_PATH_MAX_LEN
                            );
                        }
                    }
                    registry.mark_completed(job.id, format!("Saved to {remote_path}"));
                    notifier.notify_complete(
                        job.id,
                        false,
                        &file_name,
                        &format!("Saved to {remote_path}"),
                        &remote_path,
                    );
                }
                Err(AdbError::Cancelled) => {
                    info!("File push cancelled by user for {remote_path}");
                    let _ = adb.shell(serial, &format!("rm -f -- '{esc_stage}'"));
                    registry.mark_cancelled(job.id);
                    notifier.notify_cancelled(job.id, &file_name);
                }
                Err(e) => {
                    let _ = adb.shell(serial, &format!("rm -f -- '{esc_stage}'"));
                    stats.failures.fetch_add(1, Ordering::Relaxed);
                    warn!("Streaming file push failed: {e}");
                    let err_msg = format!("{e}");
                    registry.mark_failed(job.id, err_msg.clone());
                    notifier.notify_failed(job.id, &file_name, &err_msg);
                }
            }
        }
    }
}
