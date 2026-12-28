//! The BitTorrent engine. librqbit runs on its own tokio runtime so the
//! SDK's poll loop stays responsive and transfers continue behind other
//! apps.

use crate::config::Settings;
use librqbit::api::TorrentIdOrHash;
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListenerMode,
    ListenerOptions, Session, SessionOptions, SessionPersistenceConfig, TorrentStatsState,
};
use std::collections::HashMap;
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TorrentState {
    Checking,
    Downloading,
    Seeding,
    Paused,
    Error,
}

impl TorrentState {
    pub fn label(self) -> &'static str {
        match self {
            TorrentState::Checking => "Checking",
            TorrentState::Downloading => "Downloading",
            TorrentState::Seeding => "Seeding",
            TorrentState::Paused => "Paused",
            TorrentState::Error => "Error",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            TorrentState::Checking => "refresh-cw",
            TorrentState::Downloading => "download",
            TorrentState::Seeding => "repeat",
            TorrentState::Paused => "pause",
            TorrentState::Error => "triangle-alert",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            TorrentState::Checking | TorrentState::Downloading | TorrentState::Seeding
        )
    }

    pub fn is_running(self) -> bool {
        self.is_active()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TorrentInfo {
    pub id: usize,
    pub name: String,
    pub state: TorrentState,
    pub progress: u8,
    pub progress_bytes: u64,
    pub total_bytes: u64,
    pub uploaded_bytes: u64,
    pub down_bps: u64,
    pub up_bps: u64,
    pub save_path: String,
}

impl TorrentInfo {
    pub fn ratio(&self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            self.uploaded_bytes as f64 / self.total_bytes as f64
        }
    }
}

#[derive(Debug)]
pub enum BackendEvent {
    StartupFailed(String),
    Added(Result<(), String>),
    Action(Result<(), String>),
}

pub trait Backend {
    fn ready(&self) -> bool;
    fn list(&self) -> Vec<TorrentInfo>;
    fn add(&self, source: &str, output_dir: &Path);
    fn pause(&self, id: usize);
    fn resume(&self, id: usize);
    fn remove(&self, id: usize, delete_files: bool);
    fn set_limits(&self, download_kib: u32, upload_kib: u32);
    fn set_seed_ratio(&self, centi: u32);
    fn poll_events(&self) -> Vec<BackendEvent>;
    fn shutdown(&self) {}
}

pub struct RealBackend {
    inner: Arc<Inner>,
}

struct Inner {
    rt: Mutex<Option<Runtime>>,
    session: OnceLock<Arc<Session>>,
    failed: Mutex<Option<String>>,
    events: Mutex<Vec<BackendEvent>>,
    ratio_tx: watch::Sender<u32>,
    uploaded_seen: Mutex<HashMap<usize, u64>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Inner {
    fn spawn<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let guard = lock(&self.rt);
        if let Some(rt) = guard.as_ref() {
            rt.spawn(fut);
        }
    }

    fn push(&self, ev: BackendEvent) {
        lock(&self.events).push(ev);
    }

    fn remember_upload(&self, id: usize, uploaded: u64) {
        let mut map = lock(&self.uploaded_seen);
        let slot = map.entry(id).or_insert(0);
        *slot = (*slot).max(uploaded);
    }

    fn shutdown(&self) {
        let rt = lock(&self.rt).take();
        if let Some(rt) = rt {
            rt.shutdown_timeout(Duration::from_millis(100));
        }
    }
}

impl Drop for RealBackend {
    fn drop(&mut self) {
        self.inner.shutdown();
    }
}

fn nz_limit(kib: u32) -> Option<NonZeroU32> {
    let bytes = kib.saturating_mul(1024);
    NonZeroU32::new(bytes)
}

fn limits(download_kib: u32, upload_kib: u32) -> LimitsConfig {
    LimitsConfig {
        download_bps: nz_limit(download_kib),
        upload_bps: nz_limit(upload_kib),
    }
}

