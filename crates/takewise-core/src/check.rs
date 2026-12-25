//! The verdict rules: a `checked` event from a take's analysis and transcript.
//!
//! Every finding becomes a reason, in the order of the rules in
//! `docs/design.md` ("Checks"), so the first reason always explains the
//! verdict, and the verdict is the first matching rule's:
//!
//! 1. no speech → `retake` (`no-speech`)
//! 2. clipping → `retake` (`clipping`)
//! 3. missing or extra words → `retake` (`missing-words`, `extra-words`)
//! 4. overrun beyond 0.25 s or early start beyond 0.3 s → `retake`
//!    (`overrun`, `early-start`)
//! 5. transcription failed → `listen` (`words-not-checked`)
//! 6. only substitutions → `listen` (`possible-mishearing`)
//! 7. a sound whisper annotates inside the speech, such as `(coughs)` or
//!    `[Music]` → `listen` (`non-speech-sound`); outside it is dropped
//! 8. speech less than 30 dB above the pre-roll's floor → `listen`
//!    (`background-noise`); skipped when the pre-roll is digital silence
//!    (a gated interface)
//! 9. otherwise `keep`, with no reasons.
//!
//! A take cut from a passage (a piece, see [`crate::passage`]) is spoken in
//! one flow with its neighbours, so rule 4 moves to the passage's edges:
//! overrun is checked only on the last piece and early start only on the
//! first. In their place, after rule 4 and before rule 5:
//!
//! - a piece after the first whose words start more than 1.0 s from its
//!   line's start, in either direction → `listen` (`passage-drift`);
//! - a piece beside a cut that found no pause → `listen`
//!   (`passage-boundary`), since the words there may be split between the
//!   two lines.
//!
//! Tolerances are absolute; a short line is held to the same word rules as a
//! long one.

use crate::ledger::{Checked, Reason, Snapshot, Verdict, Word, WordDiff, WordDiffKind};
use crate::setup::{NOISY_SNR_DB, is_gated};
use crate::speech::Analysis;
use crate::words::{WordRules, align, is_annotation, normalize};

/// Speech may end this long after the slot before it is an overrun.
pub const OVERRUN_TOLERANCE_S: f64 = 0.25;
/// Speech may start this long before the line before it is an early start.
pub const EARLY_START_TOLERANCE_S: f64 = 0.3;
/// Silence at least this long between the energy speech start and the first
/// transcribed word means the sound before it is a breath or a noise, not
/// the first word.
pub const BREATH_GAP_S: f64 = 0.12;
/// The words of a piece after a passage's first may start this far from
/// their line's start, in either direction, before it is drift.
pub const PASSAGE_DRIFT_TOLERANCE_S: f64 = 1.0;
/// A reason names at most this many words, then says how many more.
const NAMED_WORDS: usize = 6;

/// Where a take cut from a passage lies in it, for the timing rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PieceContext {
    /// The passage's first piece: it holds the pre-roll, and only it can
    /// start early.
    pub first: bool,
    /// The passage's last piece: only it can overrun.
    pub last: bool,
    /// Which of the cuts around this piece found no pause, if any.
    pub unpaused: Option<Boundary>,
}

/// The cuts around a piece of a passage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boundary {
    /// The cut between this piece and the line before.
    Before,
    /// The cut between this piece and the next line.
    After,
    Both,
}

impl Boundary {
    /// The boundaries named by whether the cut before and the cut after
    /// are meant.
    pub fn of(before: bool, after: bool) -> Option<Self> {
        match (before, after) {
            (true, true) => Some(Self::Both),
            (true, false) => Some(Self::Before),
            (false, true) => Some(Self::After),
            (false, false) => None,
        }
    }
}

/// What transcription produced for a take.
#[derive(Debug, Clone, PartialEq)]
pub enum Transcript {
    /// Words with times in seconds from the take's first sample.
    Words(Vec<Word>),
    /// Transcription failed or is unavailable; the text says why.
    Failed(String),
}

