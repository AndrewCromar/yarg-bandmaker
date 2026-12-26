use anyhow::{Context, Result, bail};
use chartmaker::{Engine, Part, Progress, Settings, Source, Stop, existing_song, make_song, songs_in};
use clap::{Parser, Subcommand};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use stepmaker::Downloader;

/// Turn songs into full band charts for YARG. Built with Autochart
/// (https://github.com/dvar0/autochart), for non-commercial use only.
#[derive(Parser)]
#[command(name = "chartmaker", version)]
struct Args {
    #[command(subcommand)]
    command: Do,
}

#[derive(Subcommand)]
enum Do {
    /// Download the engine and its models (about 2.5 GB for the whole band).
    Setup {
        #[arg(long, value_delimiter = ',', value_parser = part, default_value = "drums,guitar,bass,vocals")]
        parts: Vec<Part>,
    },
    /// Make songs from sound files, links, or songs made by Stepmaker.
    Make {
        #[arg(required = true)]
        songs: Vec<String>,
        /// A folder inside your YARG songs folder.
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long, value_delimiter = ',', value_parser = part, default_value = "drums,guitar,bass,vocals")]
        parts: Vec<Part>,
        /// Make songs again that Chartmaker made before.
        #[arg(long)]
        replace: bool,
    },
    /// List the songs in a folder, and who made them.
    List { folder: PathBuf },
}

fn part(name: &str) -> Result<Part, String> {
    Part::ALL.into_iter().find(|p| p.name() == name).ok_or_else(|| "use drums, guitar, bass or vocals".into())
}

fn main() -> Result<()> {
    chartmaker::stand_in();
    chartmaker::carry_over();
    match Args::parse().command {
        Do::Setup { parts } => {
            Engine::install(&Engine::home()?, &parts, &Stop::default(), &mut show)?;
            say("Ready to make songs.");
            Ok(())
        }
        Do::Make { songs, output, parts, replace } => {
            make(&songs, &std::path::absolute(output)?, &Settings { parts, nudge_ms: 0.0 }, replace)
        }
        Do::List { folder } => {
            for (song, kind) in songs_in(&folder) {
                println!("{} ({kind:?})", song.file_name().unwrap_or_default().to_string_lossy());
            }
            Ok(())
        }
    }
}

fn make(songs: &[String], output: &Path, settings: &Settings, replace: bool) -> Result<()> {
    let engine = Engine::find(&Engine::home()?, &settings.parts).context("run `chartmaker setup` first")?;
    let downloads = tempfile::tempdir()?;
    let mut failed = 0;
    for song in songs {
        match open(song, downloads.path()) {
            Ok(sources) => {
                for source in sources {
                    say(&stepmaker::folder_name(&source.tags));
                    if let Err(why) = make_one(&engine, &source, output, settings, replace) {
                        say(&format!("  failed: {why:#}"));
                        failed += 1;
                    }
                }
            }
            Err(why) => {
                say(&format!("{song}: {why:#}"));
                failed += 1;
            }
        }
    }
    if failed > 0 {
        bail!("{failed} didn't work");
    }
    Ok(())
}

fn make_one(engine: &Engine, source: &Source, output: &Path, settings: &Settings, replace: bool) -> Result<()> {
    let folder = output.join(stepmaker::folder_name(&source.tags));
    match existing_song(&folder) {
        Some(kind) if !kind.is_replaceable() => bail!("it's there already, and its notes aren't Chartmaker's"),
        Some(_) if !replace => {
            say("  already there, skipped (use --replace to make it again)");
            return Ok(());
        }
        _ => {}
    }
    let start = Instant::now();
    let made = make_song(engine, source, &folder, settings, &Stop::default(), &mut show)?;
    for part in &settings.parts {
        let notes = made.notes.iter().filter(|n| n.0 == *part);
        let notes: Vec<String> = if *part == Part::Vocals {
            notes.map(|n| n.2.to_string()).collect()
        } else {
            notes.map(|n| format!("{} {}", n.1.name(), n.2)).collect()
        };
        if !notes.is_empty() {
            say(&format!("  {}: {} notes", part.name(), notes.join(", ")));
        }
    }
    for (part, why) in &made.failed {
        say(&format!("  no {}: {why:#}", part.name()));
    }
    say(&format!("  {} ({:.0} s)", made.folder.display(), start.elapsed().as_secs_f64()));
    Ok(())
}

fn open(song: &str, downloads: &Path) -> Result<Vec<Source>> {
    if !stepmaker::is_link(song) {
        return Ok(vec![Source::open(Path::new(song))?.0]);
    }
    let downloader = Downloader::new();
    let downloader = if downloader.is_installed() { downloader } else { Downloader::install()? };
    let mut sources = Vec::new();
    for track in downloader.list(song)? {
        line(&format!("downloading {}", track.title));
        match downloader.fetch(&track.url, downloads) {
            Ok((audio, tags)) => sources.push(Source { audio: vec![audio], tags }),
            Err(why) => say(&format!("{}: {why:#}", track.title)),
        }
    }
    Ok(sources)
}

fn show(progress: Progress) {
    line(&match progress {
        Progress::Downloading { done, total } => {
            format!("downloading: {} of {} MB", done / 1_000_000, total / 1_000_000)
        }
        Progress::Installing => "installing the engine".into(),
        Progress::Listening => "  listening".into(),
        Progress::Charting(part, difficulty) => format!("  charting {} {}", difficulty.name(), part.name()),
        Progress::Writing => "  writing".into(),
    });
}

/// Show progress on a line that's replaced by whatever comes next.
fn line(text: &str) {
    if std::io::stdout().is_terminal() {
        print!("\r\x1b[K{text}");
        let _ = std::io::stdout().flush();
    }
}

/// Print something that stays.
fn say(text: &str) {
    line("");
    println!("{text}");
}
