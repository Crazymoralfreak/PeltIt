// SPDX-License-Identifier: Apache-2.0

//! Pictures and films of a model for a portfolio: what the window shows
//! before and what is written goes through the same code.

mod film;
mod floor;
mod gif;
mod stage;

use std::path::{Path, PathBuf};

use peltit_render::{Camera, Place, StandardView};
pub use peltit_settings::{Show, ShowBack, ShowDress, ShowFile, ShowWhat};

pub use film::can_film;
pub use stage::{Picture, Stage};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the graphics card has failed: {0}")]
    Card(String),
    /// The model or the picture does not fit into its memory.
    #[error("it is too large for the graphics card")]
    TooLarge,
    #[error("{0}")]
    File(#[from] std::io::Error),
    /// Neither the system nor another program can write such a film.
    #[error("nothing here can write a film")]
    NoFilm,
    #[error("the film was not written: {0}")]
    Film(String),
    #[error("stopped")]
    Stopped,
}

/// The sides of the longer edge of a picture, in pixels.
pub const LEAST: u32 = 64;
pub const MOST: u32 = 8192;
/// Larger ones are not played everywhere.
pub const MOST_FILM: u32 = 4096;
pub const MOST_GIF: u32 = 2048;
/// A film lasts from one second to this many.
pub const LONGEST: u32 = 30;
pub const RATES: [u32; 5] = [10, 20, 25, 30, 50];

/// All that a picture depends on, besides the model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub how: Show,
    /// Where the 3D view looks from.
    pub camera: Camera,
    pub place: Place,
    pub turn: f32,
}

impl Shot {
    /// The same with everything in its bounds, and only what the kind of
    /// file can hold.
    pub fn sound(mut self) -> Self {
        let how = &mut self.how;
        let turns = how.what == ShowWhat::Turn;
        let most = match how.file {
            ShowFile::Gif if turns => MOST_GIF,
            ShowFile::Mp4 if turns => MOST_FILM,
            _ => MOST,
        };
        how.width = how.width.clamp(LEAST, most);
        how.height = how.height.clamp(LEAST, most);
        how.shadow = how.shadow.min(100);
        how.margin = how.margin.min(40);
        how.seconds = how.seconds.clamp(1, LONGEST);
        // A frame of a GIF lasts whole hundredths of a second.
        let rates = RATES
            .iter()
            .filter(|r| how.file != ShowFile::Gif || 100 % **r == 0);
        let near = rates.min_by_key(|r| r.abs_diff(how.rate));
        how.rate = near.copied().unwrap_or(25);
        if turns && how.file == ShowFile::Mp4 {
            // Colours are kept for two pixels at once.
            how.width &= !1;
            how.height &= !1;
            if how.back == ShowBack::Clear {
                how.back = ShowBack::Shades;
            }
        }
        if turns && how.file == ShowFile::Gif && how.back == ShowBack::Clear {
            // A pixel is there or not: no half shadows.
            how.shadow = 0;
        }
        self
    }

    pub fn frames(&self) -> u32 {
        match self.how.what {
            ShowWhat::Picture => 1,
            ShowWhat::Sides => StandardView::ALL.len() as u32,
            ShowWhat::Turn => (self.how.seconds * self.how.rate).max(1),
        }
    }

    /// The side of picture `number`, if every side gets one.
    fn side(&self, number: u32) -> Option<StandardView> {
        let sides = self.how.what == ShowWhat::Sides;
        sides.then(|| StandardView::ALL.get(number as usize).copied())?
    }

    /// How far frame `number` has turned, from 0 to 1.
    fn way(&self, number: u32) -> f64 {
        match self.how.what {
            ShowWhat::Turn => f64::from(number) / f64::from(self.frames()),
            _ => 0.0,
        }
    }

    /// The files that are written for `to`: one, or several beside each
    /// other whose names begin with its name.
    pub fn files(&self, to: &Path) -> Vec<PathBuf> {
        let stem = to.file_stem().unwrap_or_default().to_string_lossy();
        let beside = |end: String| to.with_file_name(format!("{stem}_{end}.png"));
        match (self.how.what, self.how.file) {
            (ShowWhat::Sides, _) => {
                let ends = StandardView::ALL.iter().map(|v| side_name(*v).to_owned());
                ends.map(beside).collect()
            }
            (ShowWhat::Turn, ShowFile::Frames) => (1..=self.frames())
                .map(|n| beside(format!("{n:04}")))
                .collect(),
            _ => vec![to.to_owned()],
        }
    }

    pub fn extension(&self) -> &'static str {
        match (self.how.what, self.how.file) {
            (ShowWhat::Turn, ShowFile::Gif) => "gif",
            (ShowWhat::Turn, ShowFile::Mp4) => "mp4",
            _ => "png",
        }
    }
}

fn side_name(view: StandardView) -> &'static str {
    match view {
        StandardView::Front => "front",
        StandardView::Back => "back",
        StandardView::Left => "left",
        StandardView::Right => "right",
        StandardView::Top => "top",
        StandardView::Bottom => "bottom",
        StandardView::Isometric => "three_quarter",
    }
}

/// A file that takes its name only when it is whole.
struct Draft {
    now: PathBuf,
    then: PathBuf,
}

impl Draft {
    fn new(then: &Path) -> Self {
        // The end of the name tells the system what to write.
        let name = then.file_name().unwrap_or_default().to_string_lossy();
        Self {
            now: then.with_file_name(format!(".{}.{name}", std::process::id())),
            then: then.to_owned(),
        }
    }

    fn done(self) -> Result<(), Error> {
        Ok(std::fs::rename(&self.now, &self.then)?)
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.now);
    }
}

/// Makes everything that `shot` asks for and writes it to `to`; gives the
/// files. Old ones are replaced, so ask before.
pub fn record(
    stage: &mut Stage,
    shot: &Shot,
    to: &Path,
    tell: &dyn Fn(f32),
    go_on: &dyn Fn() -> bool,
) -> Result<Vec<PathBuf>, Error> {
    let shot = shot.sound();
    let (files, frames) = (shot.files(to), shot.frames());
    let next = |stage: &mut Stage, number: u32| {
        if !go_on() {
            return Err(Error::Stopped);
        }
        let picture = stage.frame(&shot, number);
        tell((number + 1) as f32 / frames as f32);
        picture
    };
    let film = shot.how.what == ShowWhat::Turn;
    match shot.how.file {
        ShowFile::Gif if film => {
            let draft = Draft::new(to);
            gif::write(&draft.now, &shot, stage, &next)?;
            draft.done()?;
        }
        ShowFile::Mp4 if film => {
            let draft = Draft::new(to);
            film::write(&draft.now, &shot, stage, &next)?;
            draft.done()?;
        }
        _ => {
            for (number, file) in (0..frames).zip(&files) {
                let picture = next(stage, number)?;
                let draft = Draft::new(file);
                std::fs::write(&draft.now, picture.png()?)?;
                draft.done()?;
            }
        }
    }
    Ok(files)
}

/// Gives a frame by its number.
type Next<'a> = dyn Fn(&mut Stage, u32) -> Result<Picture, Error> + 'a;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
