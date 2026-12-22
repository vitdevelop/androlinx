//! Phone numbers as people store them, and which of them mean the same phone.

pub fn digits(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

fn is_dialed(c: char) -> bool {
    c.is_ascii_digit() || "+*#".contains(c)
}

/// Without the invisible marks of a web page, and with plain hyphens.
fn plain(text: &str) -> String {
    let marks = |c: &char| matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let hyphen = |c: char| if matches!(c, '\u{2010}'..='\u{2015}' | '\u{2212}') { '-' } else { c };
    text.chars().filter(|c| !marks(c)).map(hyphen).collect::<String>().trim().to_string()
}

/// Typed text that is a number or the beginning of one: "+49 (15".
pub fn looks_like_number(text: &str) -> bool {
    let t = plain(text);
    is_number(&t) || t.chars().any(|c| c.is_ascii_digit() || "*#".contains(c)) && t.chars().all(|c| is_dialed(c) || c.is_whitespace() || "-()".contains(c))
}

/// Typed (or pasted) text that is a number to call and nothing else: "112",
/// "+49 (151) 5550101", "5550101,12". Not a price, a time, a date or a range,
/// which could be a copied text that is looked for: Enter would call 112 for
/// "1.12". So a short number has to be typed without anything in between.
pub fn is_number(text: &str) -> bool {
    let t = plain(text);
    // What follows is an extension.
    let (main, extension) = t.split_at(t.find([',', ';']).unwrap_or(t.len()));
    let main = main.trim();
    let fits = main.chars().any(|c| c.is_ascii_digit() || "*#".contains(c))
        && main.chars().all(|c| is_dialed(c) || c.is_whitespace() || "-()/.".contains(c))
        && extension.chars().all(|c| c.is_ascii_digit() || ",; ".contains(c));
    if !fits {
        return false;
    }
    if extension.is_empty() && main.chars().all(is_dialed) {
        return true;
    }
    digits(main).len() >= 6 && !(extension.contains(',') && main.contains('.')) && !is_other_figure(main)
}

/// Whether this is a decimal ("1234.56", "1.234.567"), a date ("24.12.2026")
/// or an address on the network ("192.168.1.10").
fn is_other_figure(text: &str) -> bool {
    for mark in ['.', '/', '-'] {
        let groups: Vec<&str> = text.split(mark).collect();
        if groups.len() < 2 || !groups.iter().all(|g| !g.is_empty() && g.chars().all(|c| c.is_ascii_digit())) {
            continue;
        }
        let len: Vec<usize> = groups.iter().map(|g| g.len()).collect();
        let upto = |i: usize, most: u32| groups[i].parse::<u32>().is_ok_and(|n| n <= most);
        let day_and_month = |a: usize, b: usize| len[a] <= 2 && len[b] <= 2 && (upto(a, 31) && upto(b, 12) || upto(a, 12) && upto(b, 31));
        let date = groups.len() == 3 && (len[0] == 4 && day_and_month(1, 2) || day_and_month(0, 1) && (len[2] == 4 || len[2] == 2 && mark != '-'));
        let decimal = mark == '.' && (groups.len() == 2 && len[1] < 4 || len[0] < 3 && len[1..].iter().all(|l| *l == 3));
        let network = mark == '.' && groups.len() == 4 && (0..4).all(|i| upto(i, 255) && (len[i] == 1 || !groups[i].starts_with('0')));
        return date || decimal || network;
    }
    false
}

/// The number to dial for a stored one, or `None` when it is no number. People
/// save numbers with invisible marks, odd hyphens and extensions ("5550101,12",
/// "555 0101 ext. 12"); an extension is not part of what is dialed. Names that
/// messages come from ("Info112") are no numbers: Android would keep the 112.
pub fn to_dial(stored: &str) -> Option<String> {
    let mut main = stored.split([',', ';']).next().unwrap_or("");
    if let Some(at) = main.find(char::is_alphabetic) {
        let (number, rest) = main.split_at(at);
        let rest = rest.to_lowercase();
        let extension = ["extension", "ext.", "ext", "x", "p", "w"].iter().find_map(|w| rest.strip_prefix(w))?;
        let only_digits = extension.trim().chars().all(|c| c.is_ascii_digit()) && !extension.trim().is_empty();
        if digits(number).len() < 5 || !only_digits {
            return None;
        }
        main = number;
    }
    let n: String = main.chars().filter(|c| c.is_ascii_digit() || "+*#".contains(*c)).collect();
    n.chars().any(|c| c != '+').then_some(n)
}

/// Digits, and whether they begin with a country code ("+49…", "0049…").
fn parts(stored: &str) -> Option<(String, bool)> {
    let n = to_dial(stored)?;
    let d = digits(&n);
    if n.starts_with('+') {
        return Some((d, true));
    }
    Some(match d.strip_prefix("00") {
        Some(rest) if rest.len() >= 6 => (rest.to_string(), true),
        _ => (d, false),
    })
}

/// The country code that an international number ("491515550101") begins with.
fn country(international: &str) -> &str {
    const TWO: [&str; 44] = [
        "20", "27", "30", "31", "32", "33", "34", "36", "39", "40", "41", "43", "44", "45", "46", "47", "48", "49", "51", "52", "53", "54", "55", "56", "57", "58", "60", "61", "62", "63", "64", "65",
        "66", "81", "82", "84", "86", "90", "91", "92", "93", "94", "95", "98",
    ];
    let len = match international.as_bytes() {
        [b'1' | b'7', ..] => 1,
        _ if TWO.iter().any(|c| international.starts_with(c)) => 2,
        _ => 3,
    };
    international.get(..len).unwrap_or(international)
}

/// Whether `national` ("0151 5550101") is `international` ("49 151 5550101")
/// written without its country code.
fn without_country(national: &str, international: &str) -> bool {
    let code = country(international);
    let local = &international[code.len()..];
    // What is dialed inside a country in place of the country code.
    let trunk = match code {
        "7" | "370" => "8",
        "36" => "06",
        "375" => "80",
        _ => "0",
    };
    // Italy keeps the zero after the country code, others leave it out.
    local.len() >= 6 && (national == local || national.strip_prefix(trunk) == Some(local))
}

/// Whether two ways of writing a number mean the same phone. A name that
/// messages come from is only the same as itself.
pub fn same_number(a: &str, b: &str) -> bool {
    let (Some((x, x_country)), Some((y, y_country))) = (parts(a), parts(b)) else { return a.trim() == b.trim() };
    if x == y {
        return true;
    }
    match (x_country, y_country) {
        (true, true) => false,
        (false, true) => without_country(&x, &y),
        (true, false) => without_country(&y, &x),
        (false, false) => {
            let (short, long) = if x.len() < y.len() { (&x, &y) } else { (&y, &x) };
            // North America: "1 212 555 0101" and "212 555 0101".
            (short.len() == 10 && long.len() == 11 && long.starts_with('1') && long.ends_with(short.as_str()))
                // A country code written without its plus.
                || (short.starts_with('0') && without_country(short, long))
                || (short.len() >= 6 && long.strip_prefix('0') == Some(short.as_str()))
        }
    }
}

/// Which of these numbers is meant by `wanted`: the same text first, then the
/// same digits, and only then the same number written in another way.
pub fn best_match<'a>(numbers: impl Iterator<Item = &'a str> + Clone, wanted: &str) -> Option<usize> {
    let number = to_dial(wanted).map(|n| digits(&n));
    numbers
        .clone()
        .position(|n| n == wanted)
        .or_else(|| numbers.clone().position(|n| number.is_some() && to_dial(n).map(|n| digits(&n)) == number))
        .or_else(|| numbers.clone().position(|n| same_number(n, wanted)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_numbers() {
        let dial = |s: &str| to_dial(s).unwrap_or_default();
        assert_eq!(dial("+49 (151) 555-0101"), "+491515550101");
        // Pasted from a web page: invisible marks and special hyphens and spaces.
        assert_eq!(dial("\u{202a}+49\u{a0}151\u{2011}5550101\u{202c}"), "+491515550101");
        assert_eq!(dial("5550101,12"), "5550101");
        assert_eq!(dial("5550101;12"), "5550101");
        assert_eq!(dial("555 0101 ext. 12"), "5550101");
        assert_eq!(dial("5550101x12"), "5550101");
        assert_eq!(dial("*100#"), "*100#");
        for name in ["Info112", "N26", "1und1", "3Shop", "112Info", "55501 Shop 7", "Front Desk", "", "+", "5550101 home"] {
            assert_eq!(to_dial(name), None, "{name}");
        }
    }

    #[test]
    fn typed_or_pasted() {
        for n in [
            "112", "+49 (151) 55", "*100#", "0151\u{2011}5550101", "555\u{2013}0101", "\u{202a}+49\u{a0}151 55\u{202c}", "5550101,12", "212.555.0101", "06.12.34.56.78", "0151/5550101", "0151.5550101",
            "116 117", "600.123.456",
        ] {
            assert!(is_number(n) && looks_like_number(n), "{n}");
        }
        for n in ["Info112", "N26", "+", "", "15:30", "9.99 €", "room 2", "5550101, please", "9.99", "9,99", "1.12", "112,50", "1,234.50", "1/12", "1234.56", "1.234.567", "12.345,67", "24.12.2026", "24.12.26", "12/24/2026", "192.168.1.10"] {
            assert!(!is_number(n) && !looks_like_number(n), "{n}");
        }
        // The beginning of a number, or a range: nothing to call yet, but the
        // people with these digits are found.
        for n in ["1-12", "1 12", "9 99", "+49 1", "(0151", "555 01"] {
            assert!(!is_number(n) && looks_like_number(n), "{n}");
        }
        assert!(!is_number("2026-12-24"));
    }

    #[test]
    fn the_same_phone() {
        for (a, b) in [
            ("+49 151 5550101", "0151 5550101"),
            ("+49 151 5550101", "0049 151 5550101"),
            ("491515550101", "0151 5550101"),
            ("\u{202a}+49 151 5550101\u{202c}", "0151\u{2011}5550101"),
            // Norway has eight digits and no zero in front; Slovenia has one.
            ("+47 40 12 34 56", "40123456"),
            ("+386 31 123 456", "031 123 456"),
            // Italy keeps the zero.
            ("+39 06 1234567", "06 1234567"),
            ("+7 916 123 45 67", "8 916 123 45 67"),
            ("+36 20 123 4567", "06 20 123 4567"),
            ("+375 29 123 45 67", "80 29 123 45 67"),
            ("+1 (212) 555-0101", "212-555-0101"),
            ("1 212 555 0101", "212 555 0101"),
            ("+15550101", "5550101"),
            ("555 0101 ext. 12", "5550101"),
            ("112", "112"),
            ("Front Desk", "Front Desk "),
        ] {
            assert!(same_number(a, b) && same_number(b, a), "{a} and {b}");
        }
    }

    #[test]
    fn different_phones() {
        for (a, b) in [
            // Only the area code differs.
            ("(212) 555-0101", "(312) 555-0101"),
            ("+1 212 555 0101", "312 555 0101"),
            ("+1 212 555 0101", "+1 312 555 0101"),
            // The local part alone says too little.
            ("+1 415 555 0101", "5550101"),
            ("+1 650 555 0101", "5550101"),
            ("+49 30 40123456", "040 123456"),
            ("+44 20 7946 0101", "079460101"),
            ("15550102", "5550102"),
            ("262966", "+1 415 326 2966"),
            ("+49 151 5550101", "+43 151 5550101"),
            ("5550101", "5550102"),
            ("1010", "10"),
            ("Shop5550101", "5550101"),
            ("Info112", "112"),
        ] {
            assert!(!same_number(a, b) && !same_number(b, a), "{a} and {b}");
        }
    }

    #[test]
    fn whose_number() {
        let list = ["15550101", "555 0101", "+49 151 5550199"];
        let best = |w: &str| best_match(list.iter().copied(), w);
        // The first one ends in what is wanted, but the second one is it.
        assert_eq!(best("5550101"), Some(1));
        assert_eq!(best("15550101"), Some(0));
        assert_eq!(best("0151 5550199"), Some(2));
        assert_eq!(best("5550102"), None);
        // An extension is not part of the number.
        assert_eq!(best("555 0101 ext. 12"), Some(1));
        assert_eq!(best_match(["N26", "26"].into_iter(), "26"), Some(1));
    }
}
