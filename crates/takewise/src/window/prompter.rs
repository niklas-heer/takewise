//! The prompter: film time, the slot running out, the input meter, the
//! current line large with the pace guide filling it, the next line dimmed,
//! and any message or reason recording is blocked.
//!
//! During a passage take a row above the current line holds the line just
//! read for a moment after the prompter moved on, so a reader who runs a
//! little late can finish it. The row is kept, empty, for the whole take,
//! so the current line never moves while it is read.
//!
//! Up to three rows of the line show at full size. A longer line scrolls
//! smoothly so the row with the pace fill's current word stays in the
//! middle; the first and last rows hold still, and a retake starts from the
//! top.

use gpui_kit::base::input::{Input, InputState};
use gpui_kit::{
    AnyElement, Entity, HighlightStyle, IntoElement, ParentElement as _, Styled as _, StyledText,
    TextLayout, div, prelude::FluentBuilder as _, px, relative, rgb,
};
use takewise_core::{Cue, pace_fill};

use super::compose::NO_LINES;
use super::{colors, meter};

/// Rows of the current line shown at full size.
pub const VISIBLE_ROWS: usize = 3;
/// The current line's row height in pixels.
const ROW_PX: f32 = 44.0;
/// The height of the message row under the prompter, kept when empty.
const MESSAGE_ROW_PX: f32 = 20.0;
/// The height of the row for the line just read, during a passage take.
const PASSED_ROW_PX: f32 = 24.0;
/// How long one scroll step eases.
pub const SCROLL_S: f64 = 0.2;

/// How many rows to scroll a line of `rows` rows shown `visible` rows at a
/// time, so that `row_of_current` sits on the middle row: none while the
/// current word is in the first rows, at most `rows - visible` once it
/// reaches the last ones.
pub fn scroll_offset(row_of_current: usize, rows: usize, visible: usize) -> f32 {
    if rows <= visible || visible == 0 {
        return 0.0;
    }
    let middle = (visible - 1) / 2;
    #[allow(clippy::cast_precision_loss)]
    let offset = row_of_current.saturating_sub(middle).min(rows - visible) as f32;
    offset
}

/// The scroll position, easing between targets.
#[derive(Debug, Default, Clone, Copy)]
pub struct Scroll {
    from: f32,
    to: f32,
    started_s: f64,
}

impl Scroll {
    /// The offset in rows at host time `now`.
    pub fn at(&self, now: f64) -> f32 {
        let t = ((now - self.started_s) / SCROLL_S).clamp(0.0, 1.0);
        // Ease out (cubic).
        #[allow(clippy::cast_possible_truncation)]
        let eased = (1.0 - (1.0 - t).powi(3)) as f32;
        self.from + (self.to - self.from) * eased
    }

    /// Eases toward `target` from where the scroll is now. With `forward`
    /// (during a take) it never moves back.
    pub fn aim(&mut self, target: f32, now: f64, forward: bool) {
        let target = if forward { target.max(self.to) } else { target };
        if (target - self.to).abs() > f32::EPSILON {
            self.from = self.at(now);
            self.to = target;
            self.started_s = now;
        }
    }

    /// Back to the top at once (a new take or another line).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The row of the line's laid-out text that holds the character at
/// `byte` (the last one filled), and how many rows there are; `None` until
/// the text has been laid out.
pub fn current_row(layout: &TextLayout, text: &str, filled: usize) -> Option<(usize, usize)> {
    let last = text[..filled.min(text.len())]
        .char_indices()
        .last()
        .map_or(0, |(i, _)| i);
    let line_height = f32::from(layout.line_height());
    if line_height <= 0.0 {
        return None;
    }
    let bounds = layout.bounds();
    let position = layout.position_for_index(last)?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let row = ((f32::from(position.y - bounds.top()) / line_height)
        .floor()
        .max(0.0)) as usize;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let rows = ((f32::from(bounds.size.height) / line_height)
        .round()
        .max(1.0)) as usize;
    Some((row, rows.max(row + 1)))
}

/// The byte index in the reading's text up to which the pace guide has
/// filled it at film time `film_s`.
pub fn filled_bytes(reading: Reading<'_>, film_s: f64) -> usize {
    let chars = pace_fill(reading.text, reading.start, reading.end, film_s);
    byte_index(reading.text, chars)
}

/// The row above the current line for the line just read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passed<'a> {
    /// No row: no passage take runs.
    Off,
    /// The row is kept, empty, during a passage take.
    Empty,
    /// The line just read, shown in the row.
    Line(&'a str),
}

/// The line to read and its slot.
#[derive(Debug, Clone, Copy)]
pub struct Reading<'a> {
    pub text: &'a str,
    pub start: f64,
    pub end: f64,
}

