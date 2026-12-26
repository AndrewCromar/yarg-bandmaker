//! Sound for the engine. It asks a program called ffmpeg for samples, which
//! most people don't have, so Chartmaker answers in its place. That also makes
//! sure the notes are timed to exactly the sound that ends up in the song.

use anyhow::{Context, Result, bail};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use stepmaker::Audio;

const ASKED: &str = "CHARTMAKER_READS_SOUND";

/// Let the engine started by this command use us for reading sound.
pub(crate) fn answer(command: &mut std::process::Command) -> Result<()> {
    let program = std::env::current_exe().context("can't tell where Chartmaker is")?;
    command.env("AUTOCHART_FFMPEG_PATH", program).env(ASKED, "1");
    Ok(())
}

/// When the engine started this program to read sound, do that and quit.
/// Otherwise nothing happens. Call it before anything else.
pub fn stand_in() {
    if std::env::var_os(ASKED).is_none() {
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = read(&args).and_then(|samples| {
        let mut out = std::io::stdout().lock();
        out.write_all(&samples)?;
        Ok(out.flush()?)
    });
    if let Err(why) = &result {
        eprintln!("{why:#}");
    }
    std::process::exit(result.is_err() as i32);
}

/// Understands just what the engine asks: `-i FILE … -ar RATE -ac CHANNELS -f f32le -`.
fn read(args: &[String]) -> Result<Vec<u8>> {
    let after = |name: &str| args.iter().skip_while(|a| *a != name).nth(1).with_context(|| format!("no {name}"));
    let (input, rate, channels) = (after("-i")?, after("-ar")?.parse()?, after("-ac")?);
    if after("-f")? != "f32le" {
        bail!("only raw samples can be read");
    }
    let audio = if input == "pipe:0" {
        let mut file = tempfile::Builder::new().suffix(".wav").tempfile()?;
        std::io::copy(&mut std::io::stdin().lock().take(4 << 30), &mut file)?;
        Audio::open(file.path())?
    } else {
        Audio::open(Path::new(input))?
    };
    let audio = audio.resampled(rate);
    Ok(match channels.as_str() {
        "1" => audio.mono().iter().flat_map(|s| s.to_le_bytes()).collect(),
        "2" => audio.left.iter().zip(&audio.right).flat_map(|(l, r)| [*l, *r]).flat_map(f32::to_le_bytes).collect(),
        other => bail!("can't make {other} channels"),
    })
}

/// Write sound without losing any of it.
pub(crate) fn write_wav(audio: &Audio, path: &Path) -> Result<()> {
    let mut out = BufWriter::new(File::create(path)?);
    let size = audio.left.len() as u32 * 8;
    out.write_all(b"RIFF")?;
    out.write_all(&(size + 36).to_le_bytes())?;
    out.write_all(b"WAVEfmt \x10\0\0\0\x03\0\x02\0")?;
    out.write_all(&audio.rate.to_le_bytes())?;
    out.write_all(&(audio.rate * 8).to_le_bytes())?;
    out.write_all(b"\x08\0\x20\0data")?;
    out.write_all(&size.to_le_bytes())?;
    for (l, r) in audio.left.iter().zip(&audio.right) {
        out.write_all(&l.to_le_bytes())?;
        out.write_all(&r.to_le_bytes())?;
    }
    Ok(out.flush()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_the_engine() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("in.wav");
        let left: Vec<f32> = (0..44_100).map(|i| (i as f32 * 0.02).sin() * 0.5).collect();
        let right = left.iter().map(|s| s * -0.5).collect();
        write_wav(&Audio { rate: 44_100, left: left.clone(), right }, &file).unwrap();
        let ask = |rate: &str, channels: &str| {
            let args = ["-hide_banner", "-loglevel", "error", "-i", file.to_str().unwrap(), "-vn"];
            let more = ["-ar", rate, "-ac", channels, "-f", "f32le", "-"];
            let bytes = read(&args.iter().chain(&more).map(|a| a.to_string()).collect::<Vec<_>>()).unwrap();
            bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect::<Vec<f32>>()
        };
        let same = ask("44100", "2");
        assert_eq!(same.len(), 88_200);
        assert_eq!((same[2000], same[2001]), (left[1000], left[1000] * -0.5));
        let half = ask("22050", "1");
        assert_eq!(half.len(), 22_050);
        assert!((half[5000] - left[10_000] * 0.25).abs() < 0.001);
        assert_eq!(ask("1000", "1").len(), 1000);
        assert!(read(&["-i".into(), "x".into()]).is_err());
    }
}
