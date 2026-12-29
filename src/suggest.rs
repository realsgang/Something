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
    use crate::i18n::tr;
    use crate::web_search::encode;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_COOKIES, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    };

    /// Replies are about one kilobyte.
    const MAX_REPLY: usize = 64 * 1024;
    const TIMEOUT_MS: i32 = 3000;

    struct Handle(*mut c_void);
    impl Handle {
        fn new(handle: *mut c_void) -> Option<Self> {
            (!handle.is_null()).then_some(Self(handle))
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle WinHTTP gave, closed only here.
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }

    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (agent, host, verb) = (wide("Something"), wide("suggestqueries.google.com"), wide("GET"));
    let language = tr("en", "ko");
    let path = wide(&format!("/complete/search?client=firefox&ie=utf-8&oe=utf-8&hl={language}&q={}", encode(query)));
    // SAFETY: the strings are NUL-terminated and outlive the calls, the handles are open (and are
    // closed in reverse order), and the buffers are as large as stated.
    unsafe {
        let session = Handle::new(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS);
        let server = Handle::new(WinHttpConnect(session.0, host.as_ptr(), 443, 0))?;
        let request =
            Handle::new(WinHttpOpenRequest(server.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE))?;
        let cookies = WINHTTP_DISABLE_COOKIES;
        WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const cookies).cast(), 4);
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return None;
        }
        let (mut status, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        if WinHttpQueryHeaders(request.0, what, null(), (&raw mut status).cast(), &mut size, null_mut()) == 0 || status != 200 {
            return None;
        }
        let mut reply = Vec::new();
        let mut part = [0u8; 4096];
        loop {
            let mut read = 0;
            if WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut read) == 0 {
                return None;
            }
            if read == 0 {
                return String::from_utf8(reply).ok();
            }
            reply.extend_from_slice(&part[..read as usize]);
            if reply.len() > MAX_REPLY {
                return None;
            }
        }
    }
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