pub struct Prompter<'a> {
    pub film_s: f64,
    /// The line as a take started with it while it records, else the
    /// current line.
    pub reading: Option<Reading<'a>>,
    /// The line's special words with how they are said.
    pub pronounce: Vec<Cue>,
    pub note: Option<&'a str>,
    pub next: Option<&'a str>,
    /// The row above the current line for the line just read.
    pub passed: Passed<'a>,
    /// The input level and the held peak in dBFS.
    pub level_dbfs: Option<f64>,
    pub hold_dbfs: Option<f64>,
    pub near_clip: bool,
    pub recording: bool,
    pub blocked: Option<&'a str>,
    pub message: Option<&'a str>,
    pub editor: Option<&'a Entity<InputState>>,
    /// Where the line being written in `editor` starts, when it is a new
    /// one (W).
    pub new_line_at: Option<f64>,
    /// How many rows the current line is scrolled.
    pub scroll_rows: f32,
}

/// `m:ss.s`; negative times (before the film) get a minus sign.
pub fn timecode(secs: f64) -> String {
    let sign = if secs < 0.0 { "-" } else { "" };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let tenths = (secs.abs() * 10.0).round() as u64;
    format!(
        "{sign}{}:{:02}.{}",
        tenths / 600,
        (tenths / 10) % 60,
        tenths % 10
    )
}

/// What stands above the field while a new line is written (W).
pub fn new_line_label(start: f64) -> String {
    format!(
        "New line at {} · Enter saves · Esc cancels",
        timecode(start)
    )
}

/// The byte index after the first `chars` characters of `text`.
fn byte_index(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(i, _)| i)
}

fn bar(fraction: f64, width: f32, color: u32) -> AnyElement {
    #[allow(clippy::cast_possible_truncation)]
    let fill = fraction.clamp(0.0, 1.0) as f32;
    let mut bar = div();
    // In a narrow window this bar gives way before anything beside it.
    bar.style().flex_shrink = Some(400.);
    bar.w(px(width))
        .h(px(8.))
        .rounded(px(4.))
        .bg(rgb(colors::SELECTED))
        .child(
            div()
                .h_full()
                .w(relative(fill))
                .rounded(px(4.))
                .bg(rgb(color)),
        )
        .into_any_element()
}

impl Prompter<'_> {
    /// Film time, the slot bar and the level meter.
    fn status(&self) -> AnyElement {
        let slot = self.reading.map(|line| {
            let span = line.end - line.start;
            let progress = if span > 0.0 {
                (self.film_s - line.start) / span
            } else {
                0.0
            };
            (span, progress)
        });
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(14.))
            .text_size(px(15.))
            .text_color(rgb(colors::DIM))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(if self.recording {
                        colors::RECORD
                    } else {
                        colors::TEXT
                    }))
                    .child(timecode(self.film_s)),
            )
            .when_some(slot, |el, (span, progress)| {
                el.child(bar(progress, 260., colors::ACCENT))
                    .child(div().flex_none().child(format!("slot {span:.1} s")))
            })
            .child(div().flex_1())
            .child(meter::main_meter(
                self.level_dbfs,
                self.hold_dbfs,
                self.near_clip,
            ))
            .into_any_element()
    }

    /// Why nothing can be recorded. A script without lines is where a
    /// project begins, so that is said as the next step, and not at all
    /// once the first line is being written.
    fn blocked_note(&self, why: &str) -> Option<gpui_kit::Div> {
        let note = div()
            .px(px(12.))
            .py(px(8.))
            .rounded(px(6.))
            .text_size(px(15.));
        if why != NO_LINES {
            return Some(
                note.bg(rgb(0x003a_1517))
                    .text_color(rgb(colors::RECORD))
                    .child(format!("Recording is off. {why}")),
            );
        }
        self.new_line_at.is_none().then(|| {
            note.bg(rgb(colors::SELECTED))
                .text_color(rgb(colors::TEXT))
                .child(why.to_owned())
        })
    }

    /// The prompter, and the layout of the current line's text (read on
    /// the next frame to find the row of the current word).
    pub fn render(self) -> (AnyElement, Option<TextLayout>) {
        let status = self.status();
        let (filled, text) = self.reading.map_or((0, String::new()), |line| {
            (filled_bytes(line, self.film_s), line.text.to_owned())
        });
        let mut layout = None;

        let current = if let Some(editor) = self.editor {
            let field = div()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(colors::ACCENT))
                .text_size(px(30.))
                .child(Input::new(editor));
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(self.new_line_at.map(|start| {
                    div()
                        .text_size(px(15.))
                        .text_color(rgb(colors::ACCENT))
                        .child(new_line_label(start))
                }))
                .child(field)
                .into_any_element()
        } else {
            let styled = StyledText::new(text).with_highlights([(
                0..filled,
                HighlightStyle {
                    color: Some(rgb(colors::TEXT).into()),
                    ..HighlightStyle::default()
                },
            )]);
            layout = Some(styled.layout().clone());
            #[allow(clippy::cast_precision_loss)]
            let window_px = ROW_PX * VISIBLE_ROWS as f32;
            div()
                .max_h(px(window_px))
                .overflow_hidden()
                .child(
                    div()
                        .relative()
                        .top(px(-self.scroll_rows * ROW_PX))
                        .text_size(px(34.))
                        .line_height(px(ROW_PX))
                        .text_color(rgb(colors::FAINT))
                        .child(styled),
                )
                .into_any_element()
        };

        let element = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(28.))
            .py(px(18.))
            .min_h(px(250.))
            .child(status)
            .children(self.blocked.and_then(|why| self.blocked_note(why)))
            .child(with_passed(current, self.passed))
            .children(pronunciations(&self.pronounce))
            .when_some(self.note, |el, note| {
                el.child(
                    div()
                        .text_size(px(15.))
                        .italic()
                        .text_color(rgb(colors::DIM))
                        .child(note.to_owned()),
                )
            })
            .when_some(self.next, |el, next| {
                el.child(
                    div()
                        .text_size(px(18.))
                        .text_color(rgb(colors::FAINT))
                        .child(format!("next: {next}")),
                )
            })
            // The message's row is kept when there is none, so the film
            // above does not shrink when a message appears.
            .child(
                div()
                    .min_h(px(MESSAGE_ROW_PX))
                    .line_height(px(MESSAGE_ROW_PX))
                    .text_size(px(14.))
                    .text_color(rgb(colors::WARN))
                    .children(self.message.map(str::to_owned)),
            )
            .into_any_element();
        (element, layout)
    }
}

