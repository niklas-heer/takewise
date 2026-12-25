//! British and American spellings of one English word. Whisper writes what
//! it hears in American spelling most of the time, so a script's `colour`
//! comes back as `color`; that says nothing about how it was read.

/// Endings that follow a stem in either spelling: `colour`, `coloured`.
const ENDINGS: [&str; 14] = [
    "", "s", "ed", "d", "ing", "er", "ers", "ful", "fully", "able", "hood", "hoods", "ite", "ites",
];

/// Stems spelled two ways, British first. Only words said the same in both:
/// `aluminium` and `aluminum` are not, and stay a difference.
const STEMS: [(&str, &str); 57] = [
    ("armour", "armor"),
    ("behaviour", "behavior"),
    ("candour", "candor"),
    ("colour", "color"),
    ("endeavour", "endeavor"),
    ("favour", "favor"),
    ("flavour", "flavor"),
    ("glamour", "glamor"),
    ("harbour", "harbor"),
    ("honour", "honor"),
    ("humour", "humor"),
    ("labour", "labor"),
    ("neighbour", "neighbor"),
    ("odour", "odor"),
    ("parlour", "parlor"),
    ("rigour", "rigor"),
    ("rumour", "rumor"),
    ("saviour", "savior"),
    ("savour", "savor"),
    ("splendour", "splendor"),
    ("tumour", "tumor"),
    ("vapour", "vapor"),
    ("vigour", "vigor"),
    ("calibre", "caliber"),
    ("centre", "center"),
    ("fibre", "fiber"),
    ("litre", "liter"),
    ("kilometre", "kilometer"),
    ("centimetre", "centimeter"),
    ("millimetre", "millimeter"),
    ("metre", "meter"),
    ("sombre", "somber"),
    ("spectre", "specter"),
    ("theatre", "theater"),
    ("cheque", "check"),
    ("cosy", "cozy"),
    ("defence", "defense"),
    ("fulfil", "fulfill"),
    ("grey", "gray"),
    ("jewellery", "jewelry"),
    ("kerb", "curb"),
    ("licence", "license"),
    ("manoeuvre", "maneuver"),
    ("marvellous", "marvelous"),
    ("mould", "mold"),
    ("mouldy", "moldy"),
    ("offence", "offense"),
    ("plough", "plow"),
    ("practise", "practice"),
    ("programme", "program"),
    ("pyjama", "pajama"),
    ("sceptic", "skeptic"),
    ("skilful", "skillful"),
    ("storey", "story"),
    ("tyre", "tire"),
    ("catalogue", "catalog"),
    ("dialogue", "dialog"),
];

/// `-ise` and `-yse` verbs and what follows them; `organisation` too.
const ISE: [(&str, &str); 12] = [
    ("isations", "izations"),
    ("isation", "ization"),
    ("ising", "izing"),
    ("isers", "izers"),
    ("iser", "izer"),
    ("ises", "izes"),
    ("ised", "ized"),
    ("ise", "ize"),
    ("ysing", "yzing"),
    ("yses", "yzes"),
    ("ysed", "yzed"),
    ("yse", "yze"),
];

/// Endings after an `l` that British spelling doubles: `travelled`.
const DOUBLED_L: [&str; 5] = ["ed", "ing", "er", "ers", "ings"];

/// Whether two lowercased words are one English word in British and
/// American spelling, or with and without its accent (`café`, `cafe`).
pub fn is_same_word(a: &str, b: &str) -> bool {
    a != b && american(a) == american(b)
}

/// The word in American spelling without accents; most are unchanged.
fn american(word: &str) -> String {
    let word: String = word.chars().map(without_accent).collect();
    for (british, american) in STEMS {
        if let Some(ending) = word.strip_prefix(british)
            && ENDINGS.contains(&ending)
        {
            // `centred` is `centered`, not `centerd`.
            let ending = match ending {
                "d" if american.ends_with('r') => "ed",
                ending => ending,
            };
            return format!("{american}{ending}");
        }
    }
    for (british, american) in ISE {
        if let Some(stem) = word.strip_suffix(british)
            && stem.chars().count() >= 3
        {
            return format!("{stem}{american}");
        }
    }
    for ending in DOUBLED_L {
        if let Some(stem) = word
            .strip_suffix(ending)
            .and_then(|stem| stem.strip_suffix("ell"))
            && stem.chars().count() >= 2
        {
            return format!("{stem}el{ending}");
        }
    }
    word
}

pub(crate) fn without_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        'ñ' => 'n',
        'ç' => 'c',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn british_and_american_spellings_are_one_word() {
        for (british, american) in [
            ("colour", "color"),
            ("neighbours", "neighbors"),
            ("neighbourhood", "neighborhood"),
            ("favourite", "favorite"),
            ("metres", "meters"),
            ("kilometres", "kilometers"),
            ("organised", "organized"),
            ("realise", "realize"),
            ("analysed", "analyzed"),
            ("travelled", "traveled"),
            ("travellers", "travelers"),
            ("theatre", "theater"),
            ("centred", "centered"),
            ("grey", "gray"),
            ("cafe", "café"),
        ] {
            assert!(is_same_word(british, american), "{british} {american}");
            assert!(is_same_word(american, british), "{american} {british}");
        }
    }

    #[test]
    fn different_words_stay_different() {
        for (a, b) in [
            ("four", "for"),
            ("hour", "hor"),
            ("wise", "wide"),
            ("colour", "colours"),
            ("metre", "metres"),
            ("called", "caled"),
            ("filled", "filed"),
            ("aluminium", "aluminum"),
            ("rise", "rice"),
            ("same", "same"),
        ] {
            assert!(!is_same_word(a, b), "{a} {b}");
        }
    }
}
