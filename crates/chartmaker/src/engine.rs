//! Getting and running Autochart's engine, which listens to the song and
//! writes the charts. It's a Node.js program and always runs on its own.

use crate::chart::{Chart, Vocals};
use crate::programs::{Stop, download, fingerprint_of, own_folder, quiet, unpack};
use crate::{Difficulty, Part, sound};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::fs::{self, File, TryLockError};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// Autochart 0.3.2. Its model list, with fingerprints, comes with it.
const COMMIT: &str = "ced7d2aa2e259afe7066792d9693fb4859a5e28e";

/// Something that has to be there to run the engine.
struct Tool {
    url: &'static str,
    size: u64,
    sha256: &'static str,
}

/// ONNX Runtime 1.27.0, which runs the models, for every system in one.
const RUNTIME: [Tool; 2] = [
    Tool {
        url: "https://registry.npmjs.org/onnxruntime-node/-/onnxruntime-node-1.27.0.tgz",
        size: 100_893_124,
        sha256: "c3779c01c59832f8c03e2c392ac3af10bf08579f1822e8b1c63cc451edb302a2",
    },
    Tool {
        url: "https://registry.npmjs.org/onnxruntime-common/-/onnxruntime-common-1.27.0.tgz",
        size: 66_082,
        sha256: "37faaa5883b7f317b0f357ae8b2f4f8c8d97d177638be12cbcdf8239d75bbd7b",
    },
];

/// This system's name in the runtime's folders, and its Node.js.
fn system() -> Result<(&'static str, Tool)> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => (
            "linux/x64",
            Tool {
                url: "https://nodejs.org/dist/v24.24.0/node-v24.24.0-linux-x64.tar.gz",
                size: 58_536_341,
                sha256: "dde10a3a9dc4b3a942ecd0aef322dd9ed3ad869eebe7988cfba8101efd6ea937",
            },
        ),
        ("linux", "aarch64") => (
            "linux/arm64",
            Tool {
                url: "https://nodejs.org/dist/v24.24.0/node-v24.24.0-linux-arm64.tar.gz",
                size: 58_151_492,
                sha256: "b6f6681e3560e4d61ffbcd6686e25640624276f4b6b28015647bbeee0fb9a5a8",
            },
        ),
        ("macos", "aarch64") => (
            "darwin/arm64",
            Tool {
                url: "https://nodejs.org/dist/v24.24.0/node-v24.24.0-darwin-arm64.tar.gz",
                size: 53_188_409,
                sha256: "a729e07b7a04780eaf657544ab0a6d6c25a64a06f835cbc4caf50d9fe4126e14",
            },
        ),
        ("windows", "x86_64") => (
            "win32/x64",
            Tool {
                url: "https://nodejs.org/dist/v24.24.0/win-x64/node.exe",
                size: 91_081_032,
                sha256: "48d1892809ac34d21aed7b21b3fbf6d6a4273b34a6637215e02f2d8fcefcb38e",
            },
        ),
        ("macos", _) => bail!("the engine needs a Mac with an Apple chip"),
        _ => bail!("the engine doesn't run on this kind of computer"),
    })
}

