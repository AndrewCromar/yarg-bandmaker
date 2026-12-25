//! Writing `notes.mid`, the file YARG plays.
//!
//! Note numbers are from <https://thenathannator.github.io/GuitarGame_ChartFormats>.

use crate::chart::{Range, Sung, Timing, Track, Vocals};
use crate::{Difficulty, Part};
use std::collections::{BTreeMap, BTreeSet};

const STAR_POWER: u8 = 116;
const SOLO: u8 = 103;
const PHRASE: u8 = 105;
const ROLL: u8 = 126;
const DOUBLE_ROLL: u8 = 127;
const FILL: [u8; 5] = [120, 121, 122, 123, 124];

const NORMAL: u8 = 100;
const ACCENT: u8 = 127;
const GHOST: u8 = 1;

const LYRIC: u8 = 0x05;
const TEXT: u8 = 0x01;

/// Everything the band plays.
#[derive(Default)]
pub struct Band {
    pub timing: Timing,
    pub sections: Vec<(u32, String)>,
    pub parts: Vec<(Part, Difficulty, Track)>,
    pub vocals: Option<Vocals>,
}

/// The lowest note of a difficulty, which is green or the kick.
fn base(difficulty: Difficulty) -> u8 {
    match difficulty {
        Difficulty::Expert => 96,
        Difficulty::Hard => 84,
        Difficulty::Medium => 72,
        Difficulty::Easy => 60,
    }
}

pub fn write(band: &Band) -> Vec<u8> {
    let mut tracks = vec![tempo_track(&band.timing), events_track(&band.sections)];
    for (part, name) in [(Part::Guitar, "PART GUITAR"), (Part::Bass, "PART BASS"), (Part::Drums, "PART DRUMS")] {
        let mut played: Vec<_> = band.parts.iter().filter(|p| p.0 == part).map(|p| (p.1, &p.2)).collect();
        if played.is_empty() {
            continue;
        }
        played.sort_by_key(|p| std::cmp::Reverse(base(p.0)));
        let mut out = Out::new(name);
        if part == Part::Drums {
            drums(&mut out, &played)
        } else {
            frets(&mut out, &played, band.timing.resolution)
        }
        tracks.push(out.finish());
    }
    if let Some(vocals) = &band.vocals {
        tracks.push(vocals_track(vocals));
    }
    let mut file = b"MThd\0\0\0\x06\0\x01".to_vec();
    file.extend((tracks.len() as u16).to_be_bytes());
    file.extend((band.timing.resolution as u16).to_be_bytes());
    for track in tracks {
        file.extend(b"MTrk");
        file.extend((track.len() as u32).to_be_bytes());
        file.extend(track);
    }
    file
}

/// A track being put together, in any order.
struct Out {
    name: &'static str,
    /// Key and start to length and velocity.
    notes: BTreeMap<(u8, u32), (u32, u8)>,
    /// Words and other events that aren't notes.
    others: Vec<(u32, Vec<u8>)>,
}

impl Out {
    fn new(name: &'static str) -> Out {
        Out { name, notes: BTreeMap::new(), others: Vec::new() }
    }

    fn note(&mut self, key: u8, (tick, length): Range, velocity: u8) {
        let note = self.notes.entry((key, tick)).or_insert((1, velocity));
        note.0 = note.0.max(length);
    }

    fn ranges(&mut self, key: u8, ranges: &[Range]) {
        ranges.iter().for_each(|r| self.note(key, *r, NORMAL));
    }

    fn text(&mut self, tick: u32, kind: u8, text: &str) {
        self.others.push((tick, meta(kind, text.as_bytes())));
    }

    /// Make what's played at this moment a tap note, on one difficulty.
    fn tap(&mut self, tick: u32, difficulty: Difficulty) {
        let number = 3 - Difficulty::ALL.iter().position(|d| *d == difficulty).unwrap() as u8;
        for (tick, on) in [(tick, 1), (tick + 1, 0)] {
            // Phase Shift's marks: who they're for, the difficulty, tap notes, and on or off.
            self.others.push((tick, vec![0xF0, 8, b'P', b'S', 0, 0, number, 4, on, 0xF7]));
        }
    }

    fn finish(self) -> Vec<u8> {
        // Tick, then: words, ends of notes, starts of notes.
        let mut events: Vec<(u32, u8, Vec<u8>)> = Vec::new();
        for (tick, bytes) in self.others {
            events.push((tick, 0, bytes));
        }
        let notes: Vec<_> = self.notes.into_iter().collect();
        for (i, &((key, tick), (length, velocity))) in notes.iter().enumerate() {
            // A key has to be let go before it can be pressed again.
            let next = notes.get(i + 1).filter(|n| n.0.0 == key).map(|n| n.0.1);
            let end = next.map_or(tick + length, |n| n.min(tick + length));
            events.push((tick, 2, vec![0x90, key, velocity]));
            events.push((end, 1, vec![0x80, key, 0]));
        }
        events.sort_by_key(|e| (e.0, e.1));
        encode(self.name, events.into_iter().map(|(tick, _, bytes)| (tick, bytes)))
    }
}

