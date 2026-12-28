//! The app's screens: the torrent list, one torrent, Add and Settings.

use crate::config::{self, Settings};
use crate::engine::{Backend, BackendEvent, RealBackend, TorrentInfo, TorrentState};
use crate::format;
use gh0st_app::prelude::*;
use gh0st_app::{Pick, PickSpec};
use std::fs;
use std::path::{Path, PathBuf};

const CMD_ADD: u32 = 1;
const CMD_TOGGLE: u32 = 2;
const CMD_REMOVE: u32 = 3;
const CMD_SETTINGS: u32 = 4;
const CMD_DETAILS: u32 = 5;
const CMD_DELETE: u32 = 6;
const CMD_PASTE: u32 = 7;
const CMD_PICK: u32 = 8;

const ASK_REMOVE: u32 = 1;
const ASK_DELETE: u32 = 2;
const ASK_DIR: u32 = 3;
const ASK_DOWNLOAD_LIMIT: u32 = 4;
const ASK_UPLOAD_LIMIT: u32 = 5;
const ASK_SEED_RATIO: u32 = 6;
const ASK_PORT: u32 = 7;

const POLL_MS: u64 = 1000;
const FAST_POLL_MS: u64 = 250;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    List,
    Add,
    Detail,
    Settings,
}

pub struct App {
    backend: Option<Box<dyn Backend>>,
    data_dir: PathBuf,
    home: PathBuf,
    default_downloads: PathBuf,
    settings: Settings,
    screen: Screen,
    list: List,
    setting_list: List,
    torrents: Vec<TorrentInfo>,
    detail_id: Option<usize>,
    add_field: TextField,
    timer: Option<Timer>,
    in_front: bool,
    backend_ready: bool,
    startup_error: Option<String>,
    pending_adds: usize,
    pending_ops: usize,
    pending_remove: Option<usize>,
    pending_delete: Option<usize>,
}

impl App {
    pub fn new() -> App {
        App::build(None, PathBuf::new())
    }

    pub fn with_backend(backend: Box<dyn Backend>, data_dir: PathBuf) -> App {
        App::build(Some(backend), data_dir)
    }

    fn build(backend: Option<Box<dyn Backend>>, data_dir: PathBuf) -> App {
        App {
            backend,
            data_dir,
            home: PathBuf::new(),
            default_downloads: PathBuf::new(),
            settings: Settings::default(),
            screen: Screen::List,
            list: List::stopping(),
            setting_list: List::stopping(),
            torrents: Vec::new(),
            detail_id: None,
            add_field: TextField::new(),
            timer: None,
            in_front: true,
            backend_ready: false,
            startup_error: None,
            pending_adds: 0,
            pending_ops: 0,
            pending_remove: None,
            pending_delete: None,
        }
    }

    fn settings_path(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }

    fn selected_info(&self) -> Option<&TorrentInfo> {
        if self.torrents.is_empty() {
            return None;
        }
        let i = self.list.selected().min(self.torrents.len() - 1);
        self.torrents.get(i)
    }

    fn detail_info(&self) -> Option<&TorrentInfo> {
        let id = self.detail_id?;
        self.torrents.iter().find(|t| t.id == id)
    }

    fn target_info(&self) -> Option<&TorrentInfo> {
        match self.screen {
            Screen::Detail => self.detail_info(),
            _ => self.selected_info(),
        }
    }

    fn needs_timer(&self) -> bool {
        if self.startup_error.is_some() {
            return false;
        }
        !self.backend_ready
            || self.pending_adds > 0
            || self.pending_ops > 0
            || self.torrents.iter().any(|t| t.state.is_active())
    }

    fn timer_delay(&self) -> u64 {
        if !self.backend_ready || self.pending_ops > 0 {
            FAST_POLL_MS
        } else {
            POLL_MS
        }
    }

    fn schedule(&mut self, cx: &mut Cx) {
        if !self.in_front || self.timer.is_some() || !self.needs_timer() {
            return;
        }
        let ms = self.timer_delay();
        self.timer = Some(cx.after(ms));
    }

