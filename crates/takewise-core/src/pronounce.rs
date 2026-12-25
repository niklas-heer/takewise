//! How the script's special words are said: the `[pronounce]` table of
//! `project.toml` gives a name or a foreign word a respelling to read
//! (`NIZE-nuh` for Knysna), a language whose voice reads it, or a recording.
//! The window shows the ones in the current line and speaks them on
//! request, and the checks accept them as names (see
//! [`crate::words::WordRules`]).
//!
//! ```toml
//! [pronounce]
//! Knysna = "NIZE-nuh"
//! Schnapsidee = { voice = "de" }
//! "De Nuy" = { say = "duh NAY", audio = "names/de-nuy.wav" }
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::takes::{read_take_wav, write_take_wav};
use crate::whisper::{run_tool_captured, run_tool_stderr, tool_command};

/// macOS's speech and audio converter, on every Mac.
const SAY: &str = "/usr/bin/say";
const AFCONVERT: &str = "/usr/bin/afconvert";
const TOOL_TIMEOUT: Duration = Duration::from_secs(20);
/// What the spoken words are written at, as the takes are.
const RATE: u32 = 48_000;
/// The silence between two spoken words.
const GAP_S: f64 = 0.5;
/// The language that reads a respelling.
const RESPELLING_VOICE: &str = "en";

/// The `[pronounce]` table: each word or phrase as the script writes it.
pub type Pronunciations = BTreeMap<String, Pronunciation>;

/// How one word is said; a plain string in `project.toml` is `say`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Written", into = "Written")]
pub struct Pronunciation {
    /// A respelling to read, the stressed part in capitals: `NIZE-nuh`.
    pub say: Option<String>,
    /// The language whose voice reads the word as written, such as `de` or
    /// `pt-PT`; without it an English voice reads `say`.
    pub voice: Option<String>,
    /// A recording of the word, relative to the project or absolute.
    pub audio: Option<PathBuf>,
}

/// The two ways `project.toml` writes a [`Pronunciation`].
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Written {
    Say(String),
    Full {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        say: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio: Option<PathBuf>,
    },
}

impl From<Written> for Pronunciation {
    fn from(written: Written) -> Self {
        match written {
            Written::Say(say) => Pronunciation {
                say: Some(say),
                ..Pronunciation::default()
            },
            Written::Full { say, voice, audio } => Pronunciation { say, voice, audio },
        }
    }
}

impl From<Pronunciation> for Written {
    fn from(how: Pronunciation) -> Self {
        match how {
            Pronunciation {
                say: Some(say),
                voice: None,
                audio: None,
            } => Written::Say(say),
            Pronunciation { say, voice, audio } => Written::Full { say, voice, audio },
        }
    }
}

/// A word of a line with how it is said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    /// The word as `[pronounce]` has it.
    pub word: String,
    pub how: Pronunciation,
}

/// Always an object with every field: a [`Pronunciation`] itself may be
/// written as a plain string, which cannot be flattened into one.
impl Serialize for Cue {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut cue = serializer.serialize_struct("Cue", 4)?;
        cue.serialize_field("word", &self.word)?;
        cue.serialize_field("say", &self.how.say)?;
        cue.serialize_field("voice", &self.how.voice)?;
        cue.serialize_field("audio", &self.how.audio)?;
        cue.end()
    }
}

/// The words of `text` that `table` says how to say, in the order they come,
/// each once. Case does not matter, a word is found in its possessive
/// ("Dias's"), and of two that overlap the longer counts ("Bartolomeu Dias"
/// over "Dias").
pub fn cues(text: &str, table: &Pronunciations) -> Vec<Cue> {
    let text = fold(text);
    let mut words: Vec<(&String, Vec<char>)> =
        table.keys().map(|word| (word, fold(word))).collect();
    words.sort_by_key(|(_, chars)| std::cmp::Reverse(chars.len()));
    let mut taken = vec![false; text.len()];
    let mut found: Vec<(usize, &String)> = Vec::new();
    for (word, chars) in &words {
        if chars.is_empty() {
            continue;
        }
        let mut first = None;
        for at in 0..(text.len() + 1).saturating_sub(chars.len()) {
            let end = at + chars.len();
            let apart = |c: Option<&char>| c.is_none_or(|c| !c.is_alphanumeric());
            let before = at.checked_sub(1).and_then(|before| text.get(before));
            if text[at..end] == chars[..]
                && apart(before)
                && apart(text.get(end))
                && !taken[at..end].contains(&true)
            {
                taken[at..end].fill(true);
                first.get_or_insert(at);
            }
        }
        found.extend(first.map(|at| (at, *word)));
    }
    found.sort_unstable();
    found
        .into_iter()
        .filter_map(|(_, word)| {
            Some(Cue {
                word: word.clone(),
                how: table.get(word)?.clone(),
            })
        })
        .collect()
}

