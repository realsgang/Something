//! The language of the interface: English or Korean.
//!
//! Both texts stand side by side where they are used (`tr("Open", "열기")`, `trf!` for formats), so
//! neither can be forgotten. Rare technical errors, mostly about damaged drives and caches, stay
//! in English.

use std::sync::atomic::{AtomicBool, Ordering};

/// English until [`Language::apply`] is called, which tests never do.
static KOREAN: AtomicBool = AtomicBool::new(false);

pub fn korean() -> bool {
    KOREAN.load(Ordering::Relaxed)
}

/// The text in the language of the interface.
pub fn tr(english: &'static str, korean_text: &'static str) -> &'static str {
    if korean() { korean_text } else { english }
}

/// `format!` in the language of the interface: `trf!("{n} items", "{n}개 항목")`.
#[macro_export]
macro_rules! trf {
    ($english:literal, $korean:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::korean() { format!($korean $(, $arg)*) } else { format!($english $(, $arg)*) }
    };
}

/// The language chosen in Settings.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Language {
    /// The language of the operating system.
    #[default]
    System,
    English,
    Korean,
}

impl Language {
    pub fn from_key(key: &str) -> Language {
        match key {
            "en" => Language::English,
            "ko" => Language::Korean,
            _ => Language::System,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Language::System => "system",
            Language::English => "en",
            Language::Korean => "ko",
        }
    }

    fn is_korean(self, system_locale: Option<&str>) -> bool {
        match self {
            Language::System => system_locale.and_then(|l| l.split(['-', '_', '.']).next()).is_some_and(|l| l.eq_ignore_ascii_case("ko")),
            Language::English => false,
            Language::Korean => true,
        }
    }

    /// Makes this the language of the interface.
    pub fn apply(self) {
        KOREAN.store(self.is_korean(sys_locale::get_locale().as_deref()), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_stored_and_read_back() {
        for language in [Language::System, Language::English, Language::Korean] {
            assert_eq!(Language::from_key(language.key()), language);
        }
        assert_eq!(Language::from_key("xx"), Language::System);
    }

    #[test]
    fn the_system_language_decides_unless_one_is_chosen() {
        for locale in ["ko", "ko-KR", "ko_KR.UTF-8", "KO-kr"] {
            assert!(Language::System.is_korean(Some(locale)), "{locale}");
            assert!(!Language::English.is_korean(Some(locale)));
        }
        for locale in [Some("en-US"), Some("kok-IN"), Some(""), None] {
            assert!(!Language::System.is_korean(locale), "{locale:?}");
            assert!(Language::Korean.is_korean(locale));
        }
    }
}
