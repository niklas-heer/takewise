//! Text normalization and word alignment of a transcript against the script.
//!
//! Both the script line and the transcript go through [`normalize`], so that
//! spoken and written forms compare equal: case, punctuation and hyphens are
//! dropped, contractions expand ("don't" is `do not`), and numbers become
//! values, however they are written or said: "1,500", "1500", "fifteen
//! hundred" and "one thousand five hundred" are all `1500`; "one hundred and
//! five" is `105`, "two thousand and five" `2005`; a year said in two parts
//! ("eighteen sixty seven", "nineteen oh five") is its value; "1990s" and
//! "nineteen nineties" are `1990s`, "21st" and "twenty-first" `21st`, "3.5"
//! and "three point five zero" `3.5` (a decimal is its value), "$5" and
//! "five dollars" `5 dollars`, "$3.50" and "three dollars (and) fifty
//! cents" `3.5 dollars`; cents not named stay a number of their own ("five
//! dollars twenty years ago" is `5 dollars 20 years ago`), and [`align`]
//! joins them against the amount with cents ("five dollars twenty" and
//! "$5.20"); a sign is kept, so "-5", "minus five" and
//! "negative five" are `-5`, never `5`, and "-$5" and "minus five dollars"
//! are `-5 dollars`; after a number, "minus" and a free-standing dash are
//! the word `minus` ("ten minus five" and "10 - 5" are `10 minus 5`). A lone whole one stays the word `one`, since
//! it is often not a number ("every one"), and "first" and "second" are
//! ordinals only when attached ("twenty-first"), never in "a sixty second
//! timer". A number said over
//! several heard words is one token, timed from its first word to its last,
//! but never across punctuation: "pick twenty, one at a time" is `20 one`.
//! [`align`] still matches a number split in two on one side against the
//! joined form on the other (`60 second` and `62nd`, `20 first` and `21st`),
//! a clock time with a colon such as `11:30` on either side against "eleven
//! thirty", `11 30` or `11.30` (as whisper writes it) on the other, a full
//! hour such as `10:00` against "ten", `10`, `10.00` or "ten o'clock", and
//! "alright" against "all right"; without a colon on one side, two numbers
//! are never a time.
//!
//! An `'s` or a trailing apostrophe is kept as a mark on its [`Token`], since
//! it changes what the token may be heard as. [`align`] accepts a heard
//! `links`, `link is` or `link's` for a script `link's`, `families` for
//! `family's`, and `Niklas` for `Niklas's` or `Niklas'`; a plain script word
//! only accepts its own spelling (with or without a heard apostrophe), so
//! "the light is below" heard as "the lights below" is a difference. Two
//! words on one side against their concatenation on the other ("every day"
//! and "everyday", "every one" and "everyone") are one substitution, a
//! possible mishearing, since they often mean different things; joined by a
//! hyphen they are one word spelled two ways ("voice-over" and "voiceover",
//! "e-mail" and "email") and match. Diffs name
//! the words as written in the script or said in the transcript, lowercased
//! and without punctuation: `second` (not `2nd`), `1,867`, `eighteen
//! sixty-eight`, `link's`.
//!
//! An `'d` is "had" or "would", whichever is heard. The end of a contraction
//! is easily swallowed or missed: `I'd stayed` heard "I stayed" is one
//! substitution naming `i'd`, a possible mishearing, never a missing "had".
//! A lost `n't` changes the meaning and stays a missing `not`.
//!
//! What else counts as the same word is up to the project ([`WordRules`]):
//! in English, British and American spellings (`colour`, `color`), and the
//! names it lists in `[check] names`, which whisper spells as it hears them,
//! even in several words (`mauss ul` for `Mossel`), as long as the
//! spelling sounds like the name. Any other word heard in pieces that sound
//! like it is one substitution, not extra or missing words.

use std::collections::BTreeSet;

use crate::ledger::{Word, WordDiff, WordDiffKind};
use crate::project::CheckConfig;
use crate::pronounce::Pronunciations;
use crate::{sounds, spelling};

/// The version of the rules that compare a transcript with the script,
/// written to each check's `checker` (see [`WordRules::tag`]). Raise it when
/// a change here can give another verdict for the same words: takes checked
/// by older rules are then checked again from the words they have.
const RULES: u32 = 2;

/// What the project's `[check]` settings let count as the same word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordRules {
    /// The words of the names, normalized; an `'s` is not part of them.
    names: BTreeSet<String>,
    /// The names, as [`written`] has them, that `[pronounce]` respells, with
    /// the respelling: whisper may spell what it says, not the name.
    says: Vec<(String, String)>,
    english: bool,
}

impl Default for WordRules {
    fn default() -> Self {
        WordRules::new(&CheckConfig::default(), &Pronunciations::new())
    }
}

impl WordRules {
    /// The rules of a project's `[check]` and `[pronounce]`, whose words are
    /// names too.
    pub fn new(config: &CheckConfig, pronounce: &Pronunciations) -> WordRules {
        WordRules {
            says: pronounce
                .iter()
                .filter_map(|(word, how)| Some((written(&normalize(word)), how.say.clone()?)))
                .collect(),
            names: config
                .names
                .iter()
                .chain(pronounce.keys())
                .flat_map(|name| normalize(name))
                .filter(Token::is_letters)
                .map(|token| token.text)
                .collect(),
            english: matches!(config.language.as_str(), "en" | "english"),
        }
    }

    /// The rules as a check's `checker` names them, `2` or, with names,
    /// `2+names:1f2e3d4c`, so a changed list is seen.
    pub fn tag(&self) -> String {
        if self.names.is_empty() {
            return RULES.to_string();
        }
        // FNV-1a: the tag is stored, so it must not change between builds.
        let mut hash = 0x811c_9dc5_u32;
        let says = self.says.iter().flat_map(|(name, say)| [name, say]);
        for byte in self
            .names
            .iter()
            .chain(says)
            .flat_map(|text| text.bytes().chain([0]))
        {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        format!("{RULES}+names:{hash:08x}")
    }

    fn is_name(&self, token: &Token) -> bool {
        self.names.contains(&token.text)
    }
}

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// How a token ended before normalization: a script's `link's` keeps that
/// it had an apostrophe, which allows heard forms a plain `links` does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Apostrophe {
    /// No apostrophe: `links`.
    None,
    /// An `'s` ending, the text without it: `link's` is `link`.
    S,
    /// A trailing apostrophe, the text without it: `Niklas'` is `niklas`.
    Trailing,
}

/// One normalized word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    pub apostrophe: Apostrophe,
    /// Punctuation such as a comma stands between this token and the one
    /// before it, so the two are never one number.
    after_break: bool,
    /// A hyphen joins this token to the one before it: "voice-over".
    after_hyphen: bool,
    /// The end of a contraction, such as the `'d` of "I'd", which belongs
    /// to the token before it; never the `not` of "don't".
    contracted: bool,
    /// The words as written or said, lowercased and without punctuation,
    /// which diffs name: `second`, `1,867`, `eighteen sixty-eight`, `$5`.
    written: String,
}

impl Token {
    fn plain(text: impl Into<String>) -> Token {
        Token::new(text, Apostrophe::None)
    }

    fn new(text: impl Into<String>, apostrophe: Apostrophe) -> Token {
        let mut token = Token {
            text: text.into(),
            apostrophe,
            after_break: false,
            after_hyphen: false,
            contracted: false,
            written: String::new(),
        };
        token.written = token.display();
        token
    }

    /// The normalized token: `link's`, `niklas'`, `kindred`, `1867`.
    pub fn display(&self) -> String {
        match self.apostrophe {
            Apostrophe::None => self.text.clone(),
            Apostrophe::S => format!("{}'s", self.text),
            Apostrophe::Trailing => format!("{}'", self.text),
        }
    }

    fn is_plain(&self, text: &str) -> bool {
        self.apostrophe == Apostrophe::None && self.text == text
    }

    /// Whether the token is a word of letters, with an `'s` or without.
    fn is_letters(&self) -> bool {
        !self.text.is_empty() && self.text.chars().all(char::is_alphabetic)
    }

    fn is_plain_word(&self) -> bool {
        self.apostrophe == Apostrophe::None && self.text.chars().all(char::is_alphabetic)
    }
}

/// The plural of a stem ending in a consonant and `y`: `family` is
/// `families`.
fn ies_plural(stem: &str) -> Option<String> {
    let base = stem.strip_suffix('y')?;
    let before = base.chars().last()?;
    (!"aeiou".contains(before)).then(|| format!("{base}ies"))
}

/// Whether a heard token stands for an expected one. Beyond equal tokens, a
/// script token with an apostrophe accepts what it sounds like: `link's` the
/// heard `links`, `family's` `families`, `Niklas's` and `Niklas'` the heard
/// `Niklas`. A plain script token accepts only a heard token spelled the
/// same without its apostrophe (`links` the heard `link's`), never a plural
/// for a separate "is".
fn same(expected: &Token, heard: &Token) -> bool {
    use Apostrophe::{None, S, Trailing};
    if let Some((hours, minutes)) = clock(&expected.text)
        && heard.apostrophe == None
        && heard.text == format!("{hours}{minutes:02}")
    {
        return true;
    }
    if is_time_as_decimal(expected, heard)
        || is_time_as_decimal(heard, expected)
        || is_full_hour(expected, heard)
        || is_full_hour(heard, expected)
    {
        return true;
    }
    if let (Some(a), Some(b)) = (whole_number(expected), whole_number(heard))
        && a == b
    {
        return true;
    }
    if is_had_or_would(expected, heard) || is_had_or_would(heard, expected) {
        return true;
    }
    let stem = expected.text.as_str();
    match (expected.apostrophe, heard.apostrophe) {
        (a, b) if a == b => expected.text == heard.text,
        (None, S) => expected.text == format!("{}s", heard.text),
        (None | S, Trailing) | (Trailing, None | S) => expected.text == heard.text,
        (S, None) => {
            heard.text == format!("{stem}s")
                || (stem.ends_with('s') && heard.text == stem)
                || ies_plural(stem).is_some_and(|plural| heard.text == plural)
        }
        _ => false,
    }
}

/// Whether `short` is a contracted `'d` and `full` a word it stands for.
fn is_had_or_would(short: &Token, full: &Token) -> bool {
    short.contracted
        && short.text == CONTRACTED_D
        && ["had", "would", "did"]
            .iter()
            .any(|word| full.is_plain(word))
}

/// Whether `decimal` is the clock time `time` written with a point, as
/// whisper and British English write "nine thirty": `9.30` (`9.3` once
/// normalized) for `9:30`, `9.05` for `9:05`.
fn is_time_as_decimal(time: &Token, decimal: &Token) -> bool {
    let Some((hours, minutes)) = clock(&time.text) else {
        return false;
    };
    let Some((int, frac)) = decimal.text.split_once('.') else {
        return false;
    };
    decimal.apostrophe == Apostrophe::None
        && int.parse() == Ok(hours)
        && (1..=2).contains(&frac.len())
        && frac.chars().all(|c| c.is_ascii_digit())
        && format!("{frac:0<2}").parse() == Ok(minutes)
}