/// Lowercase characters, one for one, with one kind of apostrophe.
fn fold(text: &str) -> Vec<char> {
    text.trim()
        .chars()
        .map(|c| match c {
            '\u{2019}' | '\u{02bc}' => '\'',
            c => c.to_lowercase().next().unwrap_or(c),
        })
        .collect()
}

/// Speaks `cues` one after another into a 48 kHz mono WAV at `out`: each by
/// its recording, else by a macOS voice that reads the word in its language
/// or its respelling in English. Returns how long it is, in seconds. Takes
/// about a second per word that a voice reads.
pub fn speak(dir: &Path, cues: &[Cue], out: &Path) -> Result<f64> {
    let tmp = tempfile::Builder::new()
        .prefix("takewise-say-")
        .tempdir()
        .map_err(|err| Error::Voice(format!("no temporary folder: {err}")))?;
    let mut voices = None;
    let mut samples: Vec<i32> = Vec::new();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let gap = (GAP_S * f64::from(RATE)) as usize;
    for (n, cue) in cues.iter().enumerate() {
        let spoken = tmp.path().join(format!("{n}.aiff"));
        let source = if let Some(audio) = &cue.how.audio {
            dir.join(audio)
        } else {
            let (text, language) = match (&cue.how.voice, &cue.how.say) {
                (Some(language), _) => (cue.word.clone(), language.as_str()),
                // In capitals a voice spells syllables out: "N-I-Z-E".
                (None, Some(say)) => (say.to_lowercase(), RESPELLING_VOICE),
                (None, None) => (cue.word.clone(), RESPELLING_VOICE),
            };
            let voices = match &voices {
                Some(voices) => voices,
                None => voices.insert(installed_voices()?),
            };
            let voice = pick_voice(voices, language).ok_or_else(|| {
                Error::Voice(format!(
                    "no voice for {language:?} is installed; add one in System Settings › Accessibility › Spoken Content"
                ))
            })?;
            let mut command = tool_command(Path::new(SAY));
            command.args(["-v", &voice.name, "-o"]).arg(&spoken);
            // "--": a word is never an option.
            command.arg("--").arg(&text);
            run_tool_stderr(&mut command, Path::new(SAY), TOOL_TIMEOUT).map_err(Error::Voice)?;
            spoken
        };
        let wav = tmp.path().join(format!("{n}.wav"));
        let mut command = tool_command(Path::new(AFCONVERT));
        command
            .args(["-f", "WAVE", "-d", &format!("LEI24@{RATE}"), "-c", "1"])
            .arg(&source)
            .arg(&wav);
        run_tool_stderr(&mut command, Path::new(AFCONVERT), TOOL_TIMEOUT)
            .map_err(|err| Error::Voice(format!("{}: {err}", source.display())))?;
        if n > 0 {
            samples.resize(samples.len() + gap, 0);
        }
        samples.extend(read_take_wav(&wav)?.0);
    }
    write_take_wav(out, &samples, RATE)?;
    Ok(samples.len() as f64 / f64::from(RATE))
}

/// A voice macOS has: its name and its language, such as `en_GB`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Voice {
    name: String,
    language: String,
}

fn installed_voices() -> Result<Vec<Voice>> {
    let mut command = tool_command(Path::new(SAY));
    command.args(["-v", "?"]);
    let (listed, _) = run_tool_captured(&mut command, Path::new(SAY), TOOL_TIMEOUT, true)
        .map_err(|err| Error::Voice(err.into_message()))?;
    Ok(parse_voices(&String::from_utf8_lossy(&listed)))
}

/// `say -v ?` lists `Anna (Premium)      de_DE    # Hallo! …`.
fn parse_voices(listed: &str) -> Vec<Voice> {
    listed
        .lines()
        .filter_map(|line| {
            let (name, language) = line.split('#').next()?.trim_end().rsplit_once(' ')?;
            Some(Voice {
                name: name.trim().to_owned(),
                language: language.to_owned(),
            })
        })
        .collect()
}

/// macOS's plain voices, by name; its other small ones are jokes ("Bubbles")
/// or robotic.
const PLAIN: [&str; 14] = [
    "Samantha", "Daniel", "Karen", "Moira", "Tessa", "Anna", "Thomas", "Amélie", "Alice", "Mónica",
    "Joana", "Luciana", "Xander", "Ellen",
];

