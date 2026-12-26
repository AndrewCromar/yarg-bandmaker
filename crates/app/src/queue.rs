//! The list of songs and the threads that work through it.

use anyhow::{Context, Result};
use chartmaker::{
    Difficulty, Engine, Existing, Part, Progress, Settings, Shelf, Source, Stop, backup_folder, existing_song,
    make_song,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use stepmaker::{Downloader, TRIES, Tags, Track, back_up, folder_name, is_audio, may_pass, pause_after};
use tempfile::TempDir;

pub struct Entry {
    pub id: usize,
    /// The sound files. None while a link is still being downloaded.
    audio: Vec<PathBuf>,
    link: Option<Link>,
    pub tags: Tags,
    pub settings: Settings,
    pub state: State,
    /// The result of the last time it was made.
    pub made: Option<Made>,
    /// The finished song this one is a new version of.
    home: Option<PathBuf>,
    /// What was asked for that time, to notice later edits.
    asked: Option<(Tags, Settings, PathBuf)>,
    /// The mix whose song this will replace once it's downloaded.
    replaces_in: Option<PathBuf>,
    /// Ends the work on it.
    stop: Stop,
}

struct Link {
    url: String,
    /// Is this one song, or a link whose songs still have to be looked up?
    is_song: bool,
    /// Gone once the entry is removed, which cancels its download.
    alive: Arc<()>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Ready,
    Waiting,
    /// Looking up a link, or downloading its song.
    Fetching,
    /// The download failed and gets another go soon: which try that will be.
    Retrying(u32),
    /// Being made: what's happening, and how much is done from 0 to 1.
    Working(String, f32),
    Done,
    /// The mix already had this song, so it was left alone.
    AlreadyThere(Existing),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Made {
    pub folder: PathBuf,
    pub seconds: f64,
    /// How many notes each part has.
    pub notes: Vec<(Part, Difficulty, usize)>,
    /// Parts it had to do without, and why.
    pub failed: Vec<(Part, String)>,
}

impl Entry {
    pub fn busy(&self) -> bool {
        matches!(self.state, State::Waiting | State::Fetching | State::Retrying(_) | State::Working(..))
    }

    /// Is there no audio yet, because it comes from a link?
    pub fn unfetched(&self) -> bool {
        self.audio.is_empty()
    }

    /// Has anything changed since it was last made?
    pub fn edited(&self, pack: &Path) -> bool {
        self.asked.as_ref().is_some_and(|(t, s, p)| *t != self.tags || p != pack || *s != self.settings)
    }

    /// Would "Make songs" do something with it?
    pub fn wants_making(&self, pack: &Path) -> bool {
        match self.state {
            State::Ready => true,
            State::Done | State::AlreadyThere(_) | State::Failed(_) => self.edited(pack),
            _ => false,
        }
    }
}

/// Does the actual work. Tests bring their own.
type Maker =
    dyn Fn(&Source, &Path, &Settings, &Stop, &mut dyn FnMut(Progress)) -> Result<chartmaker::Made> + Send + Sync;

fn with_engine(
    source: &Source,
    folder: &Path,
    settings: &Settings,
    stop: &Stop,
    tell: &mut dyn FnMut(Progress),
) -> Result<chartmaker::Made> {
    let engine = Engine::find(&Engine::home()?, &settings.parts).context("the engine isn't installed")?;
    make_song(&engine, source, folder, settings, stop, tell)
}

struct Job {
    id: usize,
    source: Source,
    pack: PathBuf,
    settings: Settings,
    /// Where we put this song earlier, which is ours to replace.
    ours: Option<PathBuf>,
    home: Option<PathBuf>,
    replace: bool,
    stop: Stop,
}

/// Is the engine that listens to songs there?
#[derive(Clone, Debug, PartialEq)]
pub enum Setup {
    Needed,
    /// Being downloaded: how much of how many bytes, once that's known.
    Running(Option<(u64, u64)>),
    Failed(String),
    Ready,
}

/// Is yt-dlp being installed?
#[derive(PartialEq)]
pub enum Install {
    Idle,
    Running,
    Failed(String),
}

/// A song to download.
struct Errand {
    id: usize,
    downloader: Downloader,
    url: String,
    alive: Weak<()>,
    /// Which try this is, counted from 1.
    attempt: u32,
}

/// Work through downloads one at a time, to go easy on the site. One that fails
/// for the moment waits its turn again while the others go ahead.
fn download_all(inbox: &Receiver<Errand>, folder: Option<&Path>, tell: impl Fn(Event)) {
    let mut line: Vec<(Instant, Errand)> = vec![];
    loop {
        line.extend(inbox.try_iter().map(|e| (Instant::now(), e)));
        line.retain(|(_, e)| e.alive.strong_count() > 0);
        let first = line.iter().enumerate().min_by_key(|(_, (when, _))| *when).map(|(i, (when, _))| (i, *when));
        let mut errand = match first {
            Some((i, when)) if when <= Instant::now() => line.remove(i).1,
            _ => {
                let more = match first {
                    Some((_, when)) => inbox.recv_timeout(when.saturating_duration_since(Instant::now())),
                    None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match more {
                    Ok(errand) => line.push((Instant::now(), errand)),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                continue;
            }
        };
        tell(Event::Fetching(errand.id));
        let result = match folder {
            Some(folder) => errand.downloader.fetch(&errand.url, folder),
            None => Err(anyhow::anyhow!("couldn't make a download folder")),
        };
        match result {
            Err(e) if may_pass(&e) && errand.attempt < TRIES => {
                if errand.attempt == 3 {
                    // Being turned away this often can mean yt-dlp is out of date.
                    errand.downloader.refresh();
                }
                let again = Instant::now() + pause(errand.attempt);
                errand.attempt += 1;
                tell(Event::Retrying(errand.id, errand.attempt));
                line.push((again, errand));
            }
            result => {
                let result = result.map(|(path, tags)| (path, Box::new(tags)));
                tell(Event::Fetched(errand.id, result.map_err(|e| explain(&e))));
            }
        }
    }
}

fn pause(attempt: u32) -> Duration {
    if cfg!(test) { Duration::from_millis(20) } else { pause_after(attempt) }
}

fn explain(error: &anyhow::Error) -> String {
    if may_pass(error) {
        format!("{error:#} (tried {TRIES} times; updating yt-dlp may help)")
    } else {
        format!("{error:#}")
    }
}

enum Event {
    Setup(Setup),
    Installed(Result<Downloader, String>),
    Listed(usize, Result<Vec<Track>, String>),
    Fetching(usize),
    Retrying(usize, u32),
    Fetched(usize, Result<(PathBuf, Box<Tags>), String>),
    Found(Box<Source>, Settings),
    /// About making a song, unless that was stopped in the meantime.
    Working(usize, Stop, Progress),
    Finished(usize, Stop, Result<Outcome, String>),
}

pub struct Queue {
    pub entries: Vec<Entry>,
    /// Gone when closing, which ends the worker.
    jobs: Option<Sender<Job>>,
    worker: Option<std::thread::JoinHandle<()>>,
    pub setup: Setup,
    stop_setup: Stop,
    errands: Sender<Errand>,
    downloader: Downloader,
    pub install: Install,
    events: Receiver<Event>,
    report: Sender<Event>,
    /// Called from worker threads when there is news.
    wake: Arc<dyn Fn() + Send + Sync>,
    next_id: usize,
    /// Where downloads are kept so songs can be made again. Deleted with the queue.
    _downloads: Option<TempDir>,
}

impl Queue {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Queue {
        let mut queue = Queue::with(Downloader::new(), Arc::new(with_engine), wake);
        if Engine::home().is_ok_and(|home| Engine::find(&home, &Part::ALL).is_some()) {
            queue.setup = Setup::Ready;
        }
        queue
    }

    fn with(downloader: Downloader, maker: Arc<Maker>, wake: impl Fn() + Send + Sync + 'static) -> Queue {
        let (jobs, inbox) = channel::<Job>();
        let (report, events) = channel();
        let wake = Arc::new(wake) as Arc<dyn Fn() + Send + Sync>;
        // One at a time: the engine already uses the whole computer.
        let (news, nudge) = (report.clone(), wake.clone());
        let worker = std::thread::spawn(move || {
            for job in inbox {
                let (id, stop) = (job.id, job.stop.clone());
                if stop.is_stopped() {
                    continue;
                }
                let mut tell = |progress| {
                    let _ = news.send(Event::Working(id, stop.clone(), progress));
                    nudge();
                };
                tell(Progress::Listening);
                // One broken file must not take the whole queue down with it.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(job, &*maker, &mut tell)))
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("something went wrong inside Chartmaker")));
                let _ = news.send(Event::Finished(id, stop, result.map_err(|e| format!("{e:#}"))));
                nudge();
            }
        });
        let (errands, inbox) = channel::<Errand>();
        let (news, nudge) = (report.clone(), wake.clone());
        let downloads = tempfile::Builder::new().prefix("chartmaker-").tempdir().ok();
        let folder = downloads.as_ref().map(|d| d.path().to_path_buf());
        std::thread::spawn(move || {
            download_all(&inbox, folder.as_deref(), |event| {
                let _ = news.send(event);
                nudge();
            });
        });
        Queue {
            entries: vec![],
            jobs: Some(jobs),
            worker: Some(worker),
            setup: Setup::Needed,
            stop_setup: Stop::default(),
            errands,
            downloader,
            events,
            report,
            wake,
            next_id: 0,
            _downloads: downloads,
            install: Install::Idle,
        }
    }

    fn push(&mut self, audio: Vec<PathBuf>, link: Option<Link>, tags: Tags, state: State) -> usize {
        self.next_id += 1;
        let (settings, id) = (Settings::default(), self.next_id);
        self.entries.push(Entry {
            id,
            audio,
            link,
            tags,
            settings,
            state,
            made: None,
            home: None,
            asked: None,
            replaces_in: None,
            stop: Stop::default(),
        });
        id
    }

    /// Add the song or playlist behind a link. Adding it again retries what failed.
    pub fn add_link(&mut self, url: &str) {
        if !self.make_room(url) {
            return;
        }
        let tags = Tags { title: url.into(), ..Default::default() };
        let link = Link { url: url.into(), is_song: false, alive: Arc::new(()) };
        let id = self.push(vec![], Some(link), tags, State::Waiting);
        self.fetch(id);
    }

    /// Forget an earlier failure to get `url`, or that it was already there. False if it's already in the list.
    fn make_room(&mut self, url: &str) -> bool {
        let same = |e: &Entry| e.link.as_ref().is_some_and(|l| l.url == url);
        let settled = |e: &Entry| matches!(e.state, State::Failed(_) | State::AlreadyThere(_));
        self.entries.retain(|e| !(same(e) && e.unfetched() && settled(e)));
        !self.entries.iter().any(same)
    }

    /// Look up or download an entry's link.
    fn fetch(&mut self, id: usize) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else { return };
        let Some(link) = &entry.link else { return };
        let url = link.url.clone();
        if link.is_song {
            entry.state = State::Waiting;
            let _ = self.errands.send(Errand {
                id,
                downloader: self.downloader.clone(),
                url,
                alive: Arc::downgrade(&link.alive),
                attempt: 1,
            });
            return;
        }
        entry.state = State::Fetching;
        let alive = Arc::downgrade(&link.alive);
        let (downloader, report, wake) = (self.downloader.clone(), self.report.clone(), self.wake.clone());
        std::thread::spawn(move || {
            for attempt in 1.. {
                let result = downloader.list(&url);
                let again = attempt < TRIES && result.as_ref().is_err_and(may_pass);
                let event = match result {
                    Err(_) if again => Event::Retrying(id, attempt + 1),
                    result => Event::Listed(id, result.map_err(|e| explain(&e))),
                };
                let _ = report.send(event);
                wake();
                if !again {
                    return;
                }
                std::thread::sleep(pause(attempt));
                if alive.strong_count() == 0 {
                    return;
                }
            }
        });
    }

    /// Swap a looked-up link for the songs it leads to. Songs that `pack`
    /// already has are pointed out instead of downloaded.
    fn expand(&mut self, id: usize, tracks: Vec<Track>, pack: Option<&Path>) {
        let Some(at) = self.entries.iter().position(|e| e.id == id) else { return };
        self.entries.remove(at);
        let shelf = pack.map(Shelf::new);
        for track in tracks {
            if self.make_room(&track.url) {
                let there = shelf.as_ref().and_then(|s| s.find(&track)).map(|(f, kind)| (f.to_path_buf(), kind));
                if let Some((home, _)) = &there {
                    // Never have two entries for the same finished song.
                    let same = |e: &Entry| e.home.as_ref() == Some(home);
                    self.entries.retain(|e| e.busy() || !same(e));
                    if self.entries.iter().any(same) {
                        continue;
                    }
                }
                let tags = Tags { title: track.title, artist: track.artist, ..Default::default() };
                let link = Link { url: track.url, is_song: true, alive: Arc::new(()) };
                let id = self.push(vec![], Some(link), tags, State::Waiting);
                match there {
                    Some((home, kind)) => {
                        self.change(id, |e| (e.home, e.state) = (Some(home), State::AlreadyThere(kind)));
                    }
                    None => self.fetch(id),
                }
            }
        }
    }

    /// Download the engine in the background.
    pub fn install_engine(&mut self) {
        (self.setup, self.stop_setup) = (Setup::Running(None), Stop::default());
        let (report, wake, stop) = (self.report.clone(), self.wake.clone(), self.stop_setup.clone());
        std::thread::spawn(move || {
            let tell = |setup| {
                let _ = report.send(Event::Setup(setup));
                wake();
            };
            let mut show = |progress| match progress {
                Progress::Downloading { done, total } => tell(Setup::Running(Some((done, total)))),
                _ => tell(Setup::Running(None)),
            };
            let result = Engine::home().and_then(|home| Engine::install(&home, &Part::ALL, &stop, &mut show));
            tell(match result {
                Ok(_) => Setup::Ready,
                Err(_) if stop.is_stopped() => Setup::Needed,
                Err(why) => Setup::Failed(format!("{why:#}")),
            });
        });
    }

    /// Report this about the engine, as the download would.
    #[cfg(test)]
    pub fn pretend(&self, setup: Setup) {
        self.report.send(Event::Setup(setup)).unwrap();
    }

    /// What has arrived stays, so it can carry on later.
    pub fn stop_setup(&self) {
        self.stop_setup.stop();
    }

    /// Can links be used, or does yt-dlp have to be installed first?
    pub fn takes_links(&self) -> bool {
        self.downloader.is_installed()
    }

    /// Install yt-dlp in the background.
    pub fn install_downloader(&mut self) {
        self.install = Install::Running;
        let (report, wake) = (self.report.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = report.send(Event::Installed(Downloader::install().map_err(|e| format!("{e:#}"))));
            wake();
        });
    }

    pub fn downloading(&self) -> bool {
        self.entries.iter().any(|e| e.busy() && e.unfetched())
    }

    /// Give up on everything not downloaded yet.
    pub fn stop_downloads(&mut self) {
        self.entries.retain(|e| !(e.busy() && e.unfetched()));
    }

    pub fn making(&self) -> bool {
        self.entries.iter().any(|e| e.busy() && !e.unfetched())
    }

    /// Stop making songs. They stay in the list, to be made later.
    pub fn stop_making(&mut self) {
        for entry in self.entries.iter_mut().filter(|e| e.busy() && !e.unfetched()) {
            entry.stop.stop();
            (entry.state, entry.asked) = (State::Ready, None);
        }
    }

    /// Add files, and any songs inside folders, in the background.
    pub fn add(&self, paths: Vec<PathBuf>) {
        let (report, wake) = (self.report.clone(), self.wake.clone());
        std::thread::spawn(move || {
            for (source, settings) in find_songs(paths) {
                let _ = report.send(Event::Found(Box::new(source), settings));
                wake();
            }
        });
    }

    /// Take in what the worker threads have done. Returns songs that are new.
    /// `pack` is where songs are going, to see what it already has.
    pub fn update(&mut self, pack: Option<&Path>) -> Vec<usize> {
        let mut new = vec![];
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Setup(setup) => self.setup = setup,
                Event::Found(source, settings) => {
                    if self.entries.iter().any(|e| e.audio == source.audio) {
                        continue;
                    }
                    let id = self.push(source.audio, None, source.tags, State::Ready);
                    self.change(id, |e| e.settings = settings);
                    new.push(id);
                }
                Event::Installed(Ok(downloader)) => (self.downloader, self.install) = (downloader, Install::Idle),
                Event::Installed(Err(why)) => self.install = Install::Failed(why),
                Event::Listed(id, Ok(tracks)) => self.expand(id, tracks, pack),
                Event::Retrying(id, attempt) => self.change(id, |e| e.state = State::Retrying(attempt)),
                Event::Fetching(id) => self.change(id, |e| e.state = State::Fetching),
                Event::Fetched(id, Ok((source, tags))) => self.change(id, |e| {
                    (e.audio, e.tags, e.state) = (vec![source], *tags, State::Ready);
                    new.push(id);
                }),
                Event::Listed(id, Err(why)) | Event::Fetched(id, Err(why)) => {
                    self.change(id, |e| e.state = State::Failed(why));
                }
                Event::Working(_, stop, _) | Event::Finished(_, stop, _) if stop.is_stopped() => {}
                Event::Working(id, _, progress) => self.change(id, |e| {
                    let (what, done) = describe(&progress, &e.settings.parts);
                    e.state = State::Working(what, done);
                }),
                Event::Finished(id, _, result) => self.change(id, |e| match result {
                    Ok(Outcome::Made(made)) => (e.state, e.made) = (State::Done, Some(made)),
                    Ok(Outcome::Kept(existing)) => e.state = State::AlreadyThere(existing),
                    Err(why) => e.state = State::Failed(why),
                }),
            }
        }
        new
    }

    fn change(&mut self, id: usize, change: impl FnOnce(&mut Entry)) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            change(entry);
        }
    }

    /// Make a downloaded song that was waiting to replace one. False if it wasn't.
    pub fn finish_replacing(&mut self, id: usize) -> bool {
        let mix = self.entries.iter_mut().find(|e| e.id == id).and_then(|e| e.replaces_in.take());
        if let Some(pack) = &mix {
            self.make(id, pack, true);
        }
        mix.is_some()
    }

    /// Make one song. `replace` allows overwriting a song we didn't make.
    /// A song whose download failed is downloaded again instead.
    pub fn make(&mut self, id: usize, pack: &Path, replace: bool) {
        if self.entries.iter().any(|e| e.id == id && e.unfetched()) {
            if !self.entries.iter().any(|e| e.id == id && e.busy()) {
                if replace {
                    self.change(id, |e| e.replaces_in = Some(pack.to_path_buf()));
                }
                self.fetch(id);
            }
            return;
        }
        let Some(jobs) = self.jobs.clone() else { return };
        self.change(id, |e| {
            if e.busy() {
                return;
            }
            e.asked = Some((e.tags.clone(), e.settings.clone(), pack.to_path_buf()));
            (e.state, e.stop) = (State::Waiting, Stop::default());
            let _ = jobs.send(Job {
                id,
                source: Source { audio: e.audio.clone(), tags: e.tags.clone() },
                pack: pack.to_path_buf(),
                settings: e.settings.clone(),
                ours: e.made.as_ref().map(|m| m.folder.clone()),
                home: e.home.clone(),
                replace,
                stop: e.stop.clone(),
            });
        });
    }

    /// Songs that were skipped, but could be replaced without losing anyone's work.
    pub fn replaceable(&self) -> Vec<usize> {
        let can = |e: &&Entry| matches!(e.state, State::AlreadyThere(existing) if existing.is_replaceable());
        self.entries.iter().filter(can).map(|e| e.id).collect()
    }

    /// Make finished songs again, each from its own folder.
    pub fn remake(&mut self, folders: &[PathBuf], pack: &Path) {
        for folder in folders {
            self.entries.retain(|e| e.busy() || e.home.as_ref() != Some(folder));
            if self.entries.iter().any(|e| e.home.as_ref() == Some(folder)) {
                continue;
            }
            match Source::open(folder) {
                Ok((source, settings)) => {
                    let id = self.push(source.audio, None, source.tags, State::Ready);
                    self.change(id, |e| (e.home, e.settings) = (Some(folder.clone()), settings));
                    self.make(id, pack, true);
                }
                Err(e) => {
                    let title = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let tags = Tags { title, ..Default::default() };
                    self.push(vec![folder.clone()], None, tags, State::Failed(format!("{e:#}")));
                }
            }
        }
    }

    pub fn make_all(&mut self, pack: &Path) {
        let ids: Vec<usize> = self.entries.iter().filter(|e| e.wants_making(pack)).map(|e| e.id).collect();
        for id in ids {
            self.make(id, pack, false);
        }
    }
}

