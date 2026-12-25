//! Reading the `.chart` text the engine writes.

use anyhow::{Context, Result, ensure};
use serde_json::Value;

/// A stretch of ticks: where it starts and how long it is.
pub type Range = (u32, u32);

/// When things happen in the song. Every part is charted on the same one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timing {
    /// Ticks in a beat.
    pub resolution: u32,
    /// Tick and thousandths of a beat per minute.
    pub tempos: Vec<(u32, u32)>,
    /// Tick, beats in a measure, and the beat's note value as a power of two.
    pub signatures: Vec<(u32, u32, u32)>,
}

impl Timing {
    pub fn seconds(&self, tick: u32) -> f64 {
        let (mut seconds, mut at, mut bpm) = (0.0, 0, 120_000);
        let span = |ticks: u32, bpm: u32| ticks as f64 / self.resolution as f64 * 60_000.0 / bpm as f64;
        for &(start, next) in self.tempos.iter().take_while(|t| t.0 <= tick) {
            seconds += span(start - at, bpm);
            (at, bpm) = (start, next);
        }
        seconds + span(tick - at, bpm)
    }
}

/// One difficulty of an instrument.
#[derive(Clone, Debug, Default)]
pub struct Track {
    /// Tick, what is played (or a mark on it), and how long it's held.
    pub notes: Vec<(u32, u32, u32)>,
    pub star_power: Vec<Range>,
    pub fills: Vec<Range>,
    pub rolls: Vec<Range>,
    pub double_rolls: Vec<Range>,
    pub solos: Vec<Range>,
}

#[derive(Clone, Debug, Default)]
pub struct Chart {
    pub timing: Timing,
    /// Where parts of the song like a chorus start.
    pub sections: Vec<(u32, String)>,
    pub track: Track,
}

/// Something sung: `pitch` is a MIDI key, or none when it's spoken.
#[derive(Clone, Debug, PartialEq)]
pub struct Sung {
    pub tick: u32,
    pub length: u32,
    pub pitch: Option<u8>,
    pub lyric: String,
}

#[derive(Clone, Debug, Default)]
pub struct Vocals {
    pub notes: Vec<Sung>,
    pub phrases: Vec<Range>,
    pub star_power: Vec<Range>,
}

impl Chart {
    /// Read a chart holding a single instrument and difficulty.
    pub fn parse(text: &str) -> Result<Chart> {
        let mut chart = Chart::default();
        let mut section = "";
        let mut solo = None;
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name;
                continue;
            }
            let Some((key, value)) = line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) else { continue };
            if section == "Song" {
                match key {
                    "Resolution" => chart.timing.resolution = value.parse().context("bad resolution")?,
                    "Offset" => ensure!(value.parse() == Ok(0.0), "charts with an offset aren't supported"),
                    _ => {}
                }
                continue;
            }
            let Ok(tick) = key.parse::<u32>() else { continue };
            let (kind, rest) = value.split_once(' ').unwrap_or((value, ""));
            let number = |i| rest.split_whitespace().nth(i).and_then(|n: &str| n.parse::<u32>().ok());
            match (section, kind) {
                ("SyncTrack", "B") => {
                    let bpm = number(0).filter(|b| *b > 0).context("bad tempo")?;
                    chart.timing.tempos.push((tick, bpm));
                }
                ("SyncTrack", "TS") => {
                    chart.timing.signatures.push((tick, number(0).context("bad measure")?, number(1).unwrap_or(2)));
                }
                ("Events", "E") => {
                    if let Some(name) = rest.trim_matches('"').strip_prefix("section ") {
                        chart.sections.push((tick, name.to_string()));
                    }
                }
                ("Events" | "SyncTrack", _) => {}
                (_, "N") => {
                    let what = number(0).context("bad note")?;
                    chart.track.notes.push((tick, what, number(1).unwrap_or(0)));
                }
                (_, "S") => {
                    let range = (tick, number(1).unwrap_or(0));
                    match number(0) {
                        Some(2) => chart.track.star_power.push(range),
                        Some(64) => chart.track.fills.push(range),
                        Some(65) => chart.track.rolls.push(range),
                        Some(66) => chart.track.double_rolls.push(range),
                        _ => {}
                    }
                }
                (_, "E") => match (rest.trim_matches('"'), solo) {
                    ("solo", _) => solo = Some(tick),
                    // The last note of a solo is on its end.
                    ("soloend", Some(start)) => {
                        chart.track.solos.push((start, tick - start + 1));
                        solo = None;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        ensure!(chart.timing.resolution > 0 && !chart.timing.tempos.is_empty(), "the chart has no tempo");
        Ok(chart)
    }
}

impl Vocals {
    /// Read the singing out of the engine's report.
    pub fn parse(report: &Value) -> Result<Vocals> {
        let lead = &report["vocals"]["lines"][0];
        let number = |v: &Value| v.as_f64().map(|n| n.round() as i64);
        let tick = |v: &Value| number(v).and_then(|n| u32::try_from(n).ok());
        let ranges = |v: &Value| -> Vec<Range> {
            v.as_array().into_iter().flatten().filter_map(|r| Some((tick(&r[0])?, tick(&r[1])?))).collect()
        };
        let notes = lead["notes"].as_array().context("the engine wrote no singing")?;
        let notes = notes
            .iter()
            .filter_map(|n| {
                Some(Sung {
                    tick: tick(&n[0])?,
                    length: tick(&n[1])?,
                    pitch: number(&n[2]).and_then(|p| u8::try_from(p).ok()),
                    lyric: n[3].as_str().unwrap_or("").trim().to_string(),
                })
            })
            .collect();
        Ok(Vocals { notes, phrases: ranges(&lead["phrases"]), star_power: ranges(&lead["star"]) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"[Song]
{
  Offset = 0
  Resolution = 192
}
[SyncTrack]
{
  0 = TS 4
  0 = B 120000
  384 = B 60000
}
[Events]
{
  192 = E "section Verse 1"
}
[ExpertSingle]
{
  192 = N 0 0
  192 = N 5 0
  384 = N 1 96
  384 = S 2 100
  192 = E solo
  384 = E soloend
}
"#;

    #[test]
    fn reads_notes_marks_and_time() {
        let chart = Chart::parse(TEXT).unwrap();
        assert_eq!(chart.track.notes, [(192, 0, 0), (192, 5, 0), (384, 1, 96)]);
        assert_eq!(chart.track.star_power, [(384, 100)]);
        assert_eq!(chart.track.solos, [(192, 193)]);
        assert_eq!(chart.sections, [(192, "Verse 1".to_string())]);
        assert_eq!(chart.timing.seconds(384), 1.0);
        assert_eq!(chart.timing.seconds(576), 2.0);
    }

    #[test]
    fn spoken_words_have_no_pitch() {
        let report = serde_json::json!({"vocals": {"lines": [{
            "notes": [[0, 48, 60, "Hel-"], [48, 48, -1, "lo#"], [96, 10, null, ""]],
            "phrases": [[0, 106]], "star": []
        }]}});
        let vocals = Vocals::parse(&report).unwrap();
        assert_eq!(vocals.notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), [Some(60), None, None]);
        assert_eq!(vocals.phrases, [(0, 106)]);
    }

    #[test]
    fn refuses_a_chart_without_tempo() {
        assert!(Chart::parse("[Song]\n{\n  Resolution = 192\n}").is_err());
    }
}
