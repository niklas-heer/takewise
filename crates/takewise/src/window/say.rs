//! S: the current line's special words, spoken one after another (see
//! [`takewise_core::pronounce`]). A voice takes about a second per word, so
//! they are prepared off the UI thread and play once they are there, unless
//! the narrator went on meanwhile.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use gpui_kit::{Context, Window};
use takewise_core::{self as tw, Cue};

use super::{RecordingWindow, SayWords};

/// Speaks cues into a WAV and returns its length in seconds
/// ([`tw::pronounce::speak`]; tests have their own).
pub type Speak = fn(&std::path::Path, &[Cue], &std::path::Path) -> Result<f64, tw::Error>;

/// Words being prepared: the folder their file is in, kept until the next
/// ones, and how it went.
pub struct Preparing {
    folder: tempfile::TempDir,
    done: Receiver<Result<f64, String>>,
}

impl Preparing {
    fn file(&self) -> PathBuf {
        self.folder.path().join("words.wav")
    }

    fn start(project: PathBuf, cues: Vec<Cue>, speak: Speak) -> Result<Self, String> {
        let folder = tempfile::Builder::new()
            .prefix("takewise-words-")
            .tempdir()
            .map_err(|err| err.to_string())?;
        let (sender, done) = channel();
        let preparing = Self { folder, done };
        let file = preparing.file();
        std::thread::Builder::new()
            .name("takewise-say".to_owned())
            .spawn(move || {
                let spoken = speak(&project, &cues, &file).map_err(|err| err.to_string());
                let _ = sender.send(spoken);
            })
            .map_err(|err| err.to_string())?;
        Ok(preparing)
    }
}

impl RecordingWindow {
    /// S: says the current line's special words, or stops saying them.
    pub(super) fn say_words(&mut self, _: &SayWords, _: &mut Window, cx: &mut Context<Self>) {
        self.other_action();
        cx.notify();
        if self.recorder.is_recording() {
            return;
        }
        if self.preparing.take().is_some() || self.recorder.is_playing() {
            self.recorder.stop_playback(&mut *self.media);
            self.message = None;
            return;
        }
        let cues = self
            .line_state()
            .map(|line| line.pronounce.clone())
            .unwrap_or_default();
        if cues.is_empty() {
            self.message = Some("This line has no words listed in [pronounce].".to_owned());
            return;
        }
        if let Err(problem) = self.route_for_start() {
            self.say_route(problem.for_playback());
            return;
        }
        match Preparing::start(self.dir.clone(), cues, self.speak) {
            Ok(preparing) => {
                self.preparing = Some(preparing);
                self.message = None;
            }
            Err(err) => self.message = Some(format!("Cannot say the words: {err}")),
        }
    }

    /// Any action that starts or shows something else: words still being
    /// prepared are not said over it.
    pub(super) fn forget_words(&mut self) {
        self.preparing = None;
    }

    /// Space records at once while words are spoken, unlike during a
    /// playback, which it stops first.
    pub(super) fn stop_saying(&mut self) {
        if self.recorder.is_saying() {
            self.recorder.stop_playback(&mut *self.media);
        }
    }

    /// Plays the words once they are prepared.
    pub(super) fn tick_words(&mut self) {
        let Some(preparing) = &self.preparing else {
            return;
        };
        let spoken = match preparing.done.try_recv() {
            Ok(spoken) => spoken,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the voice stopped".to_owned()),
        };
        let Some(preparing) = self.preparing.take() else {
            return;
        };
        // The setup check opened meanwhile and measures what is heard.
        if self.setup.is_some() {
            return;
        }
        let started = spoken.and_then(|length_s| {
            let gain_db = self.project.config.record.voice_gain_db;
            self.recorder
                .start_saying(&mut *self.media, &preparing.file(), length_s, gain_db)
        });
        match started {
            // The player reads the file while it plays.
            Ok(()) => self.said = Some(preparing),
            Err(err) => self.message = Some(format!("Cannot say the words: {err}")),
        }
    }
}