/// Closing ends the engine too, instead of leaving it running unseen.
impl Drop for Queue {
    fn drop(&mut self) {
        self.stop_setup.stop();
        self.entries.iter().for_each(|e| e.stop.stop());
        self.jobs = None;
        let start = Instant::now();
        while self.worker.as_ref().is_some_and(|w| !w.is_finished()) && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// What's happening to a song, and roughly how much of it is done.
fn describe(progress: &Progress, parts: &[Part]) -> (String, f32) {
    // Singing takes much longer to write down than the rest.
    let weight = |part: Part| if part == Part::Vocals { 4.0 } else { part.difficulties().len() as f32 };
    let all = 1.0 + parts.iter().map(|p| weight(*p)).sum::<f32>();
    match progress {
        Progress::Charting(part, difficulty) => {
            let before: f32 = parts.iter().take_while(|p| *p != part).map(|p| weight(*p)).sum();
            let here = part.difficulties().iter().position(|d| d == difficulty).unwrap_or(0);
            (format!("writing the {}", part.name()), (1.0 + before + here as f32) / all)
        }
        Progress::Writing => ("putting it together".into(), 0.98),
        _ => ("listening".into(), 0.0),
    }
}

/// Where replaced songs are kept.
pub fn backups() -> Option<PathBuf> {
    // Tests mustn't leave anything among the user's own backups.
    if cfg!(test) {
        return Some(std::env::temp_dir().join(format!("chartmaker-test-backups-{}", std::process::id())));
    }
    backup_folder()
}

enum Outcome {
    Made(Made),
    /// There was a song already, and it was left alone.
    Kept(Existing),
}

fn run(job: Job, maker: &Maker, tell: &mut dyn FnMut(Progress)) -> Result<Outcome> {
    let tags = &job.source.tags;
    let home = job.home.filter(|h| h.parent() == Some(&job.pack));
    let mut target = home.unwrap_or_else(|| job.pack.join(folder_name(tags)));
    if let (Some(link), None, false) = (&tags.link, &job.ours, target.exists()) {
        // A playlist doesn't always name the artist. Now it's known, look again.
        let track = Track { url: link.clone(), title: tags.title.clone(), artist: tags.artist.clone() };
        if let Some((folder, _)) = Shelf::new(&job.pack).find(&track) {
            target = folder.to_path_buf();
        }
    }
    let ours = job.ours.as_ref() == Some(&target);
    if let Some(existing) = existing_song(&target) {
        if !ours && !job.replace {
            return Ok(Outcome::Kept(existing));
        }
        if !ours || !existing.is_replaceable() {
            back_up(&target, &backups().context("there's no home folder to keep backups in")?)?;
        }
    }
    if let Some(old) = job.ours.filter(|old| *old != target && old.parent() == Some(&job.pack)) {
        // Retitled since last time: move the folder instead of leaving two.
        if old.exists() && !target.exists() {
            std::fs::rename(&old, &target).with_context(|| format!("renaming {}", old.display()))?;
        }
    }
    let made = maker(&job.source, &target, &job.settings, &job.stop, tell)?;
    Ok(Outcome::Made(Made {
        folder: made.folder,
        seconds: made.seconds,
        notes: made.notes,
        failed: made.failed.into_iter().map(|(part, why)| (part, format!("{why:#}"))).collect(),
    }))
}

/// Songs among these files and folders. Finished dance songs count as well.
fn find_songs(paths: Vec<PathBuf>) -> Vec<(Source, Settings)> {
    let mut found = vec![];
    for path in paths {
        if path.is_dir() {
            // A folder with notes in it is a finished song, not music to chart.
            if existing_song(&path).is_some() {
                continue;
            }
            if path.join("song.sm").is_file()
                && let Ok(song) = Source::open(&path)
            {
                found.push(song);
                continue;
            }
            let mut inside: Vec<PathBuf> =
                std::fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()).collect();
            inside.sort();
            found.extend(find_songs(inside));
        } else if is_audio(&path) {
            found.extend(Source::open(&path));
        }
    }
    found
}
#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use stepmaker::Audio;

