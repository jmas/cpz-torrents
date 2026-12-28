//! An in-memory backend for tests and mockups: no sockets, no files.

use crate::engine::{Backend, BackendEvent, TorrentInfo, TorrentState};
use crate::format::looks_like_source;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct FakeBackend {
    state: Arc<Mutex<FakeState>>,
}

#[derive(Default)]
struct FakeState {
    ready: bool,
    torrents: Vec<TorrentInfo>,
    events: VecDeque<BackendEvent>,
    initial_error: Option<String>,
    added: Vec<String>,
    added_dirs: Vec<PathBuf>,
    removed: Vec<(usize, bool)>,
    paused: Vec<usize>,
    resumed: Vec<usize>,
    limits: (u32, u32),
    seed_ratio: u32,
    next_id: usize,
    next_error: Option<String>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn name_from_source(source: &str) -> String {
    let low = source.to_ascii_lowercase();
    if low.starts_with("magnet:") {
        if let Some(query) = source.split_once('?').map(|(_, q)| q) {
            for part in query.split('&') {
                if let Some(dn) = part.strip_prefix("dn=") {
                    let name = dn.replace('+', " ");
                    if !name.is_empty() {
                        return name.chars().take(48).collect();
                    }
                }
            }
        }
        return "Magnet download".into();
    }
    if low.starts_with("http://") || low.starts_with("https://") {
        if let Some(last) = source.trim_end_matches('/').rsplit('/').next()
            && !last.is_empty()
        {
            return last.trim_end_matches(".torrent").chars().take(48).collect();
        }
        return "Web torrent".into();
    }
    Path::new(source)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("New torrent")
        .chars()
        .take(48)
        .collect()
}

impl FakeBackend {
    pub fn new() -> FakeBackend {
        FakeBackend {
            state: Arc::new(Mutex::new(FakeState {
                ready: true,
                next_id: 1,
                ..Default::default()
            })),
        }
    }

    pub fn with_torrents(self, torrents: Vec<TorrentInfo>) -> FakeBackend {
        {
            let mut s = lock(&self.state);
            s.next_id = torrents.iter().map(|t| t.id).max().unwrap_or(0) + 1;
            s.torrents = torrents;
        }
        self
    }

    pub fn with_ready(self, ready: bool) -> FakeBackend {
        lock(&self.state).ready = ready;
        self
    }

    pub fn with_startup_error(self, message: &str) -> FakeBackend {
        {
            let mut s = lock(&self.state);
            s.initial_error = Some(message.to_string());
            s.ready = true;
        }
        self
    }

    pub fn reject_next_add(self, message: &str) -> FakeBackend {
        lock(&self.state).next_error = Some(message.to_string());
        self
    }

    pub fn set_ready(&self, ready: bool) {
        lock(&self.state).ready = ready;
    }

    pub fn set_torrents(&self, torrents: Vec<TorrentInfo>) {
        let mut s = lock(&self.state);
        s.next_id = s
            .next_id
            .max(torrents.iter().map(|t| t.id).max().unwrap_or(0) + 1);
        s.torrents = torrents;
    }

    pub fn set_progress(&self, id: usize, progress: u8) {
        let mut s = lock(&self.state);
        if let Some(t) = s.torrents.iter_mut().find(|t| t.id == id) {
            t.progress = progress.min(100);
            t.progress_bytes = t.total_bytes * t.progress as u64 / 100;
            if t.progress >= 100 && t.state == TorrentState::Downloading {
                t.state = TorrentState::Seeding;
            }
        }
    }

    pub fn set_state(&self, id: usize, state: TorrentState) {
        let mut s = lock(&self.state);
        if let Some(t) = s.torrents.iter_mut().find(|t| t.id == id) {
            t.state = state;
            if !state.is_active() {
                t.down_bps = 0;
                t.up_bps = 0;
            }
        }
    }

    pub fn added(&self) -> Vec<String> {
        lock(&self.state).added.clone()
    }

    pub fn added_dirs(&self) -> Vec<PathBuf> {
        lock(&self.state).added_dirs.clone()
    }

