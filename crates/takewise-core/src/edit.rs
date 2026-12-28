//! Format-preserving edits of `script.toml` under the project lock.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use sha2::{Digest as _, Sha256};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, TableLike, Value};

use crate::error::{Error, Result, io};
use crate::film::FilmChange;
use crate::fsutil::{lock, write_atomic};
use crate::project::{
    CalibrationInfo, ExportConfig, FilmInfo, PROJECT_FILE, PreviousFilm, SCRIPT_FILE, SetupInfo,
    parse_script, read_config, read_script_bytes,
};
use crate::pronounce::Pronunciation;
use crate::script::{Problem, Script, validate};
use crate::spelling::without_accent;
use crate::takes::lines_with_takes;

/// One field of one line.
#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Text(String),
    Start(f64),
    End(Option<f64>),
    Note(Option<String>),
}

/// The SHA-256 of `script.toml`'s bytes, used to detect edits made elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScriptVersion(pub [u8; 32]);

impl ScriptVersion {
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }
}

impl fmt::Display for ScriptVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for ScriptVersion {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let bytes = s.as_bytes();
        if bytes.len() != 64 {
            return Err("a script version is 64 hex digits".to_owned());
        }
        let mut out = [0u8; 32];
        for (slot, pair) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
            let pair = std::str::from_utf8(pair).map_err(|err| err.to_string())?;
            *slot = u8::from_str_radix(pair, 16).map_err(|err| err.to_string())?;
        }
        Ok(Self(out))
    }
}

/// The version of `script.toml` as it is on disk now (an absent file hashes as empty).
pub fn script_version(dir: &Path) -> Result<ScriptVersion> {
    Ok(ScriptVersion::of(&read_script_bytes(dir)?))
}

/// Changes one field of the line `line_id` in `script.toml`, keeping every
/// comment and the layout. Under the project lock: re-reads the file, rejects
/// the edit if `expected` no longer matches it or if the edit introduces a
/// validation problem, then replaces the file atomically.
pub fn set_line_field(
    dir: &Path,
    line_id: &str,
    field: Field,
    expected: Option<&ScriptVersion>,
) -> Result<ScriptVersion> {
    let edited = edit_script(dir, expected, |_, doc| {
        let table = doc
            .get_mut("line")
            .and_then(Item::as_array_of_tables_mut)
            .and_then(|lines| {
                lines
                    .iter_mut()
                    .find(|table| table.get("id").and_then(Item::as_str) == Some(line_id))
            })
            .ok_or_else(|| Error::UnknownLine(line_id.to_owned()))?;
        match field {
            Field::Text(text) => set_value(table, "text", Some(Value::from(text))),
            Field::Start(start) => set_value(table, "start", Some(Value::from(start))),
            Field::End(end) => set_value(table, "end", end.map(Value::from)),
            Field::Note(note) => set_value(table, "note", note.map(Value::from)),
        }
        Ok(())
    })?;
    Ok(edited.version)
}

/// A line to add to the script (see [`add_line`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewLine {
    /// Film time in seconds where the line begins.
    pub start: f64,
    pub text: String,
    pub end: Option<f64>,
    /// The line's id; without one it is made from the text's first words.
    pub id: Option<String>,
    pub note: Option<String>,
}

/// What [`add_line`] added.
#[derive(Debug, Clone, PartialEq)]
pub struct AddedLine {
    pub id: String,
    pub version: ScriptVersion,
    /// The lines whose slots the new line's slot overlaps, in script order:
    /// only an explicit `end` makes two slots overlap. Nothing about those
    /// lines was changed.
    pub overlaps: Vec<String>,
}

/// Adds a line to `script.toml` at its place in start order, keeping every
/// comment and the layout of the rest, with the version check and the rule
/// of [`set_line_field`] that an edit must not introduce a validation
/// problem.
///
/// Takes are found by their line's id, also those of a line that has left
/// the script. So an id made from the text avoids every id that has takes,
/// and a given one that has some is refused with [`Error::LineHasTakes`]:
/// the new line would otherwise adopt the old line's takes.
pub fn add_line(dir: &Path, line: &NewLine, expected: Option<&ScriptVersion>) -> Result<AddedLine> {
    let mut id = String::new();
    let edited = edit_script(dir, expected, |script, doc| {
        let recorded = lines_with_takes(dir)?;
        id = match &line.id {
            Some(id) => {
                if script.position(id).is_some() {
                    return Err(invalid(id, "duplicate-id", "is already in the script"));
                }
                if recorded.contains(id) {
                    return Err(Error::LineHasTakes(id.clone()));
                }
                id.clone()
            }
            None => free_id(&line.text, |id| {
                script.position(id).is_some() || recorded.contains(id)
            }),
        };
        if line.text.trim().is_empty() {
            return Err(invalid(&id, "empty-text", "has no text to speak"));
        }
        insert_line(doc, &id, line).map_err(|message| Error::Parse {
            path: dir.join(SCRIPT_FILE),
            message,
        })
    })?;
    let overlaps = edited
        .script
        .position(&id)
        .map(|idx| edited.script.overlaps(idx, edited.film_duration))
        .unwrap_or_default();
    Ok(AddedLine {
        id,
        version: edited.version,
        overlaps,
    })
}

fn invalid(id: &str, code: &'static str, what: &str) -> Error {
    Error::Invalid(vec![Problem::new(
        Some(id),
        code,
        format!("line {id:?} {what}"),
    )])
}

/// Puts the new line's table before the first line that starts later.
fn insert_line(doc: &mut DocumentMut, id: &str, line: &NewLine) -> Result<(), String> {
    let mut table = Table::new();
    // `+ 0.0` writes a negative zero as `0.0`.
    let start = line.start + 0.0;
    let fields = [
        ("id", Some(Value::from(id))),
        ("start", Some(Value::from(start))),
        ("end", line.end.map(Value::from)),
        ("text", Some(Value::from(line.text.as_str()))),
        ("note", line.note.as_deref().map(Value::from)),
    ];
    for (key, value) in fields {
        if value.is_some() {
            set_value(&mut table, key, value);
        }
    }

    let trailing = doc.trailing().as_str().unwrap_or_default().to_owned();
    let lines = doc
        .entry("line")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .ok_or("the lines are not [[line]] tables, so none can be added")?;
    let later = lines.iter().position(|other| {
        let start = other.get("start").and_then(Item::as_value);
        start
            .and_then(|start| {
                start.as_float().or_else(|| {
                    #[allow(clippy::cast_precision_loss)]
                    start.as_integer().map(|whole| whole as f64)
                })
            })
            .is_some_and(|start| start > line.start)
    });
    let first = lines.is_empty();
    // A blank line before the table, except at the file's top.
    let mut before = "\n".to_owned();
    match later {
        // The file's own comment, which a blank line sets apart from the
        // first line's, stays at the top.
        Some(0) => {
            let next = lines.get_mut(0).ok_or("the first line is gone")?;
            let prefix = next
                .decor()
                .prefix()
                .and_then(toml_edit::RawString::as_str)
                .unwrap_or_default()
                .to_owned();
            let (header, own) = prefix
                .rfind("\n\n")
                .map_or(("", prefix.as_str()), |at| prefix.split_at(at + 2));
            header.clone_into(&mut before);
            next.decor_mut().set_prefix(format!("\n{own}"));
        }
        // A script without lines is all comment (`init` writes how a line
        // looks), and the first line follows it.
        None if first => {
            before.clone_from(&trailing);
            if !trailing.is_empty() {
                before.push_str(if trailing.ends_with('\n') {
                    "\n"
                } else {
                    "\n\n"
                });
            }
        }
        _ => {}
    }
    table.decor_mut().set_prefix(before);
    match later {
        Some(idx) => lines.insert(idx, table),
        None => lines.push(table),
    }
    if first {
        doc.set_trailing("");
    }
    Ok(())
}

