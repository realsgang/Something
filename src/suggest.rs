//! Google's suggestions for what is typed in the quick search bar. They are asked for on a worker
//! thread, and only once the typing pauses.

use crossbeam_channel::{Receiver, Sender, unbounded};
use std::time::Duration;

/// How long the typing has to pause. Google is not sent every letter on the way.
const PAUSE: Duration = Duration::from_millis(150);
/// Longer text is hardly a search for the web; it was more likely pasted.
const MAX_CHARS: usize = 100;

/// Suggestions, and the query they are for. None are left when asking failed.
pub struct Suggestions {
    pub query: String,
    pub list: Vec<String>,
}

pub struct Suggester {
    /// The worker, started by the first query.
    queries: Option<Sender<String>>,
    to_bar: Sender<Suggestions>,
    pub results: Receiver<Suggestions>,
}

impl Suggester {
    pub fn new() -> Self {
        let (to_bar, results) = unbounded();
        Self { queries: None, to_bar, results }
    }

    /// Asks for suggestions, unless another call follows within [`PAUSE`]. `notify` is called when
    /// they are there; the one of the first call is kept.
    pub fn ask(&mut self, query: &str, notify: impl Fn() + Send + 'static) {
        if self.queries.is_none() {
            let (queries, asked) = unbounded();
            let to_bar = self.to_bar.clone();
            let worker = move || work(&asked, &to_bar, &notify);
            // Without a thread there are no suggestions; the bar works all the same.
            if std::thread::Builder::new().name("suggest".into()).spawn(worker).is_ok() {
                self.queries = Some(queries);
            }
        }
        if let Some(queries) = &self.queries {
            let _ = queries.send(query.to_string());
        }
    }

    /// Takes back a query that has not been sent yet.
    pub fn cancel(&self) {
        if let Some(queries) = &self.queries {
            let _ = queries.send(String::new());
        }
    }
}

fn work(asked: &Receiver<String>, to_bar: &Sender<Suggestions>, notify: &impl Fn()) {
    while let Ok(mut query) = asked.recv() {
        while let Ok(newer) = asked.recv_timeout(PAUSE) {
            query = newer;
        }
        if query.is_empty() {
            continue;
        }
        let list = fetch(&query).and_then(|reply| parse(&reply)).unwrap_or_default();
        if to_bar.send(Suggestions { query, list }).is_err() {
            return;
        }
        notify();
    }
}

/// Whether to ask Google about this text: not about paths and what only means something to the
/// file search (`ext:pdf`, `*.rs`, `"old copy"`).
pub fn is_for_the_web(query: &str) -> bool {
    let query = query.trim();
    !query.is_empty() && query.chars().count() <= MAX_CHARS && !query.contains([':', '*', '?', '\\', '/', '|', '!', '"'])
}

/// Reads the suggestions from a reply: `["typed",["first","second"],…]`.
fn parse(reply: &str) -> Option<Vec<String>> {
    let mut rest = reply.trim_start().strip_prefix('[')?;
    string(&mut rest)?;
    rest = rest.trim_start().strip_prefix(',')?.trim_start().strip_prefix('[')?.trim_start();
    let mut list = Vec::new();
    while !rest.starts_with(']') {
        list.push(string(&mut rest)?);
        rest = rest.trim_start();
        rest = rest.strip_prefix(',').unwrap_or(rest);
    }
    // They are shown on one line each.
    list.retain(|s| !s.trim().is_empty() && !s.contains(char::is_control));
    Some(list)
}

/// Takes a JSON string off the front of `rest`.
fn string(rest: &mut &str) -> Option<String> {
    let text = rest.trim_start().strip_prefix('"')?;
    let mut units: Vec<u16> = Vec::new();
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        let c = match c {
            '"' => {
                *rest = &text[at + 1..];
                return String::from_utf16(&units).ok();
            }
            '\\' => match chars.next()?.1 {
                'u' => {
                    let hex = text.get(at + 2..at + 6)?;
                    units.push(u16::from_str_radix(hex, 16).ok()?);
                    chars.nth(3)?;
                    continue;
                }
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'b' => '\u{8}',
                'f' => '\u{c}',
                c => c,
            },
            c => c,
        };
        units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    None
}

/// Only Windows has the bar.
#[cfg(not(windows))]
fn fetch(_query: &str) -> Option<String> {
    None
}

/// Google's reply, or `None` when there is none to be had: suggestions are not worth an error.
#[cfg(windows)]
fn fetch(query: &str) -> Option<String> {
    /// Replies are about one kilobyte.
    const MAX_REPLY: usize = 64 * 1024;
    let language = crate::i18n::tr("en", "ko");
    let path = format!("/complete/search?client=firefox&ie=utf-8&oe=utf-8&hl={language}&q={}", crate::web_search::encode(query));
    let reply = crate::http::get("suggestqueries.google.com", &path, MAX_REPLY, Duration::from_secs(3)).ok()?;
    String::from_utf8(reply).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_suggestions_of_a_reply() {
        let reply = r#"["보험",["보험","보험 조회","a \u003cb\u003e \"c\"","\ud83d\ude00"],[],{"google:suggestsubtypes":[[512]]}]"#;
        assert_eq!(parse(reply).unwrap(), ["보험", "보험 조회", "a <b> \"c\"", "😀"]);
        assert_eq!(parse(r#"["x",[],[],{}]"#).unwrap(), Vec::<String>::new());
        assert_eq!(parse(r#"["x",["one\ntwo","  ","ok"]]"#).unwrap(), ["ok"]);
    }

    #[test]
    fn other_replies_give_no_suggestions() {
        for reply in ["", "<html>", "[", r#"["x"]"#, r#"["x",["a"#, r#"["x",["a""#, r#"["x",[1]]"#, r#"["x",["\u12"#, r#"["x",["\u한글"]]"#] {
            assert_eq!(parse(reply), None, "{reply}");
        }
    }

    #[test]
    fn only_plain_text_is_for_the_web() {
        assert!(is_for_the_web("보험 조회"));
        for query in ["", "  ", "ext:pdf", r"C:\Users", "*.rs", "\"old copy\"", "!draft", "a|b", "src/main"] {
            assert!(!is_for_the_web(query), "{query}");
        }
        assert!(!is_for_the_web(&"a".repeat(MAX_CHARS + 1)));
    }

    /// Asks Google: `cargo test google_answers -- --ignored`.
    #[test]
    #[ignore = "needs the internet"]
    fn google_answers() {
        let mut suggester = Suggester::new();
        // Only the last is sent.
        for query in ["날", "날씨"] {
            suggester.ask(query, || {});
        }
        let got = suggester.results.recv_timeout(Duration::from_secs(15)).unwrap();
        assert_eq!(got.query, "날씨");
        assert!(got.list.iter().any(|s| s.contains("날씨")), "{:?}", got.list);
        suggester.ask("날씨", || {});
        suggester.cancel();
        assert!(suggester.results.recv_timeout(Duration::from_secs(2)).is_err(), "sent although taken back");
    }
}
