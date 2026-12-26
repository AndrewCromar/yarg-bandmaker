//! Making a finished song folder.

use crate::engine::{Engine, Progress};
use crate::existing::{field, mark, marker, settings};
use crate::midi::{self, Band};
use crate::programs::Stop;
use crate::sound::write_wav;
use crate::{Difficulty, Part, game};
use anyhow::{Context, Result, ensure};
use std::fs;
use std::path::{Path, PathBuf};
use stepmaker::{Audio, Tags};

const RATE: u32 = 44_100;

/// A song to chart.
#[derive(Clone, Debug)]
pub struct Source {
    /// Sound files that are the song when played together.
    pub audio: Vec<PathBuf>,
    pub tags: Tags,
}

/// How to make it.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub parts: Vec<Part>,
    /// Move every note later (or earlier, if negative) by this many ms.
    pub nudge_ms: f64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { parts: Part::ALL.into(), nudge_ms: 0.0 }
    }
}

impl Source {
    /// A sound file, or the folder of a finished song by Chartmaker or Stepmaker.
    pub fn open(path: &Path) -> Result<(Source, Settings)> {
        if !path.is_dir() {
            return Ok((Source { audio: vec![path.to_path_buf()], tags: Tags::read(path) }, Settings::default()));
        }
        if let Some(marker) = marker(path) {
            let ini = fs::read(path.join("song.ini")).with_context(|| format!("reading {}", path.display()))?;
            let ini = String::from_utf8_lossy(&ini);
            let get = |key| field(&ini, key).unwrap_or_default();
            let mut tags = Tags { title: get("name"), artist: get("artist"), genre: get("genre"), ..Tags::default() };
            if tags.artist == UNKNOWN {
                tags.artist.clear();
            }
            tags.link = marker["link"].as_str().map(String::from);
            tags.cover = picture(path, "album");
            let files =
                ["song"].into_iter().chain(Part::ALL.map(Part::name)).map(|n| path.join(n).with_extension("ogg"));
            let audio: Vec<PathBuf> = files.filter(|f| f.is_file()).collect();
            ensure!(!audio.is_empty(), "its music is missing");
            return Ok((Source { audio, tags }, settings(&marker)));
        }
        let (audio, mut tags, _) = stepmaker::reopen(path)?;
        tags.cover = tags.cover.or_else(|| picture(path, "cover"));
        Ok((Source { audio: vec![audio], tags }, Settings::default()))
    }

    fn listen(&self) -> Result<Audio> {
        let mut all: Option<Audio> = None;
        for file in &self.audio {
            let audio = Audio::open(file)?.resampled(RATE);
            all = Some(match all {
                None => audio,
                Some(mut all) => {
                    for (sum, more) in [(&mut all.left, &audio.left), (&mut all.right, &audio.right)] {
                        sum.resize(sum.len().max(more.len()), 0.0);
                        sum.iter_mut().zip(more).for_each(|(s, m)| *s += m);
                    }
                    all
                }
            });
        }
        all.context("there's no sound")
    }
}

const UNKNOWN: &str = "Unknown artist";

fn picture(folder: &Path, name: &str) -> Option<(Vec<u8>, &'static str)> {
    ["jpg", "png"].iter().find_map(|kind| Some((fs::read(folder.join(name).with_extension(kind)).ok()?, *kind)))
}

pub struct Made {
    pub folder: PathBuf,
    /// Length in seconds.
    pub seconds: f64,
    /// How many notes each part has.
    pub notes: Vec<(Part, Difficulty, usize)>,
    /// Parts that couldn't be made, and why.
    pub failed: Vec<(Part, anyhow::Error)>,
}

