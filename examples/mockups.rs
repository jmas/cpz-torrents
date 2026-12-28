//! Torrents' screens into mockups/cpz-torrents.
//!
//!     cargo run --example mockups

use cpz_torrents::app::App;
use cpz_torrents::config::Settings;
use cpz_torrents::engine::{TorrentInfo, TorrentState};
use cpz_torrents::fake::FakeBackend;
use gh0st_app::testing::Driver;
use std::fs;
use std::path::{Path, PathBuf};

const MAGNET: &str =
    "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Debian+13+netinst";
const MB: u64 = 1024 * 1024;

fn torrent(
    id: usize,
    name: &str,
    state: TorrentState,
    progress: u8,
    total: u64,
    uploaded: u64,
    speeds: (u64, u64),
) -> TorrentInfo {
    TorrentInfo {
        id,
        name: name.into(),
        state,
        progress,
        progress_bytes: total * progress as u64 / 100,
        total_bytes: total,
        uploaded_bytes: uploaded,
        down_bps: speeds.0,
        up_bps: speeds.1,
        save_path: "/home/user/Downloads".into(),
    }
}

fn fixtures() -> Vec<TorrentInfo> {
    vec![
        torrent(
            1,
            "Debian 13 netinst",
            TorrentState::Downloading,
            62,
            700 * MB,
            118 * MB,
            (1_572_864, 84 * 1024),
        ),
        torrent(
            2,
            "OpenWrt 24.10",
            TorrentState::Seeding,
            100,
            48 * MB,
            112 * MB,
            (0, 236 * 1024),
        ),
        torrent(
            3,
            "Ubuntu 24.04.3 Desktop",
            TorrentState::Paused,
            34,
            5900 * MB,
            45 * MB,
            (0, 0),
        ),
        torrent(
            4,
            "Field recordings archive",
            TorrentState::Downloading,
            7,
            1200 * MB,
            2 * MB,
            (96 * 1024, 8 * 1024),
        ),
    ]
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "cpz-torrents-mockups-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let dir = dir.join("home/.local/share/cpz-torrents");
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn app(fake: FakeBackend, dir: &Path) -> Driver {
    let mut d = Driver::new(App::with_backend(Box::new(fake), dir.to_path_buf()));
    d.frame();
    d
}

fn main() {
    let out = PathBuf::from("mockups/cpz-torrents");
    fs::create_dir_all(&out).unwrap();
    each_scene(|name, d| {
        d.save(&out.join(format!("{name}.png"))).unwrap();
    });
    println!("wrote {}", out.display());
}

#[test]
fn every_scene_keeps_the_design_rules() {
    let mut found = Vec::new();
    each_scene(|name, d| {
        for p in gh0st_app::gfx::theme::PALETTES {
            d.palette(p.name);
            found.extend(
                d.lint()
                    .into_iter()
                    .map(|f| format!("{name} {}: {f}", p.name)),
            );
        }
    });
    assert!(found.is_empty(), "{found:#?}");
}

fn each_scene(mut each: impl FnMut(&str, &mut Driver)) {
    let scenes: &[(&str, &str)] = &[
        ("01-empty", "empty"),
        ("02-list", "list"),
        ("03-detail-downloading", "detail-downloading"),
        ("04-detail-seeding", "detail-seeding"),
        ("05-add", "add"),
        ("06-settings", "settings"),
        ("07-remove-dialog", "remove-dialog"),
        ("08-delete-dialog", "delete-dialog"),
        ("09-starting", "starting"),
        ("10-startup-error", "startup-error"),
    ];
    for &(name, kind) in scenes {
        let dir = scratch(name);
        match kind {
            "empty" => {
                let mut d = app(FakeBackend::new(), &dir);
                d.frame();
                each(name, &mut d);
            }
            "list" => {
                let mut d = app(FakeBackend::new().with_torrents(fixtures()), &dir);
                d.frame();
                each(name, &mut d);
            }
            "detail-downloading" => {
                let mut d = app(FakeBackend::new().with_torrents(fixtures()), &dir);
                d.keys("enter");
                d.frame();
                each(name, &mut d);
            }
            "detail-seeding" => {
                let mut d = app(FakeBackend::new().with_torrents(fixtures()), &dir);
                d.keys("down\nenter");
                d.frame();
                each(name, &mut d);
            }
            "add" => {
                let mut d = app(FakeBackend::new(), &dir);
                d.set_clipboard(MAGNET.as_bytes());
                d.keys("a\nalt+v");
                d.frame();
                each(name, &mut d);
            }
            "settings" => {
                let home = dir
                    .ancestors()
                    .nth(3)
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| dir.clone());
                let settings = Settings {
                    download_dir: home.join("Downloads"),
                    download_limit_kib: 500,
                    upload_limit_kib: 64,
                    port: 51413,
                    seed_ratio_centi: 150,
                };
                settings.save(&dir.join("settings.json")).unwrap();
                let mut d = app(FakeBackend::new().with_torrents(fixtures()), &dir);
                d.keys("s");
                d.frame();
                each(name, &mut d);
            }
            "remove-dialog" => {
                let mut d = app(FakeBackend::new().with_torrents(fixtures()), &dir);
                d.keys("r");
                d.frame();
                each(name, &mut d);
            }
            "delete-dialog" => {
                let mut d = app(FakeBackend::new().with_torrents(fixtures()), &dir);
                d.keys("down\nenter\n7");
                d.frame();
                each(name, &mut d);
            }
            "starting" => {
                let mut d = app(FakeBackend::new().with_ready(false), &dir);
                d.frame();
                each(name, &mut d);
            }
            "startup-error" => {
                let fake = FakeBackend::new()
                    .with_startup_error("Couldn't start torrents. Check the network and restart.");
                let mut d = app(fake, &dir);
                d.frame();
                each(name, &mut d);
            }
            _ => {}
        }
        let _ = fs::remove_dir_all(dir.ancestors().nth(5).unwrap_or(&dir));
    }
}