impl RealBackend {
    pub fn start(data_dir: PathBuf, settings: &Settings) -> RealBackend {
        let (tx, _rx) = watch::channel(settings.seed_ratio_centi);
        let inner = Arc::new(Inner {
            rt: Mutex::new(None),
            session: OnceLock::new(),
            failed: Mutex::new(None),
            events: Mutex::new(Vec::new()),
            ratio_tx: tx,
            uploaded_seen: Mutex::new(HashMap::new()),
        });
        let rt = match Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("cpz-torrents-net")
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("cpz-torrents: runtime: {e}");
                let msg = "Couldn't start torrents. Restart the app.".to_string();
                *lock(&inner.failed) = Some(msg.clone());
                inner.push(BackendEvent::StartupFailed(msg));
                return RealBackend { inner };
            }
        };
        *lock(&inner.rt) = Some(rt);

        let session_dir = data_dir.join("session");
        let default_dir = settings.download_dir.clone();
        let port = settings.port;
        let rate = limits(settings.download_limit_kib, settings.upload_limit_kib);
        let boot = inner.clone();
        inner.spawn(async move {
            let listen = ListenerOptions {
                mode: ListenerMode::TcpOnly,
                listen_addr: SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)),
                ipv4_only: true,
                ..Default::default()
            };
            let opts = SessionOptions {
                dht: Some(DhtSessionConfig {
                    persistence: None,
                    ..Default::default()
                }),
                fastresume: true,
                persistence: Some(SessionPersistenceConfig::Json {
                    folder: Some(session_dir),
                }),
                listen: Some(listen),
                ratelimits: rate,
                runtime_worker_threads: Some(2),
                concurrent_init_limit: Some(2),
                peer_limit: Some(60),
                ipv4_only: true,
                client_name_and_version: Some("cpz-torrents/0.1.0".into()),
                ..Default::default()
            };
            match Session::new_with_opts(default_dir, opts).await {
                Ok(session) => {
                    let _ = boot.session.set(session.clone());
                    let rx = boot.ratio_tx.subscribe();
                    let weak = Arc::downgrade(&boot);
                    boot.spawn(monitor_ratios(session, rx, weak));
                }
                Err(e) => {
                    eprintln!("cpz-torrents: engine failed: {e:#}");
                    let msg = "Couldn't start torrents. Check the network and restart.".to_string();
                    *lock(&boot.failed) = Some(msg.clone());
                    boot.push(BackendEvent::StartupFailed(msg));
                }
            }
        });

        RealBackend { inner }
    }
}

