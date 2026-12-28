//! The torrent list, add, detail, remove and settings flows against the
//! in-memory backend.

use cpz_torrents::app::App;
use cpz_torrents::config::Settings;
use cpz_torrents::engine::{TorrentInfo, TorrentState};
use cpz_torrents::fake::FakeBackend;
use gh0st_app::testing::Driver;
use std::fs;
use std::path::{Path, PathBuf};

const MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Debian";
const URL: &str = "https://example.com/debian.torrent";
const MAGNET_2: &str = "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01&dn=OpenWrt";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cpz-torrents-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn torrent(id: usize, name: &str, state: TorrentState, progress: u8) -> TorrentInfo {
    TorrentInfo {
        id,
        name: name.into(),
        state,
        progress,
        progress_bytes: 100 * 1024 * 1024 * progress as u64 / 100,
        total_bytes: 100 * 1024 * 1024,
        uploaded_bytes: 20 * 1024 * 1024,
        down_bps: if state == TorrentState::Downloading {
            512 * 1024
        } else {
            0
        },
        up_bps: if state.is_active() { 32 * 1024 } else { 0 },
        save_path: "/home/user/Downloads".into(),
    }
}

fn app(fake: FakeBackend, dir: &Path) -> Driver {
    let mut d = Driver::new(App::with_backend(Box::new(fake), dir.to_path_buf()));
    d.frame();
    d
}