    pub fn removed(&self) -> Vec<(usize, bool)> {
        lock(&self.state).removed.clone()
    }

    pub fn paused(&self) -> Vec<usize> {
        lock(&self.state).paused.clone()
    }

    pub fn resumed(&self) -> Vec<usize> {
        lock(&self.state).resumed.clone()
    }

    pub fn limits(&self) -> (u32, u32) {
        lock(&self.state).limits
    }

    pub fn seed_ratio(&self) -> u32 {
        lock(&self.state).seed_ratio
    }
}

impl Default for FakeBackend {
    fn default() -> FakeBackend {
        FakeBackend::new()
    }
}

impl Backend for FakeBackend {
    fn ready(&self) -> bool {
        lock(&self.state).ready
    }

    fn list(&self) -> Vec<TorrentInfo> {
        lock(&self.state).torrents.clone()
    }

    fn add(&self, source: &str, output_dir: &Path) {
        let source = source.trim();
        let mut guard = lock(&self.state);
        let s = &mut *guard;
        s.added.push(source.to_string());
        s.added_dirs.push(output_dir.to_path_buf());
        if let Some(err) = s.next_error.take() {
            s.events.push_back(BackendEvent::Added(Err(err)));
            return;
        }
        if !s.ready {
            s.events.push_back(BackendEvent::Added(Err(
                "Couldn't add the torrent. The engine isn't running.".into(),
            )));
            return;
        }
        let valid = looks_like_source(source) || Path::new(source).is_file();
        if !valid {
            s.events.push_back(BackendEvent::Added(Err(
                "Couldn't add the torrent. Check the link.".into(),
            )));
            return;
        }
        let id = s.next_id;
        s.next_id += 1;
        let name = name_from_source(source);
        s.torrents.push(TorrentInfo {
            id,
            name,
            state: TorrentState::Downloading,
            progress: 0,
            progress_bytes: 0,
            total_bytes: 64 * 1024 * 1024,
            uploaded_bytes: 0,
            down_bps: 512 * 1024,
            up_bps: 32 * 1024,
            save_path: output_dir.display().to_string(),
        });
        s.events.push_back(BackendEvent::Added(Ok(())));
    }

    fn pause(&self, id: usize) {
        let mut guard = lock(&self.state);
        let s = &mut *guard;
        s.paused.push(id);
        if let Some(t) = s.torrents.iter_mut().find(|t| t.id == id) {
            t.state = TorrentState::Paused;
            t.down_bps = 0;
            t.up_bps = 0;
        }
        s.events.push_back(BackendEvent::Action(Ok(())));
    }

    fn resume(&self, id: usize) {
        let mut guard = lock(&self.state);
        let s = &mut *guard;
        s.resumed.push(id);
        if let Some(t) = s.torrents.iter_mut().find(|t| t.id == id) {
            t.state = if t.progress >= 100 {
                TorrentState::Seeding
            } else {
                TorrentState::Downloading
            };
            t.down_bps = if t.progress >= 100 { 0 } else { 512 * 1024 };
            t.up_bps = 32 * 1024;
        }
        s.events.push_back(BackendEvent::Action(Ok(())));
    }

    fn remove(&self, id: usize, delete_files: bool) {
        let mut guard = lock(&self.state);
        let s = &mut *guard;
        s.removed.push((id, delete_files));
        s.torrents.retain(|t| t.id != id);
        s.events.push_back(BackendEvent::Action(Ok(())));
    }

    fn set_limits(&self, download_kib: u32, upload_kib: u32) {
        lock(&self.state).limits = (download_kib, upload_kib);
    }

    fn set_seed_ratio(&self, centi: u32) {
        lock(&self.state).seed_ratio = centi;
    }

    fn poll_events(&self) -> Vec<BackendEvent> {
        let mut s = lock(&self.state);
        let mut out = Vec::new();
        if let Some(msg) = s.initial_error.take() {
            out.push(BackendEvent::StartupFailed(msg));
        }
        out.extend(s.events.drain(..));
        out
    }
}