fn encode(name: &str, events: impl Iterator<Item = (u32, Vec<u8>)>) -> Vec<u8> {
    let mut bytes = vec![0];
    bytes.extend(meta(0x03, name.as_bytes()));
    let mut at = 0;
    for (tick, event) in events {
        bytes.extend(varied(tick - at));
        bytes.extend(event);
        at = tick;
    }
    bytes.extend([0, 0xFF, 0x2F, 0]);
    bytes
}

fn meta(kind: u8, data: &[u8]) -> Vec<u8> {
    [&[0xFF, kind][..], &varied(data.len() as u32), data].concat()
}

/// A number in MIDI's seven bits a byte.
fn varied(mut n: u32) -> Vec<u8> {
    let mut bytes = vec![(n & 0x7F) as u8];
    while n > 0x7F {
        n >>= 7;
        bytes.push((n & 0x7F) as u8 | 0x80);
    }
    bytes.reverse();
    bytes
}

fn tempo_track(timing: &Timing) -> Vec<u8> {
    let tempos = timing.tempos.iter().map(|&(tick, bpm)| {
        let micros = (60_000_000_000 / bpm as u64).min(0xFF_FFFF) as u32;
        (tick, meta(0x51, &micros.to_be_bytes()[1..]))
    });
    let measures = timing.signatures.iter().map(|&(tick, top, bottom)| {
        // 24 clocks a click, eight 32nds a beat: the usual values.
        (tick, meta(0x58, &[top as u8, bottom as u8, 24, 8]))
    });
    let mut events: Vec<_> = measures.chain(tempos).collect();
    events.sort_by_key(|e| e.0);
    encode("", events.into_iter())
}

fn events_track(sections: &[(u32, String)]) -> Vec<u8> {
    let mut out = Out::new("EVENTS");
    for (tick, name) in sections {
        out.text(*tick, TEXT, &format!("[section {name}]"));
    }
    out.finish()
}

/// Star power and the like are shared by all difficulties, so they come from the hardest that has any.
fn shared<'a>(played: &[(Difficulty, &'a Track)], get: impl Fn(&'a Track) -> &'a Vec<Range>) -> &'a [Range] {
    played.iter().map(|(_, track)| get(track)).find(|r| !r.is_empty()).map_or(&[], |r| r)
}

/// What a `.chart` says about one moment on the fretboard.
#[derive(Default)]
struct Strum {
    /// Frets from 0 (green) to 4, or 7 for the open note, and how long each is held.
    frets: BTreeMap<u32, u32>,
    forced: bool,
    tap: bool,
}

fn frets(out: &mut Out, played: &[(Difficulty, &Track)], resolution: u32) {
    let mut open = false;
    for (difficulty, track) in played {
        let base = base(*difficulty);
        let mut strums: BTreeMap<u32, Strum> = BTreeMap::new();
        for &(tick, what, length) in &track.notes {
            let strum = strums.entry(tick).or_default();
            match what {
                0..=4 | 7 => drop(strum.frets.insert(what, length)),
                5 => strum.forced = true,
                6 => strum.tap = true,
                _ => {}
            }
        }
        // A single note soon after a different one doesn't need strumming, unless
        // the chart forces it the other way. MIDI has slightly different rules,
        // so what each one ends up as is spelled out.
        let soon = resolution / 3 + resolution / 192;
        let mut before: Option<(u32, Vec<u32>)> = None;
        for (tick, strum) in strums.iter().filter(|s| !s.1.frets.is_empty()) {
            let now: Vec<u32> = strum.frets.keys().copied().collect();
            let natural = now.len() == 1 && before.as_ref().is_some_and(|(t, b)| tick - t <= soon && *b != now);
            for (fret, length) in &strum.frets {
                open |= *fret == 7;
                let key = if *fret == 7 { base - 1 } else { base + *fret as u8 };
                out.note(key, (*tick, *length), NORMAL);
            }
            if strum.tap {
                out.tap(*tick, *difficulty);
            }
            out.note(base + if natural != strum.forced { 5 } else { 6 }, (*tick, 1), NORMAL);
            before = Some((*tick, now));
        }
    }
    if open {
        out.text(0, TEXT, "[ENHANCED_OPENS]");
    }
    out.ranges(STAR_POWER, shared(played, |t| &t.star_power));
    out.ranges(SOLO, shared(played, |t| &t.solos));
}