    fn cancel_timer(&mut self, cx: &mut Cx) {
        if let Some(t) = self.timer.take() {
            cx.cancel(t);
        }
    }

    fn kick(&mut self, cx: &mut Cx) {
        self.cancel_timer(cx);
        self.poll(cx);
        self.schedule(cx);
    }

    fn poll(&mut self, cx: &mut Cx) {
        let (events, ready, torrents) = match self.backend.as_deref() {
            Some(b) => (b.poll_events(), b.ready(), b.list()),
            None => (Vec::new(), false, Vec::new()),
        };
        self.backend_ready = ready;
        self.torrents = torrents;
        self.list.set_len(self.torrents.len());
        for ev in events {
            match ev {
                BackendEvent::StartupFailed(msg) => {
                    self.startup_error = Some(msg.clone());
                    cx.toast_tone(Tone::Critical, &msg);
                }
                BackendEvent::Added(result) => {
                    self.pending_adds = self.pending_adds.saturating_sub(1);
                    match result {
                        Ok(()) => cx.toast_tone(Tone::Ok, "Torrent added."),
                        Err(msg) => cx.toast_tone(Tone::Critical, &msg),
                    }
                }
                BackendEvent::Action(result) => {
                    self.pending_ops = self.pending_ops.saturating_sub(1);
                    if let Err(msg) = result {
                        cx.toast_tone(Tone::Critical, &msg);
                    }
                }
            }
        }
    }

    fn open_add(&mut self) {
        self.screen = Screen::Add;
        self.add_field = TextField::new();
    }

    fn paste_link(&mut self, cx: &mut Cx) {
        let link = cx
            .paste()
            .and_then(|bytes| format::clipboard_source(&bytes));
        match link {
            Some(link) => self.add_field.set(&link),
            None => cx.toast_tone(Tone::Critical, "The clipboard has no torrent link."),
        }
    }

    fn submit_add(&mut self, cx: &mut Cx) {
        let source = self.add_field.text().trim().to_string();
        self.submit_source(source, cx);
    }

    fn submit_source(&mut self, source: String, cx: &mut Cx) {
        if source.is_empty() {
            cx.toast_tone(Tone::Critical, "Enter a link or a .torrent file.");
            return;
        }
        let is_file = Path::new(&source).is_file();
        if !format::looks_like_source(&source) && !is_file {
            cx.toast_tone(Tone::Critical, "Enter a magnet link, URL or .torrent file.");
            return;
        }
        let dir = self.settings.download_dir.clone();
        if let Err(e) = fs::create_dir_all(&dir) {
            eprintln!("cpz-torrents: download folder {}: {e}", dir.display());
            cx.toast_tone(
                Tone::Critical,
                "Couldn't create the download folder. Pick another in Settings.",
            );
            return;
        }
        if let Some(backend) = self.backend.as_deref() {
            backend.add(&source, &dir);
        }
        self.pending_adds += 1;
        self.add_field = TextField::new();
        self.screen = Screen::List;
        self.kick(cx);
    }

    fn pick_torrent(&mut self, cx: &mut Cx) {
        let _ = fs::create_dir_all(&self.settings.download_dir);
        let spec = PickSpec::open()
            .filter("Torrent files", &["*.torrent"])
            .starting_in(&self.settings.download_dir);
        cx.pick(spec);
    }

    fn open_detail(&mut self) {
        if let Some(info) = self.selected_info() {
            self.detail_id = Some(info.id);
            self.screen = Screen::Detail;
        }
    }

    fn open_settings(&mut self) {
        self.screen = Screen::Settings;
        self.setting_list.select(0);
    }

    fn toggle_current(&mut self, cx: &mut Cx) {
        let Some(info) = self.target_info() else {
            return;
        };
        let (id, running) = (info.id, info.state.is_running());
        if let Some(backend) = self.backend.as_deref() {
            if running {
                backend.pause(id);
            } else {
                backend.resume(id);
            }
        }
        self.pending_ops += 1;
        self.kick(cx);
    }

