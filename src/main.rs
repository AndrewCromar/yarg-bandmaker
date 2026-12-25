use anyhow::{Context, Result, bail};
use bandmaker::{Engine, Part, Progress, Source, make_song};
use clap::{Parser, Subcommand};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use stepmaker::Downloader;

/// Turn songs into full band charts for YARG. Built with Autochart
/// (https://github.com/dvar0/autochart), for non-commercial use only.
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(subcommand)]
    command: Do,
}

#[derive(Subcommand)]
enum Do {
    /// Download the engine and its models (about 1.8 GB for the whole band).
    Setup {
        #[arg(long, value_delimiter = ',', value_parser = part, default_value = "drums,guitar,bass,vocals")]
        parts: Vec<Part>,
    },
    /// Make songs from sound files, links, or songs made by Stepmaker.
    Make {
        #[arg(required = true)]
        songs: Vec<String>,
        /// Your YARG songs folder, or a folder inside it.
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long, value_delimiter = ',', value_parser = part, default_value = "drums,guitar,bass,vocals")]
        parts: Vec<Part>,
    },
}

fn part(name: &str) -> Result<Part, String> {
    Part::ALL.into_iter().find(|p| p.name() == name).ok_or_else(|| "use drums, guitar, bass or vocals".into())
}

fn main() -> Result<()> {
    match Args::parse().command {
        Do::Setup { parts } => {
            Engine::install(&Engine::home()?, &parts, &mut show)?;
            line("Ready to make songs.");
            println!();
            Ok(())
        }
        Do::Make { songs, output, parts } => make(&songs, &output, &parts),
    }
}

fn make(songs: &[String], output: &Path, parts: &[Part]) -> Result<()> {
    let engine = Engine::find(&Engine::home()?, parts).context("run `bandmaker setup` first")?;
    let downloads = tempfile::tempdir()?;
    let mut failed = 0;
    for song in songs {
        let result = open(song, downloads.path()).map(|sources| {
            for source in sources {
                let start = Instant::now();
                println!("{}", stepmaker::folder_name(&source.tags));
                match make_song(&engine, &source, output, parts, &mut show) {
                    Ok(made) => {
                        for part in parts {
                            let notes: Vec<String> = made
                                .notes
                                .iter()
                                .filter(|n| n.0 == *part)
                                .map(|n| {
                                    if *part == Part::Vocals {
                                        n.2.to_string()
                                    } else {
                                        format!("{} {}", n.1.name(), n.2)
                                    }
                                })
                                .collect();
                            if !notes.is_empty() {
                                line(&format!("  {}: {} notes", part.name(), notes.join(", ")));
                                println!();
                            }
                        }
                        for (part, why) in &made.failed {
                            line(&format!("  no {}: {why:#}", part.name()));
                            println!();
                        }
                        println!("  {} ({:.0} s)", made.folder.display(), start.elapsed().as_secs_f64());
                    }
                    Err(why) => {
                        line(&format!("  failed: {why:#}"));
                        println!();
                        failed += 1;
                    }
                }
            }
        });
        if let Err(why) = result {
            println!("{song}: {why:#}");
            failed += 1;
        }
    }
    if failed > 0 {
        bail!("{failed} didn't work");
    }
    Ok(())
}

fn open(song: &str, downloads: &Path) -> Result<Vec<Source>> {
    if !stepmaker::is_link(song) {
        return Ok(vec![Source::open(Path::new(song))?]);
    }
    let downloader = Downloader::new();
    let downloader = if downloader.is_installed() { downloader } else { Downloader::install()? };
    let mut sources = Vec::new();
    for track in downloader.list(song)? {
        line(&format!("downloading {}", track.title));
        match downloader.fetch(&track.url, downloads) {
            Ok((audio, tags)) => sources.push(Source { audio, tags }),
            Err(why) => println!("\r{}: {why:#}", track.title),
        }
    }
    line("");
    Ok(sources)
}

fn show(progress: Progress) {
    if !std::io::stdout().is_terminal() {
        return;
    }
    line(&match progress {
        Progress::Downloading { done, total, .. } => {
            format!("downloading models: {} of {} MB", done / 1_000_000, total / 1_000_000)
        }
        Progress::Installing => "installing the engine".into(),
        Progress::Listening => "  listening".into(),
        Progress::Charting(part, difficulty) => format!("  charting {} {}", difficulty.name(), part.name()),
        Progress::Writing => "  writing".into(),
    });
}

/// Replace the line that's showing progress.
fn line(text: &str) {
    if std::io::stdout().is_terminal() {
        print!("\r\x1b[K");
    }
    print!("{text}");
    let _ = std::io::stdout().flush();
}