#[test]
fn empty_and_starting_screens_keep_the_design_rules() {
    let dir = scratch("empty");
    let mut d = app(FakeBackend::new(), &dir);
    assert_eq!(d.title(), "Torrents");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let _ = fs::remove_dir_all(&dir);

    let dir = scratch("starting");
    let fake = FakeBackend::new().with_ready(false);
    let mut d = app(fake.clone(), &dir);
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    fake.set_ready(true);
    d.wait(300);
    d.frame();
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn startup_error_is_shown_without_a_timer() {
    let dir = scratch("startup-error");
    let fake = FakeBackend::new()
        .with_startup_error("Couldn't start torrents. Check the network and restart.");
    let mut d = app(fake, &dir);
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    assert_eq!(d.idle_wakes(3000), 0, "an error screen needs no timer");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn clipboard_link_pastes_and_adds() {
    let dir = scratch("clipboard");
    let fake = FakeBackend::new();
    let mut d = app(fake.clone(), &dir);
    d.set_clipboard(MAGNET.as_bytes());
    d.keys("a");
    assert_eq!(d.title(), "Add torrent");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    d.keys("alt+v");
    d.keys("enter");
    d.frame();
    assert_eq!(fake.added(), vec![MAGNET.to_string()]);
    assert_eq!(fake.added_dirs(), vec![dir.join("downloads")]);
    assert_eq!(d.title(), "Torrents");
    assert_eq!(d.toast(), Some("Torrent added."));
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn link_can_be_pasted_with_ctrl_v_or_typed() {
    let dir = scratch("typed");
    let fake = FakeBackend::new();
    let mut d = app(fake.clone(), &dir);
    d.keys("a");
    d.set_clipboard(URL.as_bytes());
    d.keys("ctrl+v\nenter");
    assert_eq!(fake.added(), vec![URL.to_string()]);

    d.keys("a\ntype https://example.com/second.torrent\nenter");
    assert_eq!(
        fake.added(),
        vec![URL.to_string(), "https://example.com/second.torrent".into()]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn chooses_a_torrent_file_starting_in_downloads() {
    let dir = scratch("pick");
    let fake = FakeBackend::new();
    let mut d = app(fake.clone(), &dir);
    d.keys("a\nctrl+o");
    let picks = d.picks();
    assert_eq!(picks.len(), 1);
    assert_eq!(
        picks[0].folder.as_deref(),
        Some(dir.join("downloads").as_path())
    );
    assert_eq!(
        picks[0].filters,
        vec![("Torrent files".to_string(), vec!["*.torrent".to_string()])]
    );
    let file = dir.join("downloads/chosen.torrent");
    fs::write(&file, b"d4:infode").unwrap();
    d.answer_pick(Some(vec![file.clone()]));
    d.frame();
    assert_eq!(fake.added(), vec![file.display().to_string()]);
    assert_eq!(d.title(), "Torrents");
    assert_eq!(d.toast(), Some("Torrent added."));

    d.keys("a\nctrl+o");
    d.answer_pick(None);
    d.frame();
    assert_eq!(d.title(), "Add torrent");
    assert_eq!(fake.added().len(), 1);
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn invalid_link_keeps_the_add_screen_open() {
    let dir = scratch("invalid");
    let fake = FakeBackend::new();
    let mut d = app(fake.clone(), &dir);
    d.keys("a\ntype hello\nenter");
    assert_eq!(d.title(), "Add torrent");
    assert!(fake.added().is_empty());
    assert!(d.toast().is_some());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn pause_resume_and_idle() {
    let dir = scratch("pause");
    let fake = FakeBackend::new().with_torrents(vec![
        torrent(1, "Debian", TorrentState::Downloading, 40),
        torrent(2, "OpenWrt", TorrentState::Seeding, 100),
    ]);
    let mut d = app(fake.clone(), &dir);
    assert!(d.idle_wakes(1200) > 0, "active transfers refresh the list");
    d.keys("p");
    assert_eq!(fake.paused(), vec![1]);
    d.keys("down\np");
    assert_eq!(fake.paused(), vec![1, 2]);
    d.frame();
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    assert_eq!(d.idle_wakes(4000), 0, "all paused stops the refresh timer");
    d.keys("p");
    assert_eq!(fake.resumed(), vec![2]);
    d.frame();
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn remove_keeps_files_and_delete_holds() {
    let dir = scratch("remove");
    let fake =
        FakeBackend::new().with_torrents(vec![torrent(1, "Debian", TorrentState::Seeding, 100)]);
    let mut d = app(fake.clone(), &dir);
    d.keys("r");
    assert_eq!(d.dialog().map(|x| x.0), Some("Remove torrent?"));
    d.keys("enter");
    assert_eq!(fake.removed(), vec![(1, false)]);
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let _ = fs::remove_dir_all(&dir);

    let dir = scratch("delete");
    let fake =
        FakeBackend::new().with_torrents(vec![torrent(1, "Debian", TorrentState::Seeding, 100)]);
    let mut d = app(fake.clone(), &dir);
    d.keys("enter");
    assert_eq!(d.title(), "Torrent");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    d.keys("7");
    assert_eq!(d.dialog().map(|x| x.0), Some("Delete torrent and files?"));
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    d.keys("enter");
    assert!(fake.removed().is_empty(), "a hold dialog ignores Enter");
    d.keys("down 7");
    d.wait(900);
    d.keys("up 7");
    assert_eq!(fake.removed(), vec![(1, true)]);
    assert_eq!(d.title(), "Torrents");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn settings_apply_limits_ratio_and_reject_bad_values() {
    let dir = scratch("settings");
    let fake = FakeBackend::new();
    let mut d = app(fake.clone(), &dir);
    d.keys("s");
    assert_eq!(d.title(), "Settings");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    d.keys("down\nenter");
    assert_eq!(d.dialog().map(|x| x.0), Some("Download limit"));
    d.keys("type 500\nenter");
    assert_eq!(fake.limits(), (500, 0));
    let saved: Settings =
        serde_json::from_slice(&fs::read(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved.download_limit_kib, 500);

    d.keys("enter\ntype abc\nenter");
    let (_, err) = d.dialog().unwrap();
    assert!(
        err.unwrap_or("").contains("KB/s"),
        "the dialog says what is wrong"
    );
    assert_eq!(fake.limits(), (500, 0));
    d.keys("esc");
    assert_eq!(d.title(), "Settings");

    d.keys("down\ndown\nenter");
    assert_eq!(d.dialog().map(|x| x.0), Some("Seed ratio"));
    d.keys("type 1.5\nenter");
    assert_eq!(fake.seed_ratio(), 150);
    let saved: Settings =
        serde_json::from_slice(&fs::read(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved.seed_ratio_centi, 150);
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn saved_download_folder_is_used_for_new_torrents() {
    let dir = scratch("folder");
    let downloads = dir.join("card");
    fs::create_dir_all(&downloads).unwrap();
    let settings = Settings {
        download_dir: downloads.clone(),
        ..Settings::default()
    };
    settings.save(&dir.join("settings.json")).unwrap();
    let fake = FakeBackend::new();
    let mut d = app(fake.clone(), &dir);
    d.set_clipboard(MAGNET.as_bytes());
    d.keys("a\nalt+v\nenter");
    assert_eq!(fake.added(), vec![MAGNET.to_string()]);
    assert_eq!(fake.added_dirs(), vec![downloads]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opened_torrent_file_is_added() {
    let dir = scratch("opened");
    let file = dir.join("sample.torrent");
    fs::write(&file, b"d4:infode").unwrap();
    let fake = FakeBackend::new();
    let mut d = app(fake.clone(), &dir);
    d.open(&[&file]);
    assert_eq!(fake.added(), vec![file.display().to_string()]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn background_pause_drops_the_ui_timer_and_resume_restores_it() {
    let dir = scratch("background");
    let fake =
        FakeBackend::new().with_torrents(vec![torrent(1, "Debian", TorrentState::Downloading, 40)]);
    let mut d = app(fake.clone(), &dir);
    d.pause();
    assert_eq!(
        d.idle_wakes(4000),
        0,
        "behind another app the UI timer stops"
    );
    fake.set_progress(1, 100);
    d.resume();
    d.frame();
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    assert!(
        d.idle_wakes(1200) > 0,
        "back in front active progress refreshes"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn second_magnet_and_details_screen_keep_the_design_rules() {
    let dir = scratch("details");
    let fake = FakeBackend::new().with_torrents(vec![
        torrent(1, "Debian", TorrentState::Downloading, 40),
        torrent(
            2,
            "A very long torrent name from a public tracker",
            TorrentState::Paused,
            100,
        ),
    ]);
    let mut d = app(fake.clone(), &dir);
    d.set_clipboard(MAGNET_2.as_bytes());
    d.keys("a\nalt+v\nenter");
    d.keys("enter");
    assert_eq!(d.title(), "Torrent");
    assert!(d.lint().is_empty(), "{:?}", d.lint());
    d.keys("esc");
    assert_eq!(d.title(), "Torrents");
    let _ = fs::remove_dir_all(&dir);
}