/// How many of a text's words an id is made from, and how long it gets.
const ID_WORDS: usize = 4;
const ID_CHARS: usize = 32;

/// An id made from the first words of `text` that is not `taken`: a number
/// is added until it is free. A text without a letter an id can have gives
/// `line`.
fn free_id(text: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = id_from(text).unwrap_or_else(|| "line".to_owned());
    if !taken(&base) {
        return base;
    }
    let mut number = 2_u64;
    loop {
        let id = format!("{base}-{number}");
        if !taken(&id) {
            return id;
        }
        number += 1;
    }
}

/// The first words of `text` in the characters an id may have: umlauts are
/// written out, accents dropped, and other characters left out ("it's"
/// gives `its`). `None` without a letter.
fn id_from(text: &str) -> Option<String> {
    let mut id = String::new();
    let words = text
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—' | '/' | '…'))
        .map(id_word)
        .filter(|word| !word.is_empty());
    for word in words.take(ID_WORDS) {
        if id.is_empty() {
            id = word.chars().take(ID_CHARS).collect();
        } else if id.len() + 1 + word.len() <= ID_CHARS {
            id.push('-');
            id.push_str(&word);
        } else {
            break;
        }
    }
    id.bytes().any(|b| b.is_ascii_lowercase()).then_some(id)
}

fn id_word(word: &str) -> String {
    let mut out = String::new();
    for c in word.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' | 'æ' => out.push_str("ae"),
            'ö' | 'œ' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            _ => out.extend(Some(without_accent(c)).filter(char::is_ascii_alphanumeric)),
        }
    }
    out
}

/// A script edit that was written.
struct Edited {
    version: ScriptVersion,
    script: Script,
    film_duration: f64,
}

/// Edits `script.toml` with `edit`, which gets the script and its document
/// as read under the lock. The edit is rejected when `expected` no longer
/// matches the file or when it introduces a validation problem; otherwise
/// the file is replaced atomically.
fn edit_script(
    dir: &Path,
    expected: Option<&ScriptVersion>,
    edit: impl FnOnce(&Script, &mut DocumentMut) -> Result<()>,
) -> Result<Edited> {
    let path = dir.join(SCRIPT_FILE);
    let _guard = lock(dir)?;
    // Under the lock as well: `set_film` can change the film's length.
    let config = read_config(dir)?;

    let bytes = read_script_bytes(dir)?;
    if expected.is_some_and(|version| *version != ScriptVersion::of(&bytes)) {
        return Err(Error::ScriptChanged);
    }
    let text = String::from_utf8(bytes).map_err(|err| Error::Parse {
        path: path.clone(),
        message: err.to_string(),
    })?;
    let before = parse_script(&path, &text)?;
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|err: toml_edit::TomlError| Error::Parse {
            path: path.clone(),
            message: err.to_string(),
        })?;
    edit(&before, &mut doc)?;

    let edited = doc.to_string();
    let after = parse_script(&path, &edited)?;
    let duration = config.film_info.duration_s;
    let existing: HashSet<_> = validate(&before, duration)
        .into_iter()
        .map(|p| (p.line, p.code))
        .collect();
    let introduced: Vec<_> = validate(&after, duration)
        .into_iter()
        .filter(|p| !existing.contains(&(p.line.clone(), p.code)))
        .collect();
    if !introduced.is_empty() {
        return Err(Error::Invalid(introduced));
    }

    write_atomic(&path, edited.as_bytes())?;
    Ok(Edited {
        version: ScriptVersion::of(edited.as_bytes()),
        script: after,
        film_duration: duration,
    })
}

/// Points the project at a render of its film: `film` is stored as given
/// (the path the project already resolves to keeps the path as written),
/// measured as `info`. Under the lock, writes `film` and `[film_info]` and
/// records the film before as `[previous_film]`, stamped `at`; when it is
/// the same film measured the same, nothing is written. The script, the
/// takes, the ledger and the setup stay as they are. The warnings compare
/// the script, read under the lock, with the new film.
pub fn set_film(
    dir: &Path,
    film: &Path,
    info: &FilmInfo,
    at: jiff::Timestamp,
) -> Result<FilmChange> {
    point_film(dir, Some(film), None, info, at)
}

/// Re-measures the film at the path the project has: [`set_film`] with
/// the path kept. `measured` is the project's `film` as it was read when
/// `info` was measured; when the project names another film by the time
/// the lock is held (`takewise film --film` landed meanwhile), nothing is
/// written and it fails with [`Error::FilmRepointed`], so the measurement
/// of one file is never stored for another.
pub fn refresh_film(
    dir: &Path,
    measured: &Path,
    info: &FilmInfo,
    at: jiff::Timestamp,
) -> Result<FilmChange> {
    point_film(dir, None, Some(measured), info, at)
}

/// [`set_film`] (`film`) or [`refresh_film`] (`measured`).
fn point_film(
    dir: &Path,
    film: Option<&Path>,
    measured: Option<&Path>,
    info: &FilmInfo,
    at: jiff::Timestamp,
) -> Result<FilmChange> {
    let mut change = None;
    let mut refused = None;
    edit_project_when(dir, |text, doc| {
        let config: crate::ProjectConfig = toml::from_str(text).map_err(|err| err.to_string())?;
        if let Some(measured) = measured
            && config.film != measured
        {
            refused = Some(Error::FilmRepointed {
                measured: measured.to_path_buf(),
                now: config.film,
            });
            return Ok(false);
        }
        let resolved = if config.film.is_absolute() {
            config.film.clone()
        } else {
            dir.join(&config.film)
        };
        let resolved = fs::canonicalize(&resolved).unwrap_or(resolved);
        let stored = match film {
            Some(film) if film != resolved => film.to_path_buf(),
            _ => config.film.clone(),
        };
        let moved = stored != config.film;
        let changed = moved || !crate::film::same_film(&config.film_info, info);
        let script = crate::project::read_script(dir).unwrap_or_default();
        let before = &config.film_info;
        let previous = changed.then(|| PreviousFilm {
            film: config.film.clone(),
            duration_s: before.duration_s,
            size: before.size,
            modified: before.modified.clone(),
            replaced_at: jiff::Timestamp::from_second(at.as_second())
                .unwrap_or(at)
                .to_string(),
        });
        change = Some(FilmChange {
            film: stored.clone(),
            film_info: info.clone(),
            changed,
            previous: previous.clone(),
            warnings: crate::film::warnings(&script, before.duration_s, info.duration_s),
        });
        let Some(previous) = previous else {
            return Ok(false);
        };
        if moved {
            let path = stored
                .to_str()
                .ok_or_else(|| format!("the film's path {} is not UTF-8", stored.display()))?;
            set_value(doc.as_table_mut(), "film", Some(Value::from(path)));
        }
        write_film_info(table_like(doc, "film_info")?, info)?;
        let old = table_like(doc, "previous_film")?;
        let path = previous.film.to_str().ok_or_else(|| {
            format!(
                "the previous film's path {} is not UTF-8",
                previous.film.display()
            )
        })?;
        set_value(old, "film", Some(Value::from(path)));
        write_film_info(
            old,
            &FilmInfo {
                duration_s: previous.duration_s,
                size: previous.size,
                modified: previous.modified.clone(),
            },
        )?;
        set_value(
            old,
            "replaced_at",
            Some(Value::from(previous.replaced_at.as_str())),
        );
        Ok(true)
    })?;
    if let Some(err) = refused {
        return Err(err);
    }
    change.ok_or_else(|| Error::Parse {
        path: dir.join(PROJECT_FILE),
        message: "project.toml could not be read".to_owned(),
    })
}