/// "Knysna NIZE-nuh": the line's special words with how they are said, in
/// one row that wraps; nothing for a line without any.
fn pronunciations(cues: &[Cue]) -> Option<AnyElement> {
    if cues.is_empty() {
        return None;
    }
    let words = cues.iter().map(|cue| {
        div()
            .flex()
            .gap(px(8.))
            .child(div().text_color(rgb(colors::DIM)).child(cue.word.clone()))
            .children(
                cue.how
                    .say
                    .as_ref()
                    .map(|say| div().text_color(rgb(colors::ACCENT)).child(say.clone())),
            )
    });
    Some(
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(24.))
            .text_size(px(18.))
            .children(words)
            .child(div().text_color(rgb(colors::FAINT)).child("S to hear"))
            .into_any_element(),
    )
}

/// The current line, with the row for the line just read above it during
/// a passage take: one dimmed row, cut short with an ellipsis.
fn with_passed(current: AnyElement, passed: Passed<'_>) -> AnyElement {
    let text = match passed {
        Passed::Off => return current,
        Passed::Empty => None,
        Passed::Line(text) => Some(text.to_owned()),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .h(px(PASSED_ROW_PX))
                .line_height(px(PASSED_ROW_PX))
                .text_size(px(18.))
                .text_color(rgb(colors::FAINT))
                .truncate()
                .children(text),
        )
        .child(current)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecode_formats_minutes_seconds_tenths() {
        assert_eq!(timecode(0.0), "0:00.0");
        assert_eq!(timecode(5.24), "0:05.2");
        assert_eq!(timecode(65.0), "1:05.0");
        assert_eq!(timecode(-1.5), "-0:01.5");
    }

    #[test]
    fn scroll_is_monotonic() {
        let offsets: Vec<f32> = (0..5).map(|row| scroll_offset(row, 5, 3)).collect();
        assert_eq!(offsets, [0.0, 0.0, 1.0, 2.0, 2.0]);
        assert!(offsets.windows(2).all(|w| w[1] >= w[0]));
        // The eased position never goes back while the targets rise.
        let mut scroll = Scroll::default();
        let mut last = 0.0;
        for (i, target) in offsets.iter().enumerate() {
            let at = i as f64 * 0.1;
            scroll.aim(*target, at, true);
            for step in 0..10 {
                let now = at + f64::from(step) * 0.01;
                let value = scroll.at(now);
                assert!(value >= last - 1e-6, "went back from {last} to {value}");
                last = value;
            }
        }
        // During a take a lower target (a relayout) does not pull it back.
        scroll.aim(0.0, 1.0, true);
        assert!((scroll.at(2.0) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn first_rows_hold_still() {
        assert!(scroll_offset(0, 5, 3).abs() < f32::EPSILON);
        assert!(scroll_offset(1, 5, 3).abs() < f32::EPSILON);
        // Three rows or fewer never scroll.
        for row in 0..3 {
            assert!(scroll_offset(row, 3, 3).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn last_rows_hold_still() {
        assert!((scroll_offset(3, 5, 3) - 2.0).abs() < f32::EPSILON);
        assert!((scroll_offset(4, 5, 3) - 2.0).abs() < f32::EPSILON);
        assert!((scroll_offset(9, 5, 3) - 2.0).abs() < f32::EPSILON);
    }

    #[test]
    fn retake_resets_scroll() {
        let mut scroll = Scroll::default();
        scroll.aim(2.0, 10.0, true);
        assert!((scroll.at(10.0 + SCROLL_S) - 2.0).abs() < 1e-6);
        assert!(scroll.at(10.0 + SCROLL_S / 2.0) < 2.0, "it eases");
        scroll.reset();
        assert!(
            scroll.at(11.0).abs() < f32::EPSILON,
            "back to the top at once"
        );
    }

    #[test]
    fn byte_index_counts_characters() {
        assert_eq!(byte_index("héllo", 2), 3);
        assert_eq!(byte_index("abc", 10), 3);
    }
}