/// Applies the verdict rules. `line_offset_s` is the film time of the take's
/// first sample minus the line's start (from the `recorded` event), so a time
/// `t` in the take is `line_offset_s + t` in line time. Early start is
/// measured from the energy speech start, unless silence of at least
/// [`BREATH_GAP_S`] lies between it and the first transcribed word (a breath
/// or a noise before the words), then from where the sound resumes after
/// the last such gap (DTW places words late); overrun always from the
/// energy speech end.
/// `speech` and the transcript's times stay in seconds from the take's first
/// sample; `overrun_s` is signed (negative when speech ends inside the slot).
pub fn build_checked(
    snapshot: &Snapshot,
    line_offset_s: f64,
    analysis: &Analysis,
    transcript: &Transcript,
    checker: &str,
) -> Checked {
    build_checked_piece(
        snapshot,
        line_offset_s,
        analysis,
        transcript,
        checker,
        None,
        &WordRules::default(),
    )
}

/// [`build_checked`] for a take that may be a piece of a passage: with
/// `piece`, overrun counts only on the last piece and early start only on
/// the first, a later piece whose words start more than
/// [`PASSAGE_DRIFT_TOLERANCE_S`] from its line's start gets `passage-drift`,
/// and a piece beside a cut without a pause gets `passage-boundary` (both
/// `listen`). `analysis` is then made with the passage's pre-roll floor
/// (see [`crate::speech::analyze_take`]). `rules` is what the project counts
/// as the same word ([`build_checked`] takes a new project's).
pub fn build_checked_piece(
    snapshot: &Snapshot,
    line_offset_s: f64,
    analysis: &Analysis,
    transcript: &Transcript,
    checker: &str,
    piece: Option<PieceContext>,
    rules: &WordRules,
) -> Checked {
    let (heard, sounds) = split_sounds(transcript, analysis.speech);
    let word_diffs = heard
        .as_deref()
        .map(|spoken| align(&normalize(&snapshot.text), spoken, rules))
        .unwrap_or_default();
    let slot = snapshot.end - snapshot.start;
    let overrun_s = analysis.speech.map(|(_, end)| line_offset_s + end - slot);
    let onset = speech_onset(analysis, heard.as_deref());
    let early_s = onset.map(|start| -(line_offset_s + start));

    let mut reasons = Vec::new();
    let mut verdict = None;
    let mut add = |reason: Reason, rule_verdict: Verdict| {
        verdict.get_or_insert(rule_verdict);
        reasons.push(reason);
    };
    if analysis.speech.is_none() {
        add(
            reason("no-speech", "no speech detected".to_owned()),
            Verdict::Retake,
        );
    }
    if analysis.clipped_samples > 0 {
        add(
            reason(
                "clipping",
                format!(
                    "{} samples clipped (peak {:.1} dBFS)",
                    analysis.clipped_samples, analysis.peak_dbfs
                ),
            ),
            Verdict::Retake,
        );
    }
    let missing = named(&word_diffs, WordDiffKind::Missing);
    if let Some(names) = missing {
        add(
            reason("missing-words", format!("missing {names}")),
            Verdict::Retake,
        );
    }
    if let Some(names) = named(&word_diffs, WordDiffKind::Extra) {
        add(
            reason("extra-words", format!("extra {names}")),
            Verdict::Retake,
        );
    }
    for (reason, rule_verdict) in timing_reasons(piece, overrun_s, early_s) {
        add(reason, rule_verdict);
    }
    if let Transcript::Failed(error) = transcript {
        add(words_not_checked(error), Verdict::Listen);
    }
    if let Some(names) = named(&word_diffs, WordDiffKind::Substituted) {
        add(
            reason("possible-mishearing", format!("heard {names}")),
            Verdict::Listen,
        );
    }
    if !sounds.is_empty() {
        add(
            reason(
                "non-speech-sound",
                format!("non-speech sound in the speech: {}", sounds.join(", ")),
            ),
            Verdict::Listen,
        );
    }
    let speech_level_dbfs = analysis.speech_level_dbfs();
    if let Some(noise) = background_noise(analysis, speech_level_dbfs) {
        add(noise, Verdict::Listen);
    }

    Checked {
        snapshot: snapshot.clone(),
        transcript: heard,
        word_diffs,
        speech: analysis.speech,
        speech_onset_s: analysis.speech.and(onset),
        speech_level_dbfs,
        overrun_s,
        peak_dbfs: analysis.peak_dbfs,
        clipped_samples: analysis.clipped_samples,
        noise_floor_dbfs: analysis.noise_floor_dbfs,
        verdict: verdict.unwrap_or(Verdict::Keep),
        reasons,
        checker: checker.to_owned(),
    }
}

