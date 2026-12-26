//! Running other programs, and stopping them when the user has had enough.

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Tells long work to stop. Copies all belong to the same work.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub(crate) fn check(&self) -> Result<()> {
        ensure!(!self.is_stopped(), "stopped");
        Ok(())
    }

    /// Wait for a program to finish, or end it when told to stop.
    pub(crate) fn wait(&self, child: &mut Child, mut meanwhile: impl FnMut()) -> Result<ExitStatus> {
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            if self.is_stopped() {
                let _ = child.kill();
                let _ = child.wait();
                bail!("stopped");
            }
            meanwhile();
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// A command that doesn't flash up a console on Windows.
pub(crate) fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    command
}

/// curl comes with Windows, Mac and nearly every Linux.
pub(crate) fn curl() -> Command {
    let mut curl = quiet("curl");
    curl.args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https"]);
    curl.args(["--connect-timeout", "20", "--retry", "5"]).stdin(Stdio::null());
    curl
}

/// Get something small.
pub(crate) fn fetch(url: &str) -> Result<Vec<u8>> {
    let out = curl().arg(url).output().context("couldn't start curl")?;
    ensure!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(out.stdout)
}

/// Get a big file, carrying on where an earlier try stopped. `tell` hears how much has arrived.
pub(crate) fn download(url: &str, to: &Path, sha256: &str, stop: &Stop, tell: &mut dyn FnMut(u64)) -> Result<()> {
    let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
    fs::create_dir_all(to.parent().context("nowhere to put it")?)?;
    let part = PathBuf::from(format!("{}.part", to.display()));
    let mut curl = curl();
    curl.args(["--continue-at", "-", "--output"]).arg(&part).arg(url).stderr(Stdio::piped());
    let mut child = curl.spawn().context("couldn't start curl")?;
    let status = stop.wait(&mut child, || tell(fs::metadata(&part).map_or(0, |m| m.len())))?;
    if !status.success() {
        let mut why = String::new();
        let _ = child.stderr.take().map(|mut e| e.read_to_string(&mut why));
        // Asking for more of a file that's complete is refused, so see if it is.
        if !fingerprint_of(&part).is_ok_and(|f| f == sha256) {
            bail!("the download stopped, try again to carry on ({})", why.trim());
        }
    } else if fingerprint_of(&part)? != sha256 {
        let _ = fs::remove_file(&part);
        bail!("{name} arrived damaged, try again");
    }
    fs::rename(part, to).with_context(|| format!("saving {name}"))
}

/// Unpack some of a `.tar.gz` into a folder. Windows and Mac have tar too.
pub(crate) fn unpack(archive: &Path, to: &Path, only: &[String], stop: &Stop) -> Result<()> {
    fs::create_dir_all(to)?;
    let mut tar = quiet("tar");
    tar.arg("-xzf").arg(archive).arg("-C").arg(to).args(only).stdin(Stdio::null()).stderr(Stdio::null());
    let status = stop.wait(&mut tar.spawn().context("couldn't start tar")?, || {})?;
    ensure!(status.success(), "couldn't unpack {}", archive.file_name().unwrap_or_default().to_string_lossy());
    Ok(())
}

pub(crate) fn fingerprint(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn fingerprint_of(path: &Path) -> Result<String> {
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

/// This was called Bandmaker at first. Bring along what that version kept:
/// the engine, which is a big download, the backups and the app's settings.
pub fn carry_over() {
    let settings = if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from) } else { None };
    let folders = own_folder().into_iter().chain(settings.map(|s| s.join(NAME)));
    folders.for_each(|new| move_in(&new.with_file_name("yarg-bandmaker"), &new));
}

fn move_in(old: &Path, new: &Path) {
    if old.is_dir() && !new.exists() {
        let _ = fs::rename(old, new);
    }
}

const NAME: &str = "yarg-chartmaker";

/// Where the engine, backups and the like live.
pub(crate) fn own_folder() -> Option<PathBuf> {
    let from = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let home = std::env::home_dir().filter(|h| h.is_absolute());
    let data = if cfg!(windows) {
        from("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Application Support"))
    } else {
        from("XDG_DATA_HOME").or_else(|| home.map(|h| h.join(".local/share")))
    };
    data.map(|d| d.join(NAME))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn brings_the_old_folder_along_once() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        move_in(&old, &new);
        assert!(!new.exists());
        fs::create_dir(&old).unwrap();
        fs::write(old.join("engine"), "big").unwrap();
        move_in(&old, &new);
        assert!(new.join("engine").exists() && !old.exists());
        // Never over what's already there.
        fs::create_dir(&old).unwrap();
        move_in(&old, &new);
        assert!(new.join("engine").exists() && old.exists());
    }

    #[test]
    fn stopping_ends_the_program() {
        let stop = Stop::default();
        let mut child = quiet("sleep").arg("30").spawn().unwrap();
        let start = std::time::Instant::now();
        let mut looks = 0;
        let result = stop.wait(&mut child, || {
            looks += 1;
            if looks == 2 {
                stop.stop();
            }
        });
        assert!(result.is_err() && start.elapsed() < Duration::from_secs(5));
        assert!(child.try_wait().unwrap().is_some());
    }
}
