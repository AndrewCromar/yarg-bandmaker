//! Making a finished song folder.

use crate::engine::{Engine, Progress};
use crate::midi::{self, Band};
use crate::{Difficulty, Part};
use anyhow::{Context, Result, ensure};
use std::fs;
use std::path::{Path, PathBuf};
use stepmaker::{Audio, Tags};

/// Marks a folder as made by Bandmaker, so it may be replaced.
const MARKER: &str = "bandmaker.json";
const RATE: u32 = 44_100;

/// A song to chart.
#[derive(Clone, Debug)]
pub struct Source {
    pub audio: PathBuf,
    pub tags: Tags,
}

impl Source {
    /// A sound file, or the folder of a song made by Stepmaker.
    pub fn open(path: &Path) -> Result<Source> {
        if !path.is_dir() {
            return Ok(Source { audio: path.to_path_buf(), tags: Tags::read(path) });
        }
        let (audio, mut tags, _) = stepmaker::reopen(path)?;
        for (file, kind) in [("cover.jpg", "jpg"), ("cover.png", "png")] {
            if let (None, Ok(bytes)) = (&tags.cover, fs::read(path.join(file))) {
                tags.cover = Some((bytes, kind));
            }
        }
        Ok(Source { audio, tags })
    }
}

pub struct Made {
    pub folder: PathBuf,
    /// How many notes each part has.
    pub notes: Vec<(Part, Difficulty, usize)>,
    /// Parts that couldn't be made, and why.
    pub failed: Vec<(Part, anyhow::Error)>,
}

/// Make a song folder inside `songs`. A part the engine can't chart is left
/// out, as long as there's another.
pub fn make_song(
    engine: &Engine,
    source: &Source,
    songs: &Path,
    parts: &[Part],
    tell: &mut dyn FnMut(Progress),
) -> Result<Made> {
    let folder = songs.join(stepmaker::folder_name(&source.tags));
    ensure!(may_replace(&folder), "{} is there already, and Bandmaker didn't make it", folder.display());
    let audio = Audio::open(&source.audio)?.resampled(RATE);
    ensure!(audio.seconds() >= 15.0, "the song is shorter than 15 seconds");

    let work = tempfile::Builder::new().prefix("working-").tempdir_in(engine.folder())?;
    let input = fs::canonicalize(&source.audio)?;
    let session = engine.open(&input, work.path())?;
    let seed = stepmaker::seed_for(&source.tags.title) >> 1;
    let mut band = Band::default();
    let mut made = Made { folder: folder.clone(), notes: Vec::new(), failed: Vec::new() };
    tell(Progress::Listening);
    for &part in parts {
        if let Err(why) = chart_part(&session, part, seed, &mut band, &mut made, tell) {
            band.parts.retain(|p| p.0 != part);
            made.notes.retain(|n| n.0 != part);
            made.failed.push((part, why));
        }
    }
    let charted: Vec<Part> = parts.iter().copied().filter(|p| made.notes.iter().any(|n| n.0 == *p)).collect();
    if charted.is_empty() {
        return Err(made.failed.pop().map_or_else(|| anyhow::anyhow!("no parts were asked for"), |f| f.1));
    }

    tell(Progress::Writing);
    fs::create_dir_all(songs).with_context(|| format!("creating {}", songs.display()))?;
    // Finished next to where it goes, so there's never half a song.
    let new = tempfile::Builder::new().prefix(".bandmaker-").tempdir_in(songs)?;
    fs::write(new.path().join("notes.mid"), midi::write(&band))?;
    write_audio(&audio, &charted, |p| session.stem(p), new.path())?;
    if let Some((cover, kind)) = &source.tags.cover {
        fs::write(new.path().join(format!("album.{kind}")), cover)?;
    }
    let chorus = band.sections.iter().find(|s| s.1.to_lowercase().starts_with("chorus"));
    let preview = chorus.map_or(audio.seconds() / 4.0, |s| band.timing.seconds(s.0));
    fs::write(new.path().join("song.ini"), song_ini(&source.tags, &audio, preview, charted.contains(&Part::Drums)))?;
    let marker = serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "link": source.tags.link });
    fs::write(new.path().join(MARKER), serde_json::to_vec_pretty(&marker)?)?;
    if folder.exists() {
        fs::remove_dir_all(&folder)?;
    }
    fs::rename(new.path(), &folder)?;
    open_to_others(&folder);
    Ok(made)
}

