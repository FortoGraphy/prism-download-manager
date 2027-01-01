//! Numbers and times out of texts. YouTube sends most counts only as words in the content
//! language ("2,5 mil. zhlédnutí", "1.2万 回視聴"), so the multipliers of the languages Prism
//! speaks are here. Whatever isn't recognized stays available as the original text.

const K: u64 = 1_000;
const M: u64 = 1_000_000;
const G: u64 = 1_000_000_000;

/// Multipliers that mean the same everywhere they are used.
const COMMON: &[(&str, u64)] = &[
    ("k", K),
    ("m", M),
    ("b", G),
    ("lakh", 100_000),
    ("crore", 10_000_000),
    ("tis", K),
    ("mld", G),
    ("tsd", K),
    ("mio", M),
    ("mrd", G),
    ("md", G),
    ("mln", M),
    ("tys", K),
    ("тыс", K),
    ("тис", K),
    ("млн", M),
    ("млрд", G),
    ("rb", K),
    ("jt", M),
    ("χιλ", K),
    ("εκ", M),
    ("δισ", G),
    ("հզր", K),
    ("մլն", M),
    ("մլրդ", G),
    ("ألف", K),
    ("آلاف", K),
    ("مليون", M),
    ("ملايين", M),
    ("مليار", G),
    ("هزار", K),
    ("میلیون", M),
    ("میلیارد", G),
    ("হাজার", K),
    ("হা", K),
    ("লাখ", 100_000),
    ("লা", 100_000),
    ("কোটি", 10_000_000),
    ("কো", 10_000_000),
    ("हज़ार", K),
    ("लाख", 100_000),
    ("करोड़", 10_000_000),
    ("万", 10_000),
    ("萬", 10_000),
    ("億", 100_000_000),
    ("亿", 100_000_000),
    ("천", K),
    ("만", 10_000),
    ("억", 100_000_000),
];

/// The same letters mean something else in these languages; looked up first.
const BY_LANGUAGE: &[(&str, &[(&str, u64)])] = &[
    ("cs", &[("mil", M)]),
    ("sk", &[("mil", M)]),
    // "1,2 mil M" is a thousand million.
    ("es", &[("mil", K)]),
    ("pt", &[("mil", K), ("mi", M), ("bi", G)]),
    ("tr", &[("b", K), ("mn", M), ("mr", G)]),
    ("id", &[("m", G)]),
    ("vi", &[("n", K), ("tr", M), ("t", G)]),
];

/// The first number of `text` with its multiplier: "2,5 mil. zhlédnutí" in Czech is 2 500 000.
pub(crate) fn count(text: &str, language: &str) -> Option<u64> {
    let text: String = text.chars().map(plain).collect();
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let (number, rest) = split_number(&text[start..]);
    let (factor, scaled) = multiplier(rest, language);
    if !scaled {
        // Without a multiplier every separator groups thousands.
        let digits: String = number.chars().filter(char::is_ascii_digit).collect();
        return digits.parse().ok();
    }
    // With one there are at most a few digits, and a separator is the decimal one.
    let decimal: String = number
        .chars()
        .filter(|c| *c != ' ')
        .map(|c| if c.is_ascii_digit() { c } else { '.' })
        .collect();
    let value: f64 = decimal.parse().ok()?;
    Some((value * factor as f64).round() as u64)
}

/// Digits of any script as ASCII, every kind of space as a space.
fn plain(c: char) -> char {
    match c {
        '\u{660}'..='\u{669}' => digit(c, 0x660),
        '\u{6f0}'..='\u{6f9}' => digit(c, 0x6f0),
        '\u{966}'..='\u{96f}' => digit(c, 0x966),
        '\u{9e6}'..='\u{9ef}' => digit(c, 0x9e6),
        '\u{66b}' => '.',
        '\u{66c}' | '\u{2019}' => '\'',
        '\u{a0}' | '\u{202f}' | '\u{2009}' => ' ',
        _ => c,
    }
}

fn digit(c: char, zero: u32) -> char {
    char::from(b'0' + (c as u32 - zero) as u8)
}

/// Splits "67 342 views" into "67 342" and " views".
fn split_number(text: &str) -> (&str, &str) {
    let mut end = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let separator = matches!(c, ' ' | '.' | ',' | '\'')
            && chars.peek().is_some_and(|(_, next)| next.is_ascii_digit());
        if c.is_ascii_digit() || separator {
            end = at + c.len_utf8();
        } else {
            break;
        }
    }
    text.split_at(end)
}