/// A film's measurement: `duration_s`, `size` and `modified`.
fn write_film_info(table: &mut dyn TableLike, info: &FilmInfo) -> Result<(), String> {
    let size = i64::try_from(info.size).map_err(|err| err.to_string())?;
    set_value(table, "duration_s", Some(Value::from(info.duration_s)));
    set_value(table, "size", Some(Value::from(size)));
    set_value(table, "modified", Some(Value::from(info.modified.as_str())));
    Ok(())
}

/// Sets `[input] latency_offset_ms` in `project.toml` under the lock,
/// keeping the rest of the file, its comments and layout as they are.
pub fn set_latency_offset(dir: &Path, offset_ms: i32) -> Result<()> {
    edit_project(dir, |doc| {
        let input = table_like(doc, "input")?;
        set_value(
            input,
            "latency_offset_ms",
            Some(Value::from(i64::from(offset_ms))),
        );
        Ok(())
    })
}

/// Sets `[input] latency_offset_ms` together with the `[calibration]` it
/// was measured on, in one write under the lock.
pub fn set_calibration(dir: &Path, offset_ms: i32, info: &CalibrationInfo) -> Result<()> {
    edit_project(dir, |doc| write_calibration(doc, offset_ms, info))
}

/// [`set_calibration`], decided under the lock: `decide` gets the project
/// as it is on disk then, not as a caller read it some time ago, and
/// returns the offset and calibration to write, or `None` to leave the
/// file as it is. Returns whether it was written.
pub fn set_calibration_when(
    dir: &Path,
    decide: impl FnOnce(&crate::ProjectConfig) -> Option<(i32, CalibrationInfo)>,
) -> Result<bool> {
    edit_project_when(dir, |text, doc| {
        let config: crate::ProjectConfig = toml::from_str(text).map_err(|err| err.to_string())?;
        let Some((offset_ms, info)) = decide(&config) else {
            return Ok(false);
        };
        write_calibration(doc, offset_ms, &info)?;
        Ok(true)
    })
}

fn write_calibration(
    doc: &mut DocumentMut,
    offset_ms: i32,
    info: &CalibrationInfo,
) -> Result<(), String> {
    let input = table_like(doc, "input")?;
    set_value(
        input,
        "latency_offset_ms",
        Some(Value::from(i64::from(offset_ms))),
    );
    let cal = table_like(doc, "calibration")?;
    set_value(cal, "input", Some(Value::from(info.input.as_str())));
    set_value(cal, "output", Some(Value::from(info.output.as_str())));
    set_value(
        cal,
        "buffer_frames",
        info.buffer_frames.map(|n| Value::from(i64::from(n))),
    );
    set_value(cal, "date", Some(Value::from(info.date.as_str())));
    set_value(cal, "from", info.from.as_deref().map(Value::from));
    Ok(())
}

/// Writes the setup check's result as `[setup]` under the lock, keeping
/// the file's comments and layout; values the check did not measure are
/// removed.
pub fn set_setup(dir: &Path, info: &SetupInfo) -> Result<()> {
    edit_project(dir, |doc| write_setup(doc, info))
}

/// [`set_setup`], decided under the lock: `decide` gets the project as it
/// is on disk then, not as a caller read it some time ago, and returns the
/// result to write, or `None` to leave the file as it is. It runs under
/// the project lock, so what it does first (copying a room tone in) and
/// the `[setup]` that names it belong to one decision; when it fails,
/// nothing is written. Returns whether `[setup]` was written.
pub fn set_setup_when(
    dir: &Path,
    decide: impl FnOnce(&crate::ProjectConfig) -> Result<Option<SetupInfo>>,
) -> Result<bool> {
    // `decide` fails with an error of its own, not with a parse error of
    // `project.toml`.
    let mut failed = None;
    let written = edit_project_when(dir, |text, doc| {
        let config: crate::ProjectConfig = toml::from_str(text).map_err(|err| err.to_string())?;
        match decide(&config) {
            Ok(Some(info)) => write_setup(doc, &info).map(|()| true),
            Ok(None) => Ok(false),
            Err(err) => {
                failed = Some(err);
                Ok(false)
            }
        }
    })?;
    failed.map_or(Ok(written), Err)
}

fn write_setup(doc: &mut DocumentMut, info: &SetupInfo) -> Result<(), String> {
    let setup = table_like(doc, "setup")?;
    set_value(setup, "date", Some(Value::from(info.date.as_str())));
    set_value(setup, "input", Some(Value::from(info.input.as_str())));
    set_value(setup, "channel", Some(Value::from(i64::from(info.channel))));
    set_value(setup, "output", Some(Value::from(info.output.as_str())));
    set_value(
        setup,
        "room_floor_dbfs",
        info.room_floor_dbfs.map(|db| Value::from(round_db(db))),
    );
    set_value(
        setup,
        "speech_to_noise_db",
        info.speech_to_noise_db.map(|db| Value::from(round_db(db))),
    );
    set_value(setup, "from", info.from.as_deref().map(Value::from));
    Ok(())
}

/// Writes `[export]` under the lock, keeping the file's comments and
/// layout.
pub fn set_export(dir: &Path, config: &ExportConfig) -> Result<()> {
    edit_project(dir, |doc| {
        let export = table_like(doc, "export")?;
        set_value(
            export,
            "format",
            Some(Value::from(config.format.extension())),
        );
        set_value(
            export,
            "bit_depth",
            Some(Value::from(i64::from(config.bit_depth))),
        );
        set_value(
            export,
            "sample_rate",
            Some(Value::from(i64::from(config.sample_rate))),
        );
        set_value(
            export,
            "processing",
            Some(Value::from(config.processing.as_str())),
        );
        Ok(())
    })
}

/// A level to one decimal, as people read it.
fn round_db(db: f64) -> f64 {
    (db * 10.0).round() / 10.0
}

/// Sets the input device and channel and/or the output device in
/// `project.toml` under the lock, keeping its comments and layout. `None`
/// leaves that part as it is.
pub fn set_route(dir: &Path, input: Option<(&str, u16)>, output: Option<&str>) -> Result<()> {
    edit_project(dir, |doc| {
        if let Some((device, channel)) = input {
            let table = table_like(doc, "input")?;
            set_value(table, "device", Some(Value::from(device)));
            set_value(table, "channel", Some(Value::from(i64::from(channel))));
        }
        if let Some(device) = output {
            let table = table_like(doc, "output")?;
            set_value(table, "device", Some(Value::from(device)));
        }
        Ok(())
    })
}

/// Removes `[output] device` under the lock, keeping the file's comments
/// and layout: the film and the takes play through the system's default
/// output, by choice.
/// `[output]` may be a table or an inline table (`output = { device =
/// "…" }`); either way the key is removed, and an `output` of another kind
/// is an error rather than a success that left the device in place.
pub fn clear_output_device(dir: &Path) -> Result<()> {
    edit_project(dir, |doc| {
        match doc.get_mut("output") {
            None => {}
            Some(output) => {
                let table = output
                    .as_table_like_mut()
                    .ok_or("output is not a table, so its device cannot be removed")?;
                table.remove("device");
            }
        }
        Ok(())
    })
}