    fn ask_remove(&mut self, cx: &mut Cx) {
        let Some(info) = self.target_info() else {
            return;
        };
        self.pending_remove = Some(info.id);
        cx.ask(
            ASK_REMOVE,
            Dialog::confirm("Remove torrent?", "Downloaded files stay on disk.")
                .yes("remove")
                .no("cancel"),
        );
    }

    fn ask_delete(&mut self, cx: &mut Cx) {
        let Some(info) = self.target_info() else {
            return;
        };
        self.pending_delete = Some(info.id);
        cx.ask(
            ASK_DELETE,
            Dialog::confirm(
                "Delete torrent and files?",
                "The downloaded files are removed too.",
            )
            .danger()
            .hold()
            .yes("delete"),
        );
    }

    fn remove_torrent(&mut self, id: usize, delete_files: bool, cx: &mut Cx) {
        if let Some(backend) = self.backend.as_deref() {
            backend.remove(id, delete_files);
        }
        self.pending_ops += 1;
        if self.screen == Screen::Detail {
            self.screen = Screen::List;
            self.detail_id = None;
        }
        self.kick(cx);
    }

    fn save_settings(&mut self, cx: &mut Cx) {
        if let Err(e) = self.settings.save(&self.settings_path()) {
            eprintln!("cpz-torrents: save settings: {e}");
            cx.toast_tone(Tone::Critical, "Couldn't save settings.");
        }
    }

    fn apply_limits(&mut self) {
        if let Some(backend) = self.backend.as_deref() {
            backend.set_limits(
                self.settings.download_limit_kib,
                self.settings.upload_limit_kib,
            );
        }
    }

    fn apply_seed_ratio(&mut self) {
        if let Some(backend) = self.backend.as_deref() {
            backend.set_seed_ratio(self.settings.seed_ratio_centi);
        }
    }

    fn show_setting_dialog(&self, id: u32, value: &str, error: Option<&str>, cx: &mut Cx) {
        let dialog = match id {
            ASK_DIR => Dialog::text("Download folder", "Folder path")
                .value(value)
                .line("New torrents are saved here.")
                .yes("save"),
            ASK_DOWNLOAD_LIMIT => Dialog::text("Download limit", "KB/s")
                .value(value)
                .line("In KB/s. 0 is unlimited.")
                .yes("save"),
            ASK_UPLOAD_LIMIT => Dialog::text("Upload limit", "KB/s")
                .value(value)
                .line("In KB/s. 0 is unlimited.")
                .yes("save"),
            ASK_SEED_RATIO => Dialog::text("Seed ratio", "1.5")
                .value(value)
                .line("Stop seeding at this ratio. 0 is unlimited.")
                .yes("save"),
            ASK_PORT => Dialog::text("Peer port", "51413")
                .value(value)
                .line("Applies after the app restarts.")
                .yes("save"),
            _ => return,
        };
        let dialog = match error {
            Some(why) => dialog.error(why),
            None => dialog,
        };
        cx.ask(id, dialog);
    }

    fn edit_setting(&self, row: usize, cx: &mut Cx) {
        match row {
            0 => {
                let value = self.settings.download_dir.display().to_string();
                self.show_setting_dialog(ASK_DIR, &value, None, cx);
            }
            1 => {
                let value = self.settings.download_limit_kib.to_string();
                self.show_setting_dialog(ASK_DOWNLOAD_LIMIT, &value, None, cx);
            }
            2 => {
                let value = self.settings.upload_limit_kib.to_string();
                self.show_setting_dialog(ASK_UPLOAD_LIMIT, &value, None, cx);
            }
            3 => {
                let value = if self.settings.seed_ratio_centi == 0 {
                    "0".into()
                } else {
                    format::ratio(self.settings.seed_ratio_centi)
                };
                self.show_setting_dialog(ASK_SEED_RATIO, &value, None, cx);
            }
            4 => {
                let value = self.settings.port.to_string();
                self.show_setting_dialog(ASK_PORT, &value, None, cx);
            }
            _ => {}
        }
    }