/// Whether `hour` is the full hour `time` said without its minutes: `10`
/// for `10:00`, as "ten", "10" or whisper's `10.00` (`10` once normalized)
/// say it.
fn is_full_hour(time: &Token, hour: &Token) -> bool {
    clock(&time.text).is_some_and(|(hours, minutes)| {
        minutes == 0 && whole_number(hour) == Some((hours, Form::Cardinal))
    })
}

/// A clock time with a colon, such as `11:30`: its hours and minutes.
fn clock(text: &str) -> Option<(u64, u64)> {
    let (hours, minutes) = text.split_once(':')?;
    let digits = |s: &str, lengths: std::ops::RangeInclusive<usize>| {
        lengths.contains(&s.len()) && s.chars().all(|c| c.is_ascii_digit())
    };
    if !digits(hours, 1..=2) || !digits(minutes, 2..=2) {
        return None;
    }
    let (hours, minutes) = (hours.parse().ok()?, minutes.parse().ok()?);
    (hours <= 23 && minutes <= 59).then_some((hours, minutes))
}

/// A whole number token's value and form: `21` and `one` are cardinals,
/// `21st`, `first` and `second` ordinals, `1990s` a plural.
fn whole_number(token: &Token) -> Option<(u64, Form)> {
    if token.apostrophe != Apostrophe::None {
        return None;
    }
    let text = token.text.as_str();
    let parse = |digits: &str| -> Option<u64> {
        let all = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
        all.then(|| digits.parse().ok()).flatten()
    };
    match text {
        "one" => return Some((1, Form::Cardinal)),
        "first" => return Some((1, Form::Ordinal)),
        "second" => return Some((2, Form::Ordinal)),
        _ => {}
    }
    if let Some(value) = parse(text) {
        return Some((value, Form::Cardinal));
    }
    if let Some(value) = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|suffix| text.strip_suffix(suffix).and_then(parse))
    {
        return Some((value, Form::Ordinal));
    }
    text.strip_suffix('s')
        .and_then(parse)
        .map(|value| (value, Form::Plural))
}

/// How two adjacent tokens on one side match one token on the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Join {
    /// The same words, written differently: a contracted "is" (`link is`
    /// and `link's`), a number in two parts (`sixty second` and `62nd`, `20
    /// first` and `21st`), a clock time (`11:30` and `11 30`, or "nine
    /// thirty" and `9:30`), a hyphenated word (`voice-over` and
    /// `voiceover`) or "all right" and "alright".
    Same,
    /// Two separate words heard or written as one (`every day` and
    /// `everyday`): a possible mishearing.
    Compound,
}

/// One word that whisper may write as two, and the two: "alright" and "all
/// right".
const SPLIT_SPELLINGS: [(&str, &str, &str); 1] = [("alright", "all", "right")];

/// Whether `first` and `second` are `one` on the other side.
fn pair_is_one(first: &Token, second: &Token, one: &Token) -> Option<Join> {
    let contracted =
        one.apostrophe == Apostrophe::S && first.is_plain(&one.text) && second.is_plain("is");
    let spelled = SPLIT_SPELLINGS
        .iter()
        .any(|&(joined, a, b)| one.is_plain(joined) && first.is_plain(a) && second.is_plain(b));
    // "ten o'clock" is `10:00`.
    let full_hour = second.is_plain("o'clock")
        && clock(&one.text).is_some_and(|(hours, minutes)| {
            minutes == 0 && whole_number(first) == Some((hours, Form::Cardinal))
        });
    if contracted || spelled || full_hour {
        return Some(Join::Same);
    }
    // "I'd" heard "I": the ending was swallowed or missed.
    if second.contracted && first.is_plain(&one.text) && one.is_plain_word() {
        return Some(Join::Compound);
    }
    let joined = one.text.len() == first.text.len() + second.text.len()
        && one.text.starts_with(&first.text)
        && one.text.ends_with(&second.text);
    if first.is_plain_word() && second.is_plain_word() && one.is_plain_word() && joined {
        // A hyphenated pair is one word spelled two ways ("voice-over",
        // "voiceover"); an open pair may mean something else ("every one").
        return Some(if second.after_hyphen {
            Join::Same
        } else {
            Join::Compound
        });
    }
    if second.after_break {
        return None;
    }
    let (Some((a, a_form)), Some((b, b_form))) = (whole_number(first), whole_number(second)) else {
        return None;
    };
    if let Some((hours, minutes)) = clock(&one.text)
        && a_form == Form::Cardinal
        && b_form == Form::Cardinal
        && (a, b) == (hours, minutes)
        && minutes >= 10
    {
        return Some(Join::Same);
    }
    let split = a_form == Form::Cardinal
        && a >= 20
        && a % 10 == 0
        && (1..=9).contains(&b)
        && b_form != Form::Plural
        && whole_number(one) == Some((a + b, b_form));
    split.then_some(Join::Same)
}

/// Whether an amount, its currency and unnamed cents (`5 dollars 20`) are
/// the amount with the cents on the other side (`5.2 dollars`): "five
/// dollars twenty" and "$5.20".
fn amount_is_one(
    amount: &Token,
    unit: &Token,
    cents: &Token,
    one: &Token,
    one_unit: &Token,
) -> bool {
    let currency = |token: &Token| {
        (token.apostrophe == Apostrophe::None)
            .then(|| currency_word(&token.text))
            .flatten()
    };
    let Some(named) = currency(unit) else {
        return false;
    };
    if currency(one_unit) != Some(named) || cents.after_break || unit.after_break {
        return false;
    }
    let Some((c, Form::Cardinal)) = whole_number(cents) else {
        return false;
    };
    let (Some((negative, int)), Some((int_text, frac))) =
        (signed_whole(amount), one.text.split_once('.'))
    else {
        return false;
    };
    let one_negative = int_text.starts_with('-');
    let one_int = int_text.trim_start_matches('-');
    one.apostrophe == Apostrophe::None
        && (1..=99).contains(&c)
        && one_negative == negative
        && one_int.parse() == Ok(int)
        && (1..=2).contains(&frac.len())
        && frac.chars().all(|ch| ch.is_ascii_digit())
        && format!("{frac:0<2}").parse() == Ok(c)
}

/// A whole cardinal with its sign: `-5` is (true, 5), `one` (false, 1).
fn signed_whole(token: &Token) -> Option<(bool, u64)> {
    match token.text.strip_prefix('-') {
        Some(digits) if token.apostrophe == Apostrophe::None => {
            let all = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
            all.then(|| digits.parse().ok().map(|int| (true, int)))
                .flatten()
        }
        _ => match whole_number(token)? {
            (int, Form::Cardinal) => Some((false, int)),
            _ => None,
        },
    }
}

/// Lowercase words with punctuation removed, contractions expanded and
/// numbers as values.
pub fn normalize(text: &str) -> Vec<Token> {
    normalize_parts(&[text])
        .into_iter()
        .map(|(token, _, _)| token)
        .collect()
}

/// [`normalize`] over the consecutive parts of one text (the heard words),
/// each token with the first and last part it came from: a number said in
/// several heard words is one token.
fn normalize_parts(parts: &[&str]) -> Vec<(Token, usize, usize)> {
    let mut items: Vec<Lexed> = Vec::new();
    let mut pending = Sep::Space;
    // The part of a free-standing dash just read.
    let mut dash: Option<usize> = None;
    for (index, part) in parts.iter().enumerate() {
        let (raws, trailing) = raw_tokens(part);
        for (raw, sep) in raws {
            let sep = pending.max(sep);
            if raw == "-" {
                // Dropped unless it stands between two numbers; what stood
                // before it carries on to the next token.
                dash = Some(index);
                pending = sep;
                continue;
            }
            pending = Sep::Space;
            let first = items.len();
            let after_number = items.last().is_some_and(is_number_item);
            lex(&raw, index, sep, &mut items);
            // "10 - 5" is "ten minus five".
            if let Some(part) = dash.take()
                && after_number
                && items
                    .get(first)
                    .is_some_and(|l| l.sep == Sep::Space && is_number_item(l))
            {
                let minus = Token::plain("minus");
                items.insert(
                    first,
                    Lexed {
                        item: Item::Word(minus),
                        part,
                        sep: Sep::Space,
                        raw: "-".to_owned(),
                    },
                );
            }
        }
        pending = pending.max(trailing);
    }
    let words = number_words(&items);
    let mut out = Vec::new();
    let mut k = 0;
    while let Some(lexed) = items.get(k) {
        // A number ends at punctuation.
        let end = (k + 1..items.len())
            .find(|&i| items[i].sep == Sep::Break)
            .unwrap_or(items.len());
        let after_break = lexed.sep == Sep::Break;
        let after_hyphen = lexed.sep == Sep::Hyphen;
        if let Some((tokens, next)) = number_phrase(&items[..end], &words[..end], k) {
            let last = items
                .get(next.saturating_sub(1))
                .map_or(lexed.part, |l| l.part);
            let mut written = String::new();
            for (n, said) in items.get(k..next).unwrap_or_default().iter().enumerate() {
                if n > 0 {
                    written.push(if said.sep == Sep::Hyphen { '-' } else { ' ' });
                }
                written.push_str(&said.raw);
            }
            // A currency's unit token keeps its own name.
            out.extend(tokens.into_iter().enumerate().map(|(n, token)| {
                let written = if n == 0 {
                    written.clone()
                } else {
                    token.written
                };
                let token = Token {
                    after_break,
                    after_hyphen,
                    written,
                    ..token
                };
                (token, lexed.part, last)
            }));
            k = next.max(k + 1);
            continue;
        }
        if let Item::Word(token) | Item::Other(token) = &lexed.item {
            let token = Token {
                after_break,
                after_hyphen,
                ..token.clone()
            };
            out.push((token, lexed.part, lexed.part));
        }
        k += 1;
    }
    out
}

/// Whether an item is a number, in digits or a number word ("first" and
/// "second" alone are words, see [`number_words`]).
fn is_number_item(lexed: &Lexed) -> bool {
    match &lexed.item {
        Item::Number(_) => true,
        Item::Word(token) => {
            token.apostrophe == Apostrophe::None
                && !matches!(token.text.as_str(), "first" | "second")
                && number_word(&token.text).is_some()
        }
        Item::Other(_) => false,
    }
}

/// The plain words that may be part of a number, by item. "first" and
/// "second" are only ordinals when attached to a number word before them
/// ("twenty-first"); alone they are words ("a sixty second timer", "first
/// we go").
fn number_words(items: &[Lexed]) -> Vec<Option<&str>> {
    fn plain(lexed: &Lexed) -> Option<&str> {
        match &lexed.item {
            Item::Word(token) if token.apostrophe == Apostrophe::None => Some(token.text.as_str()),
            _ => None,
        }
    }
    items
        .iter()
        .enumerate()
        .map(|(k, lexed)| {
            let word = plain(lexed)?;
            let attached = lexed.sep == Sep::Hyphen
                && k.checked_sub(1)
                    .and_then(|before| items.get(before))
                    .and_then(plain)
                    .is_some_and(|before| number_word(before).is_some());
            let loose = matches!(word, "first" | "second") && !attached;
            (!loose).then_some(word)
        })
        .collect()
}

/// What stands between a raw token and the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Sep {
    /// Space, or nothing.
    Space,
    /// A hyphen right between two words: "twenty-first".
    Hyphen,
    /// Punctuation such as a comma, a full stop or a dash.
    Break,
}

