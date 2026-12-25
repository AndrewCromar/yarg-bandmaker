//! Getting and running Autochart's engine, which listens to the song and
//! writes the charts. It's a Node.js program and always runs on its own.

use crate::chart::{Chart, Vocals};
use crate::{Difficulty, Part};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Autochart 0.3.2. Its model list, with fingerprints, comes with it.
const COMMIT: &str = "ced7d2aa2e259afe7066792d9693fb4859a5e28e";
const RUNTIME: &str = "onnxruntime-node@1.27.0";
/// Oldest Node.js that can load the engine.
const NODE: u32 = 22;

/// Models every part needs, then each part's own.
const SHARED: [&str; 3] = ["melsplit-1", "mel-80-1", "md-beat-1"];

fn models(part: Part) -> &'static [&'static str] {
    match part {
        Part::Guitar => &["f3-guitar-1"],
        Part::Bass => &["f3-bass-1"],
        Part::Drums => &["f3-drums-1"],
        Part::Vocals => &["vocals-0.6b-1", "vocal-aligner-1"],
    }
}

fn generator(part: Part) -> String {
    let name = if part == Part::Vocals { "vocals-small" } else { part.name() };
    format!("autochart.fretformer.v3-{name}-onnx")
}

/// What's going on, for telling the user.
#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    /// Getting something, with bytes so far and in all.
    Downloading {
        name: String,
        done: u64,
        total: u64,
    },
    Installing,
    /// Splitting the song into instruments.
    Listening,
    Charting(Part, Difficulty),
    Writing,
}

/// An installed engine.
#[derive(Clone, Debug)]
pub struct Engine {
    home: PathBuf,
}

impl Engine {
    /// The usual place for the engine and its models.
    pub fn home() -> Result<PathBuf> {
        Ok(dirs::data_local_dir().context("there's no folder for app data")?.join("yarg-bandmaker"))
    }

    /// The engine at `home`, if it has all it needs for these parts.
    pub fn find(home: &Path, parts: &[Part]) -> Option<Engine> {
        let engine = Engine { home: home.to_path_buf() };
        let runtime = home.join("engine/node_modules/onnxruntime-node/package.json").is_file();
        let ready = runtime && engine.needed(parts).ok()?.iter().all(|file| file.is_here());
        ready.then_some(engine)
    }

    /// Download whatever these parts still need.
    pub fn install(home: &Path, parts: &[Part], tell: &mut dyn FnMut(Progress)) -> Result<Engine> {
        check_node()?;
        fs::create_dir_all(home).with_context(|| format!("creating {}", home.display()))?;
        let engine = Engine { home: home.to_path_buf() };
        if !home.join("engine/node_modules/onnxruntime-node/package.json").is_file() {
            tell(Progress::Installing);
            install_program(home)?;
        }
        let missing: Vec<ModelFile> = engine.needed(parts)?.into_iter().filter(|f| !f.is_here()).collect();
        let total = missing.iter().map(|f| f.size).sum();
        let mut done = 0;
        for file in missing {
            file.download(&mut |here| {
                tell(Progress::Downloading { name: file.name.clone(), done: done + here, total })
            })?;
            done += file.size;
        }
        Engine::find(home, parts).context("the engine isn't complete after installing it")
    }

    /// Where the engine is, with room for big temporary files.
    pub(crate) fn folder(&self) -> &Path {
        &self.home
    }

    fn read(&self, file: &str) -> Result<Value> {
        let path = self.home.join("engine/engine").join(file);
        let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        Ok(serde_json::from_str(&text)?)
    }

    fn needed(&self, parts: &[Part]) -> Result<Vec<ModelFile>> {
        let catalog = self.read("catalog.json")?;
        let mut files = Vec::new();
        for id in SHARED.iter().chain(parts.iter().flat_map(|p| models(*p))) {
            let list = catalog["components"].as_array().context("no models in the catalog")?;
            let model = list.iter().find(|c| c["id"] == *id).with_context(|| format!("no model called {id}"))?;
            let repo = &catalog["repos"][model["repo"].as_str().unwrap_or("legacy")];
            let (hub, revision) = (repo["hub"].as_str(), repo["revision"].as_str());
            let (hub, revision) = hub.zip(revision).context("a model has no address")?;
            for file in model["files"].as_array().into_iter().flatten().filter(|f| f["source"] == "remote") {
                let path = file["path"].as_str().context("a model file has no name")?;
                let safe = path.split('/').all(|p| !p.is_empty() && p != ".." && !p.contains(['\\', ':']));
                ensure!(safe, "a model file has a bad name: {path}");
                files.push(ModelFile {
                    name: id.to_string(),
                    url: format!("https://huggingface.co/{hub}/resolve/{revision}/{path}"),
                    path: self.home.join("models").join(path),
                    size: file["size"].as_u64().context("a model file has no size")?,
                    sha256: file["sha256"].as_str().context("a model file has no fingerprint")?.to_string(),
                });
            }
        }
        Ok(files)
    }

