//! F and W: playing the film by itself, and writing a new line where it
//! was stopped. The film plays without a take and without the microphone,
//! so a project whose script is still empty can be watched and written.

use gpui_kit::{Context, Window};
use takewise_core::{self as tw, NewLine, ScriptVersion};

use super::prompter::timecode;
use super::{PlayFilm, RecordingWindow, Target, WriteLine};

/// Why nothing can be recorded in a script without lines, and what to do.
pub(super) const NO_LINES: &str = "The script has no lines yet. Press F to play the film, and W where a line should start to write it.";

/// Two starts closer than this are the same one: W sets a line's start to
/// the millisecond.
const SAME_START_S: f64 = 0.0005;

impl RecordingWindow {
    /// F: plays the film by itself from the current line's pre-roll (in a
    /// script without lines, from where it rests), or stops it and leaves
    /// it there.
    pub(super) fn play_film(&mut self, _: &PlayFilm, _: &mut Window, cx: &mut Context<Self>) {
        self.forget_words();
        self.other_action();
        cx.notify();
        if self.recorder.is_recording() {
            return;
        }
        self.stop_saying();
        if self.leave_film().is_some() {
            return;
        }
        if let Err(problem) = self.route_for_start() {
            self.say_route(problem.for_playback());
            return;
        }
        if self.film_refused(false) {
            return;
        }
        let from = self.preroll_s().unwrap_or_else(|| {
            let rests = self.recorder.film_now_s(&*self.media);
            // Left at its end, it plays from the start again.
            if rests < self.project.film_duration() - SAME_START_S {
                rests
            } else {
                0.0
            }
        });
        self.message = self
            .recorder
            .start_film(&mut *self.media, &self.project, from)
            .err();
    }

    /// Stops a film that plays and leaves it where it is; returns that film
    /// time, or `None` when no film plays.
    fn leave_film(&mut self) -> Option<f64> {
        let film_end = self.project.film_duration();
        let left = self.recorder.stop_film_here(&mut *self.media, film_end)?;
        self.film_left = true;
        Some(left)
    }

    /// A take or a playback of the current line started: afterwards the
    /// film rests at that line again, not where F left it.
    pub(super) fn film_back_to_line(&mut self) {
        if self.film_left {
            self.park();
        }
    }

    /// Where the new line being written starts (W), while one is.
    pub(super) fn new_line_at(&self) -> Option<f64> {
        match self.editing.as_ref()?.target {
            Target::New(start) => Some(start),
            Target::Text(_) => None,
        }
    }

    /// W: opens the text field for a new line. It starts where the film is
    /// (W stops it) or was left by F, else where the current line's slot
    /// ends.
    pub(super) fn write_line(
        &mut self,
        _: &WriteLine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_words();
        self.other_action();
        cx.notify();
        if self.recorder.is_recording() {
            self.message =
                Some("W writes a new line between takes: stop this one first.".to_owned());
            return;
        }
        self.stop_saying();
        let start = if let Some(playhead) = self.leave_film() {
            playhead
        } else if self.film_left || self.line_id().is_none() {
            self.recorder.film_now_s(&*self.media)
        } else {
            let film_end = self.project.film_duration();
            self.project.script.slot_end(self.line, film_end)
        };
        let start = (start * 1000.0).round() / 1000.0;
        if let Some(why) = self.start_taken(start) {
            self.message = Some(format!(
                "{why} Play the film (F) and press W where the new line should start."
            ));
            return;
        }
        self.message = None;
        // The film shows what the line will be spoken over.
        self.recorder.park(&mut *self.media, start);
        self.open_field(String::new(), Target::New(start), window, cx);
    }

    /// Why no new line can start at `start`, if none can.
    fn start_taken(&self, start: f64) -> Option<String> {
        let film_end = self.project.film_duration();
        if !(0.0..film_end).contains(&start) {
            return Some(format!(
                "No line can start at {}: the film ends at {}.",
                timecode(start),
                timecode(film_end)
            ));
        }
        let lines = &self.project.script.lines;
        let line = lines
            .iter()
            .find(|line| (line.start - start).abs() < SAME_START_S)?;
        Some(format!(
            "{} already starts at {}.",
            line.id,
            timecode(start)
        ))
    }

    /// Enter in the field of a new line: adds it to the script and goes to
    /// it. A script that changed since the field opened refuses it once and
    /// keeps the field with its text: nothing in the new version is
    /// overwritten by a line added to it, so Enter again adds it there.
    pub(super) fn save_new_line(
        &mut self,
        start: f64,
        text: String,
        version: &ScriptVersion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        if text.is_empty() {
            self.message = Some("A line's text cannot be empty.".to_owned());
            return;
        }
        if let Some(why) = self.start_taken(start) {
            self.message = Some(format!("Not saved: {why} Esc leaves the field."));
            return;
        }
        let line = NewLine {
            start,
            text,
            ..NewLine::default()
        };
        match tw::add_line(&self.dir, &line, Some(version)) {
            Ok(added) => {
                self.close_editor(window, cx);
                self.reload();
                if let Some(idx) = self.project.script.position(&added.id) {
                    self.go_to_line(idx, cx);
                }
                self.message = Some(saved_note(&added, start));
            }
            Err(tw::Error::ScriptChanged) => {
                self.reload();
                if let Some(draft) = &mut self.editing {
                    draft.version = self.version;
                }
                self.message = Some(
                    "script.toml changed on disk, so the new line was not saved; the window \
                     reloaded the script. Press Enter again to add it, or Esc to leave it."
                        .to_owned(),
                );
            }
            Err(err) => self.message = Some(format!("Not saved: {err}")),
        }
    }
}

/// What saving a new line says, with the lines it overlaps.
fn saved_note(added: &tw::AddedLine, start: f64) -> String {
    let saved = format!("Added {} at {}.", added.id, timecode(start));
    if added.overlaps.is_empty() {
        return saved;
    }
    format!(
        "{saved} It starts before the slot of {} ends, so the two overlap; change an end or a start if that is not meant.",
        added.overlaps.join(" and ")
    )
}