/// A raw token read: what it is, the heard word it came from and what
/// stands before it.
struct Lexed {
    item: Item,
    part: usize,
    sep: Sep,
    /// As written: `1,500`, `$5`, `twenty`, `link's`.
    raw: String,
}

/// A raw token before numbers are read.
enum Item {
    Word(Token),
    Number(Number),
    /// Has digits but is not a number, such as `mp3`.
    Other(Token),
}

/// A number written with digits.
struct Number {
    value: Value,
    form: Form,
    /// The singular and plural of a currency symbol before it.
    currency: Option<(&'static str, &'static str)>,
}

/// A number's value as written: digits before and after the decimal point.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Value {
    negative: bool,
    int: u64,
    frac: String,
}

impl Value {
    fn whole(int: u64) -> Value {
        Value {
            negative: false,
            int,
            frac: String::new(),
        }
    }

    /// The value times a power of ten, when that is whole and fits: `1.5`
    /// million is 1500000.
    fn scaled(&self, scale: u64) -> Option<Value> {
        let zeros = usize::try_from(scale.checked_ilog10()?).ok()?;
        let pad = zeros.checked_sub(self.frac.len())?;
        let frac = if self.frac.is_empty() {
            0
        } else {
            self.frac.parse::<u64>().ok()?
        };
        let pad = 10_u64.checked_pow(u32::try_from(pad).ok()?)?;
        let int = self
            .int
            .checked_mul(scale)?
            .checked_add(frac.checked_mul(pad)?)?;
        Some(Value {
            negative: self.negative,
            ..Value::whole(int)
        })
    }

    /// The canonical token: `1867`, `-5`, `3.5`, `21st`, `1990s`; a lone
    /// whole one stays the word `one` ("every one", "no one").
    fn render(&self, form: Form) -> String {
        let sign = if self.negative { "-" } else { "" };
        match form {
            Form::Cardinal if self.frac.is_empty() && self.int == 1 && !self.negative => {
                "one".to_owned()
            }
            Form::Cardinal if self.frac.is_empty() => format!("{sign}{}", self.int),
            Form::Cardinal => format!("{sign}{}.{}", self.int, self.frac),
            Form::Ordinal => {
                let suffix = match (self.int % 10, self.int % 100) {
                    (_, 11..=13) => "th",
                    (1, _) => "st",
                    (2, _) => "nd",
                    (3, _) => "rd",
                    _ => "th",
                };
                format!("{}{suffix}", self.int)
            }
            Form::Plural => format!("{}s", self.int),
        }
    }
}

/// How a number is said: `five`, `fifth`, or `fifties` (a decade).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Cardinal,
    Ordinal,
    Plural,
}

/// Where a number word may stand in a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Zero to nine.
    Unit,
    /// Ten to nineteen.
    Teen,
    /// Twenty to ninety.
    Tens,
    Hundred,
    /// Thousand and up.
    Scale,
}

#[derive(Debug, Clone, Copy)]
struct NumberWord {
    value: u64,
    kind: Kind,
    form: Form,
}

const SCALES: [(&str, u64); 5] = [
    ("hundred", 100),
    ("thousand", 1_000),
    ("million", 1_000_000),
    ("billion", 1_000_000_000),
    ("trillion", 1_000_000_000_000),
];

fn number_word(word: &str) -> Option<NumberWord> {
    let found = |value, kind, form| Some(NumberWord { value, kind, form });
    for (value, name) in (0_u64..).zip(ONES) {
        let kind = if value < 10 { Kind::Unit } else { Kind::Teen };
        if word == name {
            return found(value, kind, Form::Cardinal);
        }
        if word == ordinal(name) {
            return found(value, kind, Form::Ordinal);
        }
    }
    for (tens, name) in (0_u64..).zip(TENS).skip(2) {
        let value = tens * 10;
        if word == name {
            return found(value, Kind::Tens, Form::Cardinal);
        }
        if word == ordinal(name) {
            return found(value, Kind::Tens, Form::Ordinal);
        }
        if name
            .strip_suffix('y')
            .is_some_and(|stem| word.strip_suffix("ies") == Some(stem))
        {
            return found(value, Kind::Tens, Form::Plural);
        }
    }
    for (name, value) in SCALES {
        let kind = if value == 100 {
            Kind::Hundred
        } else {
            Kind::Scale
        };
        if word == name {
            return found(value, kind, Form::Cardinal);
        }
        if word == ordinal(name) {
            return found(value, kind, Form::Ordinal);
        }
        if value == 100 && word == "hundreds" {
            return found(value, kind, Form::Plural);
        }
    }
    None
}

fn word_at<'a>(words: &[Option<&'a str>], i: usize) -> Option<&'a str> {
    words.get(i).copied().flatten()
}

fn number_at(words: &[Option<&str>], i: usize) -> Option<NumberWord> {
    word_at(words, i).and_then(number_word)
}

/// A digit said as a word in a decimal: `five`, `zero` or `oh`.
fn digit_at(words: &[Option<&str>], i: usize) -> Option<char> {
    if word_at(words, i) == Some("oh") {
        return Some('0');
    }
    let word = number_at(words, i).filter(|w| w.kind == Kind::Unit && w.form == Form::Cardinal)?;
    char::from_digit(u32::try_from(word.value).ok()?, 10)
}

/// A number from 0 to 99 in words starting at `i`: its value, form and the
/// index after it.
fn small(words: &[Option<&str>], i: usize) -> Option<(u64, Form, usize)> {
    let word = number_at(words, i)?;
    match word.kind {
        Kind::Unit | Kind::Teen => Some((word.value, word.form, i + 1)),
        Kind::Tens => {
            if word.form == Form::Cardinal
                && let Some(unit) = number_at(words, i + 1)
                && unit.kind == Kind::Unit
                && unit.value > 0
            {
                return Some((word.value + unit.value, unit.form, i + 2));
            }
            Some((word.value, word.form, i + 1))
        }
        Kind::Hundred | Kind::Scale => None,
    }
}

/// A number below ten thousand without a scale word: up to 99 hundreds and
/// a rest ("fifteen hundred", "three hundred and five", "a hundred"), or a
/// year said in two parts ("eighteen sixty seven", "nineteen oh five",
/// "nineteen nineties").
fn group(words: &[Option<&str>], i: usize) -> Option<(u64, Form, usize)> {
    let a_hundred = word_at(words, i) == Some("a")
        && number_at(words, i + 1).is_some_and(|w| w.kind == Kind::Hundred);
    let (value, form, j) = if a_hundred {
        (1, Form::Cardinal, i + 1)
    } else {
        small(words, i)?
    };
    if form != Form::Cardinal {
        return Some((value, form, j));
    }
    if let Some(hundred) = number_at(words, j)
        && hundred.kind == Kind::Hundred
        && value > 0
    {
        let hundreds = value * 100;
        if hundred.form != Form::Cardinal {
            return Some((hundreds, hundred.form, j + 1));
        }
        let rest_at = if word_at(words, j + 1) == Some("and") {
            j + 2
        } else {
            j + 1
        };
        if let Some((rest, rest_form, next)) = small(words, rest_at)
            && rest > 0
            && rest_form != Form::Plural
        {
            return Some((hundreds + rest, rest_form, next));
        }
        return Some((hundreds, Form::Cardinal, j + 1));
    }
    // A year in two parts starts with one word from ten to twenty.
    if (10..=20).contains(&value) && j == i + 1 {
        if word_at(words, j) == Some("oh")
            && let Some(unit) = number_at(words, j + 1)
            && unit.kind == Kind::Unit
            && unit.value > 0
        {
            return Some((value * 100 + unit.value, unit.form, j + 2));
        }
        if let Some((low, low_form, next)) = small(words, j)
            && low >= 10
        {
            return Some((value * 100 + low, low_form, next));
        }
    }
    Some((value, form, j))
}

/// A whole number in words starting at `i`: groups joined by falling scale
/// words, as in "two thousand and five" or "a million two hundred
/// thousand". `None` when no number starts there or it does not fit.
fn cardinal(words: &[Option<&str>], i: usize) -> Option<(u64, Form, usize)> {
    let a_scale = word_at(words, i) == Some("a")
        && number_at(words, i + 1).is_some_and(|w| w.kind == Kind::Scale);
    let (mut value, mut form, mut next) = if a_scale {
        (1, Form::Cardinal, i + 1)
    } else {
        group(words, i)?
    };
    let mut total: u64 = 0;
    let mut last_scale = u64::MAX;
    loop {
        let scale = number_at(words, next).filter(|w| {
            w.kind == Kind::Scale && w.value < last_scale && form == Form::Cardinal && value > 0
        });
        let Some(scale) = scale else {
            return Some((total.checked_add(value)?, form, next));
        };
        total = total.checked_add(value.checked_mul(scale.value)?)?;
        last_scale = scale.value;
        next += 1;
        if scale.form != Form::Cardinal {
            return Some((total, scale.form, next));
        }
        let rest_at = if word_at(words, next) == Some("and") {
            next + 1
        } else {
            next
        };
        let larger_scale_after = |at: usize| {
            number_at(words, at).is_some_and(|w| w.kind == Kind::Scale && w.value >= last_scale)
        };
        match group(words, rest_at) {
            Some((rest, rest_form, after)) if !larger_scale_after(after) => {
                value = rest;
                form = rest_form;
                next = after;
            }
            _ => return Some((total, Form::Cardinal, next)),
        }
    }
}

/// The canonical tokens of a number starting at item `k` and the index after
/// it, or `None` when no number starts there.
fn number_phrase(items: &[Lexed], words: &[Option<&str>], k: usize) -> Option<(Vec<Token>, usize)> {
    // "minus five" and "negative five" are `-5`; after a number, "minus" is
    // the word ("ten minus five").
    let after_number = k
        .checked_sub(1)
        .and_then(|before| items.get(before))
        .is_some_and(is_number_item)
        && items.get(k).is_some_and(|l| l.sep != Sep::Break);
    let operator = after_number && word_at(words, k) == Some("minus");
    if !operator
        && matches!(word_at(words, k), Some("minus" | "negative"))
        && items.get(k + 1).is_some_and(|l| l.sep != Sep::Break)
        && let Some((mut tokens, next)) = number_phrase(items, words, k + 1)
        && let Some(first) = tokens.first_mut()
        && let Some(negated) = negate(&first.text)
    {
        first.text = negated;
        return Some((tokens, next));
    }
    let (value, form, mut next, currency) = match &items.get(k)?.item {
        Item::Number(number) => (number.value.clone(), number.form, k + 1, number.currency),
        Item::Word(_) => {
            let (int, form, mut next) = cardinal(words, k)?;
            let mut value = Value::whole(int);
            let mut currency = None;
            if form == Form::Cardinal && word_at(words, next) == Some("point") {
                let digits: String = (next + 1..).map_while(|i| digit_at(words, i)).collect();
                if !digits.is_empty() {
                    next += 1 + digits.len();
                    value.frac = digits;
                }
            } else if form == Form::Cardinal
                && let Some(unit) = word_at(words, next).and_then(currency_word)
                && let Some((cents, after)) = cents_at(words, next + 1)
            {
                // "three dollars fifty cents" is `3.5 dollars`, as "$3.50" is.
                value.frac = format!("{cents:02}");
                currency = Some(unit);
                next = after;
            }
            (value, form, next, currency)
        }
        Item::Other(_) => return None,
    };
    let mut value = value;
    // A decimal compares by value: "3.50" is "three point five".
    value.frac.truncate(value.frac.trim_end_matches('0').len());
    if form == Form::Cardinal
        && (matches!(items.get(k).map(|l| &l.item), Some(Item::Number(_)))
            || !value.frac.is_empty())
        && let Some(scale) = number_at(words, next).filter(|w| w.form == Form::Cardinal)
        && matches!(scale.kind, Kind::Hundred | Kind::Scale)
        && let Some(scaled) = value.scaled(scale.value)
    {
        value = scaled;
        next += 1;
    }
    let text = value.render(form);
    let mut tokens = Vec::new();
    if let Some((one, many)) = currency {
        let unit = if text == "one" { one } else { many };
        tokens.push(Token::plain(text));
        tokens.push(Token::plain(unit));
    } else {
        tokens.push(Token::plain(text));
    }
    Some((tokens, next))
}