fn drums(out: &mut Out, played: &[(Difficulty, &Track)]) {
    let mut toms: BTreeMap<(u32, u32), bool> = BTreeMap::new();
    let mut dynamics = false;
    for (difficulty, track) in played {
        let marks: BTreeSet<(u32, u32)> = track.notes.iter().map(|n| (n.0, n.1)).collect();
        for &(tick, what, _) in &track.notes {
            match what {
                0..=4 => {
                    // Accents are 34 to 37 and ghost notes 40 to 43, from red.
                    let marked = |from: u32| what > 0 && marks.contains(&(tick, from + what));
                    let velocity = if marked(33) {
                        ACCENT
                    } else if marked(39) {
                        GHOST
                    } else {
                        NORMAL
                    };
                    dynamics |= velocity != NORMAL;
                    out.note(base(*difficulty) + what as u8, (tick, 1), velocity);
                    // Tom or cymbal is for all difficulties, so the hardest decides.
                    if what >= 2 {
                        toms.entry((tick, what)).or_insert(!marks.contains(&(tick, 64 + what)));
                    }
                }
                32 if *difficulty == Difficulty::Expert => out.note(base(*difficulty) - 1, (tick, 1), NORMAL),
                _ => {}
            }
        }
    }
    for ((tick, what), _) in toms.into_iter().filter(|t| t.1) {
        out.note(108 + what as u8, (tick, 1), NORMAL);
    }
    if dynamics {
        out.text(0, TEXT, "[ENABLE_CHART_DYNAMICS]");
    }
    out.ranges(STAR_POWER, shared(played, |t| &t.star_power));
    out.ranges(SOLO, shared(played, |t| &t.solos));
    for key in FILL {
        out.ranges(key, shared(played, |t| &t.fills));
    }
    out.ranges(ROLL, shared(played, |t| &t.rolls));
    out.ranges(DOUBLE_ROLL, shared(played, |t| &t.double_rolls));
}

/// An octave the game can show.
fn singable(pitch: u8) -> u8 {
    match pitch {
        0..36 => singable(pitch + 12),
        36..=84 => pitch,
        _ => singable(pitch - 12),
    }
}

