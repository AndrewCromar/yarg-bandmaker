//! Finding YARG's songs folders, and making the game notice new songs.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where YARG keeps its settings: the usual version's folder, then the nightly's.
fn data_folders() -> Vec<PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    let game = if cfg!(windows) {
        home.join("AppData/LocalLow/YARC/YARG")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/YARC/YARG")
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        config.unwrap_or_else(|| home.join(".config")).join("unity3d/YARC/YARG")
    };
    if home.is_absolute() { ["release", "nightly"].map(|n| game.join(n)).into() } else { vec![] }
}

/// The folders YARG was told to look for songs in.
fn songs_folders(data: &Path) -> Vec<PathBuf> {
    let read = || serde_json::from_slice::<Value>(&std::fs::read(data.join("settings.json")).ok()?).ok();
    let list = read().and_then(|s| s["SongFolders"].as_array().cloned()).unwrap_or_default();
    list.iter().filter_map(|f| f.as_str()).map(PathBuf::from).filter(|f| f.is_absolute()).collect()
}

/// YARG's songs folder, if it has one.
pub fn songs_folder() -> Option<PathBuf> {
    data_folders().iter().flat_map(|d| songs_folders(d)).find(|f| f.is_dir())
}

/// Has YARG been told to look in this folder, or one that it's in?
pub fn knows(folder: &Path) -> bool {
    data_folders().iter().flat_map(|d| songs_folders(d)).any(|f| folder.starts_with(f))
}

/// When it starts, YARG only reads the list it made at the last full scan, so
/// it would miss new songs. Without that list it scans again, which is quick.
pub fn look_again(folder: &Path) {
    data_folders().iter().for_each(|data| forget_list(data, folder));
}

fn forget_list(data: &Path, folder: &Path) {
    if songs_folders(data).iter().any(|f| folder.starts_with(f)) {
        let _ = std::fs::remove_file(data.join("songcache.bin"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_game_that_uses_the_folder_looks_again() {
        let data = tempfile::tempdir().unwrap();
        let songs = data.path().join("My songs");
        assert!(songs_folders(data.path()).is_empty());
        let settings = serde_json::json!({ "SongFolders": [songs, "not absolute"], "Other": 1 });
        std::fs::write(data.path().join("settings.json"), settings.to_string()).unwrap();
        assert_eq!(songs_folders(data.path()), std::slice::from_ref(&songs));
        let list = data.path().join("songcache.bin");
        std::fs::write(&list, "list").unwrap();
        forget_list(data.path(), &data.path().join("elsewhere"));
        assert!(list.exists());
        forget_list(data.path(), &songs.join("Mix"));
        assert!(!list.exists());
    }
}