    fn toggle_words(info: Option<&TorrentInfo>) -> (&'static str, &'static str, &'static str) {
        match info {
            Some(t) if t.state.is_running() => ("Pause torrent", "pause", "Pause"),
            _ => ("Start torrent", "play", "Start"),
        }
    }

    fn draw_list(&self, ui: &mut Ui) {
        if let Some(error) = &self.startup_error {
            ui.notice(
                "triangle-alert",
                Some(Tone::Critical),
                "Torrents didn't start",
                error,
                &[],
            );
            return;
        }
        if !self.backend_ready {
            ui.message("clock", "Starting torrents");
            return;
        }
        if self.torrents.is_empty() {
            if self.pending_adds > 0 {
                ui.message("clock", "Adding torrent");
            } else {
                ui.notice(
                    "download",
                    None,
                    "No torrents",
                    "Add a magnet link or .torrent URL.",
                    &[("a", "add")],
                );
            }
            return;
        }
        let down = self
            .torrents
            .iter()
            .fold(0u64, |sum, t| sum.saturating_add(t.down_bps));
        let up = self
            .torrents
            .iter()
            .fold(0u64, |sum, t| sum.saturating_add(t.up_bps));
        let active = self.torrents.iter().filter(|t| t.state.is_active()).count();
        let count = self.torrents.len();
        let plural = if count == 1 { "torrent" } else { "torrents" };
        let summary = if down > 0 || up > 0 {
            format!("↓ {}   ↑ {}", format::speed(down), format::speed(up))
        } else if active > 0 {
            format!("{count} {plural} · {active} active")
        } else {
            format!("{count} {plural} · idle")
        };
        ui.note(&summary);
        let rows: Vec<Row> = self
            .torrents
            .iter()
            .map(|t| {
                let row = Row::level(&t.name, t.progress).icon(t.state.icon());
                if t.state == TorrentState::Error {
                    row.danger()
                } else {
                    row
                }
            })
            .collect();
        ui.list(&self.list, &rows);
    }

    fn draw_detail(&self, ui: &mut Ui) {
        let Some(t) = self.detail_info() else {
            ui.notice("info", None, "Torrent not found", "It was removed.", &[]);
            return;
        };
        ui.heading(&t.name);
        let size = format!(
            "{} of {}",
            format::bytes(t.progress_bytes),
            format::bytes(t.total_bytes)
        );
        ui.progress(&size, Some(t.progress), 0);
        ui.readout("State", t.state.label());
        let speed = format!(
            "↓ {}  ↑ {}",
            format::speed(t.down_bps),
            format::speed(t.up_bps)
        );
        ui.readout("Speed", &speed);
        let ratio = format!("{:.2}", t.ratio());
        ui.readout("Ratio", &ratio);
    }

    fn draw_add(&self, ui: &mut Ui) {
        ui.note("Magnet link, URL or .torrent file");
        ui.field(&self.add_field, "magnet: or https://...", true);
        ui.note("Alt+V pastes from the clipboard.");
        ui.note("Ctrl+O picks a .torrent file.");
    }

    fn draw_settings(&self, ui: &mut Ui) {
        let folder = config::abbreviate_home(&self.settings.download_dir, &self.home);
        let download = format::limit(self.settings.download_limit_kib);
        let upload = format::limit(self.settings.upload_limit_kib);
        let ratio = format::ratio(self.settings.seed_ratio_centi);
        let port = self.settings.port.to_string();
        let rows = [
            Row::link("Download folder").value(&folder).icon("folder"),
            Row::link("Download limit")
                .value(&download)
                .icon("download"),
            Row::link("Upload limit")
                .value(&upload)
                .icon("arrow-up-down"),
            Row::link("Seed ratio").value(&ratio).icon("flag"),
            Row::link("Peer port").value(&port).icon("radio-tower"),
        ];
        ui.list(&self.setting_list, &rows);
    }
}

impl Page for App {
    fn title(&self) -> &str {
        match self.screen {
            Screen::List => "Torrents",
            Screen::Add => "Add torrent",
            Screen::Detail => "Torrent",
            Screen::Settings => "Settings",
        }
    }

