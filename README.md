# cpz-torrents

Torrents for the **M5Stack CardputerZero**, written in Rust on **Gh0st SDK v1**.
It downloads and seeds torrents with [librqbit](https://github.com/ikatson/rqbit)
on a background runtime thread, and keeps running behind other apps.

Demo video: https://youtu.be/ZMsxSAQ5AL8

![Torrent list](store/list.png)
![Torrent detail](store/detail.png)
![Add torrent](store/add.png)
![Settings](store/settings.png)

## Motivation

The CardputerZero is a pocket Linux computer with Wi-Fi, a card slot, a battery
and a keyboard. It is a useful place to fetch a Linux image, a document bundle
or some media, and then keep sharing it back without tying up a desktop. Gh0st
had no BitTorrent client.

Torrents is built to feel like a small Transmission: a list of transfers, one
detail page, one Add screen and a short settings list. The engine is librqbit,
written in Rust, and runs on a background runtime thread so the 320x170 UI
stays responsive and transfers continue while another app is in front or the
device is locked. Links can come from the clipboard, the Add field or the file
chooser, and finished files stay in the shared folder so the device can seed
them. There is no daemon to configure and no extra service: the app keeps its
own state in its data folder.

## Features

- Adds magnet links, HTTP and HTTPS `.torrent` URLs, local `.torrent` files,
  and `.torrent` files opened from Files.
- Pastes a link from the shared clipboard with `Alt+V` (or `Ctrl+V` while the
  field has focus), or lets you type it into the Add field.
- Picks a `.torrent` file in Files with `Ctrl+O`, starting in the download
  folder (`~/Downloads` by default).
- Downloads and seeds finished files until paused or until a seed ratio is
  met, and remembers the list across starts.
- Pauses, resumes, removes a torrent from the list, or deletes its files after
  a held confirmation.
- Limits download and upload speed, changes the download folder, sets the seed
  ratio and the peer port.
- Runs behind another app or while the device is locked
  (`X-Gh0st-Background=true`). Closing the app stops transfers.

## Keys

On the torrent list:

| Key | Does |
|---|---|
| Up, Down | Move the selection |
| Enter | Open the selected torrent |
| 5 or a | Add a torrent |
| 6 or p | Pause or start the selected torrent |
| 7 or r | Remove it from the list (files stay on disk) |
| s | Settings |
| 8 | App menu (Help on Fn+H) |

On a torrent:

| Key | Does |
|---|---|
| 5 or p | Pause or start |
| 6 or r | Remove from the list, keeping files |
| 7 or d | Delete the torrent and its files (hold 7 to confirm) |

On the Add screen:

| Key | Does |
|---|---|
| Alt+V, Ctrl+V | Paste a link from the clipboard |
| Ctrl+O | Pick a `.torrent` file in Files, starting in Downloads |
| Enter | Add the link or file |
| Esc | Cancel |

Settings rows are edited with Enter. Speed limits are in KB/s, where `0` means
no limit. A seed ratio of `0` means seed without a limit. The peer port takes
effect after the app restarts.

## How it works

`src/engine.rs` owns a small tokio runtime on a separate thread and a librqbit
`Session`. The session persistence folder is `session/` inside the app's data
folder, so torrents, their output folders and pause state come back on the next
start. The session uses `rust-tls`, IPv4 listeners on the configured port,
DHT, trackers, TCP peers and no UPnP port forwarding. Session ratelimits are
updated live from Settings. A small watch task pauses finished torrents when
their ratio reaches the configured seed ratio.

The SDK poll loop stays free: the page polls the backend once a second while a
torrent is active, and every 250 ms while a request is in flight. When all
torrents are paused or the app is behind another app, the UI timer stops. The
engine thread keeps transferring.

`src/fake.rs` is an in-memory backend used by tests and mockups, so the UI flows
never touch the network.

## Data and permissions

Data lives in `~/.local/share/cpz-torrents`:

- `settings.json`: download folder, speed limits, seed ratio, peer port
- `session/session.json` and the saved torrent files and bitfields

New torrents go to `~/Downloads` by default. The desktop entry asks for the
`network` permission and declares `X-Gh0st-Background=true`.

## Tests and mockups

```sh
cargo test
cargo run --example mockups    # writes mockups/cpz-torrents
```

`tests/flow.rs` covers the empty and starting screens, adding from the
clipboard and typed field, picking a `.torrent` file from Downloads, pause and
resume, idle timer behaviour, removal and held file deletion, settings and
invalid values, a saved download folder, and opening a `.torrent` file. The
mockup example doubles as a design-lint test across every palette.

## Build

Rust 1.98 or newer:

```sh
rustup target add aarch64-unknown-linux-musl
cargo build --release --target aarch64-unknown-linux-musl
./build-deb.sh
sudo apt install ./cpz-torrents_0.1.0_arm64.deb
```

On a Mac with `aarch64-linux-musl-gcc` installed, set
`CC_aarch64_unknown_linux_musl=aarch64-linux-musl-gcc` if the C build scripts
do not find the cross compiler itself. CI downloads the
`aarch64-linux-musl-cross` toolchain from the musl.cc GitHub mirror for the same reason:
`aws-lc-sys` compiles against the target libc, so a glibc cross compiler
leaves fortified symbols undefined at the static link.

The package installs `/usr/share/APPLaunch/bin/cpz-torrents`, its desktop entry,
the icon and the licences under `/usr/share/doc/cpz-torrents/`. It depends on
`ca-certificates` for HTTPS torrent URLs.

## Builds and releases

`.github/workflows/ci.yml` formats, lints, tests, builds the static arm64
binary, packages the `.deb` and uploads it as the `cpz-torrents-arm64-deb`
artifact.

`.github/workflows/release.yml` runs on a `v*` tag or manual dispatch. It checks
the version in `Cargo.toml`, `DEBIAN/control` and `app-builder.json`, tests,
builds and packages the `.deb`, writes `SHA256SUMS` and publishes the GitHub
release.

Cut a release from clean `main`:

```sh
python3 scripts/release.py 0.1.0 --push
```

## Licences

The app is MIT. The Gh0st SDK fonts, icons and code are covered by
`gh0st-app-NOTICES.txt`. librqbit is Apache-2.0, in `librqbit-LICENSE.txt`.