/// Make a song in exactly this folder, replacing whatever is there. A part the
/// engine can't chart is left out, as long as there's another.
pub fn make_song(
    engine: &Engine,
    source: &Source,
    folder: &Path,
    settings: &Settings,
    stop: &Stop,
    tell: &mut dyn FnMut(Progress),
) -> Result<Made> {
    let songs = folder.parent().context("the song needs a folder to go in")?;
    let parts = &settings.parts;
    tell(Progress::Listening);
    let audio = source.listen()?;
    ensure!(audio.seconds() >= 15.0, "the song is shorter than 15 seconds");

    let work = engine.work_folder()?;
    // The engine hears exactly what the players will, so the notes fit it.
    let input = work.path().join("song.wav");
    write_wav(&audio, &input)?;
    let session = engine.open(&input, work.path(), stop)?;
    let seed = stepmaker::seed_for(&source.tags.title) >> 1;
    let mut band = Band::default();
    let (seconds, notes, failed) = (audio.seconds(), Vec::new(), Vec::new());
    let mut made = Made { folder: folder.to_path_buf(), seconds, notes, failed };
    for &part in parts {
        if let Err(why) = chart_part(&session, part, seed, &mut band, &mut made, tell) {
            stop.check()?;
            band.parts.retain(|p| p.0 != part);
            made.notes.retain(|n| n.0 != part);
            made.failed.push((part, why));
        }
    }
    let charted: Vec<Part> = parts.iter().copied().filter(|p| made.notes.iter().any(|n| n.0 == *p)).collect();
    if charted.is_empty() {
        return Err(made.failed.pop().map_or_else(|| anyhow::anyhow!("no parts were asked for"), |f| f.1));
    }

    stop.check()?;
    tell(Progress::Writing);
    fs::create_dir_all(songs).with_context(|| format!("creating {}", songs.display()))?;
    // Finished next to where it goes, so there's never half a song.
    let new = tempfile::Builder::new().prefix(".chartmaker-").tempdir_in(songs)?;
    let notes = midi::write(&band);
    fs::write(new.path().join("notes.mid"), &notes)?;
    write_audio(&audio, &charted, |p| session.stem(p), new.path())?;
    if let Some((cover, kind)) = &source.tags.cover {
        fs::write(new.path().join(format!("album.{kind}")), cover)?;
    }
    let chorus = band.sections.iter().find(|s| s.1.to_lowercase().starts_with("chorus"));
    let preview = chorus.map_or(audio.seconds() / 4.0, |s| band.timing.seconds(s.0));
    let ini = song_ini(&source.tags, audio.seconds(), preview, settings.nudge_ms, charted.contains(&Part::Drums));
    fs::write(new.path().join("song.ini"), ini)?;
    mark(new.path(), &notes, settings, source.tags.link.as_deref())?;
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    fs::rename(new.path(), folder)?;
    open_to_others(folder);
    game::look_again(folder);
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

fn song_ini(tags: &Tags, seconds: f64, preview: f64, nudge_ms: f64, drums: bool) -> String {
    let line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let artist = if tags.artist.is_empty() { UNKNOWN } else { &tags.artist };
    let mut ini = String::from("[song]\n");
    let mut add = |key: &str, value: &str| {
        if !value.is_empty() {
            ini += &format!("{key} = {value}\n");
        }
    };
    add("name", &line(&tags.title));
    add("artist", &line(artist));
    add("genre", &line(&tags.genre));
    add("charter", "Chartmaker");
    add("loading_phrase", "Charted by a computer with Chartmaker. Built with Autochart.");
    add("song_length", &format!("{:.0}", seconds * 1000.0));
    add("preview_start_time", &format!("{:.0}", preview * 1000.0));
    // Later for a positive number.
    add("delay", &if nudge_ms == 0.0 { String::new() } else { format!("{nudge_ms:.0}") });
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
    fn a_finished_song_can_be_opened_again() {
        let folder = tempfile::tempdir().unwrap();
        let stem = folder.path().join("stem.wav");
        write_wav(&tone(0.2), &stem).unwrap();
        write_audio(&tone(0.5), &[Part::Bass], |_| stem.clone(), folder.path()).unwrap();
        let tags = Tags { title: "A = B".into(), link: Some("https://example.com".into()), ..Default::default() };
        fs::write(folder.path().join("song.ini"), song_ini(&tags, 1.0, 0.0, 5.0, false)).unwrap();
        let made = Settings { parts: vec![Part::Bass], nudge_ms: 5.0 };
        mark(folder.path(), b"", &made, tags.link.as_deref()).unwrap();
        let (source, settings) = Source::open(folder.path()).unwrap();
        assert_eq!((source.audio.len(), &source.tags, settings), (2, &tags, made));
        let (whole, before) = (source.listen().unwrap(), tone(0.5));
        for i in (5000..40000).step_by(777) {
            assert!((whole.right[i] - before.right[i]).abs() < 0.05);
        }
    }

    #[test]
    fn names_stay_on_one_line() {
        let tags = Tags { title: "A\nartist = B".into(), ..Default::default() };
        let ini = song_ini(&tags, 1.0, 1.5, -20.0, true);
        assert!(ini.starts_with("[song]\nname = A artist = B\nartist = Unknown artist\ncharter"));
        assert!(ini.contains("preview_start_time = 1500\ndelay = -20\npro_drums = True"));
    }
}
