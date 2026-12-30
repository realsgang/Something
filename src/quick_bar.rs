//! The quick search bar: a small always-on-top window, opened by the global hotkey, that finds and
//! opens things like a launcher does.
//!
//! It is a deferred viewport, because those render on their own: `eframe` runs no UI for the main
//! window while that is hidden, and an immediate viewport only renders as part of its parent. That
//! is also why the state lives behind a mutex and the bar has a searcher of its own.

use crate::actions;
use crate::app::take_plain_key;
use crate::hangul;
use crate::hotkey::{self, BarRequest, BarSignals};
use crate::i18n::tr;
use crate::trf;
use crate::index::{ATTR_HIDDEN, ATTR_SYSTEM, Index, VolumeIndex, fold_case};
use crate::icons::Icons;
use crate::search::{Hit, SearchOptions, Searcher, Sort};
use crate::suggest::{Suggester, is_for_the_web};
use crate::web_search::Engine;
use crate::util::{group_digits, win32_alias};
use crossbeam_channel::Sender;
use eframe::egui::{self, Color32, FontId, Key, Modifiers, RichText};
use regex::Regex;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The title identifies the window to `hotkey::platform`, which shows and hides it.
pub const TITLE: &str = "Something Quick Search";

const WIDTH: f32 = 640.0;
const INPUT_HEIGHT: f32 = 58.0;
const ROW_HEIGHT: f32 = 48.0;
/// Around the rows.
const ROWS_PADDING: f32 = 8.0;
const FOOTER_HEIGHT: f32 = 38.0;
const FOOTER_TEXT: f32 = 13.0;
/// How many results the bar shows.
const MAX_ROWS: usize = 8;
const SUGGESTION_HEIGHT: f32 = 36.0;
/// How many suggestions the bar shows below the results, where the screen has room for them.
const MAX_SUGGESTIONS: usize = 4;
/// How many hits are ranked. Beyond this a query matches so much that ranking all of it would take
/// longer than the next keystroke does to arrive, and it would not narrow things down anyway.
const RANK_LIMIT: usize = 500_000;
/// How long an opened bar waits to appear on screen before it gives up and counts as closed, so a
/// show that was undone (or never came) does not keep the bar repainting forever.
const FOREGROUND_TIMEOUT: Duration = Duration::from_secs(2);

pub fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("quick-search-bar")
}

fn height(rows: usize, suggestions: usize, has_footer: bool) -> f32 {
    let list = |n: usize, height: f32| if n > 0 { 2.0 * ROWS_PADDING + n as f32 * height } else { 0.0 };
    INPUT_HEIGHT + list(rows, ROW_HEIGHT) + list(suggestions, SUGGESTION_HEIGHT) + if has_footer { FOOTER_HEIGHT } else { 0.0 }
}

/// How many suggestions fit below this many rows on a screen of this height. The bar starts a fifth
/// down the screen, and the taskbar may take the end of it.
fn room_for_suggestions(rows: usize, screen: f32) -> usize {
    let left = screen * 0.8 - 48.0 - height(rows, 0, true) - 2.0 * ROWS_PADDING;
    ((left / SUGGESTION_HEIGHT).max(0.0) as usize).min(MAX_SUGGESTIONS)
}

struct Palette {
    card: Color32,
    border: Color32,
    separator: Color32,
    text: Color32,
    /// Paths and the footer.
    weak: Color32,
    hint: Color32,
    /// Behind the selected row, whose text is white.
    selection: Color32,
    /// Behind the footer, and behind a key named there.
    footer: Color32,
    key: Color32,
}

const DARK: Palette = Palette {
    card: Color32::from_rgb(0x1f, 0x21, 0x26),
    border: Color32::from_rgb(0x8d, 0x94, 0xa3),
    separator: Color32::from_rgb(0x34, 0x37, 0x3f),
    text: Color32::from_rgb(0xf1, 0xf2, 0xf4),
    weak: Color32::from_rgb(0xb0, 0xb4, 0xbc),
    hint: Color32::from_rgb(0x9a, 0x9f, 0xa9),
    selection: Color32::from_rgb(0x0b, 0x63, 0xc4),
    footer: Color32::from_rgb(0x18, 0x1a, 0x1e),
    key: Color32::from_rgb(0x34, 0x37, 0x3f),
};

const LIGHT: Palette = Palette {
    card: Color32::from_rgb(0xfb, 0xfb, 0xfc),
    border: Color32::from_rgb(0x8a, 0x90, 0x9c),
    separator: Color32::from_rgb(0xe3, 0xe5, 0xe9),
    text: Color32::from_rgb(0x1d, 0x20, 0x26),
    weak: Color32::from_rgb(0x5f, 0x65, 0x70),
    hint: Color32::from_rgb(0x7d, 0x82, 0x8c),
    selection: Color32::from_rgb(0x17, 0x69, 0xe0),
    footer: Color32::from_rgb(0xf0, 0xf1, 0xf4),
    key: Color32::from_rgb(0xdd, 0xe0, 0xe6),
};