/// The best voice for `language` (`de`, `de-DE` or `de_DE`): the exact
/// region before another, then a downloaded premium or enhanced voice, then
/// a plain one.
fn pick_voice<'a>(voices: &'a [Voice], language: &str) -> Option<&'a Voice> {
    let wanted = language.replace('-', "_").to_lowercase();
    let base = |language: &str| language.split('_').next().unwrap_or("").to_owned();
    voices
        .iter()
        .filter(|voice| base(&voice.language.to_lowercase()) == base(&wanted))
        .min_by_key(|voice| {
            let quality = if voice.name.contains("Premium") {
                0
            } else if voice.name.contains("Enhanced") || voice.name.contains("Erweitert") {
                1
            } else if PLAIN.iter().any(|plain| voice.name.starts_with(plain)) {
                2
            } else {
                3
            };
            let elsewhere = wanted.contains('_') && voice.language.to_lowercase() != wanted;
            (elsewhere, quality)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(toml: &str) -> Pronunciations {
        toml::from_str(toml).unwrap()
    }

    fn words(text: &str, table: &Pronunciations) -> Vec<String> {
        cues(text, table).into_iter().map(|cue| cue.word).collect()
    }

    #[test]
    fn a_string_is_the_respelling_and_a_table_says_more() {
        let table = table(
            "Knysna = \"NIZE-nuh\"\n\"TÜV\" = { voice = \"de\" }\n\"De Nuy\" = { say = \"duh NAY\", audio = \"names/a.wav\" }\n",
        );
        assert_eq!(table["Knysna"].say.as_deref(), Some("NIZE-nuh"));
        assert_eq!(table["TÜV"].voice.as_deref(), Some("de"));
        assert_eq!(
            table["De Nuy"].audio.as_deref(),
            Some(Path::new("names/a.wav"))
        );
        let again: Pronunciations = toml::from_str(&toml::to_string(&table).unwrap()).unwrap();
        assert_eq!(again, table);
    }

    #[test]
    fn finds_the_words_of_a_line_in_order_each_once() {
        let table = table(
            "Knysna = \"a\"\nDias = \"b\"\n\"Bartolomeu Dias\" = \"c\"\nbraai = \"d\"\n\"TÜV\" = \"e\"\n",
        );
        assert_eq!(
            words("A Braai in Knysna, then Knysna again.", &table),
            ["braai", "Knysna"]
        );
        // The longer one covers the shorter, which still counts elsewhere.
        assert_eq!(words("Bartolomeu Dias.", &table), ["Bartolomeu Dias"]);
        assert_eq!(
            words("Dias’s cross; Bartolomeu Dias", &table),
            ["Dias", "Bartolomeu Dias"]
        );
        assert_eq!(words("the TÜV", &table), ["TÜV"]);
        // Never inside another word.
        assert_eq!(words("the braais and Knysnaer", &table), [""; 0]);
        assert_eq!(words("", &table), [""; 0]);
    }

    #[test]
    fn picks_the_best_voice_of_the_language() {
        let voices = parse_voices(
            "Bubbles             en_US    # Hello!\n\
             Daniel (Englisch (UK)) en_GB    # Hello!\n\
             Anna                de_DE    # Hallo!\n\
             Petra (Premium)     de_DE    # Hallo!\n\
             Luciana             pt_BR    # Olá\n\
             Joana               pt_PT    # Olá\n",
        );
        assert_eq!(voices.len(), 6);
        let pick = |language| pick_voice(&voices, language).map(|voice| voice.name.as_str());
        assert_eq!(pick("en"), Some("Daniel (Englisch (UK))"));
        assert_eq!(pick("de"), Some("Petra (Premium)"));
        assert_eq!(pick("pt-PT"), Some("Joana"));
        assert_eq!(pick("pt-AO"), Some("Luciana"));
        assert_eq!(pick("af"), None);
    }

    #[test]
    fn recordings_are_joined_with_a_pause() {
        let tmp = tempfile::tempdir().unwrap();
        let half = vec![1_000_000; 24_000];
        write_take_wav(&tmp.path().join("a.wav"), &half, RATE).unwrap();
        let cue = |audio: &str| Cue {
            word: "a".to_owned(),
            how: Pronunciation {
                audio: Some(audio.into()),
                ..Pronunciation::default()
            },
        };
        let out = tmp.path().join("out.wav");
        let length = speak(tmp.path(), &[cue("a.wav"), cue("a.wav")], &out).unwrap();
        assert!((length - 1.5).abs() < 0.01, "{length}");
        let (samples, rate) = read_take_wav(&out).unwrap();
        assert_eq!((rate, samples[36_000]), (RATE, 0), "silent between");
        assert!(speak(tmp.path(), &[cue("missing.wav")], &out).is_err());
    }
}