/// The singular and plural of a currency named in words: `dollars` is
/// (`dollar`, `dollars`).
fn currency_word(word: &str) -> Option<(&'static str, &'static str)> {
    [
        ("dollar", "dollars"),
        ("euro", "euros"),
        ("pound", "pounds"),
    ]
    .into_iter()
    .find(|(one, many)| word == *one || word == *many)
}

/// The cents named after a currency word, from 1 to 99, and the index after
/// them: "fifty cents", "and fifty pence". Unnamed cents ("five dollars
/// twenty") stay a number of their own, since the number may count
/// something else ("five dollars twenty years ago"); [`align`] joins them
/// with the amount against "$5.20".
fn cents_at(words: &[Option<&str>], i: usize) -> Option<(u64, usize)> {
    let at = if word_at(words, i) == Some("and") {
        i + 1
    } else {
        i
    };
    let (cents, form, after) = small(words, at)?;
    let named = matches!(word_at(words, after), Some("cent" | "cents" | "pence"));
    (form == Form::Cardinal && (1..=99).contains(&cents) && named).then_some((cents, after + 1))
}

/// A cardinal token with a minus sign: `5` is `-5`, `one` `-1`; `None` for
/// one that has a sign already or is no cardinal.
fn negate(text: &str) -> Option<String> {
    if text == "one" {
        return Some("-1".to_owned());
    }
    let cardinal = text.starts_with(|c: char| c.is_ascii_digit())
        && text.chars().all(|c| c.is_ascii_digit() || c == '.');
    cardinal.then(|| format!("-{text}"))
}

/// One raw token as items: words, contractions, or a number in digits. A
/// clock time such as `11:30` stays one token; other digits around a colon
/// are separate numbers.
fn lex(raw: &str, part: usize, sep: Sep, items: &mut Vec<Lexed>) {
    let token = raw.trim_start_matches('\'');
    let bare = token.trim_end_matches('\'');
    if bare.is_empty() {
        return;
    }
    let mut push = |item: Item, sep: Sep, raw: String| {
        items.push(Lexed {
            item,
            part,
            sep,
            raw,
        });
    };
    if bare.contains(':') && clock(bare).is_none() {
        for (n, piece) in bare.split(':').enumerate() {
            lex(piece, part, if n == 0 { sep } else { Sep::Break }, items);
        }
    } else if bare.chars().any(|c| c.is_ascii_digit()) {
        let item = lex_number(bare).map_or_else(|| Item::Other(Token::plain(bare)), Item::Number);
        push(item, sep, bare.to_owned());
    } else if bare.len() < token.len() {
        let token = Token::new(bare, Apostrophe::Trailing);
        let raw = token.written.clone();
        push(Item::Word(token), sep, raw);
    } else {
        let mut tokens = Vec::new();
        expand_contraction(bare, &mut tokens);
        for (n, token) in tokens.into_iter().enumerate() {
            let raw = token.written.clone();
            push(
                Item::Word(token),
                if n == 0 { sep } else { Sep::Space },
                raw,
            );
        }
    }
}

/// A number in digits: `1,500`, `-5`, `3.5`, `21st`, `1990s`, `$5`; `None`
/// for anything else (`mp3`) or a number too large to hold.
fn lex_number(token: &str) -> Option<Number> {
    let (negative, token) = match token.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, token),
    };
    let mut chars = token.chars();
    let currency = match chars.next() {
        Some('$') => Some(("dollar", "dollars")),
        Some('€') => Some(("euro", "euros")),
        Some('£') => Some(("pound", "pounds")),
        _ => None,
    };
    let rest = if currency.is_some() {
        chars.as_str()
    } else {
        token
    };
    let ends_in_digit = |s: &str| s.ends_with(|c: char| c.is_ascii_digit());
    let ordinal = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|suffix| rest.strip_suffix(suffix).filter(|d| ends_in_digit(d)));
    let plural = rest
        .strip_suffix("'s")
        .or_else(|| rest.strip_suffix('s'))
        .filter(|d| ends_in_digit(d));
    let (digits, form) = match (ordinal, plural) {
        (Some(digits), _) => (digits, Form::Ordinal),
        (None, Some(digits)) => (digits, Form::Plural),
        (None, None) => (rest, Form::Cardinal),
    };
    let plain: String = digits.chars().filter(|&c| c != ',').collect();
    let (whole, frac) = plain.split_once('.').unwrap_or((&plain, ""));
    let all_digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if whole.is_empty() || !all_digits(whole) || !all_digits(frac) {
        return None;
    }
    if form != Form::Cardinal && (!frac.is_empty() || negative) {
        return None;
    }
    Some(Number {
        value: Value {
            negative,
            int: whole.parse().ok()?,
            frac: frac.to_owned(),
        },
        form,
        currency,
    })
}

/// Splits lowercased text into runs of letters, digits and apostrophes,
/// each with what stands before it, and what follows the last run; `.`, `,`
/// and `:` stay inside a run between two digits, a currency symbol starts a
/// run before a digit; `%` and `&` become words of their own.
fn raw_tokens(text: &str) -> (Vec<(String, Sep)>, Sep) {
    let chars: Vec<char> = text
        .chars()
        .map(|c| match c {
            '\u{2019}' | '\u{2018}' | '\u{02bc}' => '\'',
            '\u{2212}' => '-',
            other => other,
        })
        .flat_map(char::to_lowercase)
        .collect();
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut sep = Sep::Space;
    let mut flush = |current: &mut String, sep: &mut Sep| {
        if !current.is_empty() {
            tokens.push((std::mem::take(current), *sep));
            *sep = Sep::Space;
        }
    };
    for (i, &c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|before| chars.get(before));
        let after = chars.get(i + 1);
        let between_digits =
            || before.is_some_and(char::is_ascii_digit) && after.is_some_and(char::is_ascii_digit);
        if c.is_alphanumeric() || c == '\'' || (matches!(c, '.' | ',' | ':') && between_digits()) {
            current.push(c);
            continue;
        }
        // A minus sign starts a number: "-5" and "-$5", but not "10-15".
        let is_currency = |c: &char| matches!(c, '$' | '€' | '£');
        let sign = c == '-'
            && !before.is_some_and(|b| b.is_alphanumeric())
            && (after.is_some_and(char::is_ascii_digit)
                || (after.is_some_and(is_currency)
                    && chars.get(i + 2).is_some_and(char::is_ascii_digit)));
        if sign || (is_currency(&c) && after.is_some_and(char::is_ascii_digit)) {
            // A currency symbol after a sign stays in its number.
            if current != "-" {
                flush(&mut current, &mut sep);
            }
            current.push(c);
            continue;
        }
        flush(&mut current, &mut sep);
        match c {
            '%' => current.push_str("percent"),
            '&' => current.push_str("and"),
            '-' if before.is_some_and(|b| b.is_alphanumeric())
                && after.is_some_and(|a| a.is_alphanumeric()) =>
            {
                sep = sep.max(Sep::Hyphen);
            }
            // A free-standing dash, which may be a minus: "10 - 5".
            '-' if before.is_none_or(|b| b.is_whitespace())
                && after.is_none_or(|a| a.is_whitespace()) =>
            {
                current.push('-');
            }
            c if c.is_whitespace() || c == '-' => {}
            _ => sep = Sep::Break,
        }
        flush(&mut current, &mut sep);
    }
    flush(&mut current, &mut sep);
    (tokens, sep)
}

/// Contraction endings and the word each stands for. An `'s` is kept as a
/// mark instead, since it may be a possessive.
const SUFFIXES: [(&str, &str); 6] = [
    ("n't", "not"),
    ("'re", "are"),
    ("'ve", "have"),
    ("'ll", "will"),
    ("'m", "am"),
    ("'d", CONTRACTED_D),
];

/// The `'d` of "I'd", which is "had" as often as "would".
const CONTRACTED_D: &str = "'d";

fn expand_contraction(token: &str, out: &mut Vec<Token>) {
    let special: Option<&[&str]> = match token {
        "can't" | "cannot" => Some(&["can", "not"]),
        "won't" => Some(&["will", "not"]),
        "shan't" => Some(&["shall", "not"]),
        "let's" => Some(&["let", "us"]),
        _ => None,
    };
    if let Some(words) = special {
        out.extend(words.iter().map(|w| Token::plain(*w)));
        return;
    }
    for (suffix, word) in SUFFIXES {
        if let Some(stem) = token.strip_suffix(suffix)
            && !stem.is_empty()
        {
            out.push(Token::plain(stem));
            out.push(if suffix == "n't" {
                Token::plain(word)
            } else {
                Token {
                    contracted: true,
                    written: suffix.to_owned(),
                    ..Token::plain(word)
                }
            });
            return;
        }
    }
    if let Some(stem) = token.strip_suffix("'s")
        && !stem.is_empty()
    {
        out.push(Token::new(stem, Apostrophe::S));
        return;
    }
    out.push(Token::plain(token));
}

/// The ordinal of a number word: `five` is `fifth`, `twenty` `twentieth`.
fn ordinal(word: &str) -> String {
    match word {
        "one" => "first".to_owned(),
        "two" => "second".to_owned(),
        "three" => "third".to_owned(),
        "five" => "fifth".to_owned(),
        "eight" => "eighth".to_owned(),
        "nine" => "ninth".to_owned(),
        "twelve" => "twelfth".to_owned(),
        _ => match word.strip_suffix('y') {
            Some(stem) => format!("{stem}ieth"),
            None => format!("{word}th"),
        },
    }
}

/// Removes the bracketed or parenthesized annotations whisper writes for
/// sounds, such as `[BLANK_AUDIO]`, `(sighs)` or `[Music]`, before
/// alignment; an annotation may span several words. Words keep their times.
/// When a bracket is never closed, nothing is removed.
pub fn drop_annotations(words: Vec<Word>) -> Vec<Word> {
    isolate_annotations(words)
        .into_iter()
        .filter(|word| !is_annotation(&word.text))
        .collect()
}

/// Whether a word is an annotation for a sound, such as `(coughs)`.
pub fn is_annotation(text: &str) -> bool {
    text.starts_with(['[', '(']) && text.ends_with([']', ')'])
}