    fn icon(&self) -> &str {
        "download"
    }

    fn context(&self) -> Option<&str> {
        match self.screen {
            Screen::Detail => self.detail_info().map(|t| t.name.as_str()),
            _ => None,
        }
    }

    fn about(&self) -> &str {
        "Downloads and seeds torrents in the background. Paste a magnet link or .torrent URL to add one, and set speed limits, seed ratio and the peer port in Settings."
    }

    fn can_back(&self) -> bool {
        self.screen != Screen::List
    }

    fn typing(&self) -> bool {
        self.screen == Screen::Add
    }

    fn bars(&self) -> Bars {
        match self.screen {
            Screen::Add => {
                Bars::top().hints([("Esc", "cancel"), ("Alt+v", "paste"), ("Enter", "add")])
            }
            Screen::List => {
                let info = self.selected_info();
                let can = info.is_some();
                let (_, icon, word) = Self::toggle_words(info);
                Bars::top()
                    .chip(5, Chip::new("plus", "Add").runs(CMD_ADD))
                    .chip(6, Chip::new(icon, word).runs(CMD_TOGGLE).disabled(!can))
                    .chip(
                        7,
                        Chip::new("x", "Remove")
                            .runs(CMD_REMOVE)
                            .danger()
                            .disabled(!can),
                    )
            }
            Screen::Detail => {
                let info = self.detail_info();
                let can = info.is_some();
                let (_, icon, word) = Self::toggle_words(info);
                Bars::top()
                    .chip(5, Chip::new(icon, word).runs(CMD_TOGGLE).disabled(!can))
                    .chip(
                        6,
                        Chip::new("x", "Remove")
                            .runs(CMD_REMOVE)
                            .danger()
                            .disabled(!can),
                    )
                    .chip(
                        7,
                        Chip::new("trash-2", "Delete")
                            .runs(CMD_DELETE)
                            .danger()
                            .disabled(!can),
                    )
            }
            Screen::Settings => Bars::top(),
        }
    }

    fn commands(&self, c: &mut Commands) {
        match self.screen {
            Screen::List => {
                let info = self.selected_info();
                let can = info.is_some();
                let (label, _, _) = Self::toggle_words(info);
                c.group("Torrents");
                c.add(Command::action(CMD_ADD, "Add torrent").keys("a").opens());
                c.add(Command::action(CMD_TOGGLE, label).keys("p").enabled(can));
                c.add(
                    Command::action(CMD_REMOVE, "Remove torrent")
                        .keys("r")
                        .opens()
                        .enabled(can),
                );
                c.add(Command::action(CMD_DETAILS, "Details").opens().enabled(can));
                c.group("Settings");
                c.add(Command::action(CMD_SETTINGS, "Settings").keys("s").opens());
            }
            Screen::Detail => {
                let info = self.detail_info();
                let can = info.is_some();
                let (label, _, _) = Self::toggle_words(info);
                c.group("Torrent");
                c.add(Command::action(CMD_TOGGLE, label).keys("p").enabled(can));
                c.add(
                    Command::action(CMD_REMOVE, "Remove torrent")
                        .keys("r")
                        .opens()
                        .enabled(can),
                );
                c.add(
                    Command::action(CMD_DELETE, "Delete torrent and files")
                        .keys("d")
                        .enabled(can),
                );
            }
            Screen::Add => {
                c.add(
                    Command::action(CMD_PASTE, "Paste from clipboard")
                        .keys("Alt+v")
                        .keys_only(),
                );
                c.add(
                    Command::action(CMD_PICK, "Choose .torrent file")
                        .keys("Ctrl+o")
                        .keys_only(),
                );
            }
            Screen::Settings => {}
        }
    }

