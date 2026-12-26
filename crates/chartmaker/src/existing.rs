//! Songs that are already made: whose they are, and what they were made with.

use crate::programs::{fingerprint, own_folder};
use crate::{Part, Settings};
use anyhow::Result;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Notes we leave in each song folder.
const MARKER: &str = "chartmaker.json";
/// The same, from when this was called Bandmaker.
const OLD_MARKER: &str = "bandmaker.json";

/// What sort of song a folder holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Existing {
    /// Made by this very version, and not changed since.
    Current,
    /// Made by an earlier version, and not changed since as far as we can tell.
    Older,
    /// We made it, but its notes were edited afterwards.
    Edited,
    /// Somebody else made its notes.
    NotOurs,
}

impl Existing {
    /// Can it be replaced without losing anybody's work?
    pub fn is_replaceable(self) -> bool {
        matches!(self, Existing::Current | Existing::Older)
    }
}

/// Look at a song folder. `None` if there's no finished song in it.
pub fn existing_song(folder: &Path) -> Option<Existing> {
    let notes = fs::read(folder.join("notes.mid"));
    // Editors save to a chart file, and the game prefers that to ours.
    let chart = folder.join("notes.chart").is_file();
    if notes.is_err() && !chart {
        return None;
    }
    let Some(marker) = marker(folder) else { return Some(Existing::NotOurs) };
    // The very first version didn't note the fingerprint.
    let same = |notes: &[u8]| marker["notes"].as_str().is_none_or(|f| f == fingerprint(notes));
    Some(if chart || !notes.is_ok_and(|n| same(&n)) {
        Existing::Edited
    } else if marker["version"] == VERSION {
        Existing::Current
    } else {
        Existing::Older
    })
}

/// The finished songs in a mix.
pub fn songs_in(mix: &Path) -> Vec<(PathBuf, Existing)> {
    let mut folders: Vec<PathBuf> =
        fs::read_dir(mix).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    folders.sort();
    folders.into_iter().filter_map(|f| existing_song(&f).map(|kind| (f, kind))).collect()
}

/// Where replaced songs are kept.
pub fn backup_folder() -> Option<PathBuf> {
    own_folder().map(|f| f.join("backups"))
}

/// Note down how a song was made, to recognise it and its settings later.
pub(crate) fn mark(folder: &Path, notes: &[u8], settings: &Settings, link: Option<&str>) -> Result<()> {
    let marker = json!({
        "version": VERSION,
        "link": link,
        "notes": fingerprint(notes),
        "parts": settings.parts.iter().map(|p| p.name()).collect::<Vec<_>>(),
        "nudge_ms": settings.nudge_ms,
    });
    Ok(fs::write(folder.join(MARKER), format!("{marker:#}\n"))?)
}

pub(crate) fn marker(folder: &Path) -> Option<Value> {
    let text = fs::read(folder.join(MARKER)).or_else(|_| fs::read(folder.join(OLD_MARKER)));
    serde_json::from_slice(&text.ok()?).ok()
}

/// The settings a song was made with.
pub(crate) fn settings(marker: &Value) -> Settings {
    let mut settings = Settings { nudge_ms: marker["nudge_ms"].as_f64().unwrap_or(0.0), ..Default::default() };
    if let Some(names) = marker["parts"].as_array() {
        settings.parts = Part::ALL.into_iter().filter(|p| names.iter().any(|n| n == p.name())).collect();
    }
    settings
}

/// A value from `song.ini`.
pub(crate) fn field(ini: &str, key: &str) -> Option<String> {
    let mut pairs = ini.lines().filter_map(|l| l.split_once('='));
    pairs.find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_songs_apart() {
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("Band - Song");
        assert_eq!(existing_song(&song), None);
        fs::create_dir_all(&song).unwrap();
        assert_eq!(existing_song(&song), None);
        let put = |name: &str, text: &str| fs::write(song.join(name), text).unwrap();
        put("notes.mid", "notes");
        assert_eq!(existing_song(&song), Some(Existing::NotOurs));
        put(OLD_MARKER, r#"{"version": "0.1.0", "link": null}"#);
        assert_eq!(existing_song(&song), Some(Existing::Older));

        let made = Settings { parts: vec![Part::Drums, Part::Vocals], nudge_ms: -15.0 };
        mark(&song, b"notes", &made, None).unwrap();
        assert_eq!(existing_song(&song), Some(Existing::Current));
        assert_eq!(settings(&marker(&song).unwrap()), made);
        put("notes.mid", "other notes");
        assert_eq!(existing_song(&song), Some(Existing::Edited));
        put("notes.mid", "notes");
        put("notes.chart", "from an editor");
        assert_eq!(existing_song(&song), Some(Existing::Edited));
        assert_eq!(songs_in(dir.path()).len(), 1);
    }
}