/// The timing findings (rule 4), in order: speech ending `overrun_s` past
/// the slot and starting `early_s` before the line, both `retake` beyond
/// their tolerances. Inside a passage the lines run into each other, so of
/// its pieces only the last can overrun and only the first can start early;
/// instead a later piece whose words start more than
/// [`PASSAGE_DRIFT_TOLERANCE_S`] from its line's start, in either direction,
/// and a piece beside a cut that found no pause, are `listen`.
fn timing_reasons(
    piece: Option<PieceContext>,
    overrun_s: Option<f64>,
    early_s: Option<f64>,
) -> Vec<(Reason, Verdict)> {
    let mut found = Vec::new();
    let overrun_counts = piece.is_none_or(|p| p.last);
    let early_counts = piece.is_none_or(|p| p.first);
    if let Some(over) = overrun_s.filter(|&s| overrun_counts && s > OVERRUN_TOLERANCE_S) {
        found.push((
            reason("overrun", format!("speech ends {over:.2} s after the slot")),
            Verdict::Retake,
        ));
    }
    if let Some(early) = early_s.filter(|&s| early_counts && s > EARLY_START_TOLERANCE_S) {
        found.push((
            reason(
                "early-start",
                format!("speech starts {early:.2} s before the line"),
            ),
            Verdict::Retake,
        ));
    }
    let Some(piece) = piece else {
        return found;
    };
    if let Some(early) = early_s.filter(|&s| !piece.first && s.abs() > PASSAGE_DRIFT_TOLERANCE_S) {
        let side = if early > 0.0 { "before" } else { "after" };
        found.push((
            reason(
                "passage-drift",
                format!("started {:.1} s {side} its cue", early.abs()),
            ),
            Verdict::Listen,
        ));
    }
    if let Some(unpaused) = piece.unpaused {
        let boundary = match unpaused {
            Boundary::Both => "either boundary",
            Boundary::Before => "the boundary with the line before",
            Boundary::After => "the boundary with the next line",
        };
        found.push((
            reason(
                "passage-boundary",
                format!("no pause found at {boundary}; the words may be split between lines"),
            ),
            Verdict::Listen,
        ));
    }
    found
}

/// The noise rule: speech at `speech_level_dbfs` less than 30 dB above the
/// pre-roll's floor, unless the pre-roll is digital silence (gated).
fn background_noise(analysis: &Analysis, speech_level_dbfs: Option<f64>) -> Option<Reason> {
    let snr = speech_level_dbfs? - analysis.noise_floor_dbfs;
    (!is_gated(analysis.noise_floor_dbfs) && snr < NOISY_SNR_DB).then(|| {
        reason(
            "background-noise",
            format!("background noise only {snr:.0} dB below your voice"),
        )
    })
}

/// [`build_checked`] for a take whose words were transcribed by an earlier
/// check against the same text, in another slot or by other word rules: the
/// words come from
/// `previous`, and since the sounds whisper annotated are not stored, its
/// `non-speech-sound` finding (rule 7, from the same audio) carries over.
/// `None` when `previous` has no words.
pub fn rebuild_checked(
    snapshot: &Snapshot,
    line_offset_s: f64,
    analysis: &Analysis,
    previous: &Checked,
    checker: &str,
    piece: Option<PieceContext>,
    rules: &WordRules,
) -> Option<Checked> {
    let words = previous.transcript.clone()?;
    let mut rebuilt = build_checked_piece(
        snapshot,
        line_offset_s,
        analysis,
        &Transcript::Words(words),
        checker,
        piece,
        rules,
    );
    if let Some(sound) = previous
        .reasons
        .iter()
        .find(|r| r.code == "non-speech-sound")
    {
        if rebuilt.verdict == Verdict::Keep {
            rebuilt.verdict = Verdict::Listen;
        }
        rebuilt.reasons.push(sound.clone());
    }
    Some(rebuilt)
}

/// When the speech starts, in seconds from the take's first sample, for the
/// early-start rule (see [`build_checked`]) and the export: after a breath
/// or a noise set apart from the first word by a gap.
pub(crate) fn speech_onset(analysis: &Analysis, heard: Option<&[Word]>) -> Option<f64> {
    let first_word = heard.and_then(|words| words.iter().map(|w| w.start).min_by(f64::total_cmp));
    let energy_start = analysis.speech.map(|(start, _)| start);
    match (energy_start, first_word) {
        (Some(energy), Some(word))
            if analysis.frames.longest_silence_s(energy, word) >= BREATH_GAP_S - 1e-9 =>
        {
            // DTW places a word late, so the sound after the gap is the
            // words' onset.
            Some(
                analysis
                    .frames
                    .sound_after_gap(energy, word, BREATH_GAP_S)
                    .unwrap_or(word),
            )
        }
        (Some(energy), _) => Some(energy),
        (None, word) => word,
    }
}