fn vocals_track(vocals: &Vocals) -> Vec<u8> {
    let mut out = Out::new("PART VOCALS");
    let mut last = 60;
    let starts: BTreeSet<u32> = vocals
        .phrases
        .iter()
        .filter_map(|p| vocals.notes.iter().map(|n| n.tick).filter(|t| (p.0..p.0 + p.1).contains(t)).min())
        .collect();
    for Sung { tick, length, pitch, lyric } in &vocals.notes {
        let mut lyric = lyric.clone();
        if lyric == "+" && starts.contains(tick) {
            // There's nothing to slide from.
            lyric.clear();
        }
        match pitch {
            Some(pitch) => last = singable(*pitch),
            None if !lyric.ends_with(['#', '^']) => lyric.push('#'),
            None => {}
        }
        out.note(last, (*tick, *length), NORMAL);
        if !lyric.is_empty() {
            out.text(*tick, LYRIC, &lyric);
        }
    }
    out.ranges(PHRASE, &vocals.phrases);
    out.ranges(STAR_POWER, &vocals.star_power);
    out.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use midly::{MetaMessage, MidiMessage, Smf, TrackEventKind};

    fn band() -> Band {
        let timing = Timing { resolution: 192, tempos: vec![(0, 120_000)], signatures: vec![(0, 4, 2)] };
        Band { timing, ..Default::default() }
    }

    /// Tick, key, velocity and length.
    type Played = (u32, u8, u8, u32);

    /// A track's notes and texts.
    fn read(bytes: &[u8], name: &str) -> (Vec<Played>, Vec<(u32, String)>) {
        let file = Smf::parse(bytes).unwrap();
        let track = file
            .tracks
            .iter()
            .find(|t| matches!(t[0].kind, TrackEventKind::Meta(MetaMessage::TrackName(n)) if n == name.as_bytes()))
            .unwrap();
        let (mut at, mut notes, mut texts) = (0, Vec::new(), Vec::new());
        for event in track {
            at += event.delta.as_int();
            match event.kind {
                TrackEventKind::Midi { message: MidiMessage::NoteOn { key, vel }, .. } => {
                    notes.push((at, key.as_int(), vel.as_int(), u32::MAX));
                }
                TrackEventKind::Midi { message: MidiMessage::NoteOff { key, .. }, .. } => {
                    let note = notes.iter_mut().find(|n| n.1 == key.as_int() && n.3 == u32::MAX).unwrap();
                    note.3 = at - note.0;
                }
                TrackEventKind::Meta(MetaMessage::Text(t) | MetaMessage::Lyric(t)) => {
                    texts.push((at, String::from_utf8(t.to_vec()).unwrap()));
                }
                _ => {}
            }
        }
        assert!(notes.iter().all(|n| n.3 != u32::MAX), "a note never ends");
        (notes, texts)
    }

    #[test]
    fn long_numbers() {
        assert_eq!(varied(0), [0]);
        assert_eq!(varied(127), [127]);
        assert_eq!(varied(128), [0x81, 0]);
        assert_eq!(varied(100_000), [0x86, 0x8D, 0x20]);
    }

    #[test]
    fn drums_tell_toms_from_cymbals_and_loud_from_quiet() {
        let notes = vec![(0, 0, 0), (0, 2, 0), (0, 66, 0), (96, 1, 0), (96, 40, 0), (192, 3, 0), (192, 36, 0)];
        let track = Track { notes, fills: vec![(192, 100)], ..Default::default() };
        let easy = Track { notes: vec![(192, 3, 0)], ..Default::default() };
        let mut band = band();
        band.parts = vec![(Part::Drums, Difficulty::Easy, easy), (Part::Drums, Difficulty::Expert, track)];
        let (notes, texts) = read(&write(&band), "PART DRUMS");
        assert!(notes.contains(&(0, 96, NORMAL, 1)) && notes.contains(&(0, 98, NORMAL, 1)));
        assert!(notes.contains(&(96, 97, GHOST, 1)));
        assert!(notes.contains(&(192, 99, ACCENT, 1)) && notes.contains(&(192, 63, NORMAL, 1)));
        // Only the blue one is a tom.
        assert_eq!(notes.iter().filter(|n| (110..=112).contains(&n.1)).collect::<Vec<_>>(), [&(192, 111, NORMAL, 1)]);
        assert_eq!(notes.iter().filter(|n| FILL.contains(&n.1)).count(), 5);
        assert_eq!(texts, [(0, "[ENABLE_CHART_DYNAMICS]".to_string())]);
    }

    #[test]
    fn guitar_says_what_needs_strumming() {
        // Green, red soon after, red again, then a forced yellow far away.
        let notes = vec![(0, 0, 0), (48, 1, 0), (96, 1, 0), (960, 2, 192), (960, 5, 0)];
        let mut band = band();
        band.parts = vec![(Part::Guitar, Difficulty::Expert, Track { notes, ..Default::default() })];
        let (notes, _) = read(&write(&band), "PART GUITAR");
        let marks: Vec<_> = notes.iter().filter(|n| n.1 > 100).map(|n| (n.0, n.1)).collect();
        assert_eq!(marks, [(0, 102), (48, 101), (96, 102), (960, 101)]);
        assert!(notes.contains(&(960, 98, NORMAL, 192)));
    }

    #[test]
    fn a_tap_note_is_for_one_difficulty() {
        let tapped = Track { notes: vec![(192, 0, 0), (192, 6, 0)], ..Default::default() };
        let plain = Track { notes: vec![(192, 0, 0)], ..Default::default() };
        let mut band = band();
        band.parts = vec![(Part::Guitar, Difficulty::Hard, tapped), (Part::Guitar, Difficulty::Easy, plain)];
        let bytes = write(&band);
        let marks: Vec<Vec<u8>> = Smf::parse(&bytes).unwrap().tracks[2]
            .iter()
            .filter_map(|e| if let TrackEventKind::SysEx(data) = e.kind { Some(data.to_vec()) } else { None })
            .collect();
        assert_eq!(marks, [b"PS\0\0\x02\x04\x01\xF7", b"PS\0\0\x02\x04\x00\xF7"]);
    }

    #[test]
    fn a_held_note_ends_before_the_next_on_the_same_fret() {
        let track = Track { notes: vec![(0, 0, 500), (192, 0, 10)], ..Default::default() };
        let mut band = band();
        band.parts = vec![(Part::Bass, Difficulty::Hard, track)];
        let (notes, _) = read(&write(&band), "PART BASS");
        let green: Vec<_> = notes.iter().filter(|n| n.1 == 84).map(|n| (n.0, n.3)).collect();
        assert_eq!(green, [(0, 192), (192, 10)]);
    }

    #[test]
    fn singing_has_words_and_phrases() {
        let sung = |tick, pitch, lyric: &str| Sung { tick, length: 40, pitch, lyric: lyric.into() };
        let notes = vec![sung(0, Some(60), "+"), sung(48, Some(90), "Hey"), sung(96, None, "you")];
        let mut band = band();
        band.vocals = Some(Vocals { notes, phrases: vec![(0, 136)], star_power: vec![] });
        let (notes, texts) = read(&write(&band), "PART VOCALS");
        assert!(notes.contains(&(0, PHRASE, NORMAL, 136)) && notes.contains(&(48, 78, NORMAL, 40)));
        assert!(notes.contains(&(96, 78, NORMAL, 40)));
        assert_eq!(texts, [(48, "Hey".to_string()), (96, "you#".to_string())]);
    }
}