    /// Get ready to chart one song. `work` is a folder for the engine's own files.
    pub fn open<'a>(&'a self, audio: &'a Path, work: &'a Path) -> Result<Session<'a>> {
        let manifest = self.read("manifest.json")?;
        Ok(Session { engine: self, audio, work, sha256: fingerprint(audio)?, manifest })
    }
}

/// One song being charted.
pub struct Session<'a> {
    engine: &'a Engine,
    audio: &'a Path,
    work: &'a Path,
    sha256: String,
    manifest: Value,
}

impl Session<'_> {
    pub fn chart(&self, part: Part, difficulty: Difficulty, seed: u32) -> Result<Chart> {
        let folder = self.run(part, difficulty, seed)?;
        Chart::parse(&fs::read_to_string(folder.join("chart/notes.chart"))?)
    }

    pub fn vocals(&self, seed: u32) -> Result<(Chart, Vocals)> {
        let folder = self.run(Part::Vocals, Difficulty::Expert, seed)?;
        let report = fs::read_to_string(folder.join("chart/full_song_report.json"))?;
        let chart = Chart::parse(&fs::read_to_string(folder.join("chart/notes.chart"))?)?;
        Ok((chart, Vocals::parse(&serde_json::from_str(&report)?)?))
    }

    /// The song with only this part playing, once something has been charted.
    pub fn stem(&self, part: Part) -> PathBuf {
        let song = format!("cache/stems/stems_mel_stems/audio_{}", self.sha256);
        self.work.join(song).join(format!("{}.wav", part.name()))
    }

    fn run(&self, part: Part, difficulty: Difficulty, seed: u32) -> Result<PathBuf> {
        let id = generator(part);
        let generators = self.manifest["generators"].as_array().context("the engine lists no models")?;
        let generator = generators.iter().find(|g| g["id"] == *id).with_context(|| format!("no model {id}"))?;
        let name = format!("{}-{}", part.name(), difficulty.name());
        let folder = self.work.join(&name);
        let cache = self.work.join("cache");
        fs::create_dir_all(&folder)?;
        fs::create_dir_all(&cache)?;
        let job = json!({
            "schemaVersion": 1,
            "jobId": name,
            "generatorId": id,
            "generator": generator,
            "audioPath": self.audio,
            "audioSha256": self.sha256,
            "outputDir": folder,
            "cacheDir": cache,
            "demucsWorkspace": cache.join("stems"),
            "timingWorkspace": cache.join("timing"),
            "hardwareMode": "auto",
            "difficulty": difficulty.name(),
            "generation": { "controls": { "difficulty": difficulty.name(), "seedMode": "fixed", "seed": seed } },
            "engine": { "modelsFolder": self.engine.home.join("models") },
            "needStems": true,
        });
        let job_file = folder.join("job.json");
        fs::write(&job_file, serde_json::to_vec_pretty(&job)?)?;
        let log = File::create(folder.join("log.txt"))?;
        let mut child = quiet("node")
            .arg(self.engine.home.join("engine/engine/bin/autochart-engine.cjs"))
            .args(["generate", "--job"])
            .arg(&job_file)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()
            .context("couldn't start Node.js")?;
        let mut last = String::new();
        for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && event["type"] == "log"
                && let Some(message) = event["message"].as_str()
            {
                last = message.to_string();
            }
        }
        let status = child.wait()?;
        let result: Option<Value> =
            fs::read(folder.join("result.json")).ok().and_then(|r| serde_json::from_slice(&r).ok());
        match result {
            Some(r) if status.success() && r["status"] == "completed" => Ok(folder),
            Some(r) => Err(anyhow!("{}", r["error"].as_str().unwrap_or(&last).trim())),
            None => Err(anyhow!("the engine stopped: {}", if last.is_empty() { "it said nothing" } else { &last })),
        }
        .with_context(|| format!("charting {} {}", difficulty.name(), part.name()))
    }
}

struct ModelFile {
    name: String,
    url: String,
    path: PathBuf,
    size: u64,
    sha256: String,
}

impl ModelFile {
    fn is_here(&self) -> bool {
        fs::metadata(&self.path).is_ok_and(|m| m.len() == self.size)
    }