/// Makes each annotation whisper writes for a sound a word of its own,
/// such as `(clears throat)` from the words `(clears` and `throat)`, timed
/// from the start of its first word to the end of its last; the spoken rest
/// of a word stays a word with that word's times, before the annotations
/// that close in it. When a bracket is never closed, nothing changes.
pub fn isolate_annotations(words: Vec<Word>) -> Vec<Word> {
    let mut depth = 0_usize;
    let mut note: Option<Word> = None;
    let mut out = Vec::new();
    for word in &words {
        let mut text = String::new();
        // A word inside an open annotation belongs to it, brackets or not.
        let mut bracketed = note.is_some();
        let mut closed = Vec::new();
        if let Some(note) = note.as_mut() {
            note.text.push(' ');
        }
        for c in word.text.chars() {
            match c {
                '[' | '(' => {
                    depth += 1;
                    bracketed = true;
                    note.get_or_insert_with(|| Word {
                        text: String::new(),
                        ..word.clone()
                    })
                    .text
                    .push(c);
                }
                ']' | ')' => {
                    bracketed = true;
                    if let Some(open) = note.as_mut() {
                        open.text.push(c);
                        depth -= 1;
                        if depth == 0
                            && let Some(mut done) = note.take()
                        {
                            done.end = word.end;
                            done.text = tidy_annotation(&done.text);
                            closed.push(done);
                        }
                    }
                }
                _ => match note.as_mut() {
                    Some(open) => open.text.push(c),
                    None => text.push(c),
                },
            }
        }
        if !bracketed {
            out.push(word.clone());
        } else if text.chars().any(char::is_alphanumeric) {
            out.push(Word {
                text: text.trim().to_owned(),
                ..word.clone()
            });
        }
        out.extend(closed);
    }
    if depth > 0 {
        return words;
    }
    out
}

/// An annotation's words with single spaces and none inside its brackets:
/// `[ soft  music ]` is `[soft music]`.
fn tidy_annotation(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        if matches!(c, ']' | ')') && out.ends_with(' ') {
            out.pop();
        }
        if c == ' ' && out.ends_with(['[', '(']) {
            continue;
        }
        out.push(c);
    }
    out
}

/// A normalized heard token with the times of the words it came from.
struct Heard {
    token: Token,
    start: f64,
    end: f64,
}

/// Aligns normalized expected tokens with the heard words by minimum edit
/// distance (a substitution costs 1, a missing or extra token 1 each, so a
/// substitution always beats a missing+extra pair; two tokens that are one
/// on the other side cost nothing, or a substitution for a compound, which
/// is reported as one). `at` is the heard word's start for extra
/// and substituted tokens; for a missing token it is the end of the heard
/// word before it, or the start of the first heard word when nothing was
/// heard before it, or `None` when nothing was heard at all.
pub fn align(expected: &[Token], heard: &[Word], rules: &WordRules) -> Vec<WordDiff> {
    let texts: Vec<&str> = heard.iter().map(|word| word.text.as_str()).collect();
    let heard: Vec<Heard> = normalize_parts(&texts)
        .into_iter()
        .filter_map(|(token, first, last)| {
            Some(Heard {
                token,
                start: heard.get(first)?.start,
                end: heard.get(last)?.end,
            })
        })
        .collect();
    Alignment {
        expected,
        heard: &heard,
        rules,
    }
    .diffs()
}

/// The edit-distance alignment of expected tokens with heard ones.
struct Alignment<'a> {
    expected: &'a [Token],
    heard: &'a [Heard],
    rules: &'a WordRules,
}

/// The most tokens of one side that [`Alignment::group`] takes together.
const GROUP: usize = 3;

impl Alignment<'_> {
    /// Two expected tokens heard as one, ending at expected[i - 1] and
    /// heard[j - 1].
    fn two_heard_as_one(&self, i: usize, j: usize) -> Option<Join> {
        let (Some(i), Some(j)) = (i.checked_sub(2), j.checked_sub(1)) else {
            return None;
        };
        let e = self.expected;
        pair_is_one(&e[i], &e[i + 1], &self.heard[j].token)
    }

    /// One expected token heard as two, ending at expected[i - 1] and
    /// heard[j - 1].
    fn one_heard_as_two(&self, i: usize, j: usize) -> Option<Join> {
        let (Some(i), Some(j)) = (i.checked_sub(1), j.checked_sub(2)) else {
            return None;
        };
        let h = self.heard;
        pair_is_one(&h[j].token, &h[j + 1].token, &self.expected[i])
    }

    /// An amount with unnamed cents (three expected tokens) heard as one
    /// with a decimal (two heard tokens), ending at expected[i - 1] and
    /// heard[j - 1].
    fn three_heard_as_two(&self, i: usize, j: usize) -> bool {
        let (Some(i), Some(j)) = (i.checked_sub(3), j.checked_sub(2)) else {
            return false;
        };
        let (e, h) = (self.expected, self.heard);
        amount_is_one(&e[i], &e[i + 1], &e[i + 2], &h[j].token, &h[j + 1].token)
    }

    /// An amount with a decimal (two expected tokens) heard with unnamed
    /// cents (three heard tokens), ending at expected[i - 1] and
    /// heard[j - 1].
    fn two_heard_as_three(&self, i: usize, j: usize) -> bool {
        let (Some(i), Some(j)) = (i.checked_sub(2), j.checked_sub(3)) else {
            return false;
        };
        let (e, h) = (self.expected, self.heard);
        amount_is_one(
            &h[j].token,
            &h[j + 1].token,
            &h[j + 2].token,
            &e[i],
            &e[i + 1],
        )
    }

    fn matches(&self, i: usize, j: usize) -> bool {
        self.same(&self.expected[i - 1], &self.heard[j - 1].token)
            || self.is_name_heard(&self.expected[i - 1..i], &self.heard[j - 1..j])
    }

    /// [`same`] or, in English, another spelling of the word.
    fn same(&self, expected: &Token, heard: &Token) -> bool {
        same(expected, heard)
            || (self.rules.english
                && expected.apostrophe == heard.apostrophe
                && spelling::is_same_word(&expected.text, &heard.text))
    }

    /// Whether `expected` is a listed name (or several) and `heard` another
    /// spelling of its sound, but not another name of the list.
    fn is_name_heard(&self, expected: &[Token], heard: &[Heard]) -> bool {
        expected.iter().all(|e| self.rules.is_name(e))
            && heard.iter().all(|h| h.token.is_letters())
            && !heard.iter().any(|h| self.rules.is_name(&h.token))
            && self
                .spellings(expected)
                .iter()
                .any(|name| sounds::is_same_name(name, &written(tokens_of(heard))))
    }

    /// The tokens as written and, for a name `[pronounce]` respells, as said.
    fn spellings(&self, expected: &[Token]) -> Vec<String> {
        let name = written(expected);
        let said = self.rules.says.iter().filter(|(word, _)| *word == name);
        let mut spellings: Vec<String> = said.map(|(_, say)| say.clone()).collect();
        spellings.push(name);
        spellings
    }

    /// The last `n` expected tokens before `i` against the last `m` heard
    /// before `j`, one side at least of several: a name heard in other
    /// pieces, or one word in pieces (or in one piece, several) that sound
    /// like it, which is reported as one substitution.
    fn group(&self, i: usize, j: usize, n: usize, m: usize) -> Option<Join> {
        let (expected, heard) = (
            self.expected.get(i.checked_sub(n)?..i)?,
            self.heard.get(j.checked_sub(m)?..j)?,
        );
        // A word both sides share is no piece of another: in "the the
        // house" the repeated word is extra.
        let shared = expected
            .iter()
            .any(|e| heard.iter().any(|h| self.same(e, &h.token)));
        if shared
            || expected[1..].iter().any(|e| e.after_break)
            || !expected.iter().all(Token::is_letters)
            || !heard.iter().all(|h| h.token.is_letters())
        {
            return None;
        }
        let alike = |expected: &[Token], heard: &[Heard]| {
            let heard = written(tokens_of(heard));
            self.spellings(expected)
                .iter()
                .map(|name| sounds::likeness(name, &heard))
                .fold(0.0, f64::max)
        };
        let whole = alike(expected, heard);
        // Every word must bring the sounds closer: "our" is no part of
        // Montagu in "our Montague", but an extra word.
        let idle = |part: f64| part >= whole;
        if (m > 1 && (idle(alike(expected, &heard[1..])) || idle(alike(expected, &heard[..m - 1]))))
            || (n > 1
                && (idle(alike(&expected[1..], heard)) || idle(alike(&expected[..n - 1], heard))))
        {
            return None;
        }
        if self.is_name_heard(expected, heard) {
            return Some(Join::Same);
        }
        ((n == 1 || m == 1) && whole >= sounds::ALIKE).then_some(Join::Compound)
    }

    /// Every way the last tokens before `i` and `j` stand for each other
    /// other than one for one: how many expected and heard tokens, and how
    /// they join. The first that fits wins.
    fn joins(&self, i: usize, j: usize) -> Vec<(usize, usize, Join)> {
        let mut found = Vec::new();
        if self.three_heard_as_two(i, j) {
            found.push((3, 2, Join::Same));
        }
        if self.two_heard_as_three(i, j) {
            found.push((2, 3, Join::Same));
        }
        found.extend(self.two_heard_as_one(i, j).map(|join| (2, 1, join)));
        found.extend(self.one_heard_as_two(i, j).map(|join| (1, 2, join)));
        for n in 1..=GROUP {
            for m in 1..=GROUP {
                if n + m > 2 {
                    found.extend(self.group(i, j, n, m).map(|join| (n, m, join)));
                }
            }
        }
        found
    }

    /// cost[i][j]: the distance between expected[..i] and heard[..j].
    fn costs(&self) -> Vec<Vec<usize>> {
        let (n, m) = (self.expected.len(), self.heard.len());
        let mut cost = vec![vec![0_usize; m + 1]; n + 1];
        for (i, row) in cost.iter_mut().enumerate() {
            row[0] = i;
        }
        for (j, cell) in cost[0].iter_mut().enumerate() {
            *cell = j;
        }
        for i in 1..=n {
            for j in 1..=m {
                let differs = usize::from(!self.matches(i, j));
                let mut best = (cost[i - 1][j - 1] + differs)
                    .min(cost[i - 1][j] + 1)
                    .min(cost[i][j - 1] + 1);
                for (n, m, join) in self.joins(i, j) {
                    best = best.min(cost[i - n][j - m] + join_cost(join));
                }
                cost[i][j] = best;
            }
        }
        cost
    }

    fn diffs(&self) -> Vec<WordDiff> {
        let (expected, heard) = (self.expected, self.heard);
        let cost = self.costs();
        let mut diffs = Vec::new();
        let (mut i, mut j) = (expected.len(), heard.len());
        while i > 0 || j > 0 {
            if let Some((n, m, join)) = self
                .joins(i, j)
                .into_iter()
                .find(|&(n, m, join)| cost[i][j] == cost[i - n][j - m] + join_cost(join))
            {
                if join == Join::Compound {
                    diffs.push(WordDiff {
                        kind: WordDiffKind::Substituted,
                        expected: Some(written(&expected[i - n..i])),
                        heard: Some(written(tokens_of(&heard[j - m..j]))),
                        at: Some(heard[j - m].start),
                    });
                }
                i -= n;
                j -= m;
                continue;
            }
            if i > 0 && j > 0 {
                let matches = self.matches(i, j);
                if cost[i][j] == cost[i - 1][j - 1] + usize::from(!matches) {
                    if !matches {
                        diffs.push(WordDiff {
                            kind: WordDiffKind::Substituted,
                            expected: Some(expected[i - 1].written.clone()),
                            heard: Some(heard[j - 1].token.written.clone()),
                            at: Some(heard[j - 1].start),
                        });
                    }
                    i -= 1;
                    j -= 1;
                    continue;
                }
            }
            if i > 0 && cost[i][j] == cost[i - 1][j] + 1 {
                let at = match j.checked_sub(1) {
                    Some(before) => Some(heard[before].end),
                    None => heard.first().map(|h| h.start),
                };
                diffs.push(WordDiff {
                    kind: WordDiffKind::Missing,
                    expected: Some(expected[i - 1].written.clone()),
                    heard: None,
                    at,
                });
                i -= 1;
            } else {
                diffs.push(WordDiff {
                    kind: WordDiffKind::Extra,
                    expected: None,
                    heard: Some(heard[j - 1].token.written.clone()),
                    at: Some(heard[j - 1].start),
                });
                j -= 1;
            }
        }
        diffs.reverse();
        diffs
    }
}