async fn wait_session(inner: &Inner) -> Option<Arc<Session>> {
    for _ in 0..300 {
        if let Some(session) = inner.session.get() {
            return Some(session.clone());
        }
        if lock(&inner.failed).is_some() {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

fn is_url(source: &str) -> bool {
    let low = source.to_ascii_lowercase();
    low.starts_with("magnet:")
        || low.starts_with("http://")
        || low.starts_with("https://")
        || (source.len() == 40 && source.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn add_error(e: &anyhow::Error) -> String {
    let text = format!("{e:#}");
    eprintln!("cpz-torrents: add: {text}");
    let low = text.to_ascii_lowercase();
    if low.contains("magnet")
        || low.contains("unsupported url")
        || low.contains("download")
        || low.contains("connect")
        || low.contains("dns")
        || low.contains("http")
    {
        "Couldn't add the torrent. Check the link and network.".into()
    } else if low.contains("decode") || low.contains("bencode") || low.contains("torrent") {
        "Couldn't add the torrent. It isn't a valid torrent file.".into()
    } else {
        "Couldn't add the torrent. Check the link.".into()
    }
}

fn info_for(inner: &Inner, id: usize, handle: &librqbit::ManagedTorrent) -> TorrentInfo {
    let stats = handle.stats();
    let state = match stats.state {
        TorrentStatsState::Initializing { paused } => {
            if paused {
                TorrentState::Paused
            } else {
                TorrentState::Checking
            }
        }
        TorrentStatsState::Live => {
            if stats.finished {
                TorrentState::Seeding
            } else {
                TorrentState::Downloading
            }
        }
        TorrentStatsState::Paused => TorrentState::Paused,
        TorrentStatsState::Error => TorrentState::Error,
    };
    let (down_bps, up_bps) = stats
        .live
        .as_ref()
        .map(|l| (l.download_speed.as_bytes(), l.upload_speed.as_bytes()))
        .unwrap_or((0, 0));
    inner.remember_upload(id, stats.uploaded_bytes);
    let uploaded_bytes = lock(&inner.uploaded_seen)
        .get(&id)
        .copied()
        .unwrap_or(stats.uploaded_bytes);
    let progress = if stats.total_bytes == 0 {
        0
    } else {
        ((stats.progress_bytes as u128 * 100) / stats.total_bytes as u128).min(100) as u8
    };
    TorrentInfo {
        id,
        name: handle.name().unwrap_or_else(|| "Loading metadata".into()),
        state,
        progress,
        progress_bytes: stats.progress_bytes,
        total_bytes: stats.total_bytes,
        uploaded_bytes,
        down_bps,
        up_bps,
        save_path: handle.output_folder().display().to_string(),
    }
}

async fn monitor_ratios(session: Arc<Session>, mut rx: watch::Receiver<u32>, weak: Weak<Inner>) {
    let mut was_on = false;
    loop {
        let centi = *rx.borrow_and_update();
        if centi == 0 {
            was_on = false;
            if rx.changed().await.is_err() {
                break;
            }
            continue;
        }
        if !was_on {
            was_on = true;
        }
        let due: Vec<_> = session.with_torrents(|torrents| {
            torrents
                .filter_map(|(_, handle)| {
                    let stats = handle.stats();
                    if !matches!(stats.state, TorrentStatsState::Live)
                        || !stats.finished
                        || stats.total_bytes == 0
                    {
                        return None;
                    }
                    let uploaded = stats.uploaded_bytes as u128;
                    let total = stats.total_bytes as u128;
                    if uploaded * 100 >= total * centi as u128 {
                        Some((handle.clone(), stats.uploaded_bytes))
                    } else {
                        None
                    }
                })
                .collect()
        });
        for (handle, uploaded) in due {
            if let Some(inner) = weak.upgrade() {
                inner.remember_upload(handle.id(), uploaded);
            }
            let _ = session.pause(&handle).await;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
            changed = rx.changed() => {
                if changed.is_err() {
                    break;
                }
            }
        }
    }
}

impl Backend for RealBackend {
    fn ready(&self) -> bool {
        self.inner.session.get().is_some() || lock(&self.inner.failed).is_some()
    }

    fn list(&self) -> Vec<TorrentInfo> {
        let Some(session) = self.inner.session.get() else {
            return Vec::new();
        };
        let inner = &self.inner;
        let mut out: Vec<TorrentInfo> = session.with_torrents(|torrents| {
            torrents
                .map(|(id, handle)| info_for(inner, id, handle))
                .collect()
        });
        out.sort_by_key(|t| t.id);
        // Forget upload counters of torrents that are gone.
        lock(&self.inner.uploaded_seen).retain(|id, _| out.iter().any(|t| t.id == *id));
        out
    }

    fn add(&self, source: &str, output_dir: &Path) {
        let source = source.trim().to_string();
        let output_dir = output_dir.to_path_buf();
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let Some(session) = wait_session(&inner).await else {
                inner.push(BackendEvent::Added(Err(
                    "Couldn't add the torrent. The engine isn't running.".into(),
                )));
                return;
            };
            let add = if is_url(&source) {
                AddTorrent::from_url(source.clone())
            } else {
                match std::fs::read(&source) {
                    Ok(bytes) => AddTorrent::from_bytes(bytes),
                    Err(e) => {
                        eprintln!("cpz-torrents: read {source}: {e}");
                        inner.push(BackendEvent::Added(Err(
                            "Couldn't add. That file can't be read.".into(),
                        )));
                        return;
                    }
                }
            };
            let opts = AddTorrentOptions {
                overwrite: true,
                output_folder: Some(output_dir.to_string_lossy().into_owned()),
                ..Default::default()
            };
            let result = tokio::time::timeout(
                Duration::from_secs(120),
                session.add_torrent(add, Some(opts)),
            )
            .await;
            match result {
                Ok(Ok(resp)) => {
                    if matches!(resp, AddTorrentResponse::ListOnly(_)) {
                        inner.push(BackendEvent::Added(Err(
                            "Couldn't add the torrent. Check the link.".into(),
                        )));
                    } else {
                        let _ = resp.into_handle();
                        inner.push(BackendEvent::Added(Ok(())));
                    }
                }
                Ok(Err(e)) => inner.push(BackendEvent::Added(Err(add_error(&e)))),
                Err(_) => {
                    eprintln!("cpz-torrents: add timed out for {source}");
                    inner.push(BackendEvent::Added(Err(
                        "Couldn't add the torrent. No peers answered for the magnet link.".into(),
                    )));
                }
            }
        });
    }

    fn pause(&self, id: usize) {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let Some(session) = wait_session(&inner).await else {
                inner.push(BackendEvent::Action(Err(
                    "Couldn't pause the torrent. The engine isn't running.".into(),
                )));
                return;
            };
            let Some(handle) = session.get(TorrentIdOrHash::Id(id)) else {
                inner.push(BackendEvent::Action(Ok(())));
                return;
            };
            let before = handle.stats();
            match session.pause(&handle).await {
                Ok(()) => {
                    inner.remember_upload(id, before.uploaded_bytes);
                    inner.push(BackendEvent::Action(Ok(())));
                }
                Err(e) => {
                    eprintln!("cpz-torrents: pause: {e:#}");
                    inner.push(BackendEvent::Action(Err(
                        "Couldn't pause the torrent.".into()
                    )));
                }
            }
        });
    }

    fn resume(&self, id: usize) {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let Some(session) = wait_session(&inner).await else {
                inner.push(BackendEvent::Action(Err(
                    "Couldn't start the torrent. The engine isn't running.".into(),
                )));
                return;
            };
            let Some(handle) = session.get(TorrentIdOrHash::Id(id)) else {
                inner.push(BackendEvent::Action(Ok(())));
                return;
            };
            match session.unpause(&handle).await {
                Ok(()) => inner.push(BackendEvent::Action(Ok(()))),
                Err(e) => {
                    eprintln!("cpz-torrents: resume: {e:#}");
                    inner.push(BackendEvent::Action(Err(
                        "Couldn't start the torrent.".into()
                    )));
                }
            }
        });
    }

    fn remove(&self, id: usize, delete_files: bool) {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let Some(session) = wait_session(&inner).await else {
                inner.push(BackendEvent::Action(Err(
                    "Couldn't remove the torrent. The engine isn't running.".into(),
                )));
                return;
            };
            match session.delete(TorrentIdOrHash::Id(id), delete_files).await {
                Ok(()) => {
                    lock(&inner.uploaded_seen).remove(&id);
                    inner.push(BackendEvent::Action(Ok(())));
                }
                Err(e) => {
                    let text = format!("{e:#}");
                    eprintln!("cpz-torrents: remove: {text}");
                    let msg = if delete_files && text.contains("could not delete files") {
                        "Torrent removed, but some files couldn't be deleted."
                    } else {
                        "Couldn't remove the torrent."
                    };
                    inner.push(BackendEvent::Action(Err(msg.into())));
                }
            }
        });
    }

    fn set_limits(&self, download_kib: u32, upload_kib: u32) {
        if let Some(session) = self.inner.session.get() {
            session.ratelimits.set_download_bps(nz_limit(download_kib));
            session.ratelimits.set_upload_bps(nz_limit(upload_kib));
        }
    }

    fn set_seed_ratio(&self, centi: u32) {
        let _ = self.inner.ratio_tx.send(centi.min(10_000));
    }

    fn poll_events(&self) -> Vec<BackendEvent> {
        std::mem::take(&mut *lock(&self.inner.events))
    }

    fn shutdown(&self) {
        self.inner.shutdown();
    }
}