/// The spoken words of a transcript (`None` when it failed) and the sounds
/// whisper annotated inside the speech, quoted, such as `“(coughs)”`; an
/// annotation counts as inside when its middle lies in the speech range.
fn split_sounds(
    transcript: &Transcript,
    speech: Option<(f64, f64)>,
) -> (Option<Vec<Word>>, Vec<String>) {
    let Transcript::Words(words) = transcript else {
        return (None, Vec::new());
    };
    let (sounds, spoken): (Vec<&Word>, Vec<&Word>) =
        words.iter().partition(|w| is_annotation(&w.text));
    let inside = |sound: &&Word| {
        let middle = f64::midpoint(sound.start, sound.end);
        speech.is_some_and(|(start, end)| (start..=end).contains(&middle))
    };
    let sounds = sounds
        .into_iter()
        .filter(inside)
        .map(|sound| format!("“{}”", sound.text))
        .collect();
    (Some(spoken.into_iter().cloned().collect()), sounds)
}

/// The reason of a check whose transcription failed with `error`.
pub(crate) fn words_not_checked(error: &str) -> Reason {
    reason("words-not-checked", format!("words not checked: {error}"))
}

fn reason(code: &str, message: String) -> Reason {
    Reason {
        code: code.to_owned(),
        message,
    }
}

