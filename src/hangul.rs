//! Finding Korean names while they are still being typed.
//!
//! A Hangul syllable is composed key by key: `보험금` passes through `ㅂ`, `보`, `봏`, `보허`, `보험`,
//! `보험ㄱ`, `보험그`. Compared as text, hardly any of those is part of `보험금`, so results came and
//! went with each key. The pattern made here matches every name the typed text can still become:
//!
//! - a consonant on its own stands for any syllable starting with it, anywhere in the text
//!   (`ㅂㅎㄱ` finds `보험금`);
//! - the last syllable may still grow (`허` → `험`, `고` → `과`, `갑` → `값`), and its final
//!   consonant may still move on to the next syllable (`봏` → `보허`).

use regex::Regex;
use std::fmt::Write;

const FIRST: u32 = '가' as u32;
const LAST: u32 = '힣' as u32;
/// Final consonants (none included) per vowel, and vowels per initial consonant.
const FINALS: u32 = 28;
const VOWELS: u32 = 21;

/// Initial consonants, in the order of the syllables.
const INITIAL: [char; 19] =
    ['ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];

/// Final consonants from the second one on (the first is none), in the order of the syllables.
const FINAL: [char; 27] = [
    'ㄱ', 'ㄲ', 'ㄳ', 'ㄴ', 'ㄵ', 'ㄶ', 'ㄷ', 'ㄹ', 'ㄺ', 'ㄻ', 'ㄼ', 'ㄽ', 'ㄾ', 'ㄿ', 'ㅀ', 'ㅁ', 'ㅂ', 'ㅄ', 'ㅅ', 'ㅆ', 'ㅇ',
    'ㅈ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ',
];

/// The two keys a consonant cluster is typed with. Input methods also join two consonants typed
/// on their own, so `ㄱㅅ` arrives as `ㄳ`.
fn cluster(c: char) -> Option<(char, char)> {
    Some(match c {
        'ㄳ' => ('ㄱ', 'ㅅ'),
        'ㄵ' => ('ㄴ', 'ㅈ'),
        'ㄶ' => ('ㄴ', 'ㅎ'),
        'ㄺ' => ('ㄹ', 'ㄱ'),
        'ㄻ' => ('ㄹ', 'ㅁ'),
        'ㄼ' => ('ㄹ', 'ㅂ'),
        'ㄽ' => ('ㄹ', 'ㅅ'),
        'ㄾ' => ('ㄹ', 'ㅌ'),
        'ㄿ' => ('ㄹ', 'ㅍ'),
        'ㅀ' => ('ㄹ', 'ㅎ'),
        'ㅄ' => ('ㅂ', 'ㅅ'),
        _ => return None,
    })
}

fn is_syllable(c: char) -> bool {
    (FIRST..=LAST).contains(&(c as u32))
}

fn syllable(offset: u32) -> char {
    char::from_u32(FIRST + offset).expect("an offset below 11,172 is a syllable")
}

/// A class of the consonant `c` and every syllable starting with it, if any does.
fn starting_with(c: char) -> Option<String> {
    let initial = INITIAL.iter().position(|&i| i == c)? as u32;
    let count = VOWELS * FINALS;
    Some(format!("[{c}{}-{}]", syllable(initial * count), syllable((initial + 1) * count - 1)))
}

/// What a consonant typed on its own stands for.
fn consonant(c: char) -> Option<String> {
    if let Some((a, b)) = cluster(c) {
        return Some(format!("(?:{c}|{}{})", starting_with(a)?, starting_with(b)?));
    }
    starting_with(c)
}

/// What the syllable typed last can become.
fn unfinished(c: char) -> String {
    let offset = c as u32 - FIRST;
    let open = offset - offset % FINALS;
    let Some(last) = (offset % FINALS).checked_sub(1) else {
        // No final consonant yet: any may follow, and `ㅗ`, `ㅜ` and `ㅡ` may become the
        // diphthongs that start with them, which come right after them.
        let more = match offset / FINALS % VOWELS {
            8 | 13 => 3,
            18 => 1,
            _ => 0,
        };
        return format!("[{c}-{}]", syllable(open + more * FINALS + FINALS - 1));
    };
    let last = FINAL[last as usize];
    let mut re = format!("(?:[{c}");
    for (i, &f) in FINAL.iter().enumerate() {
        if cluster(f).is_some_and(|(a, _)| a == last) {
            re.push(syllable(open + i as u32 + 1));
        }
    }
    re.push(']');
    // The consonant typed last starts the next syllable once a vowel follows.
    let (stays, moves) = cluster(last).map_or((None, last), |(a, b)| (Some(a), b));
    let stays = stays.and_then(|a| FINAL.iter().position(|&f| f == a)).map_or(0, |i| i as u32 + 1);
    if let Some(next) = starting_with(moves) {
        let _ = write!(re, "|{}{next}", syllable(open + stays));
    }
    re.push(')');
    re
}

/// The pattern for `text`, or `None` when it is only found as it is: without a consonant on its
/// own or a syllable at the end. Whatever contains `text` itself matches too. Every match has a
/// Hangul character in it, so text in ASCII never matches.
pub fn pattern(text: &str) -> Option<Regex> {
    if !text.ends_with(is_syllable) && !text.contains(|c| consonant(c).is_some()) {
        return None;
    }
    let mut re = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(part) = consonant(c) {
            re.push_str(&part);
        } else if chars.peek().is_none() && is_syllable(c) {
            re.push_str(&unfinished(c));
        } else {
            re.push_str(&regex::escape(c.encode_utf8(&mut [0; 4])));
        }
    }
    // Only text far too long for a name is refused; that is then looked for as it is.
    Regex::new(&re).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(typed: &str, name: &str) -> bool {
        name.contains(typed) || pattern(typed).is_some_and(|re| re.is_match(name))
    }

    /// Each stage a Korean keyboard goes through while the name is typed.
    #[test]
    fn a_name_matches_at_every_key() {
        for (name, stages) in [
            ("보험금", "ㅂ 보 봏 보허 보험 보험ㄱ 보험그 보험금"),
            ("과제", "ㄱ 고 과 괒 과ㅈ 과제"),
            ("값이", "ㄱ 가 갑 값 값ㅇ 값이"),
            ("읽기", "ㅇ 이 일 읽 읽ㄱ 읽기"),
            ("일기", "ㅇ 이 일 읽 일기"),
            ("의사", "ㅇ 으 의 읫 의사"),
            ("까치", "ㄲ 까 깣 까치"),
            ("있어", "ㅇ 이 있 있ㅇ 있어"),
            ("이쑤시개", "이 있 이쑤 이쑷 이쑤시"),
        ] {
            for typed in stages.split(' ') {
                assert!(matches(typed, name), "{typed} → {name}");
            }
        }
    }

    #[test]
    fn consonants_stand_for_syllables() {
        assert!(matches("ㅂㅎㄱ", "2026_보험금청구서_01.jpg"));
        assert!(matches("ㅂㅎㄱㅊㄱㅅ", "보험금청구서"));
        // `ㄱㅅ` typed at the end arrives as one character.
        assert!(matches("ㅂㄳ", "보고서"));
        assert!(matches("ㄳ", "ㄳ합니다"));
        assert!(matches("2026ㄴ", "2026년.txt"));
        assert!(matches("ㅋㅋ", "ㅋㅋ.txt"));
        assert!(!matches("ㅂㅎㄱ", "보험 금"));
        assert!(!matches("ㄱ", "까치"));
    }

    #[test]
    fn only_the_last_syllable_is_unfinished() {
        assert!(!matches("보허금", "보험금"));
        assert!(!matches("보허.", "보험.txt"));
        assert!(!matches("보하", "보험"));
        assert!(!matches("험", "허가"));
        assert!(!matches("거", "과"));
    }

    #[test]
    fn other_text_needs_no_pattern() {
        for text in ["", "report", "보험.pdf", "日本", "ㅏ", "보험 "] {
            assert!(pattern(text).is_none(), "{text}");
        }
        // What is special in a regular expression is not in a name.
        assert!(matches("(1).보", "(1).보험"));
        assert!(!matches("(1).보", "1x보험"));
        assert!(pattern(&"ㅂ".repeat(1_000_000)).is_none());
    }

    #[test]
    fn every_syllable_makes_a_pattern_that_matches_it() {
        for offset in 0..=LAST - FIRST {
            let c = syllable(offset);
            assert!(Regex::new(&unfinished(c)).unwrap().is_match(c.encode_utf8(&mut [0; 4])), "{c}");
        }
    }
}
