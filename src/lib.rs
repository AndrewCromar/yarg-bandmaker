//! Turn songs into full band charts for YARG.
//!
//! The charts are written by [Autochart](https://github.com/dvar0/autochart)'s
//! engine, which [`Engine::install`] downloads and which runs as a program of
//! its own. This crate drives it and builds the song folder from what it makes.

mod chart;
mod engine;
mod midi;
mod song;

pub use engine::{Engine, Progress};
pub use song::{Made, Source, make_song};

/// A part someone in the band plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Guitar,
    Bass,
    Drums,
    Vocals,
}

impl Part {
    pub const ALL: [Part; 4] = [Part::Drums, Part::Guitar, Part::Bass, Part::Vocals];

    /// What it's called in file names and by the engine.
    pub fn name(self) -> &'static str {
        match self {
            Part::Guitar => "guitar",
            Part::Bass => "bass",
            Part::Drums => "drums",
            Part::Vocals => "vocals",
        }
    }

    /// One vocals chart serves every difficulty.
    pub fn difficulties(self) -> &'static [Difficulty] {
        if self == Part::Vocals { &[Difficulty::Expert] } else { &Difficulty::ALL }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difficulty {
    Expert,
    Hard,
    Medium,
    Easy,
}

impl Difficulty {
    /// Hardest first.
    pub const ALL: [Difficulty; 4] = [Difficulty::Expert, Difficulty::Hard, Difficulty::Medium, Difficulty::Easy];

    pub fn name(self) -> &'static str {
        match self {
            Difficulty::Expert => "expert",
            Difficulty::Hard => "hard",
            Difficulty::Medium => "medium",
            Difficulty::Easy => "easy",
        }
    }
}