/// The diffs of one kind as quoted words, such as `“a”, “birthday”`, or
/// `“kisses” for “misses”` for substitutions; `None` when there are none.
fn named(diffs: &[WordDiff], kind: WordDiffKind) -> Option<String> {
    let quote = |word: Option<&String>| format!("“{}”", word.map_or("", String::as_str));
    let names: Vec<String> = diffs
        .iter()
        .filter(|d| d.kind == kind)
        .map(|d| match kind {
            WordDiffKind::Missing => quote(d.expected.as_ref()),
            WordDiffKind::Extra => quote(d.heard.as_ref()),
            WordDiffKind::Substituted => format!(
                "{} for {}",
                quote(d.heard.as_ref()),
                quote(d.expected.as_ref())
            ),
        })
        .collect();
    if names.is_empty() {
        return None;
    }
    let shown = names.len().min(NAMED_WORDS);
    let text = names.get(..shown).unwrap_or_default().join(", ");
    Some(match names.len() - shown {
        0 => text,
        more => format!("{text} and {more} more"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::WordDiffKind;
    use crate::speech::Frames;

    const CHECKER: &str = "takewise 0.0.0 whisper ggml-large-v3-turbo.bin";
    const LINE: &str = "Nobody misses a birthday.";
    /// The take starts one second before the line (pre-roll).
    const OFFSET: f64 = -1.0;

    /// A 3 s slot at 10..13 s of film.
    fn snapshot() -> Snapshot {
        Snapshot {
            text: LINE.to_owned(),
            start: 10.0,
            end: 13.0,
        }
    }

    /// Speech from 1.0 s to 3.5 s of the take: 0.0 to 2.5 s of the line.
    fn analysis() -> Analysis {
        voiced(&[(1.0, 3.5)])
    }

    /// Sound in the given ranges of a 5 s take, silence elsewhere; the
    /// speech runs from the first range's start to the last one's end.
    fn voiced(ranges: &[(f64, f64)]) -> Analysis {
        let levels = (0..500)
            .map(|i| {
                let t = f64::from(i) / 100.0 + 0.005;
                if ranges.iter().any(|&(a, b)| (a..b).contains(&t)) {
                    -20.0
                } else {
                    -70.0
                }
            })
            .collect();
        Analysis {
            speech: Some((ranges[0].0, ranges[ranges.len() - 1].1)),
            peak_dbfs: -6.0,
            clipped_samples: 0,
            noise_floor_dbfs: -70.0,
            frames: Frames {
                levels_dbfs: levels,
                threshold_dbfs: -55.0,
                frame_s: 0.01,
            },
        }
    }

    /// `text`'s words spread evenly from `from` to 3.5 s of the take.
    fn words_from(text: &str, from: f64) -> Transcript {
        let words: Vec<&str> = text.split_whitespace().collect();
        let step = (3.5 - from) / words.len() as f64;
        Transcript::Words(
            words
                .iter()
                .enumerate()
                .map(|(i, w)| Word {
                    text: (*w).to_owned(),
                    start: from + i as f64 * step,
                    end: from + (i + 1) as f64 * step,
                    confidence: Some(0.9),
                })
                .collect(),
        )
    }

    fn words(text: &str) -> Transcript {
        words_from(text, 1.0)
    }

    fn check(analysis: &Analysis, transcript: &Transcript) -> Checked {
        build_checked(&snapshot(), OFFSET, analysis, transcript, CHECKER)
    }

    fn codes(checked: &Checked) -> Vec<&str> {
        checked.reasons.iter().map(|r| r.code.as_str()).collect()
    }

    #[test]
    fn rule_no_speech_wins_over_clipping() {
        let analysis = Analysis {
            speech: None,
            clipped_samples: 12,
            ..analysis()
        };
        let checked = check(&analysis, &Transcript::Words(Vec::new()));
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked)[0], "no-speech");
        assert!(codes(&checked).contains(&"clipping"));
        assert_eq!(checked.overrun_s, None);
    }

    #[test]
    fn rule_clipping() {
        let analysis = Analysis {
            clipped_samples: 3,
            peak_dbfs: 0.0,
            ..analysis()
        };
        let checked = check(&analysis, &words(LINE));
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked), ["clipping"]);
        assert!(checked.reasons[0].message.contains('3'));
    }

    #[test]
    fn rule_missing_word() {
        let checked = check(&analysis(), &words("Nobody misses birthday"));
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked), ["missing-words"]);
        assert!(checked.reasons[0].message.contains("“a”"));
        assert_eq!(checked.word_diffs.len(), 1);
        assert_eq!(checked.word_diffs[0].kind, WordDiffKind::Missing);
    }

    #[test]
    fn rule_extra_word() {
        let checked = check(&analysis(), &words("Nobody ever misses a birthday"));
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked), ["extra-words"]);
        assert!(checked.reasons[0].message.contains("“ever”"));
    }

    #[test]
    fn rule_overrun_beyond_quarter_second() {
        // Speech ends at 4.3 s of the take: 3.3 s into a 3 s slot.
        let analysis = Analysis {
            speech: Some((1.0, 4.3)),
            ..analysis()
        };
        let checked = check(&analysis, &words(LINE));
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked), ["overrun"]);
        assert!((checked.overrun_s.unwrap() - 0.3).abs() < 1e-9);
        assert!(checked.reasons[0].message.contains("0.30 s"));
    }

    #[test]
    fn rule_overrun_within_tolerance_keeps() {
        let analysis = Analysis {
            speech: Some((1.0, 4.2)),
            ..analysis()
        };
        let checked = check(&analysis, &words(LINE));
        assert_eq!(checked.verdict, Verdict::Keep);
        assert!((checked.overrun_s.unwrap() - 0.2).abs() < 1e-9);
    }

    #[test]
    fn rule_early_start_from_first_word_not_breath() {
        // A breath starts the energy speech 0.5 s before the line, 250 ms of
        // silence before the words; the first word is on time.
        let analysis = voiced(&[(0.5, 0.7), (0.95, 3.5)]);
        let checked = check(&analysis, &words(LINE));
        assert_eq!(checked.verdict, Verdict::Keep, "{:?}", checked.reasons);

        // Without words, the energy start is all there is.
        let checked = check(&analysis, &Transcript::Failed("no model".to_owned()));
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked), ["early-start", "words-not-checked"]);
        assert!(checked.reasons[0].message.contains("0.50 s"));

        // A first word 0.4 s early is early.
        let checked = check(&analysis, &words_from(LINE, 0.6));
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked), ["early-start"]);
    }

    #[test]
    fn rule_early_start_after_a_breath_from_the_sound_after_the_gap() {
        // A breath, a gap, then the words' sound 0.4 s before the line; DTW
        // places the first word 0.15 s late, at 0.25 s early, which alone
        // would pass. The sound after the gap is the real start.
        let analysis = voiced(&[(0.2, 0.3), (0.6, 3.5)]);
        let checked = check(&analysis, &words_from(LINE, 0.75));
        assert_eq!(checked.verdict, Verdict::Retake, "{:?}", checked.reasons);
        assert_eq!(codes(&checked), ["early-start"]);
        assert!(checked.reasons[0].message.contains("0.40 s"));
        // The check stores that start, so status places the speech as
        // export does.
        assert_eq!(checked.speech, Some((0.2, 3.5)));
        let onset = checked.speech_onset_s.unwrap();
        assert!((onset - 0.6).abs() < 0.011, "{onset}");

        // Two breaths: the sound after the last gap before the words counts.
        let analysis = voiced(&[(0.1, 0.2), (0.4, 0.5), (0.8, 3.5)]);
        let checked = check(&analysis, &words_from(LINE, 0.9));
        assert_eq!(checked.verdict, Verdict::Keep, "{:?}", checked.reasons);
    }

    #[test]
    fn rule_early_start_from_energy_just_before_first_word() {
        // DTW puts a word 0.08 to 0.20 s after its real onset: the energy
        // start 0.5 s early with the first word 0.22 s after it (0.28 s
        // early, within the tolerance on its own) is the real start.
        let analysis = voiced(&[(0.5, 3.5)]);
        let checked = check(&analysis, &words_from(LINE, 0.72));
        assert_eq!(checked.verdict, Verdict::Retake, "{:?}", checked.reasons);
        assert_eq!(codes(&checked), ["early-start"]);
        assert!(checked.reasons[0].message.contains("0.50 s"));
    }

    #[test]
    fn rule_early_start_needs_a_silent_gap_before_the_words() {
        // Sound 0.5 s early with only 100 ms of silence before the words is
        // part of the speech, however late the first word is placed.
        let analysis = voiced(&[(0.5, 0.7), (0.8, 3.5)]);
        let checked = check(&analysis, &words(LINE));
        assert_eq!(checked.verdict, Verdict::Retake, "{:?}", checked.reasons);
        assert_eq!(codes(&checked), ["early-start"]);
        assert!(checked.reasons[0].message.contains("0.50 s"));

        // A click 140 ms before the words is not the start, even when the
        // first word follows within 0.25 s.
        let analysis = voiced(&[(0.5, 0.56), (0.7, 3.5)]);
        let checked = check(&analysis, &words_from(LINE, 0.74));
        assert_eq!(checked.verdict, Verdict::Keep, "{:?}", checked.reasons);
    }

    fn check_piece(analysis: &Analysis, offset: f64, piece: PieceContext) -> Checked {
        build_checked_piece(
            &snapshot(),
            offset,
            analysis,
            &words(LINE),
            CHECKER,
            Some(piece),
            &WordRules::default(),
        )
    }

    const INTERIOR: PieceContext = PieceContext {
        first: false,
        last: false,
        unpaused: None,
    };

    #[test]
    fn inside_a_passage_overrun_and_early_start_move_to_its_edges() {
        // Speech from 0.5 s before the line to 0.4 s past its 3 s slot.
        let analysis = voiced(&[(1.0, 4.9)]);
        let offset = -1.5;
        let alone = build_checked(&snapshot(), offset, &analysis, &words(LINE), CHECKER);
        assert_eq!(codes(&alone), ["overrun", "early-start"]);

        let inside = check_piece(&analysis, offset, INTERIOR);
        assert_eq!(inside.verdict, Verdict::Keep, "{:?}", inside.reasons);
        assert_eq!(codes(&inside), [""; 0]);
        assert!(
            (inside.overrun_s.unwrap() - 0.4).abs() < 1e-9,
            "still measured"
        );

        let first = PieceContext {
            first: true,
            ..INTERIOR
        };
        assert_eq!(
            codes(&check_piece(&analysis, offset, first)),
            ["early-start"]
        );
        let last = PieceContext {
            last: true,
            ..INTERIOR
        };
        let checked = check_piece(&analysis, offset, last);
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked), ["overrun"]);
        // A passage of one piece is checked like a take of its own.
        let only = PieceContext {
            first: true,
            last: true,
            ..INTERIOR
        };
        assert_eq!(
            codes(&check_piece(&analysis, offset, only)),
            ["overrun", "early-start"]
        );
    }

    #[test]
    fn a_later_piece_far_from_its_cue_is_drift() {
        // Speech starts 1.0 s into the take.
        let analysis = analysis();
        let early = check_piece(&analysis, -2.4, INTERIOR);
        assert_eq!(early.verdict, Verdict::Listen);
        assert_eq!(codes(&early), ["passage-drift"]);
        assert_eq!(early.reasons[0].message, "started 1.4 s before its cue");
        let late = check_piece(&analysis, 0.4, INTERIOR);
        assert_eq!(codes(&late), ["passage-drift"]);
        assert_eq!(late.reasons[0].message, "started 1.4 s after its cue");
        // Up to a second either way is the narrator's own pace.
        for offset in [-1.9, -0.1] {
            let near = check_piece(&analysis, offset, INTERIOR);
            assert_eq!(near.verdict, Verdict::Keep, "{offset}: {:?}", near.reasons);
        }
        // The first piece starts early instead; it never drifts.
        let first = PieceContext {
            first: true,
            ..INTERIOR
        };
        assert_eq!(codes(&check_piece(&analysis, -2.4, first)), ["early-start"]);
    }

    #[test]
    fn a_cut_without_a_pause_flags_both_its_pieces() {
        let before = PieceContext {
            unpaused: Boundary::of(false, true),
            ..INTERIOR
        };
        let checked = check_piece(&analysis(), OFFSET, before);
        assert_eq!(checked.verdict, Verdict::Listen);
        assert_eq!(codes(&checked), ["passage-boundary"]);
        assert_eq!(
            checked.reasons[0].message,
            "no pause found at the boundary with the next line; the words may be split between lines"
        );
        let after = PieceContext {
            unpaused: Boundary::of(true, false),
            ..INTERIOR
        };
        let checked = check_piece(&analysis(), OFFSET, after);
        assert!(
            checked.reasons[0]
                .message
                .starts_with("no pause found at the boundary with the line before;"),
            "{:?}",
            checked.reasons
        );
        // Words still decide first: a word lost at the boundary is a retake,
        // and the boundary explains it.
        let both = PieceContext {
            unpaused: Boundary::of(true, true),
            ..INTERIOR
        };
        let checked = build_checked_piece(
            &snapshot(),
            OFFSET,
            &analysis(),
            &words("Nobody misses a"),
            CHECKER,
            Some(both),
            &WordRules::default(),
        );
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked), ["missing-words", "passage-boundary"]);
        assert!(checked.reasons[1].message.contains("either boundary"));
    }

    #[test]
    fn rule_failed_transcription_listens() {
        let checked = check(
            &analysis(),
            &Transcript::Failed("whisper-cli not found".to_owned()),
        );
        assert_eq!(checked.verdict, Verdict::Listen);
        assert_eq!(codes(&checked), ["words-not-checked"]);
        assert!(checked.reasons[0].message.contains("whisper-cli not found"));
        assert_eq!(checked.transcript, None);
        assert_eq!(checked.word_diffs, []);
    }

    #[test]
    fn rule_only_substitutions_listen() {
        let checked = check(&analysis(), &words("Nobody kisses a birthday"));
        assert_eq!(checked.verdict, Verdict::Listen);
        assert_eq!(codes(&checked), ["possible-mishearing"]);
        assert!(checked.reasons[0].message.contains("“kisses”"));
        assert!(checked.reasons[0].message.contains("“misses”"));
    }

    #[test]
    fn rule_keep() {
        let transcript = words("Nobody misses a birthday.");
        let checked = check(&analysis(), &transcript);
        assert_eq!(checked.verdict, Verdict::Keep);
        assert_eq!(checked.reasons, []);
        assert_eq!(checked.word_diffs, []);
        assert_eq!(checked.snapshot, snapshot());
        assert_eq!(checked.speech, Some((1.0, 3.5)));
        assert!((checked.overrun_s.unwrap() + 0.5).abs() < 1e-9);
        assert_eq!(checked.peak_dbfs, -6.0);
        assert_eq!(checked.noise_floor_dbfs, -70.0);
        assert_eq!(checked.checker, CHECKER);
        let Transcript::Words(heard) = transcript else {
            unreachable!()
        };
        assert_eq!(checked.transcript, Some(heard));
    }

    /// Words with a time each: (text, start, end) in seconds of the take.
    fn timed(words: &[(&str, f64, f64)]) -> Transcript {
        Transcript::Words(
            words
                .iter()
                .map(|&(text, start, end)| Word {
                    text: text.to_owned(),
                    start,
                    end,
                    confidence: Some(0.9),
                })
                .collect(),
        )
    }

    #[test]
    fn non_speech_sound_inside_the_speech_listens() {
        let transcript = timed(&[
            ("Nobody", 1.0, 1.5),
            ("(coughs)", 1.5, 2.0),
            ("misses", 2.0, 2.5),
            ("a", 2.5, 2.8),
            ("birthday.", 2.8, 3.5),
        ]);
        let checked = check(&analysis(), &transcript);
        assert_eq!(checked.verdict, Verdict::Listen);
        assert_eq!(codes(&checked), ["non-speech-sound"]);
        assert!(
            checked.reasons[0].message.contains("“(coughs)”"),
            "{:?}",
            checked.reasons
        );
        assert_eq!(checked.word_diffs, []);
        let heard: Vec<&str> = checked
            .transcript
            .iter()
            .flatten()
            .map(|w| w.text.as_str())
            .collect();
        assert_eq!(heard, ["Nobody", "misses", "a", "birthday."]);

        // Outside the speech an annotation is dropped.
        let transcript = timed(&[
            ("[BLANK_AUDIO]", 0.0, 0.9),
            ("Nobody", 1.0, 1.5),
            ("misses", 2.0, 2.5),
            ("a", 2.5, 2.8),
            ("birthday.", 2.8, 3.5),
            ("[Music]", 3.6, 4.5),
        ]);
        let checked = check(&analysis(), &transcript);
        assert_eq!(checked.verdict, Verdict::Keep, "{:?}", checked.reasons);
        assert_eq!(checked.transcript.map(|w| w.len()), Some(4));
    }

    #[test]
    fn noise_rule_listens_below_30_db() {
        // Speech at −20 dBFS over a pre-roll floor of −45 dBFS: 25 dB.
        let noisy = Analysis {
            noise_floor_dbfs: -45.0,
            ..analysis()
        };
        let checked = check(&noisy, &words(LINE));
        assert_eq!(checked.verdict, Verdict::Listen);
        assert_eq!(codes(&checked), ["background-noise"]);
        assert_eq!(
            checked.reasons[0].message,
            "background noise only 25 dB below your voice"
        );
        let level = checked.speech_level_dbfs.unwrap();
        assert!((level + 20.0).abs() < 1e-9, "{level}");

        // 35 dB is enough.
        let quieter = Analysis {
            noise_floor_dbfs: -55.0,
            ..analysis()
        };
        assert_eq!(check(&quieter, &words(LINE)).verdict, Verdict::Keep);
    }

    #[test]
    fn noise_rule_order_after_sound_rule() {
        let noisy = Analysis {
            noise_floor_dbfs: -45.0,
            ..analysis()
        };
        let coughed = timed(&[
            ("Nobody", 1.0, 1.5),
            ("(coughs)", 1.5, 2.0),
            ("misses", 2.0, 2.5),
            ("a", 2.5, 2.8),
            ("birthday.", 2.8, 3.5),
        ]);
        let checked = check(&noisy, &coughed);
        assert_eq!(checked.verdict, Verdict::Listen);
        assert_eq!(codes(&checked), ["non-speech-sound", "background-noise"]);

        // A retake rule still wins; the noise is named after it.
        let checked = check(&noisy, &words("Nobody misses birthday"));
        assert_eq!(checked.verdict, Verdict::Retake);
        assert_eq!(codes(&checked), ["missing-words", "background-noise"]);
    }

    #[test]
    fn gated_preroll_skips_the_noise_rule() {
        // Digital silence between words: no floor to compare against.
        let gated = Analysis {
            noise_floor_dbfs: crate::speech::SILENCE_DBFS,
            ..voiced(&[(1.0, 3.5)])
        };
        let checked = check(&gated, &words(LINE));
        assert_eq!(checked.verdict, Verdict::Keep, "{:?}", checked.reasons);
    }

    #[test]
    fn compound_join_listens() {
        let checked = build_checked(
            &Snapshot {
                text: "Everyone looked at it.".to_owned(),
                ..snapshot()
            },
            OFFSET,
            &analysis(),
            &words("Every one looked at it."),
            CHECKER,
        );
        assert_eq!(checked.verdict, Verdict::Listen);
        assert_eq!(codes(&checked), ["possible-mishearing"]);
        assert!(
            checked.reasons[0]
                .message
                .contains("“every one” for “everyone”"),
            "{:?}",
            checked.reasons
        );
    }

    #[test]
    fn short_line_single_substitution_listens() {
        let checked = check(&analysis(), &words("Nobody misses a birthdays"));
        assert_eq!(checked.verdict, Verdict::Listen);
        let checked = check(&analysis(), &words("Nobody misses birthday"));
        assert_eq!(checked.verdict, Verdict::Retake);
    }
}