/// Sets how `word` is said in `[pronounce]` under the lock, replacing what
/// was there and keeping the file's comments; `None` removes the word, which
/// must be there.
pub fn set_pronunciation(dir: &Path, word: &str, how: Option<&Pronunciation>) -> Result<()> {
    let mut known = true;
    edit_project_when(dir, |_, doc| {
        let table = table_like(doc, "pronounce")?;
        let Some(how) = how else {
            known = table.remove(word).is_some();
            return Ok(known);
        };
        let value = match (&how.say, &how.voice, &how.audio) {
            (Some(say), None, None) => Value::from(say.as_str()),
            (say, voice, audio) => {
                let mut full = toml_edit::InlineTable::new();
                let audio = audio.as_ref().map(|path| path.to_string_lossy());
                for (key, text) in [
                    ("say", say.as_deref()),
                    ("voice", voice.as_deref()),
                    ("audio", audio.as_deref()),
                ] {
                    if let Some(text) = text {
                        full.insert(key, Value::from(text));
                    }
                }
                Value::from(full)
            }
        };
        // Written as `[pronounce.word]` before, it is one entry now.
        if table.get(word).is_some_and(|item| !item.is_value()) {
            table.remove(word);
        }
        set_value(table, word, Some(value));
        Ok(true)
    })?;
    if known {
        Ok(())
    } else {
        Err(Error::UnknownWord(word.to_owned()))
    }
}

/// The levels [`set_volumes`] writes; `None` leaves that value as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Volumes {
    /// `[record] film_gain_db`
    pub film_gain_db: Option<f64>,
    /// `[record] voice_gain_db`
    pub voice_gain_db: Option<f64>,
    /// `[monitor] volume_db`
    pub monitor_db: Option<f64>,
}

/// Sets the levels in `volumes` under the lock, keeping the file's
/// comments and layout.
pub fn set_volumes(dir: &Path, volumes: Volumes) -> Result<()> {
    edit_project(dir, |doc| {
        let record = [
            ("film_gain_db", volumes.film_gain_db),
            ("voice_gain_db", volumes.voice_gain_db),
        ];
        for (key, db) in record {
            if let Some(db) = db {
                set_value(table_like(doc, "record")?, key, Some(Value::from(db)));
            }
        }
        if let Some(db) = volumes.monitor_db {
            set_value(
                table_like(doc, "monitor")?,
                "volume_db",
                Some(Value::from(db)),
            );
        }
        Ok(())
    })
}

/// Edits `project.toml` with `edit` under the lock and writes it back
/// atomically; a file that no longer parses as a project is not written.
fn edit_project(
    dir: &Path,
    edit: impl FnOnce(&mut DocumentMut) -> Result<(), String>,
) -> Result<()> {
    edit_project_when(dir, |_, doc| edit(doc).map(|()| true)).map(drop)
}

/// [`edit_project`] for an edit that depends on what the file holds:
/// `edit` also gets the file's text as read under the lock, and says
/// whether to write its change (`false`: the file is left as it is).
/// Returns whether the file was written.
fn edit_project_when(
    dir: &Path,
    edit: impl FnOnce(&str, &mut DocumentMut) -> Result<bool, String>,
) -> Result<bool> {
    let path = dir.join(PROJECT_FILE);
    let _guard = lock(dir)?;
    let text = fs::read_to_string(&path).map_err(io(&path))?;
    let parse_error = |message: String| Error::Parse {
        path: path.clone(),
        message,
    };
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|err: toml_edit::TomlError| parse_error(err.to_string()))?;
    if !edit(&text, &mut doc).map_err(parse_error)? {
        return Ok(false);
    }
    let text = doc.to_string();
    toml::from_str::<crate::ProjectConfig>(&text).map_err(|err| parse_error(err.to_string()))?;
    write_atomic(&path, text.as_bytes())?;
    Ok(true)
}

/// The table `name` as a table or an inline table (`record = { … }`),
/// a table created when missing.
fn table_like<'a>(doc: &'a mut DocumentMut, name: &str) -> Result<&'a mut dyn TableLike, String> {
    doc.entry(name)
        .or_insert_with(toml_edit::table)
        .as_table_like_mut()
        .ok_or_else(|| format!("{name} is not a table"))
}