fn palette(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

/// A magnifying glass in the square `rect`.
fn paint_magnifier(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let stroke = egui::Stroke::new(2.0, color);
    let radius = rect.width() * 0.32;
    let center = rect.min + egui::Vec2::splat(radius + 1.0);
    painter.circle_stroke(center, radius, stroke);
    let edge = center + egui::Vec2::splat(radius * std::f32::consts::FRAC_1_SQRT_2);
    painter.line_segment([edge, rect.max - egui::Vec2::splat(1.0)], stroke);
}

// ─── Ranking ────────────────────────────────────────────────────────────────

/// How well a name matches what was typed; lower is better.
fn name_tier(lower_name: &str, needle: &str) -> u8 {
    if needle.is_empty() {
        return 5;
    }
    if lower_name == needle {
        return 0;
    }
    if lower_name.rsplit_once('.').is_some_and(|(stem, _)| stem == needle) {
        return 1;
    }
    if lower_name.starts_with(needle) {
        return 2;
    }
    let at_word_start = lower_name.match_indices(needle).any(|(at, _)| {
        lower_name[..at].chars().next_back().is_some_and(|c| !c.is_alphanumeric())
    });
    if at_word_start {
        3
    } else if lower_name.contains(needle) {
        4
    } else {
        5
    }
}

/// Like [`name_tier`] for a name that only matches as unfinished Hangul (`보허` for `보험금`). Those
/// come after the names that hold the text itself, and before those that do not match at all.
fn unfinished_tier(lower_name: &str, unfinished: Option<&Regex>) -> u8 {
    let Some(re) = unfinished.filter(|_| !lower_name.is_ascii()) else { return 8 };
    re.find_iter(lower_name)
        .map(|m| match lower_name[..m.start()].chars().next_back() {
            None => 5,
            Some(c) if !c.is_alphanumeric() => 6,
            Some(_) => 7,
        })
        .min()
        .unwrap_or(8)
}

/// Splits a query at the whitespace outside quotes.
fn terms(query: &str) -> impl Iterator<Item = &str> {
    let mut in_quotes = false;
    query
        .split(move |c: char| {
            if c == '"' {
                in_quotes = !in_quotes;
            }
            c.is_whitespace() && !in_quotes
        })
        .filter(|term| !term.is_empty())
}

/// The first search term that is plain text, which is what names are compared with. Terms with
/// operators (`ext:pdf`, `*.rs`, `!draft`, `a|b`, `src\main`) filter but do not say what the name
/// is. A quoted phrase is plain text whatever it holds; with an operator in front
/// (`!"old copy"`, `folder:"my docs"`) it is not. Also tells whether it was quoted.
fn plain_term(query: &str) -> (String, bool) {
    let (term, quoted) = terms(query)
        .find_map(|term| {
            if term.starts_with('"') {
                Some((term.trim_matches('"'), true))
            } else if term.contains([':', '*', '?', '\\', '/', '|', '!', '"']) {
                None
            } else {
                Some((term, false))
            }
        })
        .unwrap_or_default();
    // As the names it is compared with are stored.
    (fold_case(term).into_owned(), quoted)
}

fn is_launchable(lower_name: &str) -> bool {
    lower_name.ends_with(".lnk") || lower_name.ends_with(".exe")
}

fn depth(v: &VolumeIndex, mut idx: u32) -> u32 {
    let mut depth = 0;
    while idx != 0 && depth < 64 {
        idx = v.entry(idx).parent;
        depth += 1;
    }
    depth
}

/// Name tier, not launchable, hidden, name length, depth. Lower is better.
type Score = (u8, bool, bool, usize, u32);

/// Picks the hits to show, best first: how well the name matches, then programs and shortcuts,
/// then visible items, shorter names and shallower paths. Equal hits keep the search's order.
pub fn rank(index: &Index, hits: &[Hit], query: &str, limit: usize) -> Vec<Hit> {
    let (needle, quoted) = plain_term(query);
    let unfinished = if quoted { None } else { hangul::pattern(&needle) };
    let mut best: Vec<(Score, Hit)> = Vec::with_capacity(limit + 1);
    for &hit in hits.iter().take(RANK_LIMIT) {
        let v = index.volume(hit.vol);
        let name = v.lower_name(hit.idx);
        let attrs = v.entry(hit.idx).attrs;
        let launchable = is_launchable(name);
        // Typing a program's name means that program, more than a file called exactly that.
        let tier = match name_tier(name, &needle) {
            1 if launchable => 0,
            5 => unfinished_tier(name, unfinished.as_ref()),
            tier => tier,
        };
        let cheap = (tier, !launchable, attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0, name.len());
        // The depth takes a walk up the parents, so it is only worked out for contenders.
        if best.len() == limit && best.last().is_some_and(|(s, _)| cheap > (s.0, s.1, s.2, s.3)) {
            continue;
        }
        let score = (cheap.0, cheap.1, cheap.2, cheap.3, depth(v, hit.idx));
        if best.len() == limit && best.last().is_some_and(|(s, _)| score >= *s) {
            continue;
        }
        let at = best.partition_point(|(s, _)| *s <= score);
        best.insert(at, (score, hit));
        best.truncate(limit);
    }
    best.into_iter().map(|(_, hit)| hit).collect()
}

// ─── The bar ────────────────────────────────────────────────────────────────

/// What to do with the selected result.
#[derive(Clone, Copy)]
enum Activate {
    Open,
    Reveal,
    CopyPath,
}

/// What a key press asks the bar to do.
#[derive(Clone, Copy)]
enum Command {
    Close,
    /// Show all results in the main window.
    ShowAll,
    /// Search the web for the text.
    WebSearch,
    Activate(Activate),
}

pub struct QuickBar {
    ctx: egui::Context,
    icons: Arc<Icons>,
    /// Where Alt+Enter searches the web.
    engine: Engine,
    /// Whether to show Google's suggestions, if that is the engine.
    suggest: bool,
    suggester: Suggester,
    suggestions: Vec<String>,
    /// The query the suggestions are for. They stay until those for the next query come.
    suggested_for: String,
    /// How many of them fit on the screen.
    room: usize,
    index: Index,
    query: String,
    searcher: Searcher,
    latest_generation: u64,
    needs_search: bool,
    searching: bool,
    /// The query of the latest search.
    submitted: String,
    /// The query the rows answer. While it is the one typed, a search still running only repeats
    /// it on a newer index, and the rows can be acted on.
    answered: String,
    /// Snapshot the rows refer to.
    shown: Index,
    rows: Vec<Hit>,
    total: usize,
    /// Among the rows and, after them, the suggestions.
    selected: usize,
    error: Option<String>,
    signals: Arc<BarSignals>,
    is_open: bool,
    focus_input: bool,
    /// The bar has opened and still has to take the foreground, which it can only once it shows:
    /// when it opened, until it has.
    take_foreground: Option<Instant>,
    /// The window has had the focus since it opened. Until then it not being focused says nothing.
    was_focused: bool,
    /// Where "show in Something" sends the query.
    to_main: Sender<String>,
    /// Where Open and Show in folder report failures that come after the bar closed: the main
    /// window's status bar.
    shell_errors: std::sync::mpsc::Sender<String>,
    last_height: f32,
}

impl QuickBar {
    pub fn new(
        ctx: egui::Context,
        icons: Arc<Icons>,
        engine: Engine,
        suggest: bool,
        signals: Arc<BarSignals>,
        to_main: Sender<String>,
        shell_errors: std::sync::mpsc::Sender<String>,
    ) -> Self {
        let repaint = ctx.clone();
        QuickBar {
            ctx,
            icons,
            engine,
            suggest,
            suggester: Suggester::new(),
            suggestions: Vec::new(),
            suggested_for: String::new(),
            room: MAX_SUGGESTIONS,
            index: Index::default(),
            query: String::new(),
            searcher: Searcher::with_ranker(
                move || repaint.request_repaint_of(viewport_id()),
                Box::new(|index, hits, text| rank(index, hits, text, MAX_ROWS)),
            ),
            latest_generation: 0,
            needs_search: false,
            searching: false,
            submitted: String::new(),
            answered: String::new(),
            shown: Index::default(),
            rows: Vec::new(),
            total: 0,
            selected: 0,
            error: None,
            signals,
            is_open: false,
            focus_input: false,
            take_foreground: None,
            was_focused: false,
            to_main,
            shell_errors,
            last_height: height(0, 0, false),
        }
    }

    pub fn set_engine(&mut self, engine: Engine, suggest: bool) {
        self.engine = engine;
        self.suggest = suggest;
        self.forget_suggestions();
    }

    fn forget_suggestions(&mut self) {
        self.suggester.cancel();
        self.suggestions.clear();
        self.suggested_for.clear();
    }

    /// Asks for suggestions for what is typed now.
    fn ask_for_suggestions(&mut self) {
        if self.suggest && self.engine.is_google() && is_for_the_web(&self.query) {
            let ctx = self.ctx.clone();
            self.suggester.ask(&self.query, move || ctx.request_repaint_of(viewport_id()));
        } else {
            self.forget_suggestions();
        }
    }

    /// The suggestions there is room for.
    fn shown_suggestions(&self) -> &[String] {
        &self.suggestions[..self.suggestions.len().min(self.room)]
    }

    /// The selected suggestion, if it is not a row that is selected.
    fn selected_suggestion(&self) -> Option<&String> {
        self.shown_suggestions().get(self.selected.checked_sub(self.rows.len())?)
    }

    fn poll_suggestions(&mut self) {
        while let Ok(new) = self.suggester.results.try_recv() {
            // Those for an older query may come after the bar has closed.
            if new.query != self.query || !self.suggest || !self.engine.is_google() {
                continue;
            }
            let typed = new.query.trim();
            self.suggestions = new.list;
            // Alt+Enter searches for that.
            self.suggestions.retain(|s| s != typed);
            self.suggested_for = new.query;
        }
    }

    /// A newer index snapshot. While the bar is closed it is only remembered for the next search.
    pub fn set_index(&mut self, index: Index) {
        self.index = index;
        if self.is_open && !self.query.trim().is_empty() {
            self.needs_search = true;
            self.ctx.request_repaint_of(viewport_id());
        }
    }

    fn clear_results(&mut self) {
        self.rows.clear();
        self.total = 0;
        self.selected = 0;
        self.error = None;
        self.searching = false;
        self.answered.clear();
        self.shown = Index::default();
        // Results of a search still running are dropped when they arrive.
        self.latest_generation = 0;
    }

    /// Hides the bar and forgets the search.
    fn hide(&mut self) {
        hotkey::hide_bar();
        // Changes on the drives are no longer urgent.
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
        self.is_open = false;
        self.take_foreground = None;
        self.query.clear();
        self.needs_search = false;
        self.forget_suggestions();
        self.clear_results();
    }

    /// The bar closes itself: the next hotkey press opens it again.
    fn close(&mut self) {
        // Hide first: a hotkey press after `closed` queues its show behind this hide, so the
        // window opens. The other order let a press in between queue its show first, and the hide
        // then left the bar marked open but off screen.
        self.hide();
        self.signals.closed();
    }

    /// The full path of the selected row.
    fn selected_path(&self) -> Option<String> {
        self.rows.get(self.selected).map(|hit| self.shown.volume(hit.vol).full_path(hit.idx))
    }

    fn poll(&mut self) {
        while let Ok(res) = self.searcher.results.try_recv() {
            if res.generation != self.latest_generation {
                continue;
            }
            self.searching = false;
            self.error = res.error;
            // The same query on a newer index can put the selected item in another row: the
            // selection follows it. The results of a new query start at the top.
            let same_query = self.answered == self.submitted;
            let keep = if same_query { self.selected_path() } else { None };
            let suggestion = self.selected.checked_sub(self.rows.len()).filter(|_| same_query && self.selected_suggestion().is_some());
            self.answered.clone_from(&self.submitted);
            if self.error.is_none() {
                self.rows = res.top;
                self.total = res.hits.len();
                self.shown = res.index;
                self.selected = keep
                    .and_then(|path| self.rows.iter().position(|hit| self.shown.volume(hit.vol).full_path(hit.idx) == path))
                    .or(suggestion.map(|i| self.rows.len() + i))
                    .unwrap_or(0);
            } else {
                // The rows belong to an older query; Enter must not open one of them while the
                // footer reports an error for what is typed now.
                self.rows.clear();
                self.total = 0;
                self.selected = 0;
                self.shown = Index::default();
            }
        }
        if std::mem::take(&mut self.needs_search) {
            if self.query.trim().is_empty() {
                self.clear_results();
            } else {
                self.searching = true;
                self.submitted.clone_from(&self.query);
                self.latest_generation =
                    self.searcher.submit(self.index.clone(), &self.query, SearchOptions::default(), Sort::default());
            }
        }
    }

    fn activate(&mut self, action: Activate, ctx: &egui::Context) {
        let Some(&hit) = self.rows.get(self.selected) else {
            // As with the rows, those of an older query wait for the new ones.
            if matches!(action, Activate::Open)
                && self.suggested_for == self.query
                && let Some(text) = self.selected_suggestion().cloned()
            {
                self.search_web(&text);
            }
            return;
        };
        let full = self.shown.volume(hit.vol).full_path(hit.idx);
        let result = match action {
            Activate::CopyPath => {
                ctx.copy_text(full);
                Ok(())
            }
            // The shell would act on a different item for these, as in the main window (FC-15);
            // elsewhere such names are ordinary.
            _ if cfg!(windows) && win32_alias(&full) => Err(std::io::Error::other(
                tr("the name ends in a dot or space or is a device name, so Windows would open a different item", "이름이 점이나 공백으로 끝나거나 장치 이름이어서 Windows가 다른 항목을 열게 됩니다"),
            )),
            // The shell can block for seconds (slow share, placeholder, handler load), and this
            // runs on the UI thread, so the launch goes to a worker and the bar closes at once.
            Activate::Open | Activate::Reveal => {
                let path = PathBuf::from(&full);
                let reveal = matches!(action, Activate::Reveal);
                self.launch(move || if reveal { actions::reveal(&path) } else { actions::open(&path) })
            }
        };
        self.close_unless_failed(result);
    }

    fn search_web(&mut self, text: &str) {
        let address = self.engine.address(text);
        let result = self.launch(move || actions::open_url(&address));
        self.close_unless_failed(result);
    }

    /// Runs a shell action on a worker; the main window reports its failure.
    fn launch(&self, action: impl FnOnce() -> std::io::Result<()> + Send + 'static) -> std::io::Result<()> {
        let errors = self.shell_errors.clone();
        let main = self.ctx.clone();
        actions::in_background(action, move |result| {
            if let Err(e) = result {
                let _ = errors.send(e.to_string());
                main.request_repaint();
            }
        })
    }

    fn close_unless_failed(&mut self, result: std::io::Result<()>) {
        match result {
            Ok(()) => self.close(),
            Err(e) => self.error = Some(trf!("Failed: {e}", "실패: {e}")),
        }
    }

    /// Takes this frame's key presses. Moving the selection happens at once; what a key asks for
    /// is returned and run by `run` after the text box has taken this frame's typing. Typing and
    /// Enter can arrive in one frame, and acting before the edit would use the previous query's
    /// rows and text.
    fn read_keys(&mut self, ctx: &egui::Context) -> Option<Command> {
        let (mut close, mut to_main, mut web, mut action) = (false, false, false, None);
        let mut nav = 0isize;
        ctx.input_mut(|i| {
            close = take_plain_key(i, Key::Escape);
            if take_plain_key(i, Key::ArrowDown) {
                nav = 1;
            }
            if take_plain_key(i, Key::ArrowUp) {
                nav = -1;
            }
            if i.consume_key(Modifiers::ALT, Key::Enter) {
                web = true;
            } else if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::C) {
                action = Some(Activate::CopyPath);
            } else if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                action = Some(Activate::Reveal);
            } else if i.consume_key(Modifiers::SHIFT, Key::Enter) {
                to_main = true;
            } else if take_plain_key(i, Key::Enter) {
                action = Some(Activate::Open);
            }
        });
        let count = self.rows.len() + self.shown_suggestions().len();
        if nav != 0 && count > 0 {
            self.selected = (self.selected as isize + nav).rem_euclid(count as isize) as usize;
        }
        if close {
            Some(Command::Close)
        } else if to_main {
            Some(Command::ShowAll)
        } else if web {
            Some(Command::WebSearch)
        } else {
            action.map(Command::Activate)
        }
    }

    fn run(&mut self, command: Command, ctx: &egui::Context) {
        match command {
            Command::Close => self.close(),
            Command::ShowAll => {
                let _ = self.to_main.send(self.query.clone());
                ctx.request_repaint_of(egui::ViewportId::ROOT);
                self.close();
            }
            // Needs no results, so it does not wait for any.
            Command::WebSearch if self.query.trim().is_empty() => {}
            Command::WebSearch => {
                let text = self.query.clone();
                self.search_web(&text);
            }
            // The rows are those of an older query until the search for this one has answered.
            Command::Activate(_) if self.answered != self.query => {}
            Command::Activate(action) => self.activate(action, ctx),
        }
    }

    /// A row of the list: where it is, whether it was clicked, and the colours for its text.
    fn list_item(&mut self, ui: &mut egui::Ui, i: usize, height: f32) -> (egui::Rect, bool, Color32, Color32) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
        // Only a moving pointer selects: the bar may open with the pointer resting over a row.
        if resp.hovered() && ui.input(|inp| inp.pointer.delta() != egui::Vec2::ZERO) {
            self.selected = i;
        }
        let colors = palette(ui);
        let (strong, weak) = if self.selected == i {
            ui.painter().rect_filled(rect, 8.0, colors.selection);
            (Color32::WHITE, Color32::from_white_alpha(210))
        } else {
            (colors.text, colors.weak)
        };
        (rect, resp.clicked(), strong, weak)
    }

    fn suggestion_row(&mut self, ui: &mut egui::Ui, i: usize, text: String) -> bool {
        let (rect, clicked, strong, weak) = self.list_item(ui, i, SUGGESTION_HEIGHT);
        let glass = egui::Rect::from_center_size(egui::pos2(rect.left() + 24.0, rect.center().y), egui::Vec2::splat(16.0));
        paint_magnifier(ui.painter(), glass, weak);
        let left = rect.left() + 50.0;
        paint_line(ui.painter(), egui::pos2(left, rect.center().y), rect.right() - 10.0 - left, text, 15.0, strong);
        clicked
    }

    fn row(&mut self, ui: &mut egui::Ui, i: usize, hit: Hit) -> bool {
        let (rect, clicked, strong, weak) = self.list_item(ui, i, ROW_HEIGHT);
        let v = self.shown.volume(hit.vol);
        let painter = ui.painter().with_clip_rect(rect.shrink2(egui::vec2(8.0, 0.0)));
        let left = rect.left() + 10.0;
        let square = egui::Rect::from_center_size(egui::pos2(left + 14.0, rect.center().y), egui::Vec2::splat(28.0));
        let item = (v.name(hit.idx), v.entry(hit.idx).is_dir());
        self.icons.paint(&painter, square, item, || Some(v.full_path(hit.idx)), weak, false);
        let text_left = left + 40.0;
        let width = rect.right() - 10.0 - text_left;
        for (text, size, color, y) in [(v.name(hit.idx).to_string(), 15.0, strong, 15.0), (v.parent_path(hit.idx).to_string(), 12.0, weak, 34.0)] {
            paint_line(&painter, egui::pos2(text_left, rect.top() + y), width, text, size, color);
        }
        clicked
    }

    /// Closes and opens the bar as asked since the last frame: by the window itself
    /// (`close_requested`) and by the hotkey (`request`).
    fn follow(&mut self, close_requested: bool, request: BarRequest) {
        if close_requested && !request.open {
            self.close();
        } else if close_requested || request.close {
            // The hotkey has already marked the bar closed, and may have reopened it since. If it
            // has, the bar stays marked open, so that the next press closes it again.
            self.hide();
        }
        if request.open {
            // Queued after any hide this bar has queued, in this frame or an earlier one: the
            // hotkey's own show can come before a hide from a request taken just before it, and
            // then the bar would be open but hidden. Showing a shown window again does nothing.
            hotkey::show_bar();
            // The main window, also a hidden one, sets how soon changes on the drives show.
            self.ctx.request_repaint_of(egui::ViewportId::ROOT);
            self.is_open = true;
            self.focus_input = true;
            self.take_foreground = Some(Instant::now());
            self.was_focused = false;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Alt+F4 and the like: eframe leaves closing a secondary window to the viewport's owner.
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        self.follow(close_requested, self.signals.take());
        if let Some(since) = self.take_foreground {
            if hotkey::focus_bar() {
                self.take_foreground = None;
            } else if since.elapsed() > FOREGROUND_TIMEOUT {
                // It never showed: count it closed, so the next press opens it again.
                self.close();
            } else {
                ctx.request_repaint_after(Duration::from_millis(15));
            }
        }
        match ctx.input(|i| i.viewport().focused) {
            Some(true) => self.was_focused = true,
            // Clicking elsewhere dismisses the bar.
            Some(false) if self.was_focused && self.is_open => self.close(),
            _ => {}
        }
        self.poll();
        self.poll_suggestions();
        if let Some(screen) = ctx.input(|i| i.viewport().monitor_size) {
            self.room = room_for_suggestions(self.rows.len(), screen.y);
        }
        self.selected = self.selected.min((self.rows.len() + self.shown_suggestions().len()).saturating_sub(1));
        let command = if self.is_open { self.read_keys(&ctx) } else { None };

        let mut clicked = None;
        let colors = palette(ui);
        // All of the window: outside it, only Windows can draw.
        let card = ctx.content_rect();
        ui.painter().rect_filled(card, 0.0, colors.card);
        ui.scope_builder(egui::UiBuilder::new().max_rect(card), |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            let (input, _) = ui.allocate_exact_size(egui::vec2(WIDTH, INPUT_HEIGHT), egui::Sense::hover());
            let glass = egui::Rect::from_center_size(egui::pos2(input.left() + 30.0, input.center().y), egui::Vec2::splat(24.0));
            paint_magnifier(ui.painter(), glass, colors.text);
            let text = egui::Rect::from_min_max(egui::pos2(glass.right() + 10.0, input.top()), input.max - egui::vec2(16.0, 0.0));
            let resp = ui.put(
                text,
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(RichText::new(tr("Search Something", "Something 검색")).size(22.0).color(colors.hint))
                    .font(FontId::proportional(22.0))
                    .text_color(colors.text)
                    .frame(egui::Frame::NONE)
                    .align(egui::Align2::LEFT_CENTER),
            );
            if std::mem::take(&mut self.focus_input) || !resp.has_focus() {
                resp.request_focus();
            }
            if resp.changed() {
                self.needs_search = true;
                self.ask_for_suggestions();
                ctx.request_repaint();
            }

            let has_footer = self.has_footer();
            if has_footer || !self.rows.is_empty() {
                ui.painter().hline(card.shrink(1.0).x_range(), input.bottom(), egui::Stroke::new(1.0, colors.separator));
            }
            let rows = self.rows.clone();
            let suggestions = self.shown_suggestions().to_vec();
            let (count, mut top) = (rows.len(), input.bottom());
            if !rows.is_empty() {
                let list = egui::Rect::from_min_size(
                    egui::pos2(input.left(), top) + egui::Vec2::splat(ROWS_PADDING),
                    egui::vec2(WIDTH - 2.0 * ROWS_PADDING, rows.len() as f32 * ROW_HEIGHT),
                );
                top = list.bottom() + ROWS_PADDING;
                ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
                    for (i, hit) in rows.into_iter().enumerate() {
                        if self.row(ui, i, hit) {
                            clicked = Some(i);
                        }
                    }
                });
            }
            if !suggestions.is_empty() {
                ui.painter().hline(card.shrink(1.0).x_range(), top, egui::Stroke::new(1.0, colors.separator));
                let list = egui::Rect::from_min_size(
                    egui::pos2(input.left(), top) + egui::Vec2::splat(ROWS_PADDING),
                    egui::vec2(WIDTH - 2.0 * ROWS_PADDING, suggestions.len() as f32 * SUGGESTION_HEIGHT),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
                    for (i, text) in suggestions.into_iter().enumerate() {
                        if self.suggestion_row(ui, count + i, text) {
                            clicked = Some(count + i);
                        }
                    }
                });
            }
            if has_footer {
                let line = egui::Rect::from_min_max(egui::pos2(card.left(), card.bottom() - FOOTER_HEIGHT), card.max);
                self.footer(ui, line, colors);
            }
        });
        ui.painter().rect_stroke(visible_rect(&ctx), 0.0, egui::Stroke::new(1.0, colors.border), egui::StrokeKind::Inside);
        if let Some(command) = command {
            self.run(command, &ctx);
        }
        if let Some(i) = clicked {
            self.selected = i;
            // Through `run`, like Enter: text typed this frame makes the clicked row a stale one.
            self.run(Command::Activate(Activate::Open), &ctx);
        }

        let wanted = height(self.rows.len(), self.shown_suggestions().len(), self.has_footer());
        if wanted != self.last_height {
            self.last_height = wanted;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(WIDTH, wanted)));
        }
    }

    fn has_footer(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// What there is to say on the left, and the keys on the right.
    fn footer(&self, ui: &mut egui::Ui, rect: egui::Rect, colors: &Palette) {
        ui.painter().rect_filled(rect, 0.0, colors.footer);
        ui.painter().hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, colors.separator));
        let (text, color) = if let Some(err) = &self.error {
            (err.clone(), ui.visuals().error_fg_color)
        } else if !self.rows.is_empty() {
            (trf!("{} results", "결과 {}개", group_digits(self.total)), colors.weak)
        } else if self.searching {
            (tr("Searching…", "검색하는 중…").to_string(), colors.weak)
        } else if self.index.volumes.is_empty() {
            (tr("Indexing drives…", "드라이브를 인덱싱하는 중…").to_string(), colors.weak)
        } else {
            (tr("No results", "결과 없음").to_string(), colors.weak)
        };
        let web = trf!("{}", "{} 검색", self.engine.label());
        let mut keys = vec![("Alt+Enter", web.as_str())];
        if self.selected_suggestion().is_some() {
            keys.push(("Enter", tr("Search for this", "이 검색어로 검색")));
        } else if !self.rows.is_empty() {
            keys.extend([
                ("Shift+Enter", tr("All", "전체")),
                ("Ctrl+Enter", tr("Folder", "폴더")),
                ("Enter", tr("Open", "열기")),
            ]);
        }
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(16.0, 0.0))).layout(layout), |ui| {
            for (key, what) in keys {
                ui.label(RichText::new(what).size(FOOTER_TEXT).color(colors.weak));
                ui.add_space(5.0);
                let galley = ui.painter().layout_no_wrap(key.to_string(), FontId::proportional(FOOTER_TEXT - 1.0), colors.text);
                let (cap, _) = ui.allocate_exact_size(galley.size() + egui::vec2(12.0, 6.0), egui::Sense::hover());
                ui.painter().rect_filled(cap, 4.0, colors.key);
                ui.painter().galley(cap.center() - galley.size() / 2.0, galley, colors.text);
                ui.add_space(12.0);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(text).size(FOOTER_TEXT).color(color)).truncate());
            });
        });
    }
}

