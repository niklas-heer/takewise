//! How alike two spellings sound, for names. Whisper spells a name it does
//! not know the way English would: `neissner` for Knysna, `bar tulum eur`
//! for Bartolomeu. The spellings differ in most letters, so they are
//! compared by a rough sound: voiced and unvoiced consonants are one (b and
//! p, d and t, g and k), letters that sound alike merge, and vowels, which
//! differ most between languages, weigh little.
//!
//! The rules were set on the 94 lines of a film in English with Afrikaans,
//! German and Portuguese names: correct readings that whisper misspelled
//! score 0.68 and up, except where it lost or added a sound (`niqua` for
//! Outeniqua, `poiki costs` for potjiekos).

/// From this likeness on, two spellings may be one word. Of the film's names
/// against its other words, one pair in 250 scores this high by chance.
pub const ALIKE: f64 = 0.65;

/// What a vowel weighs against a consonant's 1.
const VOWEL: f64 = 0.4;

/// Letter groups with one sound, applied in this order. `S` stands for
/// every hushing sound (sh, ch as in church, j).
const GROUPS: [(&str, &str); 12] = [
    ("tsch", "S"),
    ("sch", "S"),
    ("sh", "S"),
    ("tch", "S"),
    ("ch", "k"),
    ("ph", "f"),
    ("ck", "k"),
    ("th", "t"),
    ("dg", "S"),
    ("qu", "kv"),
    ("x", "ks"),
    ("ß", "s"),
];

/// A spelling's sound: one letter per sound, `S` for a hushing one.
fn sound(text: &str) -> Vec<char> {
    let mut text: String = text
        .to_lowercase()
        .chars()
        .map(crate::spelling::without_accent)
        .filter(|c| c.is_alphabetic())
        .collect();
    for (letters, one) in GROUPS {
        text = text.replace(letters, one);
    }
    // The silent first letter of "knee", "gnome" and "write".
    let text = match text.get(..2) {
        Some("kn" | "gn" | "wr") => &text[1..],
        _ => &text,
    };
    let chars: Vec<char> = text.chars().collect();
    let mut sound: Vec<char> = Vec::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).map(|before| chars[before]);
        let one = match c {
            'c' if matches!(chars.get(i + 1), Some('e' | 'i' | 'y')) => 's',
            'c' | 'g' | 'q' => 'k',
            'd' => 't',
            'b' => 'p',
            'v' | 'w' => 'f',
            'z' => 's',
            'y' => 'i',
            'j' => 'S',
            // "Kahlo": the h only lengthens the vowel.
            'h' if before.is_some_and(is_vowel) => continue,
            other => other,
        };
        if sound.last() != Some(&one) {
            sound.push(one);
        }
    }
    sound
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u')
}

fn weight(c: char) -> f64 {
    if is_vowel(c) || c == 'h' { VOWEL } else { 1.0 }
}

/// What hearing `a` as `b` costs.
fn change(a: char, b: char) -> f64 {
    if a == b {
        return 0.0;
    }
    match (is_vowel(a), is_vowel(b)) {
        (true, true) => 0.3,
        (false, false) => match (a.min(b), a.max(b)) {
            ('l', 'r') | ('S', 's' | 'k') | ('m', 'n') => 0.5,
            _ => 1.0,
        },
        // "w" and "j" are close to the vowels u and i.
        _ if [a, b].iter().any(|c| matches!(c, 'i' | 'u'))
            && [a, b].iter().any(|c| matches!(c, 'S' | 'f')) =>
        {
            0.5
        }
        _ => 0.6 * (weight(a) + weight(b)),
    }
}

/// How alike two spellings sound, from 0 to 1 (the same sounds). Spaces do
/// not count: `sky joe` is `skyjo`.
pub fn likeness(a: &str, b: &str) -> f64 {
    let (a, b) = (sound(a), sound(b));
    let total = |s: &[char]| s.iter().copied().map(weight).sum::<f64>();
    let most = total(&a).max(total(&b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut row: Vec<f64> = Vec::with_capacity(b.len() + 1);
    row.push(0.0);
    for &c in &b {
        row.push(row[row.len() - 1] + weight(c));
    }
    for &x in &a {
        let mut diagonal = row[0];
        row[0] += weight(x);
        for (j, &y) in b.iter().enumerate() {
            let best = (diagonal + change(x, y))
                .min(row[j + 1] + weight(x))
                .min(row[j] + weight(y));
            diagonal = row[j + 1];
            row[j + 1] = best;
        }
    }
    1.0 - row[b.len()] / most
}

/// Whether two spellings may be one name: they sound alike, and an `s` at
/// the end, which may be a possessive, is in both or in neither.
pub fn is_same_name(a: &str, b: &str) -> bool {
    let ends_in_s = |text: &str| sound(text).last() == Some(&'s');
    ends_in_s(a) == ends_in_s(b) && likeness(a, b) >= ALIKE
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What whisper wrote for names read correctly.
    #[test]
    fn a_misspelled_name_sounds_like_the_name() {
        for (name, heard) in [
            ("knysna", "neissner"),
            ("mossel", "mosul"),
            ("mossel", "mauss ul"),
            ("bartolomeu", "bar tulum eur"),
            ("sigurd's", "sigerts"),
            ("kalk", "cork"),
            ("klein hoek", "kleinhuck"),
            ("kloof", "kluf"),
            ("van loveren", "fanlufuren"),
            ("de nuy", "dunay"),
            ("bloubergstrand", "bloberg strand"),
            ("skyjo", "sky joe"),
            ("schnapsidee", "schnapps idee"),
            ("tsitsikamma", "tsitsikama"),
            ("paarl", "parle"),
        ] {
            assert!(is_same_name(name, heard), "{name} {heard}");
        }
    }

    #[test]
    fn another_name_does_not() {
        for (name, heard) in [
            ("knysna", "montagu"),
            ("sigurd", "astrid"),
            ("mossel", "paarl"),
            ("sigurd's", "sigurd"),
            ("sigurd", "sigurd's"),
            ("kalk", ""),
            ("knysna", "123"),
        ] {
            assert!(!is_same_name(name, heard), "{name} {heard}");
        }
    }
}
