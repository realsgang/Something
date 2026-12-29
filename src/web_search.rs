//! Searching the web for what was typed in the quick search bar: the search engines to choose
//! from, and the address each one is asked at.

use crate::i18n::tr;

/// Where an address takes the search text.
const PLACE: &str = "%s";

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Engine {
    name: String,
    url: String,
}

impl Engine {
    /// The name to show.
    pub fn label(&self) -> &str {
        match self.name.as_str() {
            "Naver" => tr("Naver", "네이버"),
            "Daum" => tr("Daum", "다음"),
            "YouTube" => tr("YouTube", "유튜브"),
            name => name,
        }
    }

    /// Whether `suggest` can ask for suggestions of this engine. The user's own cannot take the name.
    pub fn is_google(&self) -> bool {
        self.name == "Google"
    }

    /// The address that searches for `text`.
    pub fn address(&self, text: &str) -> String {
        self.url.replace(PLACE, &encode(text.trim()))
    }
}

/// Percent-encodes everything but the characters that mean nothing special in an address.
pub fn encode(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn built_in() -> Vec<Engine> {
    [
        ("Google", "https://www.google.com/search?q=%s"),
        ("Naver", "https://search.naver.com/search.naver?query=%s"),
        ("Daum", "https://search.daum.net/search?q=%s"),
        ("Bing", "https://www.bing.com/search?q=%s"),
        ("YouTube", "https://www.youtube.com/results?search_query=%s"),
    ]
    .map(|(name, url)| Engine { name: name.into(), url: url.into() })
    .into()
}

/// The built-in engines followed by the user's own, and which one is used.
pub struct Engines {
    list: Vec<Engine>,
    built_in: usize,
    chosen: usize,
}

impl Engines {
    /// From what [`Self::own_to_save`] and [`Self::chosen_to_save`] gave.
    pub fn load(own: &str, chosen: &str) -> Self {
        let list = built_in();
        let mut engines = Self { built_in: list.len(), list, chosen: 0 };
        for (name, url) in own.lines().filter_map(|line| line.split_once('\t')) {
            // One that is no good is left out.
            let _ = engines.add(name, url);
        }
        engines.chosen = engines.list.iter().position(|e| e.name == chosen).unwrap_or(0);
        engines
    }

    pub fn own_to_save(&self) -> String {
        self.own().map(|(_, e)| format!("{}\t{}\n", e.name, e.url)).collect()
    }

    pub fn chosen_to_save(&self) -> String {
        self.chosen().name.clone()
    }

    pub fn all(&self) -> &[Engine] {
        &self.list
    }

    /// The engines the user added, with their position among all.
    pub fn own(&self) -> impl Iterator<Item = (usize, &Engine)> {
        self.list.iter().enumerate().skip(self.built_in)
    }

    pub fn chosen(&self) -> &Engine {
        &self.list[self.chosen]
    }

    pub fn choose(&mut self, i: usize) {
        if i < self.list.len() {
            self.chosen = i;
        }
    }

    /// Adds an engine and uses it; or says what is wrong with it.
    pub fn add(&mut self, name: &str, url: &str) -> Result<(), String> {
        let (name, url) = (name.trim(), url.trim());
        if name.is_empty() || name.contains(char::is_control) {
            return Err(tr("Enter a name for the search engine", "검색 엔진 이름을 입력하세요").into());
        }
        if self.list.iter().any(|e| e.name.eq_ignore_ascii_case(name) || e.label() == name) {
            return Err(tr("There already is a search engine of that name", "같은 이름의 검색 엔진이 이미 있습니다").into());
        }
        // Nothing but a web page: the shell would start a program just as well.
        let scheme = url.split_once("://").map(|(scheme, _)| scheme.to_ascii_lowercase());
        if !matches!(scheme.as_deref(), Some("https" | "http")) || url.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"') {
            return Err(tr("The address has to start with https:// or http:// and hold no spaces", "주소는 https:// 또는 http://로 시작하고 공백이 없어야 합니다").into());
        }
        if !url.contains(PLACE) {
            return Err(tr("Put %s in the address where the search text goes", "주소에서 검색어가 들어갈 자리에 %s를 넣으세요").into());
        }
        self.list.push(Engine { name: name.into(), url: url.into() });
        self.chosen = self.list.len() - 1;
        Ok(())
    }

    /// Removes one the user added.
    pub fn remove(&mut self, i: usize) {
        if i < self.built_in || i >= self.list.len() {
            return;
        }
        self.list.remove(i);
        if self.chosen == i {
            self.chosen = 0;
        } else if self.chosen > i {
            self.chosen -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_cannot_change_the_address() {
        let google = Engines::load("", "").chosen().clone();
        assert_eq!(google.address(" 보험 a&b=c#d "), "https://www.google.com/search?q=%EB%B3%B4%ED%97%98%20a%26b%3Dc%23d");
        assert_eq!(google.address("100%s"), "https://www.google.com/search?q=100%25s");
    }

    #[test]
    fn own_engines_are_added_chosen_saved_and_removed() {
        let mut engines = Engines::load("", "Naver");
        assert_eq!(engines.chosen().name, "Naver");
        engines.add("GitHub", "https://github.com/search?q=%s").unwrap();
        engines.add("위키", "https://ko.wikipedia.org/w/index.php?search=%s").unwrap();
        assert_eq!(engines.chosen().name, "위키");

        let mut again = Engines::load(&engines.own_to_save(), &engines.chosen_to_save());
        assert_eq!(again.all(), engines.all());
        assert_eq!(again.chosen().name, "위키");
        let github = again.own().next().unwrap().0;
        again.remove(github);
        assert_eq!(again.chosen().name, "위키", "the choice moves along");
        again.remove(github);
        assert_eq!(again.chosen().name, "Google");
        again.remove(0);
        assert_eq!(again.all(), built_in(), "the built-in ones stay");
    }

    #[test]
    fn what_is_no_search_address_is_refused() {
        let mut engines = Engines::load("bad line\nX\tcalc.exe %s\n", "gone");
        assert_eq!(engines.all(), built_in());
        assert_eq!(engines.chosen().name, "Google");
        for (name, url) in [
            ("", "https://a.example/?q=%s"),
            ("google", "https://a.example/?q=%s"),
            ("A", "https://a.example/"),
            ("A", "file:///C:/%s"),
            ("A", r"C:\Windows\%s"),
            ("A", "https://a.example/?q=%s --flag"),
        ] {
            assert!(engines.add(name, url).is_err(), "{name} {url}");
        }
    }
}