/// Tokens as diffs name them: words with spaces, a contraction in one.
fn written<'a>(tokens: impl IntoIterator<Item = &'a Token>) -> String {
    let mut out = String::new();
    for token in tokens {
        if !out.is_empty() && !token.contracted {
            out.push(' ');
        }
        out.push_str(&token.written);
    }
    out
}

fn tokens_of(heard: &[Heard]) -> impl Iterator<Item = &Token> {
    heard.iter().map(|h| &h.token)
}

/// What a join of two tokens with one costs in the alignment: nothing for
/// the same words, a substitution for a compound.
fn join_cost(join: Join) -> usize {
    match join {
        Join::Same => 0,
        Join::Compound => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::WordDiffKind;

    /// [`super::align`] by the rules of a new project.
    fn align(expected: &[Token], heard: &[Word]) -> Vec<WordDiff> {
        super::align(expected, heard, &WordRules::default())
    }

    fn with_names(names: &[&str]) -> WordRules {
        WordRules::new(
            &CheckConfig {
                names: names.iter().map(|&name| name.to_owned()).collect(),
                ..CheckConfig::default()
            },
            &Pronunciations::new(),
        )
    }

    /// The differences as `expected>heard`, `-missing` and `+extra`.
    fn named(script: &str, said: &str, rules: &WordRules) -> Vec<String> {
        super::align(&normalize(script), &heard(said), rules)
            .into_iter()
            .map(|diff| match (diff.expected, diff.heard) {
                (Some(expected), Some(heard)) => format!("{expected}>{heard}"),
                (Some(expected), None) => format!("-{expected}"),
                (None, Some(heard)) => format!("+{heard}"),
                (None, None) => String::new(),
            })
            .collect()
    }

    #[test]
    fn a_contracted_d_is_had_or_would() {
        let rules = WordRules::default();
        for said in ["I'd stayed up", "I had stayed up", "I would stayed up"] {
            assert_eq!(named("I'd stayed up", said, &rules), tokens(""), "{said}");
            assert_eq!(named(said, "I'd stayed up", &rules), tokens(""), "{said}");
        }
        assert_eq!(named("I had to go", "I would to go", &rules), ["had>would"]);
        assert_eq!(
            named("Where'd they go", "Where did they go", &rules),
            tokens("")
        );
    }

    #[test]
    fn a_swallowed_contraction_is_a_mishearing_and_names_the_contraction() {
        let rules = WordRules::default();
        assert_eq!(named("I'd stayed up", "I stayed up", &rules), ["i'd>i"]);
        assert_eq!(named("I stayed up", "I'd stayed up", &rules), ["i>i'd"]);
        assert_eq!(named("They're here", "They here", &rules), ["they're>they"]);
        // Two words written out, or a lost "not", are missing as before.
        assert_eq!(named("I had stayed", "I stayed", &rules), ["-had"]);
        assert_eq!(named("I don't go", "I do go", &rules), ["-not"]);
    }

    #[test]
    fn british_and_american_spellings_match_in_english() {
        let (script, said) = (
            "Our neighbours' favourite colour",
            "Our neighbors' favorite color",
        );
        assert_eq!(named(script, said, &WordRules::default()), tokens(""));
        let german = WordRules::new(
            &CheckConfig {
                language: "de".to_owned(),
                ..CheckConfig::default()
            },
            &Pronunciations::new(),
        );
        assert_eq!(named("schön", "schon", &german), ["schön>schon"]);
    }

    #[test]
    fn a_listed_name_matches_what_sounds_like_it() {
        let rules = with_names(&["Knysna", "Mossel", "Klein Hoek Kloof", "Sigurd", "Astrid"]);
        for (script, said) in [
            ("On to Knysna.", "On to Neissner."),
            ("Mossel Bay again", "Mauss Ul Bay again"),
            ("Up Klein Hoek Kloof", "Up Kleinhuck Kluf"),
            ("Sigurd's house", "Sigert's house"),
        ] {
            assert_eq!(named(script, said, &rules), tokens(""), "{said}");
        }
        assert_eq!(
            named("Sigurd waved", "Astrid waved", &rules),
            ["sigurd>astrid"]
        );
        assert_eq!(
            named("Sigurd waved", "Table waved", &rules),
            ["sigurd>table"]
        );
        assert_eq!(
            named("Sigurd's house", "Sigert house", &rules),
            ["sigurd's>sigert"]
        );
        assert_eq!(named("On to Knysna now", "On to now", &rules), ["-knysna"]);
        assert_eq!(named("On to Knysna", "On to to Neissner", &rules), ["+to"]);
        assert_eq!(named("To Sigurd", "To our Sigert", &rules), ["+our"]);
    }

    #[test]
    fn a_word_with_a_pronunciation_matches_what_sounds_like_it() {
        let table: Pronunciations =
            toml::from_str("potjiekos = \"POY-kee-koss\"\n\"De Nuy\" = \"duh NAY\"\n").unwrap();
        let rules = WordRules::new(&CheckConfig::default(), &table);
        for said in ["a poiki costs", "a poikey kos", "a potjiekos"] {
            assert_eq!(named("a potjiekos", said, &rules), tokens(""), "{said}");
        }
        assert_eq!(named("at De Nuy", "at Dunay", &rules), tokens(""));
        assert_eq!(
            named("a potjiekos", "a sandwich", &rules),
            ["potjiekos>sandwich"]
        );
        // Another way to say it is another rule.
        assert_ne!(rules.tag(), with_names(&["potjiekos", "De Nuy"]).tag());
    }

    #[test]
    fn a_word_heard_in_pieces_is_one_mishearing() {
        let rules = WordRules::default();
        assert_eq!(
            named("Skyjo again", "Sky Joe again", &rules),
            ["skyjo>sky joe"]
        );
        assert_eq!(named("near De Nuy", "near Dunay", &rules), ["de nuy>dunay"]);
        // Words of their own stay extra or missing.
        assert_eq!(named("the house", "the the house", &rules), ["+the"]);
        assert_eq!(named("the house", "the big house", &rules), ["+big"]);
        assert_eq!(named("a very big house", "a big house", &rules), ["-very"]);
    }

    #[test]
    fn the_tag_changes_with_the_names_and_only_with_them() {
        let plain = WordRules::default().tag();
        let one = with_names(&["Knysna", "Paarl"]).tag();
        assert_eq!(one, with_names(&["paarl", "Knysna", "Knysna"]).tag());
        assert_ne!(one, with_names(&["Knysna"]).tag());
        assert_ne!(one, plain);
        assert!(!one.contains(' '), "{one}");
    }

    fn tokens(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    /// The normalized tokens as diffs name them.
    fn shown(text: &str) -> Vec<String> {
        normalize(text).iter().map(Token::display).collect()
    }

    /// Heard words one per second: word i spans i..i+0.5.
    fn heard(text: &str) -> Vec<Word> {
        text.split_whitespace()
            .enumerate()
            .map(|(i, w)| Word {
                text: w.to_owned(),
                start: i as f64,
                end: i as f64 + 0.5,
                confidence: None,
            })
            .collect()
    }

    #[test]
    fn normalizes_contractions() {
        assert_eq!(shown("There's a link's"), tokens("there's a link's"));
        assert_eq!(shown("there's a link's"), shown("There’s a link’s"));
        assert_eq!(shown("Niklas' dogs'"), tokens("niklas' dogs'"));
        assert_eq!(
            shown("I can't, won't, don't"),
            tokens("i can not will not do not")
        );
        assert_eq!(
            shown("We're, they've, you'll, I'm, she'd"),
            tokens("we are they have you will i am she 'd")
        );
        assert_eq!(shown("Let's go"), tokens("let us go"));
        assert_eq!(shown("cannot"), tokens("can not"));
    }

    #[test]
    fn normalizes_numbers_to_values() {
        assert_eq!(shown("1867"), tokens("1867"));
        assert_eq!(shown("eighteen sixty-seven"), tokens("1867"));
        assert_eq!(shown("in nineteen hundred"), tokens("in 1900"));
        assert_eq!(shown("nineteen oh five"), tokens("1905"));
        assert_eq!(shown("twenty twenty four"), tokens("2024"));
        assert_eq!(shown("two thousand and five"), tokens("2005"));
        assert_eq!(shown("zero"), tokens("0"));
        assert_eq!(shown("seven days"), tokens("7 days"));
        assert_eq!(shown("forty two"), tokens("42"));
        assert_eq!(shown("a hundred"), tokens("100"));
        assert_eq!(shown("three hundred and five"), tokens("305"));
        assert_eq!(shown("1,000"), tokens("1000"));
        assert_eq!(
            shown("nine thousand nine hundred ninety nine"),
            tokens("9999")
        );
        assert_eq!(shown("three point five"), tokens("3.5"));
        assert_eq!(
            shown("first second third twenty-first"),
            tokens("first second 3rd 21st")
        );
        assert_eq!(
            shown("1st 2nd 3rd 21st 11th"),
            tokens("1st 2nd 3rd 21st 11th")
        );
        assert_eq!(shown("50%"), tokens("50 percent"));
        assert_eq!(shown("$5 and $1"), tokens("5 dollars and one dollar"));
        assert_eq!(shown("the '90s"), tokens("the 90s"));
        // A lone "one" stays a word, so "every one" can be "everyone".
        assert_eq!(shown("1 and one"), tokens("one and one"));
        // "and" joins only the parts of one number.
        assert_eq!(shown("one and two"), tokens("one and 2"));
        // Not numbers.
        assert_eq!(shown("mp3 a point oh"), tokens("mp3 a point oh"));
        // Too large for a number stays as words.
        assert_eq!(
            shown("ninety nine trillion trillion"),
            tokens("99000000000000 trillion")
        );
        assert_eq!(
            shown("99999999999999999999"),
            tokens("99999999999999999999")
        );
        assert_eq!(
            shown("99999999999 trillion"),
            tokens("99999999999 trillion")
        );
    }

    #[test]
    fn align_matches_numbers_in_any_spelling() {
        for (written, said) in [
            ("1,500", "1500"),
            ("1,500", "fifteen hundred"),
            ("1500", "one thousand five hundred"),
            ("105", "one hundred and five"),
            ("105", "one hundred five"),
            ("2005", "two thousand and five"),
            ("2005", "two thousand five"),
            ("1867", "eighteen sixty seven"),
            ("1867", "eighteen sixty-seven"),
            ("1990", "nineteen ninety"),
            ("1905", "nineteen oh five"),
            ("1500", "fifteen hundred"),
            ("the 1990s", "the nineteen nineties"),
            ("the 1990's", "the nineteen nineties"),
            ("the 90s", "the nineties"),
            ("$5", "five dollars"),
            ("$1", "one dollar"),
            ("$1.5 million", "one point five million dollars"),
            ("5 million", "five million"),
            ("21st", "twenty first"),
            ("3.5", "three point five"),
            ("50%", "fifty percent"),
            ("a hundred", "100"),
        ] {
            assert_eq!(
                align(&normalize(written), &heard(said)),
                [],
                "{written} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(written)),
                [],
                "{said} / {written}"
            );
        }
        let diffs = align(&normalize("$5"), &heard("six dollars"));
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].expected.as_deref(), Some("$5"));
        assert_eq!(diffs[0].heard.as_deref(), Some("six"));
    }

    #[test]
    fn numbers_never_fuse_across_punctuation() {
        assert_eq!(
            shown("Pick twenty, one at a time"),
            tokens("pick 20 one at a time")
        );
        assert_eq!(
            shown("I ordered 10, 20, and 30"),
            tokens("i ordered 10 20 and 30")
        );
        assert_eq!(
            shown("I ordered ten, twenty, and thirty"),
            tokens("i ordered 10 20 and 30")
        );
        assert_eq!(
            shown("chapter twenty, first part"),
            tokens("chapter 20 first part")
        );
        // Heard words carry their punctuation; a comma ends the number.
        let said = |text: &str| -> Vec<String> {
            let parts: Vec<&str> = text.split_whitespace().collect();
            normalize_parts(&parts)
                .iter()
                .map(|(token, _, _)| token.display())
                .collect()
        };
        assert_eq!(
            said("pick twenty, one at a time"),
            tokens("pick 20 one at a time")
        );
        assert_eq!(said("ten, twenty, and thirty"), tokens("10 20 and 30"));
        // Without punctuation a number still spans heard words.
        assert_eq!(said("eighteen sixty seven"), tokens("1867"));
        // The pairing rule does not cross punctuation either.
        let diffs = align(
            &normalize("Pick twenty, one at a time"),
            &heard("Pick 21 at a time"),
        );
        assert_ne!(diffs, []);
    }

    #[test]
    fn first_and_second_are_ordinals_only_when_attached() {
        assert_eq!(shown("a sixty second timer"), tokens("a 60 second timer"));
        assert_eq!(shown("first we go"), tokens("first we go"));
        assert_eq!(shown("twenty-first"), tokens("21st"));
        assert_eq!(shown("sixty-second"), tokens("62nd"));
        assert_eq!(shown("twenty first"), tokens("20 first"));
        assert_eq!(shown("2nd and 1st"), tokens("2nd and 1st"));
        // Other ordinals are unambiguous.
        assert_eq!(shown("twenty third"), tokens("23rd"));
        assert_eq!(shown("the third"), tokens("the 3rd"));
    }

    #[test]
    fn align_matches_split_and_joined_numbers() {
        for (script, said) in [
            ("a sixty second timer", "a 60-second timer"),
            ("a 60-second timer", "a sixty-second timer"),
            ("the 21st century", "the twenty first century"),
            ("the 2nd day", "the second day"),
            ("the 1st day", "the first day"),
            ("the 62nd floor", "the sixty second floor"),
            ("twenty one", "21"),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [],
                "{said} / {script}"
            );
        }
    }

    #[test]
    fn diffs_name_words_as_written() {
        let named = |script: &str, said: &str| -> Vec<(Option<String>, Option<String>)> {
            align(&normalize(script), &heard(said))
                .into_iter()
                .map(|d| (d.expected, d.heard))
                .collect()
        };
        let pair = |e: &str, h: &str| (Some(e.to_owned()), Some(h.to_owned()));
        assert_eq!(
            named("the second day", "the 3rd day"),
            [pair("second", "3rd")]
        );
        assert_eq!(
            named("the 2nd day", "the third day"),
            [pair("2nd", "third")]
        );
        assert_eq!(
            named("in 1,867", "in eighteen sixty-eight"),
            [pair("1,867", "eighteen sixty-eight")]
        );
        assert_eq!(named("$5", "six dollars"), [pair("$5", "six")]);
        assert_eq!(
            named("3.50%", "three point six percent"),
            [pair("3.50", "three point six")]
        );
        assert_eq!(
            named("Niklas's link's below", "Niklas lynx below"),
            [pair("link's", "lynx")]
        );
        let missing = align(&normalize("the twenty-first day"), &heard("the day"));
        assert_eq!(missing[0].expected.as_deref(), Some("twenty-first"));
    }

    #[test]
    fn decimals_compare_by_value() {
        assert_eq!(shown("3.50%"), tokens("3.5 percent"));
        assert_eq!(shown("three point five zero"), tokens("3.5"));
        assert_eq!(shown("2.0"), tokens("2"));
        for (script, said) in [
            ("3.50%", "three point five percent"),
            ("3.5", "three point five zero"),
            ("$1.50", "one point five dollars"),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [],
                "{said} / {script}"
            );
        }
        assert_ne!(align(&normalize("3.5"), &heard("three point five one")), []);
    }

    #[test]
    fn align_accepts_whisper_spellings() {
        for (script, said) in [
            ("at 9:30", "at 9.30"),
            ("at 9:30", "at 9:30"),
            ("at 9:30", "at nine thirty"),
            ("at 9:05", "at 9.05"),
            ("at nine thirty", "at 9:30"),
            ("Alright, let's go", "All right, let's go"),
            ("All right, let's go", "Alright, let's go"),
            ("It costs $3.50", "It costs three dollars fifty"),
            ("It costs $3.50", "It costs three dollars and fifty cents"),
            ("It costs $3.05", "It costs three dollars five"),
            ("It costs $1.50", "It costs one dollar fifty"),
            ("It costs €3.50", "It costs three euros fifty"),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [],
                "{said} / {script}"
            );
        }
        // Another time or amount is a difference.
        assert_ne!(align(&normalize("at 9:30"), &heard("at 9.35")), []);
        assert_ne!(align(&normalize("at 9:30"), &heard("at 10.30")), []);
        assert_ne!(
            align(
                &normalize("It costs $3.50"),
                &heard("It costs three dollars sixty")
            ),
            []
        );
        // "and" joins cents only when they are named.
        assert_eq!(
            shown("three dollars and two apples"),
            tokens("3 dollars and 2 apples")
        );
        // "three fifty" may be 350: a possible mishearing to listen to.
        let diffs = align(&normalize("It costs $3.50"), &heard("It costs three fifty"));
        assert_ne!(diffs, []);
        assert!(
            diffs.iter().all(|d| d.kind == WordDiffKind::Substituted),
            "{diffs:?}"
        );
    }

    #[test]
    fn negative_numbers_keep_their_sign() {
        assert_eq!(shown("-5 and −3.5"), tokens("-5 and -3.5"));
        assert_eq!(shown("minus five"), tokens("-5"));
        assert_eq!(shown("negative one"), tokens("-1"));
        assert_eq!(shown("-1"), tokens("-1"));
        // A hyphen between words or numbers is no sign.
        assert_eq!(shown("pages 10-15"), tokens("pages 10 15"));
        for (script, said) in [
            ("It was -5 degrees", "It was minus five degrees"),
            ("It was -5 degrees", "It was negative five degrees"),
            ("It was -5 degrees", "It was -5 degrees"),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [],
                "{said} / {script}"
            );
        }
        let diffs = align(&normalize("It was -5 degrees"), &heard("It was 5 degrees"));
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].expected.as_deref(), Some("-5"));
        let diffs = align(&normalize("minus five"), &heard("five"));
        assert_ne!(diffs, []);
    }

    #[test]
    fn an_amount_never_swallows_the_number_after_it() {
        // Unnamed cents are joined only while aligning, against "$5.20".
        assert_eq!(
            shown("five dollars twenty years ago"),
            tokens("5 dollars 20 years ago")
        );
        assert_eq!(
            shown("three dollars and fifty cents"),
            tokens("3.5 dollars")
        );
        for (script, said) in [
            (
                "It cost five dollars twenty years ago",
                "It cost $5 20 years ago",
            ),
            ("seven pounds eight ounces", "7 pounds 8 ounces"),
            ("It costs $5.20", "It costs five dollars twenty"),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [],
                "{said} / {script}"
            );
        }
        assert_ne!(
            align(
                &normalize("It costs $5.20"),
                &heard("It costs five dollars thirty")
            ),
            []
        );
        assert_ne!(
            align(
                &normalize("It costs $5.20"),
                &heard("It costs five pounds twenty")
            ),
            []
        );
        // Punctuation ends an amount.
        assert_ne!(
            align(
                &normalize("It costs $5.20"),
                &heard("It costs five dollars, twenty")
            ),
            []
        );
    }

    #[test]
    fn a_negative_amount_keeps_its_sign() {
        assert_eq!(
            shown("-$5 and -£3.50"),
            tokens("-5 dollars and -3.5 pounds")
        );
        assert_eq!(shown("minus $5"), tokens("-5 dollars"));
        for (script, said) in [
            ("It lost -$5", "It lost minus five dollars"),
            ("It lost -$5", "It lost minus $5"),
            ("It costs -$5.20", "It costs minus five dollars twenty"),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [],
                "{said} / {script}"
            );
        }
        let diffs = align(&normalize("It lost -$5"), &heard("It lost $5"));
        assert_eq!(diffs.len(), 1, "{diffs:?}");
        assert_eq!(diffs[0].expected.as_deref(), Some("-$5"));
        assert_ne!(align(&normalize("It lost $5"), &heard("It lost -$5")), []);
    }

    #[test]
    fn a_full_hour_matches_its_spoken_forms() {
        for said in [
            "at 10.00",
            "at 10:00",
            "at 10",
            "at ten",
            "at ten o'clock",
            "at 10 o'clock",
            "at ten o’clock",
        ] {
            assert_eq!(align(&normalize("at 10:00"), &heard(said)), [], "{said}");
        }
        for (script, said) in [
            ("at ten o'clock", "at 10:00"),
            ("at 10:00", "at ten o'clock"),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [],
                "{said} / {script}"
            );
        }
        // Another hour is a difference.
        assert_ne!(align(&normalize("at 10:00"), &heard("at 11.00")), []);
        assert_ne!(
            align(&normalize("at 10:00"), &heard("at eleven o'clock")),
            []
        );
        assert_ne!(align(&normalize("at 10:30"), &heard("at 10")), []);
    }

    #[test]
    fn minus_between_two_numbers_is_a_word() {
        assert_eq!(shown("ten minus five"), tokens("10 minus 5"));
        assert_eq!(shown("10 - 5"), tokens("10 minus 5"));
        assert_eq!(shown("10 − 5"), tokens("10 minus 5"));
        // Still a sign elsewhere, and a hyphen between numbers is a range.
        assert_eq!(shown("from ten to minus five"), tokens("from 10 to -5"));
        assert_eq!(shown("ten, minus five"), tokens("10 -5"));
        assert_eq!(shown("pages 10-15"), tokens("pages 10 15"));
        assert_eq!(shown("ten - well"), tokens("10 well"));
        for (script, said) in [
            ("Ten minus five is five.", "10 - 5 is 5."),
            ("Ten minus five is five.", "10 minus 5 is 5."),
            ("10 - 5 is 5.", "ten minus five is five"),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [],
                "{said} / {script}"
            );
        }
        assert_ne!(align(&normalize("Ten minus five"), &heard("10 5")), []);
    }

    #[test]
    fn time_rule_needs_a_clock_time_in_the_script() {
        for said in ["at eleven thirty", "at 11:30", "at 11 30", "at nine thirty"] {
            let script = if said.contains("nine") {
                "at 9:30"
            } else {
                "at 11:30"
            };
            assert_eq!(align(&normalize(script), &heard(said)), [], "{said}");
        }
        // Without a colon, two numbers are not a time.
        assert_ne!(align(&normalize("in 1130"), &heard("in 11 30")), []);
        assert_ne!(align(&normalize("10 20"), &heard("1020")), []);
        assert_ne!(
            align(&normalize("at eleven thirty"), &heard("at 11 30")),
            []
        );
    }

    #[test]
    fn normalizes_punctuation_and_hyphens() {
        assert_eq!(shown("Open-source, free!"), tokens("open source free"));
        assert_eq!(
            shown("“Hello” — he said... (twice)"),
            tokens("hello he said twice")
        );
        assert_eq!(shown("'quoted' dogs"), tokens("quoted' dogs"));
        assert_eq!(
            shown("A daily quiz; made from records."),
            tokens("a daily quiz made from records")
        );
        assert_eq!(shown("Rock & roll"), tokens("rock and roll"));
        assert_eq!(shown("  "), Vec::<String>::new());
    }

    #[test]
    fn drops_bracketed_annotations() {
        let said =
            |words: Vec<Word>| -> Vec<String> { words.into_iter().map(|w| w.text).collect() };
        let words =
            heard("[BLANK_AUDIO] Nobody (sighs) misses [Music] a (clears throat) birthday.");
        let kept = drop_annotations(words);
        assert_eq!(said(kept.clone()), ["Nobody", "misses", "a", "birthday."]);
        // Each word keeps its own times.
        assert_eq!(kept[1].start, 3.0);
        // An annotation inside a word goes, the word stays.
        assert_eq!(
            said(drop_annotations(heard("hello(laughs) there"))),
            ["hello", "there"]
        );
        // An unclosed bracket is not an annotation.
        assert_eq!(said(drop_annotations(heard("a (b c"))), ["a", "(b", "c"]);
    }

    #[test]
    fn isolates_annotations_as_words_of_their_own() {
        let said =
            |words: &[Word]| -> Vec<String> { words.iter().map(|w| w.text.clone()).collect() };
        let words = isolate_annotations(heard(
            "[BLANK_AUDIO] Nobody (clears throat) misses hello(laughs) birthday.",
        ));
        assert_eq!(
            said(&words),
            [
                "[BLANK_AUDIO]",
                "Nobody",
                "(clears throat)",
                "misses",
                "hello",
                "(laughs)",
                "birthday."
            ]
        );
        // A multi-word annotation spans its words; others keep their times.
        assert_eq!((words[2].start, words[2].end), (2.0, 3.5));
        assert_eq!((words[5].start, words[5].end), (5.0, 5.5));
        assert!(is_annotation("(clears throat)") && is_annotation("[Music]"));
        assert!(!is_annotation("hello") && !is_annotation("(b"));
        // An unclosed bracket is not an annotation.
        assert_eq!(
            said(&isolate_annotations(heard("a (b c"))),
            ["a", "(b", "c"]
        );
    }

    #[test]
    fn an_annotation_over_several_words_keeps_its_middle_words() {
        let said =
            |words: &[Word]| -> Vec<String> { words.iter().map(|w| w.text.clone()).collect() };
        let words = isolate_annotations(heard("Nobody [background music playing] misses"));
        assert_eq!(
            said(&words),
            ["Nobody", "[background music playing]", "misses"]
        );
        assert_eq!((words[1].start, words[1].end), (1.0, 3.5));
        // Brackets as words of their own.
        let words = isolate_annotations(heard("a [ soft music ] b"));
        assert_eq!(said(&words), ["a", "[soft music]", "b"]);
        assert_eq!(
            said(&drop_annotations(heard("a (clears his throat) b"))),
            ["a", "b"]
        );
    }

    #[test]
    fn align_exact_is_empty() {
        let expected = normalize("Nobody misses a birthday.");
        assert_eq!(align(&expected, &heard("Nobody misses a birthday.")), []);
    }

    #[test]
    fn align_reports_missing_with_time() {
        let expected = normalize("Nobody misses a birthday.");
        let diffs = align(&expected, &heard("Nobody misses birthday."));
        assert_eq!(
            diffs,
            [WordDiff {
                kind: WordDiffKind::Missing,
                expected: Some("a".to_owned()),
                heard: None,
                at: Some(1.5),
            }]
        );
        // A missing first word takes the next heard word's start.
        let diffs = align(&expected, &heard("misses a birthday"));
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].expected.as_deref(), Some("nobody"));
        assert_eq!(diffs[0].at, Some(0.0));
        // Nothing heard at all: no time.
        let diffs = align(&expected, &[]);
        assert_eq!(diffs.len(), 4);
        assert!(
            diffs
                .iter()
                .all(|d| d.kind == WordDiffKind::Missing && d.at.is_none())
        );
    }

    #[test]
    fn align_reports_extra() {
        let expected = normalize("Nobody misses a birthday.");
        let diffs = align(&expected, &heard("Nobody ever misses a birthday."));
        assert_eq!(
            diffs,
            [WordDiff {
                kind: WordDiffKind::Extra,
                expected: None,
                heard: Some("ever".to_owned()),
                at: Some(1.0),
            }]
        );
    }

    #[test]
    fn align_prefers_substitution() {
        let expected = normalize("So I built Kindred around a page.");
        let diffs = align(&expected, &heard("So I built Kindread around a page."));
        assert_eq!(
            diffs,
            [WordDiff {
                kind: WordDiffKind::Substituted,
                expected: Some("kindred".to_owned()),
                heard: Some("kindread".to_owned()),
                at: Some(3.0),
            }]
        );
    }

    #[test]
    fn align_kindred_end_line() {
        let expected =
            normalize("Kindred is free and open source. Try the demo; the link's below.");
        let diffs = align(
            &expected,
            &heard("Kindred is free and open-source, try the demo, the link is below"),
        );
        assert_eq!(diffs, []);
    }

    #[test]
    fn align_hears_contracted_is_as_s() {
        // whisper writes the spoken "link's" as "links" and "it's" as "its".
        let expected = normalize("Try the demo; the link's below.");
        assert_eq!(
            align(&expected, &heard("Try the demo, the links below")),
            []
        );
        assert_eq!(
            align(&expected, &heard("Try the demo, the link's below")),
            []
        );
        let expected = normalize("It's free.");
        assert_eq!(align(&expected, &heard("Its free")), []);
        // A heard contraction stands for a written "is".
        let expected = normalize("There is a little fun.");
        assert_eq!(align(&expected, &heard("There's a little fun")), []);
        // A heard apostrophe on a plural that sounds the same.
        let expected = normalize("The links below.");
        assert_eq!(align(&expected, &heard("The link's below")), []);
        // A different word is still a difference.
        let expected = normalize("the link's below");
        let diffs = align(&expected, &heard("the lynx below"));
        assert_ne!(diffs, []);
    }

    #[test]
    fn align_accepts_possessive_forms_only_for_apostrophes() {
        let ok = |script: &str, said: &str| {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
        };
        ok("the family's tree", "the families tree");
        ok("the family's tree", "the family's tree");
        ok("Niklas's demo", "Niklas demo");
        ok("Niklas's demo", "Niklas' demo");
        ok("Niklas' demo", "Niklas demo");
        ok("Niklas' demo", "Niklas's demo");
        ok("Niklas demo", "Niklas' demo");
        ok("the link's below", "the links below");
        ok("the link's below", "the link is below");

        // Without an apostrophe in the script, a plural is not a separate
        // "is", nor the reverse.
        let diffs = align(&normalize("the light is below"), &heard("the lights below"));
        assert_ne!(diffs, []);
        let diffs = align(&normalize("the links below"), &heard("the link is below"));
        assert_ne!(diffs, []);
        let diffs = align(&normalize("the family tree"), &heard("the families tree"));
        assert_ne!(diffs, []);
        let diffs = align(&normalize("the link below"), &heard("the links below"));
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].expected.as_deref(), Some("link"));
    }

    #[test]
    fn align_flags_compounds_both_ways() {
        let substituted = |expected: &str, heard: &str, at: f64| WordDiff {
            kind: WordDiffKind::Substituted,
            expected: Some(expected.to_owned()),
            heard: Some(heard.to_owned()),
            at: Some(at),
        };
        for (script, said, two, one, at) in [
            ("every day", "everyday", "every day", "everyday", 0.0),
            ("every one", "everyone", "every one", "everyone", 0.0),
            (
                "Kindred is free and open source.",
                "Kindred is free and opensource",
                "open source",
                "opensource",
                4.0,
            ),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [substituted(two, one, at)],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [substituted(one, two, at)],
                "{said} / {script}"
            );
        }
        // Only the two words that make it up.
        let diffs = align(&normalize("every day"), &heard("everyone"));
        assert_ne!(diffs, []);
    }

    #[test]
    fn align_joins_hyphenated_words() {
        for (script, said) in [
            ("a voice-over", "a voiceover"),
            ("send an e-mail", "send an email"),
            ("free and open-source", "free and opensource"),
            ("a voice-over", "a voice-over"),
            ("a voice-over", "a voice over"),
        ] {
            assert_eq!(
                align(&normalize(script), &heard(said)),
                [],
                "{script} / {said}"
            );
            assert_eq!(
                align(&normalize(said), &heard(script)),
                [],
                "{said} / {script}"
            );
        }
        // An open compound is still a possible mishearing.
        assert_eq!(align(&normalize("every one"), &heard("everyone")).len(), 1);
    }

    #[test]
    fn align_spans_numbers_over_heard_words() {
        // "eighteen sixty seven" is one token from three heard words; a
        // missing token after it is placed at the last word's end.
        let expected = normalize("born in 1867 here");
        let diffs = align(&expected, &heard("born in eighteen sixty seven"));
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].expected.as_deref(), Some("here"));
        assert_eq!(diffs[0].at, Some(4.5));
        // A substituted number is placed at its first word.
        let diffs = align(&normalize("in 1867"), &heard("in eighteen sixty eight"));
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].heard.as_deref(), Some("eighteen sixty eight"));
        assert_eq!(diffs[0].at, Some(1.0));
    }

    #[test]
    fn align_splits_heard_words_into_tokens_with_their_times() {
        // One heard word "it's" covers two tokens; a missing token after it
        // is placed at that word's end.
        let expected = normalize("so it is here");
        let diffs = align(&expected, &heard("so it's"));
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].expected.as_deref(), Some("here"));
        assert_eq!(diffs[0].at, Some(1.5));
    }
}