/// One line of text, centred on the height of `left`, that ends in an ellipsis beyond `width`.
fn paint_line(painter: &egui::Painter, left: egui::Pos2, width: f32, text: String, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text, FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = painter.layout_job(job);
    painter.galley(egui::pos2(left.x, left.y - galley.size().y / 2.0), galley, color);
}

/// The part of the window that shows. On Windows, `winit` moves the content of an undecorated window
/// down by a pixel, which cuts off its last row.
fn visible_rect(ctx: &egui::Context) -> egui::Rect {
    let mut rect = ctx.content_rect();
    if cfg!(windows) {
        rect.max.y -= 1.0 / ctx.pixels_per_point();
    }
    rect
}

/// Keeps the bar's window alive. Called on every pass of the main window; the window itself stays
/// hidden until the hotkey shows it.
pub fn register(ctx: &egui::Context, bar: &Arc<Mutex<QuickBar>>) {
    let builder = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size([WIDTH, height(0, 0, false)])
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_visible(false);
    let bar = Arc::clone(bar);
    ctx.show_viewport_deferred(viewport_id(), builder, move |ui, _class| {
        bar.lock().unwrap_or_else(|e| e.into_inner()).ui(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{ATTR_DIRECTORY, Source, VolumeBuilder};
    use std::time::Duration;

    #[test]
    fn plain_term_reads_quoted_phrases() {
        assert_eq!(plain_term("\"Visual Studio\" ext:exe").0, "visual studio");
        assert_eq!(plain_term("ext:exe \"Visual Studio\"").0, "visual studio");
        // Inside the quotes everything is literal text.
        assert_eq!(plain_term("\"a:b\"").0, "a:b");
        // Still being typed.
        assert_eq!(plain_term("\"visual stu").0, "visual stu");
    }

    #[test]
    fn quoted_queries_rank_by_name() {
        let names = [("my visual studio notes", 0), ("visual studio", 0), ("visual studio.exe", 0)];
        assert_eq!(
            ranked(&names, "\"visual studio\"", 10),
            ["visual studio.exe", "visual studio", "my visual studio notes"]
        );
    }

    /// The term is compared with names lowercased by the index, where every small sigma is `σ`.
    #[test]
    fn terms_rank_as_names_are_stored() {
        let names = [("η ΟΔΟΣ", 0), ("ΟΔΟΣ κέντρου", 0)];
        assert_eq!(ranked(&names, "οδος", 10), ["ΟΔΟΣ κέντρου", "η ΟΔΟΣ"]);
    }

    /// Names that hold what was typed come before those it can still become.
    #[test]
    fn unfinished_hangul_ranks_by_name() {
        let names = [("서류보험.txt", 0), ("내 보험.txt", 0), ("보험금청구.txt", 0), ("보허.txt", 0), ("없음.txt", 0)];
        assert_eq!(ranked(&names, "보허", 4), ["보허.txt", "보험금청구.txt", "내 보험.txt", "서류보험.txt"]);
        assert_eq!(ranked(&names, "ㅂㅎㄱ", 1), ["보험금청구.txt"]);
    }

    #[test]
    fn name_tiers_prefer_closer_matches() {
        assert_eq!(name_tier("code", "code"), 0);
        assert_eq!(name_tier("code.exe", "code"), 1);
        assert_eq!(name_tier("codec.dll", "code"), 2);
        assert_eq!(name_tier("visual code.txt", "code"), 3);
        assert_eq!(name_tier("my_code.txt", "code"), 3);
        assert_eq!(name_tier("barcode.txt", "code"), 4);
        assert_eq!(name_tier("other.txt", "code"), 5);
        assert_eq!(name_tier("anything", ""), 5);
    }

    #[test]
    fn plain_term_skips_operators() {
        assert_eq!(plain_term("Report ext:pdf").0, "report");
        assert_eq!(plain_term("ext:pdf Report").0, "report");
        assert_eq!(plain_term("!draft *.rs src\\main a|b Notes").0, "notes");
        assert_eq!(plain_term("!\"old copy\" folder:\"my docs\" Notes").0, "notes");
        assert_eq!(plain_term("ext:pdf").0, "");
        assert_eq!(plain_term("  ").0, "");
    }

    fn index(names: &[(&str, u32)]) -> (Index, Vec<Hit>) {
        let mut b = VolumeBuilder::new('C');
        let deep = b.push("deep", 0, ATTR_DIRECTORY, 0, 0);
        let mut ids = Vec::new();
        for &(name, attrs) in names {
            // A name starting with `~` goes one folder deeper, under the name after it.
            let (name, parent) = name.strip_prefix('~').map_or((name, 0), |n| (n, deep));
            ids.push(b.push(name, parent, attrs, 0, 0));
        }
        let v = b.finish(Source::Walk, Duration::ZERO).unwrap();
        let index = Index::default().with_volume(Arc::new(v));
        let hits = ids.into_iter().map(|idx| Hit { vol: 0, idx }).collect();
        (index, hits)
    }

    fn ranked(names: &[(&str, u32)], query: &str, limit: usize) -> Vec<String> {
        let (index, hits) = index(names);
        rank(&index, &hits, query, limit).iter().map(|h| index.volume(h.vol).name(h.idx).to_string()).collect()
    }

    #[test]
    fn ranks_closer_names_first() {
        let names = [("barcode.txt", 0), ("codec.dll", 0), ("code.exe", 0), ("my code.txt", 0), ("code", 0)];
        assert_eq!(ranked(&names, "CODE", 10), ["code.exe", "code", "codec.dll", "my code.txt", "barcode.txt"]);
    }

    /// Git for Windows ships an extensionless `notepad` that must not beat the real program.
    #[test]
    fn a_program_beats_a_file_named_exactly_like_it() {
        let names = [("notepad", 0), ("notepad.exe", 0), ("notepad.txt", 0)];
        assert_eq!(ranked(&names, "notepad", 10), ["notepad.exe", "notepad", "notepad.txt"]);
    }

    #[test]
    fn programs_and_shortcuts_beat_other_files() {
        let names = [("notes.txt", 0), ("notes.lnk", 0), ("notes.exe", 0)];
        assert_eq!(ranked(&names, "notes", 10), ["notes.lnk", "notes.exe", "notes.txt"]);
    }

    #[test]
    fn hidden_items_and_deep_paths_come_later() {
        let names = [("a.txt", ATTR_HIDDEN), ("~b.txt", 0), ("c.txt", 0), ("d.txt", ATTR_SYSTEM)];
        assert_eq!(ranked(&names, "txt", 10), ["c.txt", "b.txt", "a.txt", "d.txt"]);
    }

    #[test]
    fn equal_hits_keep_the_search_order() {
        let names = [("b.txt", 0), ("a.txt", 0), ("c.txt", 0)];
        assert_eq!(ranked(&names, "ext:txt", 10), ["b.txt", "a.txt", "c.txt"]);
    }

    #[test]
    fn the_limit_keeps_the_best() {
        let names = [("zz code", 0), ("code b", 0), ("code", 0), ("code a", 0)];
        assert_eq!(ranked(&names, "code", 2), ["code", "code b"]);
        assert_eq!(ranked(&names, "code", 0), Vec::<String>::new());
    }

    /// An open bar showing the rows of an earlier query "code".
    fn bar_showing_rows() -> QuickBar {
        let (index, hits) = index(&[("code.exe", 0), ("code.txt", 0)]);
        let (to_main, _) = crossbeam_channel::unbounded();
        let (errors, _) = std::sync::mpsc::channel();
        let mut bar = QuickBar::new(egui::Context::default(), Icons::new(crate::icons::IconStyle::Simple, false), crate::web_search::Engines::load("", "").chosen().clone(), false, Arc::default(), to_main, errors);
        bar.index = index.clone();
        bar.shown = index;
        bar.total = hits.len();
        bar.rows = hits;
        bar.query = "code".into();
        bar.submitted = "code".into();
        bar.answered = "code".into();
        bar.is_open = true;
        bar
    }

    /// Runs the bar's search and takes its answer.
    fn finish_search(bar: &mut QuickBar) {
        let start = std::time::Instant::now();
        loop {
            bar.poll();
            if !bar.searching {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "the search never answered");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_query_error_drops_the_rows_of_the_previous_query() {
        let mut bar = bar_showing_rows();
        bar.query = "regex:(".into();
        bar.needs_search = true;
        finish_search(&mut bar);
        assert!(bar.error.is_some());
        assert!(bar.rows.is_empty(), "Enter would open a result of the old query");
    }

    #[test]
    fn enter_waits_for_the_search_of_what_was_typed() {
        let ctx = egui::Context::default();
        let copy = Command::Activate(Activate::CopyPath);
        let mut bar = bar_showing_rows();
        bar.query = "code t".into();
        bar.needs_search = true;
        bar.run(copy, &ctx);
        assert!(bar.is_open, "acted on rows of an older query, before its search started");
        bar.poll();
        bar.run(copy, &ctx);
        assert!(bar.is_open, "acted on rows of an older query, during the search");
        let mut bar = bar_showing_rows();
        bar.run(copy, &ctx);
        assert!(!bar.is_open, "the bar should act on rows that match the query");
    }

    /// Followed drives publish an index every few seconds. The search it repeats used to swallow
    /// an Enter pressed meanwhile.
    #[test]
    fn enter_works_while_the_same_query_is_refreshed() {
        let ctx = egui::Context::default();
        for (searching, needs_search) in [(true, false), (false, true)] {
            let mut bar = bar_showing_rows();
            bar.searching = searching;
            bar.needs_search = needs_search;
            bar.run(Command::Activate(Activate::CopyPath), &ctx);
            assert!(!bar.is_open, "ignored during a refresh (searching: {searching})");
        }
    }

    /// The refreshed results used to select the first row, so Enter opened another item.
    #[test]
    fn a_refresh_keeps_the_selected_item() {
        let mut bar = bar_showing_rows();
        bar.selected = 1;
        assert!(bar.selected_path().is_some_and(|p| p.ends_with("code.txt")));

        bar.set_index(index(&[("code.lnk", 0), ("code.exe", 0), ("code.txt", 0)]).0);
        finish_search(&mut bar);
        assert_eq!(bar.selected, 2);
        assert!(bar.selected_path().is_some_and(|p| p.ends_with("code.txt")));

        bar.set_index(index(&[("code.lnk", 0), ("code.exe", 0)]).0);
        finish_search(&mut bar);
        assert_eq!(bar.selected, 0, "the selected item is gone");
    }

    #[test]
    fn a_new_query_starts_at_the_first_row() {
        let mut bar = bar_showing_rows();
        bar.selected = 1;
        bar.query = "cod".into();
        bar.needs_search = true;
        finish_search(&mut bar);
        assert_eq!((bar.rows.len(), bar.selected), (2, 0));
    }

    #[test]
    fn alt_enter_searches_the_web_and_opens_no_file() {
        let ctx = egui::Context::default();
        let mut bar = bar_showing_rows();
        let press = |modifiers| egui::RawInput {
            events: vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers }],
            ..Default::default()
        };
        let mut command = |modifiers| {
            let mut command = None;
            let mut output = ctx.run_ui(press(modifiers), |_| command = command.or(bar.read_keys(&ctx)));
            output.textures_delta.clear();
            command
        };
        assert!(matches!(command(Modifiers::ALT), Some(Command::WebSearch)));
        assert!(matches!(command(Modifiers::NONE), Some(Command::Activate(Activate::Open))));
        // Nothing typed, nothing searched: the bar stays.
        bar.query = "  ".into();
        bar.run(Command::WebSearch, &ctx);
        assert!(bar.is_open);
    }

    /// Suggestions come after the rows, and stay selected while the rows are refreshed.
    #[test]
    fn suggestions_follow_the_rows() {
        let ctx = egui::Context::default();
        let mut bar = bar_showing_rows();
        bar.suggestions = vec!["code editor".into(), "code review".into()];
        bar.suggested_for = "cod".into();
        assert_eq!(bar.selected_suggestion(), None);
        bar.selected = 3;
        assert_eq!(bar.selected_suggestion().unwrap(), "code review");
        // Those of an older query are not searched for, and no file is opened instead.
        bar.run(Command::Activate(Activate::Open), &ctx);
        assert!(bar.is_open);

        bar.set_index(index(&[("code.exe", 0)]).0);
        finish_search(&mut bar);
        assert_eq!((bar.rows.len(), bar.selected), (1, 2));
        assert_eq!(bar.selected_suggestion().unwrap(), "code review");

        bar.hide();
        assert!(bar.suggestions.is_empty());
    }

    #[test]
    fn suggestions_take_only_the_room_there_is() {
        assert_eq!(room_for_suggestions(MAX_ROWS, 1080.0), MAX_SUGGESTIONS);
        assert_eq!(room_for_suggestions(0, 720.0), MAX_SUGGESTIONS);
        assert!(room_for_suggestions(MAX_ROWS, 720.0) < MAX_SUGGESTIONS);
        assert_eq!(room_for_suggestions(MAX_ROWS, 480.0), 0);
    }

    /// Alt+F4 in the frame the hotkey reopens the bar: the bar ends up open, so the next press
    /// has to close it rather than "open" it again.
    #[test]
    fn a_close_request_gives_way_to_a_reopen() {
        let mut bar = bar_showing_rows();
        bar.is_open = false;
        assert!(bar.signals.toggle());
        bar.follow(true, bar.signals.take());
        assert!(bar.is_open);
        assert!(!bar.signals.toggle(), "the next press should close the bar");

        let mut bar = bar_showing_rows();
        assert!(bar.signals.toggle());
        bar.follow(false, bar.signals.take());
        bar.follow(true, bar.signals.take());
        assert!(!bar.is_open);
        assert!(bar.signals.toggle(), "the next press should open the closed bar");
    }
}