fn chart_part(
    session: &crate::engine::Session,
    part: Part,
    seed: u32,
    band: &mut Band,
    made: &mut Made,
    tell: &mut dyn FnMut(Progress),
) -> Result<()> {
    for &difficulty in part.difficulties() {
        tell(Progress::Charting(part, difficulty));
        let (chart, count) = if part == Part::Vocals {
            let (chart, vocals) = session.vocals(seed)?;
            ensure!(!vocals.notes.is_empty(), "nobody seems to be singing");
            let count = vocals.notes.len();
            band.vocals = Some(vocals);
            (chart, count)
        } else {
            let chart = session.chart(part, difficulty, seed)?;
            // Marks on notes aren't notes: cymbals and accents, or forced and tapped.
            let is_note = |what: u32| what <= 4 || what == if part == Part::Drums { 32 } else { 7 };
            let count = chart.track.notes.iter().filter(|n| is_note(n.1)).count();
            ensure!(count > 0, "the engine heard no {}", part.name());
            band.parts.push((part, difficulty, chart.track.clone()));
            (chart, count)
        };
        if band.timing.resolution == 0 {
            band.timing = chart.timing;
        } else {
            ensure!(band.timing == chart.timing, "the {} came out on a different beat", part.name());
        }
        if band.sections.is_empty() {
            band.sections = chart.sections;
        }
        made.notes.push((part, difficulty, count));
    }
    Ok(())
}

fn may_replace(folder: &Path) -> bool {
    let empty = fs::read_dir(folder).map_or(true, |mut files| files.next().is_none());
    empty || folder.join(MARKER).is_file()
}

/// A sound file for each part, and one with everything else. Together they are
/// the song exactly as it was; the game mutes a part when its player misses.
fn write_audio(audio: &Audio, parts: &[Part], stem: impl Fn(Part) -> PathBuf, folder: &Path) -> Result<()> {
    let mut rest = audio.clone();
    for part in parts {
        let mut alone = Audio::open(&stem(*part)).context("reading a part's sound")?.resampled(RATE);
        for (rest, alone) in [(&mut rest.left, &mut alone.left), (&mut rest.right, &mut alone.right)] {
            alone.resize(rest.len(), 0.0);
            rest.iter_mut().zip(alone.iter()).for_each(|(r, a)| *r -= a);
        }
        alone.write_ogg(&folder.join(format!("{}.ogg", part.name())))?;
    }
    rest.write_ogg(&folder.join("song.ogg"))
}

fn song_ini(tags: &Tags, audio: &Audio, preview: f64, drums: bool) -> String {
    let line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let artist = if tags.artist.is_empty() { "Unknown artist" } else { &tags.artist };
    let mut ini = String::from("[song]\n");
    let mut add = |key: &str, value: &str| {
        if !value.is_empty() {
            ini += &format!("{key} = {value}\n");
        }
    };
    add("name", &line(&tags.title));
    add("artist", &line(artist));
    add("genre", &line(&tags.genre));
    add("charter", "Bandmaker");
    add("loading_phrase", "Charted by a computer with Bandmaker. Built with Autochart.");
    add("song_length", &format!("{:.0}", audio.seconds() * 1000.0));
    add("preview_start_time", &format!("{:.0}", preview * 1000.0));
    // Without this, some games ignore which notes are cymbals.
    add("pro_drums", if drums { "True" } else { "" });
    // Notes that aren't held are a tick long, and short holds are meant.
    add("sustain_cutoff_threshold", "2");
    ini
}

/// A temporary folder is private, which a song needn't be.
fn open_to_others(_folder: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(_folder, fs::Permissions::from_mode(0o755));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(volume: f32) -> Audio {
        let wave =
            |f: f32| (0..RATE).map(|i| volume * (i as f32 * f / RATE as f32 * std::f32::consts::TAU).sin()).collect();
        Audio { rate: RATE, left: wave(220.0), right: wave(330.0) }
    }

    #[test]
    fn parts_add_up_to_the_song() {
        let folder = tempfile::tempdir().unwrap();
        let stem = folder.path().join("stem.ogg");
        tone(0.2).write_ogg(&stem).unwrap();
        write_audio(&tone(0.5), &[Part::Bass], |_| stem.clone(), folder.path()).unwrap();
        let bass = Audio::open(&folder.path().join("bass.ogg")).unwrap();
        let rest = Audio::open(&folder.path().join("song.ogg")).unwrap();
        for i in (5000..40000).step_by(777) {
            let off = bass.left[i] + rest.left[i] - tone(0.5).left[i];
            assert!(off.abs() < 0.03, "{off} at {i}");
        }
        assert!(rest.left[5000..40000].iter().fold(0.0f32, |a, b| a.max(b.abs())) < 0.4);
    }

    #[test]
    fn only_replaces_its_own_songs() {
        let folder = tempfile::tempdir().unwrap();
        assert!(may_replace(folder.path()) && may_replace(&folder.path().join("new")));
        fs::write(folder.path().join("notes.mid"), "").unwrap();
        assert!(!may_replace(folder.path()));
        fs::write(folder.path().join(MARKER), "{}").unwrap();
        assert!(may_replace(folder.path()));
    }

    #[test]
    fn names_stay_on_one_line() {
        let tags = Tags { title: "A\nartist = B".into(), ..Default::default() };
        let ini = song_ini(&tags, &tone(0.1), 1.5, true);
        assert!(ini.starts_with("[song]\nname = A artist = B\nartist = Unknown artist\ncharter"));
        assert!(ini.contains("preview_start_time = 1500\npro_drums = True"));
    }
}