    fn start(&mut self, cx: &mut Cx) {
        let dir = if self.data_dir.as_os_str().is_empty() {
            cx.data_dir()
        } else {
            self.data_dir.clone()
        };
        let (home, downloads) = config::roots(&dir);
        self.data_dir = dir;
        self.home = home;
        self.default_downloads = downloads;
        let _ = fs::create_dir_all(&self.data_dir);
        let settings_path = self.settings_path();
        self.settings = Settings::load(&settings_path, &self.default_downloads);
        let _ = fs::create_dir_all(&self.settings.download_dir);
        if self.backend.is_none() {
            let backend = RealBackend::start(self.data_dir.clone(), &self.settings);
            self.backend = Some(Box::new(backend));
        }
        self.apply_limits();
        self.apply_seed_ratio();
        if let Some(backend) = self.backend.as_deref() {
            self.backend_ready = backend.ready();
        }
        self.poll(cx);
        self.schedule(cx);
    }

    fn stop(&mut self, _cx: &mut Cx) {
        if let Some(backend) = self.backend.as_deref() {
            backend.shutdown();
        }
    }

    fn front(&mut self, front: bool, cx: &mut Cx) {
        self.in_front = front;
        if front {
            self.kick(cx);
        } else {
            self.cancel_timer(cx);
        }
    }

    fn timer(&mut self, timer: Timer, cx: &mut Cx) {
        if self.timer != Some(timer) {
            return;
        }
        self.timer = None;
        self.poll(cx);
        self.schedule(cx);
    }

    fn key(&mut self, key: Key, cx: &mut Cx) {
        match self.screen {
            Screen::Add => {
                if self.add_field.key(key) == Some(Edit::Submit) {
                    self.submit_add(cx);
                }
            }
            Screen::List => {
                if let Some(Action::Open(_)) = self.list.key(key) {
                    self.open_detail();
                }
            }
            Screen::Detail => {}
            Screen::Settings => {
                if let Some(Action::Open(row)) = self.setting_list.key(key) {
                    self.edit_setting(row, cx);
                }
            }
        }
    }

    fn back(&mut self, cx: &mut Cx) -> bool {
        if self.screen == Screen::List {
            return true;
        }
        if self.screen == Screen::Add {
            self.add_field = TextField::new();
        }
        self.screen = Screen::List;
        self.detail_id = None;
        self.pending_remove = None;
        self.pending_delete = None;
        self.kick(cx);
        false
    }

    fn command(&mut self, id: u32, _step: Step, cx: &mut Cx) {
        match id {
            CMD_ADD => self.open_add(),
            CMD_TOGGLE => self.toggle_current(cx),
            CMD_REMOVE => self.ask_remove(cx),
            CMD_SETTINGS => self.open_settings(),
            CMD_DETAILS => self.open_detail(),
            CMD_DELETE => self.ask_delete(cx),
            CMD_PASTE => self.paste_link(cx),
            CMD_PICK => self.pick_torrent(cx),
            _ => {}
        }
    }