    /// Carries on where an earlier try stopped.
    fn download(&self, tell: &mut dyn FnMut(u64)) -> Result<()> {
        fs::create_dir_all(self.path.parent().unwrap())?;
        let part = PathBuf::from(format!("{}.part", self.path.display()));
        let mut child = curl().args(["--continue-at", "-", "--output"]).arg(&part).arg(&self.url).spawn()?;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            tell(fs::metadata(&part).map_or(0, |m| m.len()));
            std::thread::sleep(std::time::Duration::from_millis(250));
        };
        ensure!(status.success(), "downloading {} didn't work; try again to carry on", self.name);
        if fingerprint(&part)? != self.sha256 {
            let _ = fs::remove_file(&part);
            bail!("{} arrived damaged; try again", self.name);
        }
        fs::rename(part, &self.path)?;
        Ok(())
    }
}

/// Put the engine's program, but not its models, in `home`.
fn install_program(home: &Path) -> Result<()> {
    let temp = tempfile::Builder::new().prefix("installing-").tempdir_in(home)?;
    let archive = temp.path().join("engine.tar.gz");
    let url = format!("https://codeload.github.com/dvar0/autochart/tar.gz/{COMMIT}");
    let got = curl().arg("--output").arg(&archive).arg(url).status().context("couldn't start curl")?;
    ensure!(got.success(), "couldn't download the engine");
    let unpacked = quiet("tar").arg("-xzf").arg(&archive).arg("-C").arg(temp.path()).status()?;
    ensure!(unpacked.success(), "couldn't unpack the engine");
    let folder = temp.path().join(format!("autochart-{COMMIT}"));
    // Only what's needed to run it, instead of the whole app's packages.
    fs::write(folder.join("package.json"), r#"{ "private": true, "type": "module" }"#)?;
    let _ = fs::remove_file(folder.join("package-lock.json"));
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let out = quiet(npm)
        // Its install script only fetches support for CUDA, which isn't used.
        .args(["install", "--ignore-scripts", "--no-audit", "--no-fund", "--save-exact", RUNTIME])
        .current_dir(&folder)
        .stdin(Stdio::null())
        .output()
        .context("couldn't start npm, which comes with Node.js")?;
    ensure!(out.status.success(), "npm: {}", String::from_utf8_lossy(&out.stderr).trim());
    let to = home.join("engine");
    if to.exists() {
        fs::remove_dir_all(&to)?;
    }
    fs::rename(folder, to)?;
    Ok(())
}

fn check_node() -> Result<()> {
    let get = format!("Bandmaker needs Node.js {NODE} or newer: https://nodejs.org");
    let out = quiet("node").arg("--version").output().map_err(|_| anyhow!(get.clone()))?;
    let version = String::from_utf8_lossy(&out.stdout);
    let major = version.trim().trim_start_matches('v').split('.').next().and_then(|v| v.parse::<u32>().ok());
    ensure!(major.is_some_and(|m| m >= NODE), get);
    Ok(())
}

fn curl() -> Command {
    let mut curl = quiet("curl");
    curl.args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https"]);
    curl.args(["--connect-timeout", "20", "--retry", "5"]).stdin(Stdio::null());
    curl
}

/// A command that doesn't flash up a console on Windows.
fn quiet(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    command
}

fn fingerprint(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        match file.read(&mut block)? {
            0 => break,
            n => hash.write_all(&block[..n])?,
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_catalog(path: &str) -> (tempfile::TempDir, Engine) {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("engine/engine");
        fs::create_dir_all(&folder).unwrap();
        let ids = ["melsplit-1", "mel-80-1", "md-beat-1", "f3-drums-1"];
        let models: Vec<Value> = ids
            .iter()
            .map(|id| {
                let file = json!({"path": path.replace("ID", id), "size": 3, "sha256": "x", "source": "remote"});
                json!({"id": id, "repo": "r", "files": [file, {"path": "licence", "source": "bundled-license"}]})
            })
            .collect();
        let catalog = json!({"repos": {"r": {"hub": "a/b", "revision": "c"}}, "components": models});
        fs::write(folder.join("catalog.json"), catalog.to_string()).unwrap();
        let engine = Engine { home: home.path().into() };
        (home, engine)
    }

    #[test]
    fn knows_what_a_part_needs() {
        let (home, engine) = with_catalog("ID/model.onnx");
        let files = engine.needed(&[Part::Drums]).unwrap();
        assert_eq!(files.len(), 4);
        assert_eq!(files[3].url, "https://huggingface.co/a/b/resolve/c/f3-drums-1/model.onnx");
        assert!(!files[3].is_here());
        fs::create_dir_all(files[3].path.parent().unwrap()).unwrap();
        fs::write(&files[3].path, "abc").unwrap();
        assert!(files[3].is_here());
        assert!(engine.needed(&[Part::Guitar]).is_err());
        assert!(Engine::find(home.path(), &[Part::Drums]).is_none());
    }

    #[test]
    fn a_model_cannot_be_written_somewhere_else() {
        assert!(with_catalog("../../ID").1.needed(&[Part::Drums]).is_err());
    }
}