fn multiplier(mut rest: &str, language: &str) -> (u64, bool) {
    let own = BY_LANGUAGE
        .iter()
        .find(|(l, _)| language.split('-').next() == Some(l))
        .map_or(&[][..], |(_, list)| list);
    let (mut factor, mut found) = (1u64, false);
    // At most two in a row ("mil M").
    for _ in 0..2 {
        rest = rest.trim_start_matches([' ', '.', '\u{200f}', '\u{200e}']);
        let lower = rest.to_lowercase();
        let longest = |list: &'static [(&str, u64)]| {
            list.iter()
                .filter(|(word, _)| whole_word(&lower, word))
                .max_by_key(|(word, _)| word.len())
        };
        let Some((word, by)) = longest(own).or_else(|| longest(COMMON)) else {
            break;
        };
        factor = factor.saturating_mul(*by);
        found = true;
        // Lowercase may have another length in bytes, so this slice is a checked one.
        rest = rest.get(word.len()..).unwrap_or_default();
    }
    (factor, found)
}

/// `word` at the start of `text`, not as the beginning of a longer one ("m" isn't in "minutes").
/// Chinese, Japanese and Korean put no space after it, and Bengali glues its counting word "টি"
/// to it ("3.7 লাটি ভিউ").
fn whole_word(text: &str, word: &str) -> bool {
    let Some(rest) = text.strip_prefix(word) else {
        return false;
    };
    let rest = rest.strip_prefix("টি").unwrap_or(rest);
    let cjk = word.chars().all(|c| c as u32 >= 0x3000);
    cjk || !rest.chars().next().is_some_and(char::is_alphabetic)
}

/// "1:04:58" in seconds. None for anything else ("LIVE", "Upcoming").
pub(crate) fn duration(text: &str) -> Option<u32> {
    let text: String = text.trim().chars().map(plain).collect();
    let parts: Vec<&str> = text.split([':', '.']).collect();
    if !(2..=4).contains(&parts.len()) {
        return None;
    }
    parts.iter().try_fold(0u32, |sum, part| {
        let part = part.trim();
        if part.is_empty() || part.len() > 5 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        sum.checked_mul(60)?.checked_add(part.parse().ok()?)
    })
}

/// About when "3 days ago" was. English only: used where the answer was asked for in English.
pub(crate) fn ago(text: &str, now_ms: i64) -> Option<i64> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let end = words.iter().position(|w| *w == "ago")?;
    let [number, unit] = words.get(end.checked_sub(2)?..end)? else {
        return None;
    };
    let number: i64 = number.parse().ok()?;
    let minutes = match unit.trim_end_matches('s') {
        "second" => 0,
        "minute" => 1,
        "hour" => 60,
        "day" => 60 * 24,
        "week" => 60 * 24 * 7,
        "month" => 60 * 24 * 30,
        "year" => 60 * 24 * 365,
        _ => return None,
    };
    now_ms.checked_sub(number.checked_mul(minutes)?.checked_mul(60_000)?)
}