const NODE: &str = if cfg!(windows) { "node.exe" } else { "node" };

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
        own_folder().context("there's no home folder to keep the engine in")
    }

    /// The engine at `home`, if it has all it needs for these parts.
    pub fn find(home: &Path, parts: &[Part]) -> Option<Engine> {
        let engine = Engine { home: home.to_path_buf() };
        let ready = engine.has_programs() && engine.needed(parts).ok()?.iter().all(|file| file.is_here());
        ready.then_some(engine)
    }

    /// Download whatever these parts still need.
    pub fn install(home: &Path, parts: &[Part], stop: &Stop, tell: &mut dyn FnMut(Progress)) -> Result<Engine> {
        fs::create_dir_all(home).with_context(|| format!("creating {}", home.display()))?;
        let lock = File::create(home.join("installing.lock"))?;
        if let Err(TryLockError::WouldBlock) = lock.try_lock() {
            bail!("Chartmaker is already downloading this in another window");
        }
        let engine = Engine { home: home.to_path_buf() };
        tell(Progress::Installing);
        if !engine.has_programs() {
            engine.get_programs(stop, tell)?;
        }
        let missing: Vec<ModelFile> = engine.needed(parts)?.into_iter().filter(|f| !f.is_here()).collect();
        let total = missing.iter().map(|f| f.size).sum();
        let mut done = 0;
        for file in missing {
            download(&file.url, &file.path, &file.sha256, stop, &mut |here| {
                tell(Progress::Downloading { done: done + here, total });
            })
            .with_context(|| format!("getting {}", file.name))?;
            done += file.size;
        }
        Engine::find(home, parts).context("the engine isn't complete after installing it")
    }

    fn node(&self) -> PathBuf {
        self.home.join("engine/bin").join(NODE)
    }

    /// Is everything but the models there, and the version we want?
    fn has_programs(&self) -> bool {
        fs::read_to_string(self.home.join("engine/version")).is_ok_and(|v| v == COMMIT) && self.node().is_file()
    }

    /// Get the engine's own program and what runs it.
    fn get_programs(&self, stop: &Stop, tell: &mut dyn FnMut(Progress)) -> Result<()> {
        let (system, node) = system()?;
        let downloads = self.home.join("downloads");
        let total = node.size + RUNTIME.iter().map(|t| t.size).sum::<u64>();
        let mut done = 0;
        let mut files = Vec::new();
        for tool in [&node].into_iter().chain(&RUNTIME) {
            let file = downloads.join(tool.url.rsplit('/').next().unwrap());
            if !fingerprint_of(&file).is_ok_and(|f| f == tool.sha256) {
                download(tool.url, &file, tool.sha256, stop, &mut |here| {
                    tell(Progress::Downloading { done: done + here, total });
                })?;
            }
            done += tool.size;
            files.push(file);
        }
        tell(Progress::Installing);
        let temp = tempfile::Builder::new().prefix("installing-").tempdir_in(&self.home)?;
        let archive = temp.path().join("engine.tar.gz");
        // Named by its contents, so this can only ever be that version.
        let url = format!("https://codeload.github.com/dvar0/autochart/tar.gz/{COMMIT}");
        let mut child = crate::programs::curl().arg("--output").arg(&archive).arg(url).spawn()?;
        ensure!(stop.wait(&mut child, || {})?.success(), "couldn't download the engine");
        unpack(&archive, temp.path(), &[], stop)?;
        let folder = temp.path().join(format!("autochart-{COMMIT}"));
        // The original describes the whole app, with packages that aren't here.
        fs::write(folder.join("package.json"), r#"{ "private": true, "type": "module" }"#)?;

        let bin = folder.join("bin");
        fs::create_dir_all(&bin)?;
        if cfg!(windows) {
            fs::copy(&files[0], bin.join(NODE))?;
        } else {
            let inside = format!("{}/bin/node", files[0].file_name().unwrap().to_string_lossy().replace(".tar.gz", ""));
            unpack(&files[0], temp.path(), std::slice::from_ref(&inside), stop)?;
            fs::rename(temp.path().join(inside), bin.join(NODE))?;
        }
        let modules = folder.join("node_modules");
        fs::create_dir_all(&modules)?;
        for (name, file, only) in [
            ("onnxruntime-node", &files[1], vec![format!("package/bin/napi-v6/{system}")]),
            ("onnxruntime-common", &files[2], vec![]),
        ] {
            let mut only = only;
            only.extend(["package/dist", "package/package.json"].map(String::from));
            unpack(file, temp.path(), &only, stop)?;
            fs::rename(temp.path().join("package"), modules.join(name))?;
        }
        fs::write(folder.join("version"), COMMIT)?;
        let to = self.home.join("engine");
        if to.exists() {
            fs::remove_dir_all(&to)?;
        }
        fs::rename(folder, to)?;
        let _ = fs::remove_dir_all(downloads);
        Ok(())
    }

    /// The runtime needs Microsoft's C++ files, which not every Windows has.
    /// Ours come with the program, and work from the folder they're used in.
    fn add_system_files(&self, from: &Path) -> Result<()> {
        let to = self.home.join("engine/node_modules/onnxruntime-node/bin/napi-v6/win32/x64");
        for file in fs::read_dir(from).into_iter().flatten().flatten() {
            let copy = to.join(file.file_name());
            if !copy.exists() {
                fs::copy(file.path(), copy).context("couldn't add Microsoft's C++ files to the engine")?;
            }
        }
        Ok(())
    }

    /// A folder for one song's temporary files, which can take a few hundred MB.
    pub(crate) fn work_folder(&self) -> Result<tempfile::TempDir> {
        if cfg!(windows) {
            self.add_system_files(&std::env::current_exe()?.with_file_name("runtime"))?;
        }
        // Left behind if the computer went off half-way through a song.
        for old in fs::read_dir(&self.home)?.flatten() {
            let age = old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if old.file_name().to_string_lossy().starts_with("working-") && age.is_some_and(|a| a.as_secs() > 86_400) {
                let _ = fs::remove_dir_all(old.path());
            }
        }
        Ok(tempfile::Builder::new().prefix("working-").tempdir_in(&self.home)?)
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
    pub fn open<'a>(&'a self, audio: &'a Path, work: &'a Path, stop: &'a Stop) -> Result<Session<'a>> {
        let manifest = self.read("manifest.json")?;
        Ok(Session { engine: self, audio, work, stop, sha256: fingerprint_of(audio)?, manifest })
    }
}

/// One song being charted.
pub struct Session<'a> {
    engine: &'a Engine,
    audio: &'a Path,
    work: &'a Path,
    stop: &'a Stop,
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
        // The engine keeps this name short on Windows, where paths can't be long.
        let mut song = format!("audio_{}", self.sha256);
        song.truncate(if cfg!(windows) { 32 } else { 96 });
        self.work.join("cache/stems/stems_mel_stems").join(song).join(format!("{}.wav", part.name()))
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
        let mut node = quiet(self.engine.node());
        sound::answer(&mut node)?;
        let mut child = node
            .arg(self.engine.home.join("engine/engine/bin/autochart-engine.cjs"))
            .args(["generate", "--job"])
            .arg(&job_file)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()
            .context("couldn't start the engine")?;
        // It talks all the while, so somebody has to listen.
        let out = BufReader::new(child.stdout.take().unwrap());
        let listener = std::thread::spawn(move || {
            let events = out.lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Value>(&l).ok());
            let messages = events.filter(|e| e["type"] == "log" || e["type"] == "error");
            messages.filter_map(|e| e["message"].as_str().map(String::from)).last().unwrap_or_default()
        });
        let status = self.stop.wait(&mut child, || {})?;
        let last = listener.join().unwrap_or_default();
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
