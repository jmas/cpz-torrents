//! Settings stored in the app's data folder as JSON.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub download_dir: PathBuf,
    pub download_limit_kib: u32,
    pub upload_limit_kib: u32,
    pub port: u16,
    pub seed_ratio_centi: u32,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            download_dir: PathBuf::new(),
            download_limit_kib: 0,
            upload_limit_kib: 0,
            port: 51413,
            seed_ratio_centi: 0,
        }
    }
}

impl Settings {
    pub fn load(path: &Path, default_download_dir: &Path) -> Settings {
        let mut s: Settings = fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if s.download_dir.as_os_str().is_empty() {
            s.download_dir = default_download_dir.to_path_buf();
        }
        if s.port == 0 {
            s.port = 51413;
        }
        s.seed_ratio_centi = s.seed_ratio_centi.min(10_000);
        s.download_limit_kib = s.download_limit_kib.min(1_000_000);
        s.upload_limit_kib = s.upload_limit_kib.min(1_000_000);
        s
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let body = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, body).map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}

/// Where the app's data folder lives and where new torrents go by default.
pub fn roots(data_dir: &Path) -> (PathBuf, PathBuf) {
    let tail: Vec<_> = data_dir
        .components()
        .rev()
        .take(3)
        .map(|c| c.as_os_str().to_os_string())
        .collect();
    let home = if tail.len() == 3
        && tail[0] == "cpz-torrents"
        && tail[1] == "share"
        && tail[2] == ".local"
    {
        data_dir
            .ancestors()
            .nth(3)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| data_dir.to_path_buf())
    } else {
        data_dir.to_path_buf()
    };
    let downloads = if home == data_dir {
        data_dir.join("downloads")
    } else {
        home.join("Downloads")
    };
    (home, downloads)
}

/// Expands a leading `~` to the home folder.
pub fn expand_home(text: &str, home: &Path) -> PathBuf {
    let s = text.trim();
    if s == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = s.strip_prefix("~/") {
        return home.join(rest);
    }
    PathBuf::from(s)
}

/// Shows a path under home as `~/...`.
pub fn abbreviate_home(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_defaults() {
        let dir = std::env::temp_dir().join(format!("cpz-torrents-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");
        let defaults = Settings::load(&path, Path::new("/home/user/Downloads"));
        assert_eq!(defaults.download_dir, Path::new("/home/user/Downloads"));
        assert_eq!(defaults.port, 51413);
        let changed = Settings {
            download_dir: "/media/card".into(),
            download_limit_kib: 400,
            upload_limit_kib: 80,
            port: 6881,
            seed_ratio_centi: 150,
        };
        changed.save(&path).unwrap();
        assert_eq!(
            Settings::load(&path, Path::new("/home/user/Downloads")),
            changed
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn home_paths_expand_and_abbreviate() {
        let home = Path::new("/home/user");
        assert_eq!(
            expand_home("~/Files", home),
            PathBuf::from("/home/user/Files")
        );
        assert_eq!(
            abbreviate_home(Path::new("/home/user/Files"), home),
            "~/Files"
        );
        assert_eq!(abbreviate_home(Path::new("/mnt/card"), home), "/mnt/card");
    }

    #[test]
    fn data_folder_finds_the_users_downloads() {
        let (home, downloads) = roots(Path::new("/home/user/.local/share/cpz-torrents"));
        assert_eq!(home, Path::new("/home/user"));
        assert_eq!(downloads, Path::new("/home/user/Downloads"));
        let (home, downloads) = roots(Path::new("/tmp/scratch/data"));
        assert_eq!(home, Path::new("/tmp/scratch/data"));
        assert_eq!(downloads, Path::new("/tmp/scratch/data/downloads"));
    }
}