    fn answer(&mut self, id: u32, answer: Answer, cx: &mut Cx) {
        match id {
            ASK_REMOVE => {
                let target = self.pending_remove.take();
                if matches!(answer, Answer::Yes(_))
                    && let Some(torrent) = target
                {
                    self.remove_torrent(torrent, false, cx);
                }
            }
            ASK_DELETE => {
                let target = self.pending_delete.take();
                if matches!(answer, Answer::Yes(_))
                    && let Some(torrent) = target
                {
                    self.remove_torrent(torrent, true, cx);
                }
            }
            ASK_DIR => {
                let Answer::Yes(text) = answer else {
                    return;
                };
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    self.show_setting_dialog(id, trimmed, Some("Enter a folder path."), cx);
                    return;
                }
                let path = config::expand_home(trimmed, &self.home);
                if path.exists() && !path.is_dir() {
                    self.show_setting_dialog(
                        id,
                        trimmed,
                        Some("That path is a file. Pick a folder."),
                        cx,
                    );
                    return;
                }
                if let Err(e) = fs::create_dir_all(&path) {
                    eprintln!("cpz-torrents: folder {}: {e}", path.display());
                    self.show_setting_dialog(
                        id,
                        trimmed,
                        Some("Couldn't create that folder. Pick another path."),
                        cx,
                    );
                    return;
                }
                self.settings.download_dir = path;
                self.save_settings(cx);
            }
            ASK_DOWNLOAD_LIMIT => {
                let Answer::Yes(text) = answer else {
                    return;
                };
                match format::parse_limit(&text) {
                    Some(kib) => {
                        self.settings.download_limit_kib = kib;
                        self.apply_limits();
                        self.save_settings(cx);
                    }
                    None => self.show_setting_dialog(
                        id,
                        text.trim(),
                        Some("Enter whole KB/s, 0 for unlimited."),
                        cx,
                    ),
                }
            }
            ASK_UPLOAD_LIMIT => {
                let Answer::Yes(text) = answer else {
                    return;
                };
                match format::parse_limit(&text) {
                    Some(kib) => {
                        self.settings.upload_limit_kib = kib;
                        self.apply_limits();
                        self.save_settings(cx);
                    }
                    None => self.show_setting_dialog(
                        id,
                        text.trim(),
                        Some("Enter whole KB/s, 0 for unlimited."),
                        cx,
                    ),
                }
            }
            ASK_SEED_RATIO => {
                let Answer::Yes(text) = answer else {
                    return;
                };
                match format::parse_ratio_centi(&text) {
                    Some(centi) => {
                        self.settings.seed_ratio_centi = centi;
                        self.apply_seed_ratio();
                        self.save_settings(cx);
                    }
                    None => self.show_setting_dialog(
                        id,
                        text.trim(),
                        Some("Enter a ratio like 1.5, or 0 for unlimited."),
                        cx,
                    ),
                }
            }
            ASK_PORT => {
                let Answer::Yes(text) = answer else {
                    return;
                };
                match format::parse_port(&text) {
                    Some(port) => {
                        self.settings.port = port;
                        self.save_settings(cx);
                    }
                    None => self.show_setting_dialog(
                        id,
                        text.trim(),
                        Some("Use a port from 1 to 65535."),
                        cx,
                    ),
                }
            }
            _ => {}
        }
    }

    fn opened(&mut self, paths: &[PathBuf], cx: &mut Cx) {
        let mut added = false;
        for path in paths {
            let Some(source) = path.to_str() else {
                continue;
            };
            let dir = self.settings.download_dir.clone();
            let _ = fs::create_dir_all(&dir);
            if let Some(backend) = self.backend.as_deref() {
                backend.add(source, &dir);
            }
            self.pending_adds += 1;
            added = true;
        }
        if added {
            self.screen = Screen::List;
            self.kick(cx);
        }
    }

    fn picked(&mut self, _pick: Pick, paths: Option<Vec<PathBuf>>, cx: &mut Cx) {
        if self.screen != Screen::Add {
            return;
        }
        let Some(path) = paths.and_then(|p| p.into_iter().next()) else {
            return;
        };
        let Some(source) = path.to_str() else {
            cx.toast_tone(Tone::Critical, "That file's name can't be read.");
            return;
        };
        self.submit_source(source.to_string(), cx);
    }

    fn detail(&self) -> Vec<(&str, String)> {
        match self.screen {
            Screen::List => self
                .selected_info()
                .map(|t| {
                    vec![
                        ("State", t.state.label().to_string()),
                        ("Size", format::bytes(t.total_bytes)),
                        ("Save path", t.save_path.clone()),
                    ]
                })
                .unwrap_or_default(),
            Screen::Detail => self
                .detail_info()
                .map(|t| {
                    vec![
                        ("Save path", t.save_path.clone()),
                        ("Downloaded", format::bytes(t.progress_bytes)),
                        ("Uploaded", format::bytes(t.uploaded_bytes)),
                    ]
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn draw(&self, ui: &mut Ui) {
        match self.screen {
            Screen::List => self.draw_list(ui),
            Screen::Add => self.draw_add(ui),
            Screen::Detail => self.draw_detail(ui),
            Screen::Settings => self.draw_settings(ui),
        }
    }
}

impl Default for App {
    fn default() -> App {
        App::new()
    }
}