/// An ISO time ("2026-12-23T09:03:16-08:00") as Unix milliseconds.
pub(crate) fn iso(text: &str) -> Option<i64> {
    let text = text.trim();
    chrono::DateTime::parse_from_rfc3339(text)
        .map(|t| t.timestamp_millis())
        .or_else(|_| {
            // Takeout: "2023-05-14 10:20:30 UTC", old pages: "2014-11-10".
            let naive = text.trim_end_matches("UTC").trim_end();
            chrono::NaiveDateTime::parse_from_str(naive, "%Y-%m-%d %H:%M:%S")
                .or_else(|_| {
                    chrono::NaiveDate::parse_from_str(naive, "%Y-%m-%d")
                        .map(|d| d.and_time(chrono::NaiveTime::MIN))
                })
                .map(|t| t.and_utc().timestamp_millis())
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_in_the_languages_of_prism() {
        for (text, language, expected) in [
            ("16,696 views", "en", 16_696),
            ("3.7\u{a0}লাটি ভিউ", "bn", 370_000),
            ("1.5\u{a0}হাটি ভিডিও", "bn", 1_500),
            ("২.৫ কোটি ভিউ", "bn", 25_000_000),
            ("23M views", "en", 23_000_000),
            ("1.26M subscribers", "en", 1_260_000),
            ("5,286 Comments", "en", 5_286),
            ("18 minutes", "en", 18),
            ("1.2B plays", "en", 1_200_000_000),
            ("67\u{a0}342 zhlédnutí", "cs", 67_342),
            ("2,5 mil. zhlédnutí", "cs", 2_500_000),
            ("6,7 tis. zhlédnutí", "cs", 6_700),
            ("938 tis.", "cs", 938_000),
            ("2,5 Mio. Aufrufe", "de", 2_500_000),
            ("16.696 Aufrufe", "de", 16_696),
            ("2,5 M de visualizaciones", "es", 2_500_000),
            ("67 mil visualizaciones", "es", 67_000),
            ("1,2 mil M de visualizaciones", "es", 1_200_000_000),
            ("67 mil visualizações", "pt", 67_000),
            ("2,5 mi de visualizações", "pt-BR", 2_500_000),
            ("1,2 bi de visualizações", "pt", 1_200_000_000),
            ("2,5 M de vues", "fr", 2_500_000),
            ("1,2 Md de vues", "fr", 1_200_000_000),
            ("2,5 Mln di visualizzazioni", "it", 2_500_000),
            ("67 tys. wyświetleń", "pl", 67_000),
            ("2,5 млн просмотров", "ru", 2_500_000),
            ("67 тыс. просмотров", "ru", 67_000),
            ("67 B görüntüleme", "tr", 67_000),
            ("2,5 Mn görüntüleme", "tr", 2_500_000),
            ("67 rb x ditonton", "id", 67_000),
            ("1,2 M x ditonton", "id", 1_200_000_000),
            ("67 N lượt xem", "vi", 67_000),
            ("2,5 Tr lượt xem", "vi", 2_500_000),
            ("67 χιλ. προβολές", "el", 67_000),
            ("2,5 εκ. προβολές", "el", 2_500_000),
            ("67 հզր դիտում", "hy", 67_000),
            ("٢٫٥ مليون مشاهدة", "ar", 2_500_000),
            ("۶۷ هزار بازدید", "fa", 67_000),
            ("২৫ লাখ ভিউ", "bn", 2_500_000),
            ("254万 回視聴", "ja", 2_540_000),
            ("1.2億 回視聴", "ja", 120_000_000),
            ("6.7万次观看", "zh-CN", 67_000),
            ("觀看次數：254萬次", "zh-TW", 2_540_000),
            ("조회수 6.7만회", "ko", 67_000),
        ] {
            assert_eq!(count(text, language), Some(expected), "{language}: {text}");
        }
        for none in ["No views", "", "LIVE"] {
            assert_eq!(count(none, "en"), None);
        }
        // Too many digits for a number.
        assert_eq!(count(&"9".repeat(40), "en"), None);
    }

    #[test]
    fn durations() {
        assert_eq!(duration("0:59"), Some(59));
        assert_eq!(duration("1:04:58"), Some(3898));
        assert_eq!(duration("٣:٣٤"), Some(214));
        for none in [
            "LIVE",
            "",
            "12",
            ":",
            "1:",
            "a:b",
            "1:2:3:4:5",
            "99999:99999:99999:9",
        ] {
            assert_eq!(duration(none), None, "{none}");
        }
    }

    #[test]
    fn times() {
        let now = 1_800_000_000_000;
        assert_eq!(ago("2 days ago", now), Some(now - 2 * 86_400_000));
        assert_eq!(
            ago("Streamed 7 months ago", now),
            Some(now - 210 * 86_400_000)
        );
        assert_eq!(ago("1 hour ago", now), Some(now - 3_600_000));
        for none in ["ago", "Scheduled for 12/25/26, 12:00 PM", "x days ago", ""] {
            assert_eq!(ago(none, now), None);
        }
        assert_eq!(ago("9223372036854775807 years ago", now), None);
        assert_eq!(iso("2026-12-25T20:00:00+00:00"), Some(1_798_228_800_000));
        assert_eq!(iso("2026-12-25 20:00:00 UTC"), Some(1_798_228_800_000));
        assert_eq!(iso("2026-12-25"), Some(1_798_156_800_000));
        assert_eq!(iso("yesterday"), None);
    }
}
