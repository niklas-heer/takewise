//! F, W and Shift+M: playing the film by itself, writing a new line where
//! it was stopped, and setting where a line ends. The film plays without a take and without the microphone,
//! so a project whose script is still empty can be watched and written.

use gpui_kit::{Context, Window};
use takewise_core::{self as tw, Field, NewLine, ScriptVersion};

use super::prompter::timecode;
use super::{MarkEnd, PlayFilm, RecordingWindow, Target, WriteLine};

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
    /// film rests at that line again, not where F left it. One that could
    /// not start leaves the film there.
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
        if self.times_another_film("W") {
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

    /// Whether the film playing here is not the render the project now uses,
    /// so that `key` would write a time of the old one. The message says so.
    pub(super) fn times_another_film(&mut self, key: &str) -> bool {
        if let Err(why) = self.notice_film_change() {
            self.message = Some(why);
            return true;
        }
        let replaced = self.film_replaced_note().is_some();
        if replaced {
            self.message = Some(format!(
                "{key} is off: the project now uses another render, and the times of the film \
                 playing here may not fit it. Close and open this window again."
            ));
        }
        replaced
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
                let mut note = saved_note(&added, start);
                // Its words would fill all the way to the film's end.
                if self
                    .project
                    .script
                    .lines
                    .last()
                    .is_some_and(|last| last.id == added.id && last.end.is_none())
                {
                    note.push_str(" Play the film (F) and press ⇧M where it should end.");
                }
                self.message = Some(note);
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

    /// Shift+M: sets the current line's end to the playhead while the film
    /// plays. An end past the next line's start is saved and said, like a
    /// line W writes into another's slot; a running take goes on to the
    /// end it started with.
    pub(super) fn mark_end(&mut self, _: &MarkEnd, _: &mut Window, cx: &mut Context<Self>) {
        let Some((id, playhead)) = self.playhead_to_mark("⇧M", "end", cx) else {
            return;
        };
        let film_end = self.project.film_duration();
        let end = ((playhead * 1000.0).round() / 1000.0).min(film_end);
        let Some(line) = self.project.script.lines.get(self.line) else {
            return;
        };
        if end <= line.start {
            self.message = Some(format!(
                "Not saved: {id} starts at {}, and its end must come after that. Press ⇧M later in the film.",
                timecode(line.start)
            ));
            return;
        }
        let version = self.version;
        let what = format!("end {end:.3} s");
        if !self.write_field(&id, Field::End(Some(end)), &what, &version, "Try again.") {
            return;
        }
        let Some(idx) = self.project.script.position(&id) else {
            return;
        };
        let overlaps = self.project.script.overlaps(idx, film_end);
        if !overlaps.is_empty() {
            self.message = Some(format!(
                "Saved {id}: {what}. Its slot overlaps the slot of {}; change an end or a start if that is not meant.",
                overlaps.join(" and ")
            ));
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