/// Replaces, inserts or removes `key`, keeping the old value's surrounding
/// whitespace and trailing comment.
fn set_value(table: &mut dyn TableLike, key: &str, new: Option<Value>) {
    let Some(mut new) = new else {
        table.remove(key);
        return;
    };
    if let Some(Item::Value(old)) = table.get_mut(key) {
        *new.decor_mut() = old.decor().clone();
        *old = new;
    } else {
        table.insert(key, Item::Value(new));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::{CalibrationInfo, Error, FilmInfo, Project};

    const SCRIPT: &str = r#"# Kindred promo narration
# drafted by an agent

[[line]]
id = "hook"
start = 0.0
text = "First words."   # keep this comment

# the second line
[[line]]
id = "today"
text = "Old text."  # inline comment
start = 5.0
note = "warm"

[[line]]
id = "question"
start = 10
text = "Third."
"#;

    fn project() -> (tempfile::TempDir, std::path::PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p.takewise");
        let info = FilmInfo {
            duration_s: 51.5,
            size: 1,
            modified: "2026-11-22T20:05:11Z".to_owned(),
        };
        Project::init(&dir, Path::new("film.mp4"), info).unwrap();
        fs::write(dir.join("script.toml"), SCRIPT).unwrap();
        (tmp, dir)
    }

    fn script_text(dir: &Path) -> String {
        fs::read_to_string(dir.join("script.toml")).unwrap()
    }

    #[test]
    fn pronunciations_are_set_replaced_and_removed() {
        let (_tmp, dir) = project();
        let read = || Project::open(&dir).unwrap().config.pronounce;
        let say = |say: &str| Pronunciation {
            say: Some(say.to_owned()),
            ..Pronunciation::default()
        };
        set_pronunciation(&dir, "Knysna", Some(&say("NIZE-nuh"))).unwrap();
        let german = Pronunciation {
            voice: Some("de".to_owned()),
            ..Pronunciation::default()
        };
        set_pronunciation(&dir, "TÜV", Some(&german)).unwrap();
        assert_eq!(
            (&read()["Knysna"], &read()["TÜV"]),
            (&say("NIZE-nuh"), &german)
        );
        set_pronunciation(&dir, "TÜV", Some(&say("tüff"))).unwrap();
        assert_eq!(read()["TÜV"], say("tüff"));
        set_pronunciation(&dir, "TÜV", None).unwrap();
        assert_eq!(read().len(), 1);
        assert!(matches!(
            set_pronunciation(&dir, "TÜV", None),
            Err(Error::UnknownWord(_))
        ));
    }

    #[test]
    fn script_set_preserves_comments() {
        let (_tmp, dir) = project();
        set_line_field(
            &dir,
            "today",
            Field::Text("New text, with \"quotes\".".to_owned()),
            None,
        )
        .unwrap();
        let expected = SCRIPT.replace(r#""Old text.""#, r#"'New text, with "quotes".'"#);
        let actual = script_text(&dir);
        let reparsed = crate::project::read_script(&dir).unwrap();
        assert_eq!(reparsed.lines[1].text, "New text, with \"quotes\".");
        // toml_edit may pick either quoting style; compare with the value normalized.
        let normalized = actual.replace(
            r#""New text, with \"quotes\".""#,
            r#"'New text, with "quotes".'"#,
        );
        assert_eq!(normalized, expected);
    }

    #[test]
    fn script_set_changes_start_in_place() {
        let (_tmp, dir) = project();
        set_line_field(&dir, "today", Field::Start(6.5), None).unwrap();
        assert_eq!(
            script_text(&dir),
            SCRIPT.replace("start = 5.0", "start = 6.5")
        );
    }

    #[test]
    fn script_set_adds_and_removes_optional_fields() {
        let (_tmp, dir) = project();
        set_line_field(&dir, "hook", Field::End(Some(4.0)), None).unwrap();
        set_line_field(&dir, "today", Field::Note(None), None).unwrap();
        let script = crate::project::read_script(&dir).unwrap();
        assert_eq!(script.lines[0].end, Some(4.0));
        assert_eq!(script.lines[1].note, None);
        assert!(script_text(&dir).contains("# the second line"));
    }

    #[test]
    fn script_set_returns_new_version() {
        let (_tmp, dir) = project();
        let before = script_version(&dir).unwrap();
        let after =
            set_line_field(&dir, "hook", Field::Text("Hi.".to_owned()), Some(&before)).unwrap();
        assert_ne!(before, after);
        assert_eq!(after, script_version(&dir).unwrap());
        let parsed: ScriptVersion = after.to_string().parse().unwrap();
        assert_eq!(parsed, after);
    }

    #[test]
    fn script_set_rejects_stale_version() {
        let (_tmp, dir) = project();
        let seen = script_version(&dir).unwrap();
        fs::write(
            dir.join("script.toml"),
            format!("{SCRIPT}# edited elsewhere\n"),
        )
        .unwrap();
        let before = script_text(&dir);
        let err =
            set_line_field(&dir, "hook", Field::Text("Hi.".to_owned()), Some(&seen)).unwrap_err();
        assert!(matches!(err, Error::ScriptChanged), "{err:?}");
        assert_eq!(script_text(&dir), before);
    }

    #[test]
    fn script_set_rejects_invalid_start() {
        let (_tmp, dir) = project();
        let err = set_line_field(&dir, "today", Field::Start(12.0), None).unwrap_err();
        let Error::Invalid(problems) = err else {
            panic!("expected Error::Invalid, got {err:?}");
        };
        assert!(
            problems.iter().any(|p| p.code == "unordered"),
            "{problems:?}"
        );
        assert_eq!(script_text(&dir), SCRIPT);
    }

    fn new_line(start: f64, text: &str) -> NewLine {
        NewLine {
            start,
            text: text.to_owned(),
            ..NewLine::default()
        }
    }

    fn ids(dir: &Path) -> Vec<String> {
        let script = crate::project::read_script(dir).unwrap();
        script.lines.into_iter().map(|line| line.id).collect()
    }

    #[test]
    fn add_line_goes_to_its_place_and_keeps_the_rest() {
        let (_tmp, dir) = project();
        let seen = script_version(&dir).unwrap();
        let line = NewLine {
            end: Some(9.0),
            note: Some("slowly".to_owned()),
            ..new_line(7.25, "It's a new line, right here.")
        };
        let added = add_line(&dir, &line, Some(&seen)).unwrap();
        assert_eq!(added.id, "its-a-new-line");
        assert_eq!(added.version, script_version(&dir).unwrap());
        assert_eq!(added.overlaps, Vec::<String>::new());
        let table = "\n[[line]]\nid = \"its-a-new-line\"\nstart = 7.25\nend = 9.0\n\
                     text = \"It's a new line, right here.\"\nnote = \"slowly\"\n";
        assert_eq!(
            script_text(&dir),
            SCRIPT.replace("note = \"warm\"\n", &format!("note = \"warm\"\n{table}"))
        );
    }

    #[test]
    fn add_line_at_the_end_and_before_the_first_line() {
        let (_tmp, dir) = project();
        set_line_field(&dir, "hook", Field::Start(1.0), None).unwrap();
        let trailing = format!("{}\n# the outro comes later\n", script_text(&dir));
        fs::write(dir.join("script.toml"), &trailing).unwrap();
        add_line(&dir, &new_line(20.0, "Last."), None).unwrap();
        add_line(&dir, &new_line(0.0, "Very first."), None).unwrap();
        assert_eq!(
            ids(&dir),
            ["very-first", "hook", "today", "question", "last"]
        );
        let text = script_text(&dir);
        assert!(
            text.starts_with(
                "# Kindred promo narration\n# drafted by an agent\n\n[[line]]\nid = \"very-first\"\n\
                 start = 0.0\ntext = \"Very first.\"\n\n[[line]]\nid = \"hook\"\n"
            ),
            "the file's comment stays at the top: {text}"
        );
        for comment in [
            "# keep this comment",
            "# the second line\n[[line]]\nid = \"today\"",
        ] {
            assert!(text.contains(comment), "{comment} in {text}");
        }
        assert!(text.ends_with("# the outro comes later\n"), "{text}");
    }

    #[test]
    fn a_comment_on_the_first_line_stays_with_it() {
        let (_tmp, dir) = project();
        fs::write(
            dir.join("script.toml"),
            "# about a\n[[line]]\nid = \"a\"\nstart = 5\ntext = \"A.\"\n",
        )
        .unwrap();
        add_line(&dir, &new_line(1.0, "Before."), None).unwrap();
        assert_eq!(
            script_text(&dir),
            "[[line]]\nid = \"before\"\nstart = 1.0\ntext = \"Before.\"\n\n\
             # about a\n[[line]]\nid = \"a\"\nstart = 5\ntext = \"A.\"\n"
        );
    }

    #[test]
    fn add_line_starts_an_empty_script() {
        let (_tmp, dir) = project();
        let path = dir.join("script.toml");
        let table = "[[line]]\nid = \"hello-there\"\nstart = 2.0\ntext = \"Hello there.\"\n";
        // As `init` writes it: how a line looks, all in comments.
        let other = dir.with_file_name("new.takewise");
        let info = crate::project::read_config(&dir).unwrap().film_info;
        Project::init(&other, Path::new("film.mp4"), info).unwrap();
        let header = script_text(&other);
        add_line(&other, &new_line(2.0, "Hello there."), None).unwrap();
        assert_eq!(script_text(&other), format!("{header}\n{table}"));
        // An empty file, a comment without a newline, and no file at all.
        for (before, after) in [
            (Some(""), table.to_owned()),
            (Some("# mine"), format!("# mine\n\n{table}")),
            (None, table.to_owned()),
        ] {
            match before {
                Some(text) => fs::write(&path, text).unwrap(),
                None => fs::remove_file(&path).unwrap(),
            }
            add_line(&dir, &new_line(2.0, "Hello there."), None).unwrap();
            assert_eq!(script_text(&dir), after, "from {before:?}");
        }
        // The next line goes after it.
        add_line(&dir, &new_line(5.0, "Hello there."), None).unwrap();
        assert_eq!(ids(&dir), ["hello-there", "hello-there-2"]);
    }

    #[test]
    fn add_line_refuses_what_would_be_invalid_and_writes_nothing() {
        let (_tmp, dir) = project();
        let before = script_text(&dir);
        let with_id = |id: &str| NewLine {
            id: Some(id.to_owned()),
            ..new_line(7.0, "Words.")
        };
        for (line, code) in [
            (new_line(5.0, "At the start of today."), "unordered"),
            (new_line(51.5, "After the film."), "out-of-film"),
            (new_line(-1.0, "Before the film."), "out-of-film"),
            (new_line(f64::NAN, "Nowhere."), "out-of-film"),
            (new_line(7.0, "  "), "empty-text"),
            (with_id("Not an id"), "bad-id"),
            (with_id("today"), "duplicate-id"),
            (
                NewLine {
                    end: Some(6.0),
                    ..new_line(7.0, "Ends early.")
                },
                "empty-slot",
            ),
        ] {
            let err = add_line(&dir, &line, None).unwrap_err();
            let Error::Invalid(problems) = &err else {
                panic!("expected {code}, got {err:?}");
            };
            assert!(problems.iter().any(|p| p.code == code), "{code}: {err}");
        }
        let seen = ScriptVersion::of(b"an older script");
        let err = add_line(&dir, &new_line(7.0, "Words."), Some(&seen)).unwrap_err();
        assert!(matches!(err, Error::ScriptChanged), "{err:?}");
        assert_eq!(script_text(&dir), before);

        // Lines that are no [[line]] tables are left alone.
        let inline = "line = [{ id = \"a\", start = 1.0, text = \"A.\" }]\n";
        fs::write(dir.join("script.toml"), inline).unwrap();
        let err = add_line(&dir, &new_line(7.0, "Words."), None).unwrap_err();
        assert_eq!(err.code(), "parse");
        assert_eq!(script_text(&dir), inline);
    }

    #[test]
    fn add_line_goes_into_a_script_that_already_has_a_problem() {
        let (_tmp, dir) = project();
        let script = SCRIPT.replace("start = 10", "start = 90");
        fs::write(dir.join("script.toml"), script).unwrap();
        add_line(&dir, &new_line(7.0, "Fine."), None).unwrap();
        assert_eq!(ids(&dir), ["hook", "today", "fine", "question"]);
    }

    #[test]
    fn a_new_line_never_adopts_an_old_lines_takes() {
        use crate::{Event, EventKind, append};
        let (_tmp, dir) = project();
        // `old-line` is only in the ledger, `old-line-2` has a take's file
        // and `old-line-3` a take a crash left behind.
        let chosen = EventKind::Chosen(crate::Chosen {
            by: "narrator".to_owned(),
        });
        append(&dir, &Event::new("old-line", 1, chosen)).unwrap();
        for file in ["old-line-2/001.wav", "old-line-3/.x.wav.partial"] {
            let path = dir.join("takes").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"").unwrap();
        }
        // A folder without a take holds nothing to adopt.
        fs::create_dir_all(dir.join("takes/free")).unwrap();

        let added = add_line(&dir, &new_line(7.0, "Old line."), None).unwrap();
        assert_eq!(added.id, "old-line-4");
        for id in ["old-line", "old-line-2", "old-line-3"] {
            let line = NewLine {
                id: Some(id.to_owned()),
                ..new_line(8.0, "Another.")
            };
            let err = add_line(&dir, &line, None).unwrap_err();
            assert!(matches!(&err, Error::LineHasTakes(line) if line == id));
            assert!(err.to_string().contains("choose another id"), "{err}");
        }
        let line = NewLine {
            id: Some("free".to_owned()),
            ..new_line(8.0, "Another.")
        };
        assert_eq!(add_line(&dir, &line, None).unwrap().id, "free");
    }

    #[test]
    fn add_line_names_the_lines_it_overlaps() {
        let (_tmp, dir) = project();
        set_line_field(&dir, "today", Field::End(Some(9.0)), None).unwrap();
        let added = add_line(&dir, &new_line(7.0, "Inside today."), None).unwrap();
        assert_eq!(added.overlaps, ["today"]);
        let script = crate::project::read_script(&dir).unwrap();
        assert_eq!(script.lines[1].end, Some(9.0), "today keeps its end");
        let long = NewLine {
            end: Some(12.0),
            ..new_line(9.0, "Into the question.")
        };
        assert_eq!(add_line(&dir, &long, None).unwrap().overlaps, ["question"]);
    }

    #[test]
    fn ids_come_from_the_first_words() {
        for (text, id) in [
            ("I put our whole family tree together.", "i-put-our-whole"),
            ("Über die Größe", "ueber-die-groesse"),
            ("Café – déjà vu!", "cafe-deja-vu"),
            ("3, 2, 1, lift-off", "3-2-1-lift"),
            ("1969", "line"),
            ("東京へ", "line"),
            ("...", "line"),
            (
                "Donaudampfschifffahrtsgesellschaftskapitän ahoy",
                "donaudampfschifffahrtsgesellscha",
            ),
        ] {
            let made = free_id(text, |_| false);
            assert_eq!(made, id, "{text}");
            assert!(crate::script::is_valid_id(&made), "{made}");
        }
    }

    #[test]
    fn write_preserves_project_toml_comments() {
        let (_tmp, dir) = project();
        let path = dir.join("project.toml");
        let original = fs::read_to_string(&path).unwrap();
        let commented = original.replacen(
            "[input]\n",
            "# the RODECaster's chat mix\n[input]\ndevice = \"Chat\"  # by name\n",
            1,
        );
        let commented = commented.replacen(
            "latency_offset_ms = 0",
            "latency_offset_ms = 0  # from the loopback test",
            1,
        );
        fs::write(&path, &commented).unwrap();

        set_latency_offset(&dir, -32).unwrap();

        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(
            written,
            commented.replace(
                "latency_offset_ms = 0  # from",
                "latency_offset_ms = -32  # from"
            )
        );
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.input.latency_offset_ms, -32);
        assert_eq!(config.input.device.as_deref(), Some("Chat"));
    }

    #[test]
    fn set_route_preserves_comments() {
        let (_tmp, dir) = project();
        let path = dir.join("project.toml");
        let original = fs::read_to_string(&path).unwrap();
        let commented = original.replacen(
            "[input]\n",
            "# the RODECaster's chat mix\n[input]\ndevice = \"Chat\"  # by name\n",
            1,
        );
        let commented = commented.replacen("channel = 1", "channel = 1  # left", 1);
        fs::write(&path, &commented).unwrap();

        set_route(&dir, Some(("Main Stereo", 2)), Some("Main Stereo")).unwrap();

        let written = fs::read_to_string(&path).unwrap();
        assert!(
            written.contains("# the RODECaster's chat mix\n[input]"),
            "{written}"
        );
        assert!(
            written.contains("device = \"Main Stereo\"  # by name"),
            "{written}"
        );
        assert!(written.contains("channel = 2  # left"), "{written}");
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.input.device.as_deref(), Some("Main Stereo"));
        assert_eq!(config.input.channel, 2);
        assert_eq!(config.output.device.as_deref(), Some("Main Stereo"));

        // Only the output: the input stays.
        set_route(&dir, None, Some("Speakers")).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.input.device.as_deref(), Some("Main Stereo"));
        assert_eq!(config.output.device.as_deref(), Some("Speakers"));
    }

    #[test]
    fn set_setup_writes_the_table() {
        let (_tmp, dir) = project();
        let info = SetupInfo {
            date: "2026-11-23".to_owned(),
            input: "Duo".to_owned(),
            channel: 2,
            output: "Duo Phones".to_owned(),
            room_floor_dbfs: Some(-68.04),
            speech_to_noise_db: Some(46.27),
            from: None,
        };
        set_setup(&dir, &info).unwrap();
        let config = Project::open(&dir).unwrap().config;
        assert_eq!(
            config.setup,
            Some(SetupInfo {
                room_floor_dbfs: Some(-68.0),
                speech_to_noise_db: Some(46.3),
                ..info.clone()
            })
        );
        // A gated input has no floor to store.
        let gated = SetupInfo {
            room_floor_dbfs: None,
            speech_to_noise_db: None,
            ..info
        };
        set_setup(&dir, &gated).unwrap();
        assert_eq!(
            Project::open(&dir).unwrap().config.setup,
            Some(gated.clone())
        );
        // A copied result says so; a measured one afterwards drops the mark.
        let copied = SetupInfo {
            from: Some(crate::project::REMEMBERED.to_owned()),
            ..gated.clone()
        };
        set_setup(&dir, &copied).unwrap();
        let text = fs::read_to_string(dir.join(PROJECT_FILE)).unwrap();
        assert!(text.contains("from = \"remembered\""), "{text}");
        assert!(
            Project::open(&dir)
                .unwrap()
                .config
                .setup
                .unwrap()
                .is_remembered()
        );
        set_setup(&dir, &gated).unwrap();
        assert_eq!(Project::open(&dir).unwrap().config.setup, Some(gated));
    }

    #[test]
    fn set_calibration_writes_offset_and_record() {
        let (_tmp, dir) = project();
        let info = CalibrationInfo {
            input: "Duo".to_owned(),
            output: "Duo".to_owned(),
            buffer_frames: Some(512),
            date: "2026-11-23".to_owned(),
            from: None,
        };
        set_calibration(&dir, 14, &info).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.input.latency_offset_ms, 14);
        assert_eq!(config.calibration, Some(info.clone()));

        // A buffer size not known now removes the old one.
        let unknown = CalibrationInfo {
            buffer_frames: None,
            ..info.clone()
        };
        set_calibration(&dir, 15, &unknown).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.calibration, Some(unknown));

        // A copied offset says so; measuring again drops the mark.
        let copied = CalibrationInfo {
            from: Some(crate::project::REMEMBERED.to_owned()),
            ..info.clone()
        };
        set_calibration(&dir, -29, &copied).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert!(config.calibration.unwrap().is_remembered());
        set_calibration(&dir, -30, &info).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.calibration, Some(info));
    }

    #[test]
    fn clear_output_device_leaves_the_system_output() {
        let (_tmp, dir) = project();
        clear_output_device(&dir).unwrap();
        set_route(&dir, None, Some("Phones")).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.output.device.as_deref(), Some("Phones"));
        clear_output_device(&dir).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.output.device, None);

        // Written as an inline table, by hand or by an agent.
        let path = dir.join("project.toml");
        let text = fs::read_to_string(&path).unwrap().replace("[output]\n", "");
        let text = format!("output = {{ device = \"Phones\" }}\n{text}");
        fs::write(&path, &text).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.output.device.as_deref(), Some("Phones"), "{text}");
        clear_output_device(&dir).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.output.device, None);
    }

    #[test]
    fn clear_output_device_refuses_an_output_that_is_no_table() {
        let (_tmp, dir) = project();
        let path = dir.join("project.toml");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("output = \"Phones\"\n{text}")).unwrap();
        assert!(clear_output_device(&dir).is_err());
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .starts_with("output = \"Phones\"")
        );
    }

    #[test]
    fn set_volumes_writes_film_voice_and_monitor_levels() {
        let (_tmp, dir) = project();
        let film = Volumes {
            film_gain_db: Some(-9.0),
            ..Volumes::default()
        };
        set_volumes(&dir, film).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert!((config.record.film_gain_db + 9.0).abs() < f64::EPSILON);
        assert!(config.record.voice_gain_db.abs() < f64::EPSILON);
        assert!((config.monitor.volume_db + 6.0).abs() < f64::EPSILON);
        let others = Volumes {
            voice_gain_db: Some(-4.0),
            monitor_db: Some(3.0),
            ..Volumes::default()
        };
        set_volumes(&dir, others).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert!((config.record.film_gain_db + 9.0).abs() < f64::EPSILON);
        assert!((config.record.voice_gain_db + 4.0).abs() < f64::EPSILON);
        assert!((config.monitor.volume_db - 3.0).abs() < f64::EPSILON);
        assert!(!config.monitor.enabled, "enabled keeps its default");
    }

    #[test]
    fn route_calibration_and_setup_write_into_inline_tables() {
        let (_tmp, dir) = project();
        let path = dir.join("project.toml");
        let text = fs::read_to_string(&path).unwrap();
        // [input] as an inline table at the top, and an inline [output].
        let start = text.find("[input]").unwrap();
        let end = text[start..].find("\n\n").map_or(text.len(), |n| start + n);
        let inline = "input = { device = \"Mic\", channel = 1, latency_offset_ms = 0 }\n\
                      output = { device = \"Phones\" }\n";
        let text = format!("{inline}{}{}", &text[..start], &text[end..]);
        fs::write(&path, &text).unwrap();

        set_route(&dir, Some(("Duo", 2)), Some("Studio Phones")).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.input.device.as_deref(), Some("Duo"));
        assert_eq!(config.input.channel, 2);
        assert_eq!(config.output.device.as_deref(), Some("Studio Phones"));
        set_latency_offset(&dir, -12).unwrap();
        assert_eq!(
            crate::project::read_config(&dir)
                .unwrap()
                .input
                .latency_offset_ms,
            -12
        );
        let written = fs::read_to_string(&path).unwrap();
        assert!(written.starts_with("input = {"), "{written}");
        assert!(
            !written.contains("[input]") && !written.contains("[output]"),
            "{written}"
        );
    }

    #[test]
    fn set_volumes_writes_into_an_inline_table() {
        let (_tmp, dir) = project();
        let path = dir.join("project.toml");
        let text = fs::read_to_string(&path).unwrap();
        // Every [record] key on one line, as `record = { … }` at the top.
        let config = crate::project::read_config(&dir).unwrap();
        let record = &config.record;
        let start = text.find("[record]").unwrap();
        let end = text[start..].find("\n\n").map_or(text.len(), |n| start + n);
        let inline = format!(
            "record = {{ preroll_s = {:?}, tail_s = {:?}, film_gain_db = -12.0, passage_gap_s = {:?} }}\n",
            record.preroll_s, record.tail_s, record.passage_gap_s
        );
        let text = format!("{inline}{}{}", &text[..start], &text[end..]);
        fs::write(&path, &text).unwrap();
        let volumes = Volumes {
            film_gain_db: Some(-20.0),
            voice_gain_db: Some(-3.0),
            monitor_db: Some(-9.0),
        };
        set_volumes(&dir, volumes).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert!((config.record.film_gain_db + 20.0).abs() < f64::EPSILON);
        assert!((config.record.voice_gain_db + 3.0).abs() < f64::EPSILON);
        assert!((config.monitor.volume_db + 9.0).abs() < f64::EPSILON);
        let written = fs::read_to_string(&path).unwrap();
        assert!(written.starts_with("record = {"), "{written}");
        assert!(!written.contains("[record]"), "{written}");
    }

    #[test]
    fn set_latency_offset_adds_a_missing_input_table() {
        let (_tmp, dir) = project();
        let path = dir.join("project.toml");
        let original = fs::read_to_string(&path).unwrap();
        let start = original.find("[input]").unwrap();
        let end = original[start..]
            .find("\n\n")
            .map_or(original.len(), |i| start + i + 2);
        fs::write(&path, format!("{}{}", &original[..start], &original[end..])).unwrap();

        set_latency_offset(&dir, 12).unwrap();
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.input.latency_offset_ms, 12);
        assert_eq!(config.input.channel, 1);
    }

    #[test]
    fn refresh_film_keeps_the_rest() {
        let (_tmp, dir) = project();
        let path = dir.join("project.toml");
        let original = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("# my film\n{original}")).unwrap();
        let info = FilmInfo {
            duration_s: 60.25,
            size: 99,
            modified: "2026-11-23T08:00:00Z".to_owned(),
        };
        let change =
            refresh_film(&dir, Path::new("film.mp4"), &info, jiff::Timestamp::now()).unwrap();
        assert!(change.changed);
        assert_eq!(change.film, Path::new("film.mp4"));
        let config = crate::project::read_config(&dir).unwrap();
        assert_eq!(config.film, Path::new("film.mp4"));
        assert_eq!(config.film_info, info);
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .starts_with("# my film\n")
        );
    }

    #[test]
    fn refresh_film_refuses_when_the_project_was_pointed_elsewhere_meanwhile() {
        // `status --refresh-film` measured film.mp4; before it took the
        // lock, `takewise film --film v2.mp4` pointed the project at
        // another render. film.mp4's measurement must not land on v2.mp4.
        let (_tmp, dir) = project();
        let v2 = FilmInfo {
            duration_s: 55.0,
            size: 2,
            modified: "2026-11-26T09:00:00Z".to_owned(),
        };
        let at: jiff::Timestamp = "2026-11-26T10:00:00Z".parse().unwrap();
        set_film(&dir, Path::new("/renders/v2.mp4"), &v2, at).unwrap();
        let path = dir.join(PROJECT_FILE);
        let written = fs::read_to_string(&path).unwrap();

        let stale = FilmInfo {
            duration_s: 50.0,
            size: 1,
            modified: "2026-11-26T09:30:00Z".to_owned(),
        };
        let err = refresh_film(&dir, Path::new("film.mp4"), &stale, at).unwrap_err();
        assert!(
            matches!(
                &err,
                Error::FilmRepointed { measured, now }
                    if measured == Path::new("film.mp4") && now == Path::new("/renders/v2.mp4")
            ),
            "{err:?}"
        );
        assert_eq!(err.code(), "film-repointed");
        // Nothing written: v2's measurement and the record of film.mp4
        // as the film it replaced stay.
        assert_eq!(fs::read_to_string(&path).unwrap(), written);
        let config = Project::open(&dir).unwrap().config;
        assert_eq!(config.film_info, v2);
        assert_eq!(
            config.previous_film.map(|p| p.film),
            Some("film.mp4".into())
        );
    }

    #[test]
    fn set_film_points_at_a_new_render_and_keeps_the_rest() {
        let (_tmp, dir) = project();
        set_setup(
            &dir,
            &SetupInfo {
                date: "2026-11-23".to_owned(),
                input: "Duo".to_owned(),
                channel: 2,
                output: "Duo".to_owned(),
                room_floor_dbfs: None,
                speech_to_noise_db: None,
                from: None,
            },
        )
        .unwrap();
        let path = dir.join(PROJECT_FILE);
        let original = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("# my film\n{original}")).unwrap();
        let before = Project::open(&dir).unwrap().config;
        let script_before = script_text(&dir);
        let at: jiff::Timestamp = "2026-11-26T10:00:00.5Z".parse().unwrap();

        // A shorter render elsewhere: "today" (5 s, up to "question")
        // now runs past its end, and "question" (10 s) starts after it.
        let info = FilmInfo {
            duration_s: 9.5,
            size: 2,
            modified: "2026-11-26T09:00:00Z".to_owned(),
        };
        let change = set_film(&dir, Path::new("/renders/v2.mp4"), &info, at).unwrap();
        assert!(change.changed);
        assert_eq!(change.film, Path::new("/renders/v2.mp4"));
        let previous = PreviousFilm {
            film: "film.mp4".into(),
            duration_s: 51.5,
            size: 1,
            modified: "2026-11-22T20:05:11Z".to_owned(),
            replaced_at: "2026-11-26T10:00:00Z".to_owned(),
        };
        assert_eq!(change.previous.as_ref(), Some(&previous));
        let codes: Vec<_> = change
            .warnings
            .iter()
            .map(|w| (w.code, w.line.as_deref()))
            .collect();
        assert_eq!(
            codes,
            [
                ("film-duration-changed", None),
                ("slot-past-film-end", Some("today")),
                ("slot-past-film-end", Some("question")),
            ]
        );

        let config = Project::open(&dir).unwrap().config;
        assert_eq!(config.film, Path::new("/renders/v2.mp4"));
        assert_eq!(config.film_info, info);
        assert_eq!(config.previous_film, Some(previous));
        // The setup, the script and the file's comments stay.
        assert_eq!(config.setup, before.setup);
        assert_eq!(config.input, before.input);
        assert_eq!(script_text(&dir), script_before);
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .starts_with("# my film\n")
        );

        // The same film again, measured the same: nothing is written.
        let written = fs::read_to_string(&path).unwrap();
        let again = set_film(&dir, Path::new("/renders/v2.mp4"), &info, at).unwrap();
        assert!(!again.changed);
        assert_eq!(again.previous, None);
        assert_eq!(fs::read_to_string(&path).unwrap(), written);
        let kept = refresh_film(&dir, Path::new("/renders/v2.mp4"), &info, at).unwrap();
        assert!(!kept.changed);
        assert_eq!(kept.film, Path::new("/renders/v2.mp4"));
    }

    #[test]
    fn set_film_keeps_a_relative_path_to_the_same_file() {
        let (tmp, dir) = project();
        // `film = "film.mp4"`, a file in the project folder.
        let film = dir.join("film.mp4");
        fs::write(&film, b"film").unwrap();
        let canonical = fs::canonicalize(&film).unwrap();
        let info = FilmInfo {
            duration_s: 52.0,
            size: 4,
            modified: "2026-11-26T09:00:00Z".to_owned(),
        };
        let change = set_film(&dir, &canonical, &info, jiff::Timestamp::now()).unwrap();
        assert!(change.changed, "measured differently");
        assert_eq!(change.film, Path::new("film.mp4"));
        let config = Project::open(&dir).unwrap().config;
        assert_eq!(config.film, Path::new("film.mp4"));
        assert_eq!(config.film_info, info);
        let previous = config.previous_film.unwrap();
        assert_eq!(previous.film, Path::new("film.mp4"));
        assert!((previous.duration_s - 51.5).abs() < f64::EPSILON);
        drop(tmp);
    }

    #[test]
    fn set_film_writes_into_an_inline_film_info() {
        let (_tmp, dir) = project();
        let path = dir.join(PROJECT_FILE);
        let text = fs::read_to_string(&path).unwrap();
        let start = text.find("[film_info]").unwrap();
        let end = text[start..].find("\n\n").map_or(text.len(), |n| start + n);
        // An inline table comes before the first [table].
        let inline =
            "film_info = { duration_s = 51.5, size = 1, modified = \"2026-11-22T20:05:11Z\" }\n";
        let text = format!("{inline}{}{}", &text[..start], &text[end..]);
        fs::write(&path, &text).unwrap();
        assert_eq!(Project::open(&dir).unwrap().config.film_info.size, 1);
        let info = FilmInfo {
            duration_s: 60.0,
            size: 3,
            modified: "2026-11-26T09:00:00Z".to_owned(),
        };
        refresh_film(&dir, Path::new("film.mp4"), &info, jiff::Timestamp::now()).unwrap();
        let config = Project::open(&dir).unwrap().config;
        assert_eq!(config.film_info, info);
        assert!(config.previous_film.is_some());
    }

    #[test]
    fn script_set_unknown_line() {
        let (_tmp, dir) = project();
        let err = set_line_field(&dir, "nope", Field::Text("x".to_owned()), None).unwrap_err();
        assert!(
            matches!(err, Error::UnknownLine(ref id) if id == "nope"),
            "{err:?}"
        );
    }
}