    pub fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("chartmaker-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A second of silence, which is enough for the engine's stand-in.
    pub fn write_song(path: &Path) {
        Audio { rate: 44_100, left: vec![0.0; 44_100], right: vec![0.0; 44_100] }.write_ogg(path).unwrap();
    }

    /// Stands in for the engine. Nobody sings in songs called "Two", a song
    /// called "Broken" fails, and one called "Endless" goes on until it's stopped.
    pub fn fake_engine(
        source: &Source,
        folder: &Path,
        settings: &Settings,
        stop: &Stop,
        tell: &mut dyn FnMut(Progress),
    ) -> Result<chartmaker::Made> {
        let title = source.tags.title.as_str();
        anyhow::ensure!(title != "Broken", "that isn't music");
        if title == "Endless" {
            while !stop.is_stopped() {
                tell(Progress::Charting(Part::Bass, Difficulty::Hard));
                std::thread::sleep(Duration::from_millis(5));
            }
            anyhow::bail!("stopped");
        }
        let (mut notes, mut failed) = (vec![], vec![]);
        for part in &settings.parts {
            if *part == Part::Vocals && title == "Two" {
                failed.push((*part, anyhow::anyhow!("nobody seems to be singing")));
                continue;
            }
            notes.extend(part.difficulties().iter().map(|d| (*part, *d, 100)));
        }
        std::fs::create_dir_all(folder)?;
        let ini = format!("[song]\nname = {title}\nartist = {}\n", source.tags.artist);
        std::fs::write(folder.join("song.ini"), ini)?;
        std::fs::write(folder.join("notes.mid"), "notes")?;
        std::fs::copy(&source.audio[0], folder.join("new.ogg"))?;
        std::fs::rename(folder.join("new.ogg"), folder.join("song.ogg"))?;
        let link = source.tags.link.as_ref().map_or("null".into(), |l| format!("{l:?}"));
        let marker = format!(r#"{{"version": "{}", "link": {link}, "nudge_ms": {}}}"#, VERSION, settings.nudge_ms);
        std::fs::write(folder.join("chartmaker.json"), marker)?;
        Ok(chartmaker::Made { folder: folder.into(), seconds: 1.0, notes, failed })
    }

    pub const VERSION: &str = env!("CARGO_PKG_VERSION");

    pub fn quick(downloader: Downloader) -> Queue {
        quick_with(downloader, || {})
    }

    pub fn quick_with(downloader: Downloader, wake: impl Fn() + Send + Sync + 'static) -> Queue {
        let mut queue = Queue::with(downloader, Arc::new(fake_engine), wake);
        queue.setup = Setup::Ready;
        queue
    }

    fn no_downloader() -> Downloader {
        Downloader::with_program("/none".into())
    }

    fn wait(queue: &mut Queue, done: impl Fn(&Queue) -> bool) {
        let start = Instant::now();
        while !done(queue) {
            assert!(start.elapsed() < Duration::from_secs(30), "timed out");
            std::thread::sleep(Duration::from_millis(5));
            queue.update(None);
        }
    }

    fn idle(queue: &Queue) -> bool {
        queue.entries.iter().all(|e| !e.busy())
    }

    /// Stands in for yt-dlp: a playlist of a good song, a missing one and another good one.
    #[cfg(unix)]
    pub fn fake_downloader(dir: &Path) -> Downloader {
        use std::os::unix::fs::PermissionsExt;
        write_song(&dir.join("music.ogg"));
        image::RgbImage::from_pixel(320, 180, image::Rgb([200, 60, 60])).save(dir.join("thumbnail.png")).unwrap();
        let script = r#"#!/bin/sh
here=$(dirname "$0")
for last; do :; done
case "$*" in
*--flat-playlist*)
  case $last in
  *nothing*) echo "ERROR: no such playlist" >&2; exit 1 ;;
  esac
  for n in 1 2 3; do echo "{\"webpage_url\": \"https://example.com/$n\", \"title\": \"Band - Song $n\"}"; done
  exit ;;
esac
echo "$last" >> "$here/fetched"
if [ "$last" = https://example.com/2 ] && [ ! -e "$here/fixed" ]; then
  echo "ERROR: Video unavailable" >&2; exit 1
fi
if [ -e "$here/refusals" ]; then
  left=$(cat "$here/refusals")
  if [ "$left" -gt 0 ]; then
    echo $((left - 1)) > "$here/refusals"
    echo "ERROR: unable to download video data: HTTP Error 403: Forbidden" >&2; exit 1
  fi
fi
while [ "$1" != --output ]; do shift; done
cp "$here/music.ogg" "$(dirname "$2")/audio.ogg"
cp "$here/thumbnail.png" "$(dirname "$2")/audio.png"
echo "{\"title\": \"Band - Song ${last##*/} (Official Video)\"}"
"#;
        let program = dir.join("yt-dlp");
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Downloader::with_program(program)
    }

    #[cfg(unix)]
    #[test]
    fn gets_songs_from_links() {
        let dir = scratch("links");
        let pack = dir.join("Songs/Web");
        let mut queue = quick(fake_downloader(&dir));
        let link = "https://example.com/playlist";
        queue.add_link(link);
        queue.add_link(link);
        assert_eq!(queue.entries.len(), 1, "the same link was added twice");
        wait(&mut queue, |q| q.entries.len() == 3 && idle(q));
        let states: Vec<State> = queue.entries.iter().map(|e| e.state.clone()).collect();
        assert_eq!(states, [State::Ready, State::Failed("Video unavailable".into()), State::Ready]);
        queue.make_all(&pack);
        wait(&mut queue, idle);
        assert!(pack.join("Band - Song 1/notes.mid").exists() && pack.join("Band - Song 3/song.ogg").exists());
        assert!(!pack.join("Band - Song 2").exists());

        // Adding the playlist again only gets what failed.
        std::fs::write(dir.join("fixed"), "").unwrap();
        queue.add_link(link);
        wait(&mut queue, |q| q.entries.len() == 3 && idle(q));
        assert!(queue.entries.iter().all(|e| !e.unfetched()));
        let fetched = || std::fs::read_to_string(dir.join("fetched")).unwrap();
        assert_eq!(fetched().lines().count(), 4);

        // Another time, the list is checked against the mix before downloading.
        // Song 2 was never made, and a song known by its link may be renamed.
        std::fs::rename(pack.join("Band - Song 3"), pack.join("My favourite")).unwrap();
        std::fs::remove_file(dir.join("fetched")).unwrap();
        let mut later = quick(fake_downloader(&dir));
        later.add_link(link);
        let start = Instant::now();
        while later.entries.len() != 3 || !idle(&later) {
            assert!(start.elapsed() < Duration::from_secs(30), "stuck");
            later.update(Some(&pack));
            std::thread::sleep(Duration::from_millis(5));
        }
        let there = State::AlreadyThere(Existing::Current);
        let states: Vec<State> = later.entries.iter().map(|e| e.state.clone()).collect();
        assert_eq!(states, [there.clone(), State::Ready, there]);
        assert_eq!(fetched().lines().collect::<Vec<_>>(), ["https://example.com/2"]);
        // Replacing downloads just those, and keeps each in its own folder.
        for id in later.replaceable() {
            later.make(id, &pack, true);
        }
        while later.entries.iter().filter(|e| e.state == State::Done).count() != 2 {
            assert!(start.elapsed() < Duration::from_secs(60), "stuck");
            for id in later.update(Some(&pack)) {
                assert!(later.finish_replacing(id));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(fetched().lines().count(), 3);
        assert!(pack.join("My favourite/notes.mid").exists() && !pack.join("Band - Song 3").exists());

        // Closing the app deletes the downloads.
        let download = queue.entries[0].audio[0].clone();
        assert!(download.exists());
        drop(queue);
        assert!(!download.exists());

        let mut stopped = quick(fake_downloader(&dir));
        stopped.add_link(link);
        stopped.stop_downloads();
        std::thread::sleep(Duration::from_millis(300));
        stopped.update(None);
        assert!(stopped.entries.is_empty(), "a stopped link came back");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn keeps_trying_when_refused() {
        let dir = scratch("refused");
        std::fs::write(dir.join("fixed"), "").unwrap();
        let tries = || std::fs::read_to_string(dir.join("fetched")).unwrap().lines().count();

        // Turned away often, spread over three songs: all arrive in the end.
        std::fs::write(dir.join("refusals"), "15").unwrap();
        let mut queue = quick(fake_downloader(&dir));
        queue.add_link("https://example.com/playlist");
        wait(&mut queue, |q| q.entries.len() == 3 && idle(q));
        assert!(queue.entries.iter().all(|e| e.state == State::Ready), "a song was given up on");
        assert_eq!(tries(), 18);
        let first: Vec<String> =
            std::fs::read_to_string(dir.join("fetched")).unwrap().lines().take(3).map(String::from).collect();
        assert_eq!(
            first.len(),
            first.iter().collect::<std::collections::HashSet<_>>().len(),
            "one song held up the rest"
        );

        // Never let in: it stops, and says why.
        std::fs::write(dir.join("refusals"), "9999").unwrap();
        std::fs::remove_file(dir.join("fetched")).unwrap();
        let mut queue = quick(fake_downloader(&dir));
        queue.add_link("https://example.com/playlist");
        wait(&mut queue, |q| q.entries.len() == 3 && idle(q));
        assert!(queue.entries.iter().all(|e| matches!(&e.state, State::Failed(why) if why.contains("403"))));
        assert_eq!(tries(), 3 * TRIES as usize);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn makes_edits_and_protects_songs() {
        let dir = scratch("flow");
        let (music, pack) = (dir.join("music"), dir.join("Songs/My Mix"));
        std::fs::create_dir_all(music.join("more")).unwrap();
        for name in ["Band - One.ogg", "Band - Broken.ogg", "more/Band - Two.ogg"] {
            write_song(&music.join(name));
        }
        std::fs::write(music.join("notes.txt"), "ignored").unwrap();
        let mut queue = quick(no_downloader());
        queue.add(vec![music.clone()]);
        wait(&mut queue, |q| q.entries.len() == 3);
        queue.add(vec![music.clone()]);
        std::thread::sleep(Duration::from_millis(200));
        queue.update(None);
        assert_eq!(queue.entries.len(), 3, "the same files were added twice");

        queue.make_all(&pack);
        wait(&mut queue, idle);
        let at = |q: &Queue, title: &str| q.entries.iter().position(|e| e.tags.title == title).unwrap();
        assert_eq!(queue.entries[at(&queue, "Broken")].state, State::Failed("that isn't music".into()));
        assert_eq!(queue.entries[at(&queue, "Two")].made.as_ref().unwrap().failed.len(), 1);
        let one = at(&queue, "One");
        assert_eq!(queue.entries[one].state, State::Done);
        assert!(!queue.entries[one].wants_making(&pack));

        // Retitling moves the folder instead of leaving two.
        queue.entries[one].tags.title = "Uno".into();
        queue.entries[one].settings.nudge_ms = -10.0;
        assert!(queue.entries[one].wants_making(&pack));
        let id = queue.entries[one].id;
        queue.make(id, &pack, false);
        wait(&mut queue, idle);
        assert!(pack.join("Band - Uno/notes.mid").exists() && !pack.join("Band - One").exists());
        assert!(find_songs(vec![pack.clone()]).is_empty(), "a finished song was taken for new music");

        // A fresh session must not overwrite what's already in the mix.
        let fresh = || {
            let mut queue = quick(no_downloader());
            queue.add(vec![music.join("more")]);
            wait(&mut queue, |q| q.entries.len() == 1);
            queue.make_all(&pack);
            wait(&mut queue, idle);
            queue
        };
        assert_eq!(fresh().replaceable().len(), 1);
        std::fs::write(pack.join("Band - Two/notes.chart"), "edited by hand").unwrap();
        let mut later = fresh();
        assert_eq!(later.entries[0].state, State::AlreadyThere(Existing::Edited));
        assert!(later.replaceable().is_empty(), "an edited song was offered for replacing");
        let id = later.entries[0].id;
        later.make(id, &pack, true);
        wait(&mut later, idle);
        assert_eq!(later.entries[0].state, State::Done);
        let saved = std::fs::read_dir(backups().unwrap().join("My Mix")).unwrap();
        let saved: Vec<_> = saved.map(|e| e.unwrap().path().join("notes.chart")).filter(|p| p.exists()).collect();
        assert_eq!(saved.len(), 1, "the edited notes weren't backed up");

        // A whole mix can be made again from its own folders, keeping fixes.
        let uno = pack.join("Band - Uno");
        let mut remade = quick(no_downloader());
        remade.remake(std::slice::from_ref(&uno), &pack);
        wait(&mut remade, idle);
        assert_eq!((&remade.entries[0].state, remade.entries[0].settings.nudge_ms), (&State::Done, -10.0));
        let _ = std::fs::remove_dir_all(backups().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stops_when_told() {
        let dir = scratch("stop");
        let pack = dir.join("Songs/Stopped");
        for name in ["Band - Endless.ogg", "Band - One.ogg"] {
            write_song(&dir.join(name));
        }
        let mut queue = quick(no_downloader());
        queue.add(vec![dir.join("Band - Endless.ogg"), dir.join("Band - One.ogg")]);
        wait(&mut queue, |q| q.entries.len() == 2);
        queue.make_all(&pack);
        wait(&mut queue, |q| matches!(&q.entries[0].state, State::Working(what, _) if what == "writing the bass"));
        queue.stop_making();
        std::thread::sleep(Duration::from_millis(100));
        queue.update(None);
        assert!(queue.entries.iter().all(|e| e.state == State::Ready), "{:?}", queue.entries[0].state);
        assert!(!pack.exists());
        // They can still be made later, and nothing of the stopped try gets in the way.
        queue.entries[0].tags.title = "Ended".into();
        queue.make_all(&pack);
        wait(&mut queue, idle);
        assert!(queue.entries.iter().all(|e| e.state == State::Done));

        // Closing doesn't leave anything running.
        let running = Arc::new(AtomicUsize::new(0));
        let count = running.clone();
        let maker = move |s: &Source, f: &Path, p: &Settings, stop: &Stop, tell: &mut dyn FnMut(Progress)| {
            count.fetch_add(1, Ordering::SeqCst);
            let result = fake_engine(s, f, p, stop, tell);
            count.fetch_sub(1, Ordering::SeqCst);
            result
        };
        let mut queue = Queue::with(no_downloader(), Arc::new(maker), || {});
        queue.add(vec![dir.join("Band - Endless.ogg")]);
        wait(&mut queue, |q| q.entries.len() == 1);
        queue.make_all(&pack);
        wait(&mut queue, |q| matches!(q.entries[0].state, State::Working(..)));
        while running.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(queue);
        assert_eq!(running.load(Ordering::SeqCst), 0, "the engine was left running");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn progress_only_goes_up() {
        let mut last = -1.0;
        for part in Part::ALL {
            for difficulty in part.difficulties() {
                let (_, done) = describe(&Progress::Charting(part, *difficulty), &Part::ALL);
                assert!(done > last && done < describe(&Progress::Writing, &Part::ALL).1);
                last = done;
            }
        }
    }
}
