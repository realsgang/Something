//! The desktop UI.

use crate::actions;
#[cfg(windows)]
use crate::autostart;
#[cfg(windows)]
use crate::helper_task;
use crate::editors::{self, Choice, Editor};
use crate::i18n::{Language, tr};
use crate::icons::{IconStyle, Icons};
use crate::trf;
use crate::hotkey::{self, Background, BarSignals, DEFAULT_HOTKEY, Hotkey, Opens};
use crate::index::{ATTR_HIDDEN, ATTR_SYSTEM, Index, SortKey, Source, data_dir, fold_case};
use crate::indexer::{Drive, Indexer, Phase, Update, fixed_drives};
use crate::mft_helper::MftHelper;
use crate::memory;
use crate::preview::{Content, Preview, PreviewLoader, SaveError};
use crate::quick_bar::{self, QuickBar};
use crate::search::{Hit, Item, SearchOptions, Searcher, Sort, find_hit, find_row, left_out_folder};
use crate::session_end::SessionEnd;
use crate::update::{self, Release};
use crate::web_search::Engines;
use crate::util::{format_local, format_size, fs_path, group_digits, native_separators, volume_name, win32_alias};
use eframe::egui::{self, Align, Color32, Key, Layout, Modifiers, RichText};
use egui_extras::{Column, TableBuilder};
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// The editor command chosen in Settings; empty while the default is in use.
const KEY_EDITOR: &str = "editor_command";
/// What 0.1.0 stored: the editor command in use, chosen or not.
const KEY_EDITOR_IN_USE: &str = "editor";
const KEY_EXCLUDED: &str = "excluded_drives";
const KEY_LEFT_OUT: &str = "left_out_folders";

/// Whether `c` names a volume on this platform: a drive letter on Windows, `/` (the one volume
/// `indexer` reports) elsewhere.
fn is_volume_id(c: char) -> bool {
    if cfg!(windows) { c.is_ascii_uppercase() } else { c == '/' }
}
const KEY_MAX_AGE: &str = "reindex_after_minutes";
const KEY_PREVIEW: &str = "show_preview";
const KEY_OPTIONS: &str = "search_options";
const KEY_SORT: &str = "sort";
const KEY_FOLDERS_LAST: &str = "ignore_folder_sizes";
const KEY_QUICK_SEARCH: &str = "quick_search";
const KEY_HOTKEY: &str = "quick_search_hotkey";
/// Empty while the main window has no hotkey.
const KEY_MAIN_HOTKEY: &str = "main_window_hotkey";
const KEY_LANGUAGE: &str = "language";
const KEY_THEME: &str = "theme";
/// The search engines the user added, and the name of the one in use.
const KEY_ENGINES: &str = "web_search_engines";
const KEY_ENGINE: &str = "web_search_engine";
const KEY_SUGGEST: &str = "web_search_suggestions";
const KEY_CHECK_UPDATES: &str = "check_updates";
const KEY_ICONS: &str = "icons";
const KEY_ALWAYS_FAST: &str = "always_fast_ntfs_indexing";
const KEY_CLOSE_NOTICE_SHOWN: &str = "close_notice_shown";
/// Upper end of the "re-index when older than" setting: one week.
const MAX_AGE_LIMIT_MINUTES: u64 = 10_080;
/// How long a status message stays in the status bar, once it can be seen there.
const STATUS_DURATION: Duration = Duration::from_secs(6);
/// The text fields the result keys (arrows, Enter, F4 …) keep working in: the search box and the
/// read-only preview text. Any other focused text field gets those keys itself.
const SEARCH_BOX_ID: &str = "search_box";
const PREVIEW_TEXT_ID: &str = "preview_text";
/// The inline editor. One id for every file, its state (undo history, cursor) reset whenever
/// an edit session starts, so Undo never brings back another file's or an earlier session's text.
const PREVIEW_EDIT_ID: &str = "preview_edit";

/// Id of the text field for a new file name.
#[cfg(windows)]
const RENAME_ID: &str = "new_name";

/// The most results one Shift selection takes in; the path of each is kept.
const RANGE_LIMIT: usize = 10_000;

/// What a search looks for, and the order of its results.
#[derive(Clone, PartialEq)]
struct Searched {
    query: String,
    options: SearchOptions,
    sort: Sort,
}

enum Pending {
    /// The item to select, which can be in another row by then.
    Select(Item),
    Close,
    /// Nothing but the question itself: signing out or shutting down is held up until the edits
    /// are saved or discarded, and the user then starts it again.
    SessionEnd,
    #[cfg(windows)]
    Update,
}

/// How many left-out folders Settings shows at once.
const LEFT_OUT_ROWS: usize = 8;

/// The result the context menu was opened on. The menu stays where it opened while live updates
/// move the rows under it, so its commands go by this and not by the row.
struct RowMenu {
    item: Item,
    is_dir: bool,
    /// See [`folder_of`].
    folder: Option<String>,
}

/// The row `item` is in: usually still `row`, where it was last seen.
fn locate(index: &Index, hits: &[Hit], sort: Sort, item: &Item, row: usize) -> Option<usize> {
    if hits.get(row).is_some_and(|&hit| Item::of(index, hit) == *item) {
        return Some(row);
    }
    find_row(index, hits, sort, item)
}

/// A save running on a worker thread.
struct Saving {
    done: std::sync::mpsc::Receiver<crate::preview::SaveDone>,
    /// What to do once it succeeds.
    then: Option<Pending>,
}

/// A look for drives on a worker thread: a disk that has to spin up, or a faulty one, can take
/// seconds to answer.
struct DriveSearch {
    found: std::sync::mpsc::Receiver<Vec<Drive>>,
    /// Re-index every included drive afterwards (F5), not only those without an index.
    reindex: bool,
}

/// An elevated launch of the external editor waiting for the user's confirmation.
struct EditorConfirm {
    /// The editor command line; its arguments are passed to the program.
    command: String,
    file: PathBuf,
    /// The program the editor command resolved to, which is what runs once confirmed.
    program: Result<PathBuf, String>,
}

/// The file being renamed, and what its new name is so far.
#[cfg(windows)]
struct Renaming {
    path: String,
    name: String,
    /// How many characters are selected at first.
    select: usize,
    /// The text field has had the keyboard.
    started: bool,
}

/// The item at `path` as it is, and as it is called once renamed to `name`.
#[cfg(windows)]
fn renamed_items(path: &str, name: &str) -> Option<(Item, Item)> {
    let (folder, old) = path.rsplit_once('\\')?;
    let item = |name: &str| Item { lower_name: crate::index::lower_key(name).into_owned(), path: format!("{folder}\\{name}") };
    Some((item(old), item(name)))
}

/// Whether Windows takes `name` for a file as it is.
#[cfg(windows)]
fn usable_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(|c: char| c.is_control() || "\\/:*?\"<>|".contains(c)) && !win32_alias(name)
}

/// Closing the window to the notification area. The search is emptied after the window has left the
/// screen but before it is hidden, as a hidden window is not painted: emptied earlier, the whole
/// list flashed up at the end, and later, the old results would when the window opens again.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hiding {
    /// Off the screen, still with the old search.
    Cloaked,
    /// Emptied at this time; hidden once the first screen is painted.
    Emptied(Instant),
    /// Told to hide. Lasts until it has, as the input method can type its last syllable then.
    Hidden,
}

/// The longest to wait for the empty search before hiding anyway: the window has the keyboard.
const HIDING_WAIT: Duration = Duration::from_millis(300);

/// What closing the window comes to, once no edits stand in the way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CloseStep {
    Exit,
    Hide,
    /// Say once that Something keeps running, before hiding for the first time.
    NoticeThenHide,
}

/// The notice only makes sense on a window the user can see and has just closed; anything else
/// (an outside close of a hidden window) must not use it up unseen.
fn close_step(has_background: bool, quitting: bool, notice_shown: bool, window_visible: bool) -> CloseStep {
    if !has_background || quitting {
        CloseStep::Exit
    } else if notice_shown || !window_visible {
        CloseStep::Hide
    } else {
        CloseStep::NoticeThenHide
    }
}

/// Takes a press of `key` without Ctrl, Cmd or Alt. egui's own `consume_key` lets Alt pass as no
/// modifier, which made Alt+F4 an F4 as well.
pub fn take_plain_key(input: &mut egui::InputState, key: Key) -> bool {
    let mut taken = false;
    input.events.retain(|event| {
        let hit = matches!(event, egui::Event::Key { key: pressed_key, modifiers, pressed: true, .. }
            if *pressed_key == key && !modifiers.alt && modifiers.matches_logically(Modifiers::NONE));
        taken |= hit;
        !hit
    });
    taken
}

/// Where Tab takes the keyboard focus in the main window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TabMove {
    /// From the search box to the results.
    ToResults,
    /// From the results back to the search box, with its text selected.
    ToSearchBox,
}

/// Takes a plain Tab for switching between the search box and the results, in place of egui's own
/// focus traversal. Any other focused text field (the preview text, the inline editor) keeps it.
fn take_tab(ctx: &egui::Context) -> Option<TabMove> {
    let search_box = egui::Id::unique(SEARCH_BOX_ID);
    let tab_move = if ctx.memory(|m| m.has_focus(search_box)) {
        TabMove::ToResults
    } else if ctx.text_edit_focused() {
        return None;
    } else {
        TabMove::ToSearchBox
    };
    if !ctx.input_mut(|i| take_plain_key(i, Key::Tab)) {
        return None;
    }
    ctx.memory_mut(|m| {
        // egui read the Tab when the pass began and would hand the focus to the next widget.
        m.move_focus(egui::FocusDirection::None);
        match tab_move {
            TabMove::ToResults => m.surrender_focus(search_box),
            TabMove::ToSearchBox => m.request_focus(search_box),
        }
    });
    Some(tab_move)
}

/// The focused text field, if it is one that gets the keys itself: any but the search box and the
/// read-only preview text.
fn typing_in(ctx: &egui::Context) -> Option<egui::Id> {
    let id = ctx.memory(|m| m.focused())?;
    let own_keys = ctx.text_edit_focused() && id != egui::Id::unique(SEARCH_BOX_ID) && id != egui::Id::unique(PREVIEW_TEXT_ID);
    own_keys.then_some(id)
}

/// Takes an Esc meant for the window itself. One that closes an open menu, or that leaves the
/// text field `was_typing_in` had at the end of the last pass, is only for those: egui has already
/// taken the focus from the field when the pass begins, and still needs the key for the menu.
fn take_escape(ctx: &egui::Context, was_typing_in: Option<egui::Id>) -> bool {
    let left_field = was_typing_in.is_some_and(|id| ctx.memory(|m| m.had_focus_last_frame(id) && !m.has_focus(id)));
    !left_field && !egui::Popup::is_any_open(ctx) && ctx.input_mut(|i| take_plain_key(i, Key::Escape))
}

/// Drops what is typed into a window that is being hidden. Keys released are still told.
fn drop_typing(input: &mut egui::RawInput) {
    use egui::Event;
    input.events.retain(|event| !matches!(event, Event::Text(_) | Event::Paste(_) | Event::Ime(_) | Event::Key { pressed: true, .. }));
}

/// Selects all of `text` in the text field `id`, so typing replaces it.
fn select_all_text(ctx: &egui::Context, id: egui::Id, text: &str) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ctx, id);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Index,
    QuickSearch,
}

/// What becomes of the text in the settings' hotkey field.
#[derive(Clone, PartialEq, Eq, Debug)]
enum HotkeyEdit {
    /// The user is still typing.
    Wait,
    /// The hotkey in effect stays as it is: the field shows it again, nothing is registered.
    Keep,
    /// Register this hotkey.
    Apply(Hotkey),
    /// Use no hotkey.
    Clear,
    /// The text is no hotkey, for this reason.
    Invalid(String),
}

/// The field is settled when it loses the focus, or when Settings closes: that takes the field
/// away without it ever losing the focus, and a hotkey typed there would stay on display without
/// being registered. Text that is no hotkey then gives way to the hotkey in effect, as nothing is
/// left to say what is wrong with it.
///
/// Registering again the hotkey that is already registered would lose a press made meanwhile, so
/// an unchanged hotkey that works is kept. One that does not work is registered again when the
/// user leaves the field with it, in case whatever held it has let go, but not on every close.
fn hotkey_edit(text: &str, in_effect: Hotkey, works: bool, lost_focus: bool, settings_closed: bool) -> HotkeyEdit {
    if !lost_focus && !settings_closed {
        return HotkeyEdit::Wait;
    }
    match Hotkey::parse(text) {
        Ok(hotkey) if hotkey == in_effect && (works || !lost_focus) => HotkeyEdit::Keep,
        Ok(hotkey) => HotkeyEdit::Apply(hotkey),
        Err(_) if settings_closed => HotkeyEdit::Keep,
        Err(e) => HotkeyEdit::Invalid(e),
    }
}

/// [`hotkey_edit`] for the main window's hotkey, which is optional and must not be the one of `bar`.
fn main_hotkey_edit(text: &str, in_effect: Option<Hotkey>, bar: Hotkey, works: bool, lost_focus: bool, settings_closed: bool) -> HotkeyEdit {
    if !lost_focus && !settings_closed {
        return HotkeyEdit::Wait;
    }
    if text.trim().is_empty() {
        return if in_effect.is_some() { HotkeyEdit::Clear } else { HotkeyEdit::Keep };
    }
    match (Hotkey::parse(text), in_effect) {
        (Ok(hotkey), _) if hotkey == bar && settings_closed => HotkeyEdit::Keep,
        (Ok(hotkey), _) if hotkey == bar => {
            HotkeyEdit::Invalid(trf!("{hotkey} already opens quick search", "{hotkey} 키는 이미 빠른 검색창에 쓰고 있습니다"))
        }
        (_, Some(in_effect)) => hotkey_edit(text, in_effect, works, lost_focus, settings_closed),
        (Ok(hotkey), None) => HotkeyEdit::Apply(hotkey),
        (Err(_), None) if settings_closed => HotkeyEdit::Keep,
        (Err(e), None) => HotkeyEdit::Invalid(e),
    }
}

/// The search options to remember. `Shift+Enter` in the bar switches the main window to the
/// default options, to show the bar's results; that lasts for the session, and the user's own
/// options are still the ones saved, unless the user changes an option in the meantime.
fn options_to_save(options: SearchOptions, before_bar: Option<SearchOptions>) -> SearchOptions {
    match before_bar {
        Some(own) if options == SearchOptions::default() => own,
        _ => options,
    }
}

/// The editor command the user chose, if any: `saved` is what is stored under [`KEY_EDITOR`], and
/// `in_use` under [`KEY_EDITOR_IN_USE`]. The latter can be a default nobody chose: the platform's
/// own is taken for one, so that the environment variables are looked at again.
fn chosen_editor(saved: Option<String>, in_use: Option<String>) -> Option<String> {
    saved
        .or_else(|| in_use.filter(|editor| editor != actions::FALLBACK_EDITOR))
        .filter(|editor| !editor.trim().is_empty())
}

/// The editor command to store: none while it is the default, which can change with the
/// environment.
fn editor_to_save<'a>(editor: &'a str, default: &str) -> &'a str {
    if editor.trim() == default.trim() { "" } else { editor }
}

#[derive(Clone, Copy)]
enum RowAction {
    Open,
    Reveal,
    Properties,
    EditInline,
    EditExternal,
    CopyPath,
    CopyName,
    LeaveOut,
    #[cfg(windows)]
    Rename,
    #[cfg(windows)]
    Delete,
}

pub struct SomethingApp {
    indexer: Indexer,
    searcher: Searcher,
    drives: Vec<Drive>,
    drive_search: Option<DriveSearch>,
    /// Latest snapshot of all indexed volumes.
    index: Index,

    query: String,
    options: SearchOptions,
    /// The user's own options while the default ones of a query from the bar stand in for them.
    options_before_bar: Option<SearchOptions>,
    sort: Sort,
    /// The latest search.
    submitted: Searched,
    /// The search `hits` answer, with the order they are in. While it is the one the window asks
    /// for, a search still running only repeats it on a newer index, and the rows can be acted on.
    answered: Searched,
    needs_search: bool,
    /// The index changed since the latest search started, which is repeated for it: not before
    /// it has answered, so frequent changes cannot keep cancelling a slow one.
    index_changed: bool,
    /// When the latest search answered.
    answered_at: Instant,
    /// The window is shown (not hidden in the notification area or minimized). Searches wait
    /// until it is: a drive followed live publishes a new index every few seconds, and searching
    /// each one for nobody would keep a core busy.
    window_visible: bool,
    latest_generation: u64,
    searching: bool,
    search_error: Option<String>,
    search_time: Duration,
    /// Snapshot the current `hits` refer to.
    shown: Index,
    hits: Arc<Vec<Hit>>,

    selected: Option<Hit>,
    selected_row: Option<usize>,
    selected_item: Option<Item>,
    /// The selected item left the results of the query it was selected in (deleted, renamed).
    selection_lost: bool,
    /// The paths of all selected results when Shift or Ctrl selected several; otherwise empty.
    several: HashSet<String>,
    /// Where a Shift selection starts, if not at the selected item.
    range_start: Option<Item>,
    /// The keyboard leaves the search box for the results in this pass.
    to_results: bool,
    #[cfg(windows)]
    renaming: Option<Renaming>,
    /// What the user last renamed, before and after, until the index has the new name: the
    /// selection goes along then.
    renamed: Option<(Item, Item)>,
    /// The paths Del was last used on: when the selected one leaves the results, the next result
    /// is selected.
    deleted: HashSet<String>,
    /// The result clicked last: a double-click opens it only if both clicks were on it.
    last_clicked: Option<Item>,
    /// What the context menu, if one is open, was opened on.
    row_menu: Option<RowMenu>,
    scroll_to_selected: bool,
    scroll_to_top: bool,
    visible_rows: usize,

    show_preview: bool,
    preview: Option<Preview>,
    preview_loader: PreviewLoader,
    preview_request: Option<PathBuf>,
    edit_when_ready: bool,
    pending: Option<Pending>,
    saving: Option<Saving>,
    /// The NTFS helper being started (UAC prompt, connection).
    helper_start: Option<std::sync::mpsc::Receiver<std::io::Result<MftHelper>>>,
    /// The helper starts with Something, through a scheduled task that asks for nothing (Windows).
    always_fast: bool,
    /// That task being set up or removed (UAC prompt): whether it is wanted, and how it went.
    #[cfg(windows)]
    always_fast_change: Option<(bool, std::sync::mpsc::Receiver<std::io::Result<()>>)>,
    /// Something is installed where the task is safe, as it was when Settings was opened.
    #[cfg(windows)]
    can_always_be_fast: bool,
    allow_close: bool,
    /// Holds up the end of the session, and quitting on macOS, while there are unsaved edits.
    session_end: Option<SessionEnd>,
    /// The user asked to exit, as opposed to closing the window while the tray icon stays.
    quitting: bool,

    quick_bar: Arc<Mutex<QuickBar>>,
    icons: Arc<Icons>,
    /// Where the bar searches the web.
    engines: Engines,
    /// Whether the quick search bar shows Google's suggestions while Google is the engine.
    suggest: bool,
    /// The engine being added in Settings: its name and address, and what is wrong with them.
    new_engine: (String, String),
    new_engine_error: Option<String>,
    bar_signals: Arc<BarSignals>,
    /// Queries the bar hands over to this window.
    from_bar: crossbeam_channel::Receiver<String>,
    /// The hotkey and tray icon. While this exists, closing the window hides it.
    background: Option<Background>,
    quick_search: bool,
    /// The hotkey in the settings field, possibly half-typed.
    hotkey_text: String,
    /// Why the text in the hotkey field is no hotkey.
    hotkey_text_error: Option<String>,
    /// The last valid hotkey that was asked for.
    hotkey: Hotkey,
    /// Why quick search or its hotkey does not work.
    hotkey_error: Option<String>,
    /// The same for the hotkey that opens the main window, which is optional.
    main_hotkey: Option<Hotkey>,
    main_hotkey_text: String,
    main_hotkey_text_error: Option<String>,
    main_hotkey_error: Option<String>,
    /// The notice about keeping running is open.
    close_notice: bool,
    close_notice_shown: bool,

    /// The language chosen in Settings; [`Language::apply`] makes it the one in use.
    language: Language,
    theme: egui::ThemePreference,
    /// Whether Something starts with Windows, as it was when Settings was opened.
    #[cfg(windows)]
    autostart: bool,
    /// Hide the window once its first frame has set up the quick search bar.
    #[cfg(windows)]
    start_hidden: bool,
    /// Keeps that first frame off the screen.
    #[cfg(windows)]
    cloak: Option<autostart::Cloak>,
    /// The main window's handle.
    #[cfg(windows)]
    window: Option<isize>,
    hiding: Option<Hiding>,

    /// Looks for new versions; not running in tests.
    checker: Option<update::Checker>,
    /// It does so by itself.
    check_updates: bool,
    /// The version to update to, once found.
    newer: Option<Release>,
    /// The new version being downloaded and installed: ends only when that failed, as otherwise
    /// the installer ends Something.
    #[cfg(windows)]
    updating: Option<std::sync::mpsc::Receiver<std::io::Result<()>>>,

    editor: String,
    /// The installed editors, once looked for; Settings looks again whenever it opens.
    editors: Option<Vec<Editor>>,
    /// The editor command is being typed: its field stays, whatever the text matches meanwhile.
    editor_typed: bool,
    /// The file dialog for picking an editor is open.
    #[cfg(windows)]
    picking_editor: bool,
    /// Installed editors and picked programs, from worker threads.
    editors_found: (std::sync::mpsc::Sender<editors::Found>, std::sync::mpsc::Receiver<editors::Found>),
    /// Elevated only: the editor command the user agreed to run as administrator this session,
    /// and the program it resolved to then. The command comes from settings or the environment,
    /// which unelevated code can change.
    editor_confirmed: Option<(String, PathBuf)>,
    /// Elevated only: a file waiting for that confirmation before it opens in the editor.
    editor_confirm: Option<EditorConfirm>,
    /// Failures of shell actions (open, show in folder, properties), which run on worker threads.
    shell_errors: (std::sync::mpsc::Sender<String>, std::sync::mpsc::Receiver<String>),
    /// Elevated only: editor commands resolved on a worker thread, as `PATH` can name slow or dead
    /// shares; each waits there for the confirmation.
    editor_resolved: (std::sync::mpsc::Sender<EditorConfirm>, std::sync::mpsc::Receiver<EditorConfirm>),
    excluded: BTreeSet<char>,
    /// The Settings field for another folder to leave out, and what is wrong with it.
    new_left_out: String,
    new_left_out_error: Option<String>,
    /// What the list of these folders in Settings is narrowed to.
    left_out_filter: String,
    /// Scroll that list to its end, where a folder was added.
    show_last_left_out: bool,
    /// The folder chosen in the dialog for that, while it is open; none when it was cancelled.
    #[cfg(windows)]
    picking_left_out: Option<std::sync::mpsc::Receiver<std::io::Result<Option<String>>>>,
    max_age_minutes: u64,
    show_settings: bool,
    /// Settings was shown on the last pass, so that closing it, however it happens, is noticed.
    settings_shown: bool,
    settings_tab: SettingsTab,
    show_help: bool,
    focus_search: bool,
    /// The text field that had the focus and gets the keys itself, at the end of the last pass.
    was_typing_in: Option<egui::Id>,
    /// The status message, and since when it has been on screen.
    status: Option<(String, Option<Instant>)>,
    /// Wakes the window to show a status message.
    egui_ctx: egui::Context,
    /// The edit session whose state the inline editor holds ([`Preview::edit_session`]).
    editor_session: u64,
    /// Ctrl+S was pressed this frame; saved after the editor has taken the frame's input.
    save_shortcut: bool,
}

impl SomethingApp {
    /// `in_background` starts with only the notification area icon, as at sign-in.
    pub fn new(cc: &eframe::CreationContext<'_>, in_background: bool) -> Self {
        let mut app = Self::with_drives(cc, fixed_drives());
        app.language.apply();
        cc.egui_ctx.set_theme(app.theme);
        let ctx = cc.egui_ctx.clone();
        // Without a thread for it nothing is found; Something works all the same.
        app.checker = update::Checker::start(app.check_updates, move || ctx.request_repaint()).ok();
        // Another copy, not installed where the task is safe, shares the settings but not the task.
        #[cfg(windows)]
        if app.always_fast && helper_task::is_protected() && !app.indexer.fast_indexing() {
            app.start_fast_indexing(&cc.egui_ctx, false);
        }
        // The hotkey and tray icon exist on Windows only.
        if app.quick_search && cfg!(windows) {
            app.start_background(&cc.egui_ctx);
        }
        // Without the icon nothing could bring a hidden window back, so then it is shown.
        #[cfg(windows)]
        {
            app.window = autostart::window_of(cc);
            if in_background && app.background.is_some() {
                app.start_hidden = true;
                app.cloak = app.window.map(autostart::Cloak::new);
            }
        }
        #[cfg(not(windows))]
        let _ = in_background;
        app
    }

    /// The app with the stored settings, indexing those of `drives` that are not left out.
    fn with_drives(cc: &eframe::CreationContext<'_>, drives: Vec<Drive>) -> Self {
        let get = |key: &str| cc.storage.and_then(|s| s.get_string(key));
        let editor = chosen_editor(get(KEY_EDITOR), get(KEY_EDITOR_IN_USE)).unwrap_or_else(actions::default_editor);
        let excluded: BTreeSet<char> = get(KEY_EXCLUDED).unwrap_or_default().chars().filter(|&c| is_volume_id(c)).collect();
        // One per line.
        let left_out = get(KEY_LEFT_OUT).unwrap_or_default().lines().filter_map(|f| left_out_folder(f).ok()).collect();
        // Clamped like the settings field, so an edited value cannot overflow the duration.
        let max_age_minutes = get(KEY_MAX_AGE).and_then(|s| s.parse().ok()).unwrap_or(60).min(MAX_AGE_LIMIT_MINUTES);
        let show_preview = get(KEY_PREVIEW).is_none_or(|s| s == "1");
        let flags = get(KEY_OPTIONS).unwrap_or_default();
        let options = SearchOptions {
            match_case: flags.contains('c'),
            match_path: flags.contains('p'),
            regex: flags.contains('r'),
        };
        let mut sort = get(KEY_SORT).map(|s| decode_sort(&s)).unwrap_or_default();
        sort.folders_last = get(KEY_FOLDERS_LAST).is_some_and(|s| s == "1");

        let ctx = cc.egui_ctx.clone();
        let searcher = Searcher::new(move || ctx.request_repaint());
        let ctx = cc.egui_ctx.clone();
        let mut indexer = Indexer::new(move || ctx.request_repaint());
        let ctx = cc.egui_ctx.clone();
        let preview_loader = PreviewLoader::new(move || ctx.request_repaint());

        let included: Vec<Drive> = drives.iter().filter(|d| !excluded.contains(&d.letter)).cloned().collect();
        indexer.start(included, Duration::from_secs(max_age_minutes * 60), false);

        let quick_search = get(KEY_QUICK_SEARCH).is_none_or(|s| s == "1");
        let hotkey = get(KEY_HOTKEY)
            .and_then(|s| Hotkey::parse(&s).ok())
            .unwrap_or_else(|| Hotkey::parse(DEFAULT_HOTKEY).expect("the default is valid"));
        let main_hotkey = get(KEY_MAIN_HOTKEY).and_then(|s| Hotkey::parse(&s).ok());
        let bar_signals = Arc::new(BarSignals::default());
        let (to_main, from_bar) = crossbeam_channel::unbounded();
        let shell_errors = std::sync::mpsc::channel();
        let icons = Icons::new(IconStyle::from_key(&get(KEY_ICONS).unwrap_or_default()), indexer.elevated);
        let engines = Engines::load(&get(KEY_ENGINES).unwrap_or_default(), &get(KEY_ENGINE).unwrap_or_default());
        let suggest = get(KEY_SUGGEST).is_none_or(|s| s != "0");
        let quick_bar = Arc::new(Mutex::new(QuickBar::new(
            cc.egui_ctx.clone(),
            Arc::clone(&icons),
            engines.chosen().clone(),
            suggest,
            Arc::clone(&bar_signals),
            to_main,
            shell_errors.0.clone(),
        )));

        let nothing_searched = Searched { query: String::new(), options, sort };
        SomethingApp {
            indexer,
            searcher,
            drives,
            drive_search: None,
            index: Index::default().leaving_out(left_out),
            query: String::new(),
            options,
            options_before_bar: None,
            sort,
            submitted: nothing_searched.clone(),
            answered: nothing_searched,
            needs_search: true,
            index_changed: false,
            answered_at: Instant::now(),
            window_visible: true,
            latest_generation: 0,
            searching: false,
            search_error: None,
            search_time: Duration::ZERO,
            shown: Index::default(),
            hits: Arc::new(Vec::new()),
            selected: None,
            selected_row: None,
            selected_item: None,
            selection_lost: false,
            several: HashSet::new(),
            range_start: None,
            to_results: false,
            #[cfg(windows)]
            renaming: None,
            renamed: None,
            deleted: HashSet::new(),
            last_clicked: None,
            row_menu: None,
            scroll_to_selected: false,
            scroll_to_top: false,
            visible_rows: 20,
            show_preview,
            preview: None,
            preview_loader,
            preview_request: None,
            edit_when_ready: false,
            pending: None,
            saving: None,
            helper_start: None,
            always_fast: cfg!(windows) && get(KEY_ALWAYS_FAST).is_some_and(|s| s == "1"),
            #[cfg(windows)]
            always_fast_change: None,
            #[cfg(windows)]
            can_always_be_fast: false,
            allow_close: false,
            session_end: SessionEnd::watch(cc),
            quitting: false,
            quick_bar,
            icons,
            engines,
            suggest,
            new_engine: Default::default(),
            new_engine_error: None,
            bar_signals,
            from_bar,
            background: None,
            quick_search,
            hotkey_text: hotkey.to_string(),
            hotkey_text_error: None,
            hotkey,
            hotkey_error: None,
            main_hotkey,
            main_hotkey_text: main_hotkey.map(|h| h.to_string()).unwrap_or_default(),
            main_hotkey_text_error: None,
            main_hotkey_error: None,
            language: get(KEY_LANGUAGE).map(|s| Language::from_key(&s)).unwrap_or_default(),
            theme: get(KEY_THEME).map(|s| decode_theme(&s)).unwrap_or_default(),
            #[cfg(windows)]
            autostart: false,
            #[cfg(windows)]
            start_hidden: false,
            #[cfg(windows)]
            cloak: None,
            #[cfg(windows)]
            window: None,
            hiding: None,
            checker: None,
            check_updates: get(KEY_CHECK_UPDATES).is_none_or(|s| s != "0"),
            newer: None,
            #[cfg(windows)]
            updating: None,
            close_notice: false,
            close_notice_shown: get(KEY_CLOSE_NOTICE_SHOWN).is_some_and(|s| s == "1"),
            editor,
            editors: None,
            editor_typed: false,
            #[cfg(windows)]
            picking_editor: false,
            editors_found: std::sync::mpsc::channel(),
            editor_confirmed: None,
            editor_confirm: None,
            shell_errors,
            editor_resolved: std::sync::mpsc::channel(),
            excluded,
            new_left_out: String::new(),
            new_left_out_error: None,
            left_out_filter: String::new(),
            show_last_left_out: false,
            #[cfg(windows)]
            picking_left_out: None,
            max_age_minutes,
            show_settings: false,
            settings_shown: false,
            settings_tab: SettingsTab::General,
            show_help: false,
            focus_search: true,
            was_typing_in: None,
            status: None,
            egui_ctx: cc.egui_ctx.clone(),
            editor_session: 0,
            save_shortcut: false,
        }
    }

    // ── Quick search and the background window ──

    fn start_background(&mut self, ctx: &egui::Context) {
        match Background::start([Some(self.hotkey), self.main_hotkey], ctx.clone(), Arc::clone(&self.bar_signals)) {
            Ok(background) => self.background = Some(background),
            Err(e) => self.hotkey_error = Some(trf!("Quick search is not available: {e}", "빠른 검색을 사용할 수 없습니다: {e}")),
        }
    }

    /// Settles the hotkey field once it has lost the focus or Settings has closed.
    fn apply_hotkey_text(&mut self, lost_focus: bool, settings_closed: bool) {
        let works = self.hotkey_error.is_none();
        match hotkey_edit(&self.hotkey_text, self.hotkey, works, lost_focus, settings_closed) {
            HotkeyEdit::Wait => {}
            HotkeyEdit::Keep => {
                self.hotkey_text = self.hotkey.to_string();
                self.hotkey_text_error = None;
            }
            HotkeyEdit::Apply(hotkey) => {
                self.hotkey = hotkey;
                self.hotkey_text = hotkey.to_string();
                self.hotkey_text_error = None;
                // Without the background thread, the error says why that is not running.
                if let Some(background) = &self.background {
                    self.hotkey_error = None;
                    background.set_hotkey(Opens::Bar, Some(hotkey));
                }
            }
            HotkeyEdit::Clear => {}
            HotkeyEdit::Invalid(e) => self.hotkey_text_error = Some(e),
        }
    }

    /// The same for the main window's hotkey.
    fn apply_main_hotkey_text(&mut self, lost_focus: bool, settings_closed: bool) {
        let works = self.main_hotkey_error.is_none();
        let edit = main_hotkey_edit(&self.main_hotkey_text, self.main_hotkey, self.hotkey, works, lost_focus, settings_closed);
        let changed = match edit {
            HotkeyEdit::Wait => return,
            HotkeyEdit::Invalid(e) => {
                self.main_hotkey_text_error = Some(e);
                return;
            }
            HotkeyEdit::Keep => false,
            HotkeyEdit::Apply(hotkey) => {
                self.main_hotkey = Some(hotkey);
                true
            }
            HotkeyEdit::Clear => {
                self.main_hotkey = None;
                true
            }
        };
        self.main_hotkey_text = self.main_hotkey.map(|h| h.to_string()).unwrap_or_default();
        self.main_hotkey_text_error = None;
        if changed {
            self.main_hotkey_error = None;
            if let Some(background) = &self.background {
                background.set_hotkey(Opens::Main, self.main_hotkey);
            }
        }
    }

    /// Whether the window is shown (perhaps behind others): not hidden, nor minimized. On Windows
    /// `eframe` is not told that a window is hidden, so the window itself is asked.
    fn on_screen(&self, ctx: &egui::Context) -> bool {
        #[cfg(windows)]
        if self.window.is_some_and(|window| !autostart::is_shown(window)) {
            return false;
        }
        ctx.input(|i| i.viewport().visible() != Some(false) && i.viewport().minimized != Some(true))
    }

    fn show_main(&mut self, ctx: &egui::Context) {
        self.end_hiding(ctx);
        #[cfg(windows)]
        {
            self.start_hidden = false;
            self.cloak = None;
        }
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        self.focus_search = true;
        // It is by the next pass. A search that waited for that starts in this one.
        self.window_visible = true;
    }

    /// Edits that would be lost if the program ended now.
    fn has_unsaved(&self) -> bool {
        self.saving.is_some() || self.preview.as_ref().is_some_and(|p| p.dirty)
    }

    /// Asks about the unsaved edits that have just held up signing out or shutting down (or on
    /// macOS, where that cannot be told apart, quitting from the Dock).
    fn handle_session_end(&mut self, ctx: &egui::Context) {
        let Some(session_end) = &self.session_end else { return };
        if !session_end.take_refused() {
            return;
        }
        if cfg!(target_os = "macos") {
            self.quit(ctx);
            return;
        }
        if !self.has_unsaved() {
            return;
        }
        self.show_main(ctx);
        if let Some(saving) = self.saving.as_mut() {
            // Asks again only if there is something left to ask once the save has finished.
            saving.then.get_or_insert(Pending::SessionEnd);
        } else if self.pending.is_none() {
            self.pending = Some(Pending::SessionEnd);
        }
    }

    /// Tells the hook on the window whether the Windows session may end.
    fn update_session_end(&self) {
        if let Some(session_end) = &self.session_end {
            session_end.set_unsaved(self.has_unsaved());
        }
    }

    /// Exits the program. Unsaved edits need the window, to ask about them.
    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        if self.has_unsaved() {
            self.show_main(ctx);
        }
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
    }

    /// Finishes closing the window, now that no edits stand in the way.
    fn close_window(&mut self, ctx: &egui::Context) {
        match close_step(self.background.is_some(), self.quitting, self.close_notice_shown, self.on_screen(ctx)) {
            CloseStep::Exit => {
                self.allow_close = true;
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
            }
            CloseStep::Hide => self.hide_window(ctx),
            CloseStep::NoticeThenHide => self.close_notice = true,
        }
    }

    /// Says once, the first time closing the window would hide it, that Something keeps running and
    /// how to quit. It is a dialog rather than a tray balloon, because Windows drops those silently
    /// while notifications are off, which would use up the only time this is shown.
    fn close_notice_modal(&mut self, ctx: &egui::Context) {
        if !self.close_notice {
            return;
        }
        let mut keep_running = false;
        let mut exit = false;
        let modal = egui::Modal::new(egui::Id::unique("close-notice")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(tr("Something keeps running", "Something은 계속 실행됩니다"));
            ui.label(trf!(
                "Closing the window keeps Something in the notification area, so {} can open quick search from anywhere.", "창을 닫아도 Something은 알림 영역에 남아 있어서, 어디서나 {} 키로 빠른 검색을 열 수 있습니다.",
                self.hotkey
            ));
            if let Some(err) = &self.hotkey_error {
                ui.add_space(4.0);
                ui.colored_label(ui.visuals().error_fg_color, trf!("{err}. Choose another hotkey in File > Settings.", "{err}. 파일 > 설정에서 다른 단축키를 선택하세요."));
            }
            ui.add_space(4.0);
            ui.label(tr("To quit, use File > Exit or right-click the icon. To close normally instead, turn off quick search in File > Settings.", "완전히 끝내려면 파일 > 종료를 누르거나 알림 영역 아이콘을 마우스 오른쪽 버튼으로 클릭하세요. 창을 닫을 때 바로 종료하려면 파일 > 설정에서 빠른 검색을 끄세요."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                keep_running = ui.button(tr("Keep running", "계속 실행")).clicked();
                exit = ui.button(tr("Exit now", "지금 종료")).clicked();
            });
        });
        // Dismissing it leaves the window open and answers nothing, so it can ask again.
        if modal.should_close() && !keep_running && !exit {
            self.close_notice = false;
        }
        if keep_running || exit {
            self.close_notice = false;
            self.close_notice_shown = true;
        }
        if exit {
            self.quit(ctx);
        } else if keep_running {
            self.close_window(ctx);
        }
    }

    /// However it was closed, the window comes back with an empty search.
    fn hide_window(&mut self, ctx: &egui::Context) {
        if self.hiding.is_some() {
            return;
        }
        #[cfg(windows)]
        if let Some(window) = self.window {
            if self.window_visible {
                self.cloak = Some(autostart::Cloak::new(window));
            }
            autostart::cancel_composition(window);
        }
        self.hiding = Some(Hiding::Cloaked);
        if !self.window_visible {
            // Minimized, it is not painted either.
            self.end_hiding(ctx);
            self.send_hide(ctx);
        }
        ctx.request_repaint();
    }

    fn send_hide(&mut self, ctx: &egui::Context) {
        self.hiding = Some(Hiding::Hidden);
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Visible(false));
        // For the pass that notices it.
        ctx.request_repaint();
    }

    /// The step of hiding at the start of a pass.
    fn continue_hiding(&mut self, ctx: &egui::Context) {
        match self.hiding {
            Some(Hiding::Hidden) if !self.window_visible => self.hiding = None,
            Some(Hiding::Cloaked) => {
                self.empty_search(ctx);
                self.hiding = Some(Hiding::Emptied(Instant::now()));
            }
            _ => {}
        }
        if matches!(self.hiding, Some(Hiding::Emptied(_))) {
            if self.window_visible {
                ctx.request_repaint();
            } else {
                self.send_hide(ctx);
            }
        }
    }

    /// The step at the end of a pass, whose frame is painted before the window hides.
    fn finish_hiding(&mut self, ctx: &egui::Context) {
        if let Some(Hiding::Emptied(since)) = self.hiding
            && (!self.searching || since.elapsed() > HIDING_WAIT)
        {
            self.send_hide(ctx);
        }
    }

    /// The window is wanted again, or gets another search: only the emptying is still made up for.
    fn end_hiding(&mut self, ctx: &egui::Context) {
        if self.hiding.take() == Some(Hiding::Cloaked) {
            self.empty_search(ctx);
        }
    }

    fn empty_search(&mut self, ctx: &egui::Context) {
        self.reset_search();
        // Its cursor and composition belong to the old text.
        egui::text_edit::TextEditState::default().store(ctx, egui::Id::unique(SEARCH_BOX_ID));
    }

    /// Empties the search box and lets go of the selection. Searches at once, though the window is
    /// going away: when it is back, it must not show the old results first.
    fn reset_search(&mut self) {
        self.query.clear();
        #[cfg(windows)]
        {
            self.renaming = None;
        }
        self.selected_item = None;
        self.restore_selection(None);
        // `restore_selection` leaves the preview alone when nothing was selected.
        if !self.pane_locked() {
            self.preview = None;
            self.preview_request = None;
        }
        self.scroll_to_selected = false;
        self.scroll_to_top = true;
        self.start_search();
    }

    /// Closes the window for Esc and its hotkey, as its close button does. If it stays open after
    /// all (unsaved changes), the search box has the focus.
    fn close_by_key(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        self.focus_search = true;
    }

    /// The main window's hotkey. A window behind others comes to the front: closing it there would
    /// look as if nothing had happened.
    fn toggle_main(&mut self, ctx: &egui::Context) {
        let in_front = self.on_screen(ctx) && ctx.input(|i| i.viewport().focused) == Some(true);
        if in_front && self.hiding.is_none() {
            self.close_by_key(ctx);
        } else {
            self.show_main(ctx);
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.allow_close {
            return;
        }
        if let Some(saving) = self.saving.as_mut() {
            // Close once the save in progress has finished.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            saving.then = Some(Pending::Close);
        } else if self.preview.as_ref().is_some_and(|p| p.dirty) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Pending::Close);
            // Closed from outside while hidden (`taskkill`): the question needs the window.
            self.show_main(ctx);
        } else if self.background.is_some() && !self.quitting {
            // Only the window goes away; the hotkey and the tray icon stay.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_window(ctx);
        }
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        if self.options != SearchOptions::default() {
            // The user has chosen options again since a query came from the bar.
            self.options_before_bar = None;
        }
        while let Ok(query) = self.from_bar.try_recv() {
            // The bar searches with the default options, so this shows the same results. They
            // stand in for the user's own only in this session: those are still what is saved.
            if self.options != SearchOptions::default() {
                self.options_before_bar = Some(self.options);
            }
            self.options = SearchOptions::default();
            self.end_hiding(ctx);
            self.query = query;
            self.submit_search();
            self.show_main(ctx);
        }
        while let Some(background) = &self.background {
            let event = match background.events.try_recv() {
                Ok(event) => event,
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    // No tray icon or hotkey is left to bring a hidden window back.
                    self.background = None;
                    self.hotkey_error = Some(tr("Quick search stopped unexpectedly. Turn it off and on to restart it.", "빠른 검색이 예기치 않게 멈췄습니다. 껐다가 다시 켜면 다시 시작됩니다.").into());
                    self.show_main(ctx);
                    break;
                }
            };
            match event {
                hotkey::Event::ShowMain => self.show_main(ctx),
                hotkey::Event::ToggleMain => self.toggle_main(ctx),
                hotkey::Event::Quit => self.quit(ctx),
                hotkey::Event::HotkeyRegistered(opens, result) => {
                    if let Err(e) = &result {
                        self.set_status(e.clone());
                    }
                    match opens {
                        Opens::Bar => self.hotkey_error = result.err(),
                        Opens::Main => self.main_hotkey_error = result.err(),
                    }
                }
            }
        }
    }

    // ── New versions ──

    fn poll_updates(&mut self) {
        while let Some(checked) = self.checker.as_ref().and_then(|c| c.results.try_recv().ok()) {
            match checked.newer {
                Ok(newer) => {
                    if checked.asked {
                        self.set_status(match &newer {
                            Some(release) => trf!("Version {} is available", "{} 버전이 나왔습니다", release.version),
                            None => trf!("This is the newest version ({})", "최신 버전입니다 ({})", update::VERSION),
                        });
                    }
                    self.newer = newer;
                }
                Err(e) if checked.asked => self.set_status(trf!("Could not look for a new version: {e}", "새 버전을 확인할 수 없습니다: {e}")),
                // It tries again by itself.
                Err(_) => {}
            }
        }
        #[cfg(windows)]
        if let Some(updating) = &self.updating
            && let Ok(result) = updating.try_recv()
        {
            self.updating = None;
            if let Err(e) = result {
                self.set_status(trf!("Not updated: {e}", "업데이트하지 못했습니다: {e}"));
            }
        }
    }

    /// Installs the new version, or shows its page where the user has to do that.
    fn update(&mut self, ctx: &egui::Context) {
        let Some(release) = self.newer.clone() else { return };
        #[cfg(windows)]
        if update::can_install() {
            if self.updating.is_some() {
                return;
            }
            // Something exits for it.
            if let Some(saving) = self.saving.as_mut() {
                saving.then = Some(Pending::Update);
                return;
            }
            if self.has_unsaved() {
                self.pending = Some(Pending::Update);
                return;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let repaint = ctx.clone();
            let install = move || {
                let _ = tx.send(update::install(&release));
                repaint.request_repaint();
            };
            match std::thread::Builder::new().name("update".into()).spawn(install) {
                Ok(_) => self.updating = Some(rx),
                Err(e) => self.set_status(trf!("Not updated: {e}", "업데이트하지 못했습니다: {e}")),
            }
            return;
        }
        if let Err(e) = self.shell_in_background(ctx, move || actions::open_url(&release.page())) {
            self.set_status(trf!("Failed: {e}", "실패: {e}"));
        }
    }

    fn update_button(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(version) = self.newer.as_ref().map(|release| release.version) else { return };
        ui.separator();
        #[cfg(windows)]
        if self.updating.is_some() {
            ui.spinner();
            ui.label(trf!("Updating to {version}…", "{version}(으)로 업데이트하는 중…"));
            return;
        }
        let (label, tip) = if update::can_install() {
            (
                trf!("Update to {version}", "{version}(으)로 업데이트"),
                tr("Downloads and installs it, and starts Something again. Windows may ask for permission.", "내려받아 설치하고 Something을 다시 켭니다. Windows가 권한을 물을 수 있습니다."),
            )
        } else {
            (trf!("Version {version} is available", "{version} 버전이 나왔습니다"), tr("Opens the download page", "다운로드 페이지를 엽니다"))
        };
        if ui.add(egui::Button::new(RichText::new(label).strong()).small()).on_hover_text(tip).clicked() {
            self.update(ctx);
        }
    }

    /// Tells the bar about a new snapshot of the index.
    fn publish_index(&self) {
        self.quick_bar.lock().unwrap_or_else(|e| e.into_inner()).set_index(self.index.clone());
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), None));
        self.egui_ctx.request_repaint();
    }

    fn max_age(&self) -> Duration {
        Duration::from_secs(self.max_age_minutes * 60)
    }

    fn included_drives(&self) -> Vec<Drive> {
        self.drives.iter().filter(|d| !self.excluded.contains(&d.letter)).cloned().collect()
    }

    /// The included drives that have no index and no job making one: just included, attached or
    /// swapped for another disk.
    fn unindexed_drives(&self) -> Vec<Drive> {
        let status = self.indexer.status.lock().unwrap_or_else(|e| e.into_inner());
        self.included_drives().into_iter().filter(|d| !status.contains_key(&d.letter)).collect()
    }

    // ── Background results ──

    fn poll(&mut self) {
        while let Some(update) = self.indexer.next_update() {
            match update {
                Update::Ready(volume) => {
                    if self.excluded.contains(&volume.letter) {
                        continue;
                    }
                    self.index = self.index.with_volume(volume);
                }
                Update::Replaced(drive) => self.index = replace_drive(&mut self.drives, &self.index, drive),
            }
            self.index_changed = true;
            self.publish_index();
        }

        while let Ok(res) = self.searcher.results.try_recv() {
            if res.generation != self.latest_generation {
                continue;
            }
            if let Some(item) = &self.selected_item
                && res.error.is_none()
                && res.select.as_ref() != Some(item)
            {
                // Selected while the search ran, which looked for the item selected before.
                self.latest_generation = self.searcher.find_again(res, item.clone());
                continue;
            }
            self.searching = false;
            self.answered_at = Instant::now();
            if let Some(err) = res.error {
                // Keep the previous results visible while the query is being typed.
                self.search_error = Some(err);
                continue;
            }
            self.search_error = None;
            self.search_time = res.elapsed;
            let next = if res.row.is_none() { self.next_after_deleted(&res.index, &res.hits, res.sort) } else { None };
            self.hits = res.hits;
            self.shown = res.index;
            let same_query = self.answered.query == self.submitted.query && self.answered.options == self.submitted.options;
            self.answered = self.submitted.clone();
            let had_selection = self.selected_item.is_some();
            self.restore_selection(res.row);
            if !same_query || self.selected.is_none() {
                self.forget_several();
            }
            // An unsaved edit of the deleted file keeps the pane.
            if same_query
                && !self.pane_locked()
                && let Some(row) = next
            {
                self.select(row);
            }
            // A new query starts without a selection if its results do not have the item.
            self.selection_lost = same_query && (self.selection_lost || had_selection && self.selected_item.is_none());
        }

        if let Some(preview) = self.preview_loader.poll()
            && self.preview_request.as_ref() == Some(&preview.path)
        {
            self.preview_request = None;
            self.preview = Some(preview);
            if std::mem::take(&mut self.edit_when_ready) {
                self.start_edit();
            }
        }

        if self.needs_search && self.window_visible {
            self.start_search();
        } else if self.index_changed && self.window_visible && !self.searching {
            // A search that takes long is repeated less often.
            let rest = (self.search_time * 4).min(Duration::from_secs(5)).saturating_sub(self.answered_at.elapsed());
            if rest.is_zero() {
                self.start_search();
            } else {
                self.egui_ctx.request_repaint_after(rest);
            }
        }
    }

    fn start_search(&mut self) {
        self.needs_search = false;
        self.index_changed = false;
        self.follow_rename();
        self.searching = true;
        self.submitted = Searched { query: self.query.clone(), options: self.options, sort: self.sort };
        let select = self.selected_item.clone();
        self.latest_generation = self.searcher.submit_selecting(self.index.clone(), &self.query, self.options, self.sort, select);
    }

    /// The row in the new results `hits` to select when the selected item was deleted with Del: the
    /// next one of the results shown so far that is still there, or else the one before.
    fn next_after_deleted(&self, index: &Index, hits: &[Hit], sort: Sort) -> Option<usize> {
        // Results that went for another reason cost a search each: not many of them are tried.
        const TRIES: usize = 32;
        let deleted = |path: &str| {
            // A deleted folder takes what is below it along.
            self.deleted.contains(path) || path.match_indices('\\').any(|(end, _)| self.deleted.contains(&path[..end]))
        };
        let (row, selected) = (self.selected_row?, self.selected_item.as_ref()?);
        if !deleted(&selected.path) {
            return None;
        }
        let still_there = |rows: &mut dyn Iterator<Item = usize>| {
            rows.filter(|&row| !deleted(&self.path_in(row)))
                .take(TRIES)
                .find_map(|row| find_row(index, hits, sort, &Item::of(&self.shown, self.hits[row])))
        };
        still_there(&mut (row + 1..self.hits.len())).or_else(|| still_there(&mut (0..row).rev()))
    }

    /// Moves the selection to the new name of what the user renamed, once the index to be searched
    /// next has it.
    fn follow_rename(&mut self) {
        let Some((from, to)) = self.renamed.take_if(|(from, to)| find_hit(&self.index, to).is_some() && find_hit(&self.index, from).is_none()) else {
            return;
        };
        if self.several.remove(&from.path) {
            self.several.insert(to.path.clone());
        }
        if self.range_start.as_ref() == Some(&from) {
            self.range_start = Some(to.clone());
        }
        if self.selected_item.as_ref() != Some(&from) {
            return;
        }
        // An edit goes on in the renamed file; saving it under the old name would fail.
        if self.saving.is_none()
            && let Some(p) = self.preview.as_mut()
            && p.editing
            && p.path == fs_path(&from.path)
        {
            p.path = fs_path(&to.path);
        }
        self.selected_item = Some(to);
    }

    /// Selects the previously selected item in the new results, where the searcher found it in
    /// `row`.
    fn restore_selection(&mut self, row: Option<usize>) {
        self.selected = None;
        self.selected_row = None;
        if self.selected_item.is_none() {
            return;
        }
        match row {
            Some(row) => {
                self.selected_row = Some(row);
                self.selected = Some(self.hits[row]);
            }
            None => {
                self.selected_item = None;
                // Unsaved changes and conflicts stay reachable in the preview pane.
                if !self.preview.as_ref().is_some_and(|p| p.editing && (p.dirty || p.conflict.is_some())) {
                    self.preview = None;
                    self.preview_request = None;
                    self.edit_when_ready = false;
                }
            }
        }
    }

    /// The preview pane cannot be hidden while it edits, or while an edit waits for the whole
    /// file to be read: once editing started, nothing could show the pane again.
    fn pane_locked(&self) -> bool {
        self.edit_when_ready || self.preview.as_ref().is_some_and(|p| p.editing)
    }

    fn submit_search(&mut self) {
        self.needs_search = true;
    }

    // ── Selection ──

    fn request_select(&mut self, row: usize) {
        if row >= self.hits.len() {
            return;
        }
        let same = self.selected_row == Some(row);
        if !same && self.saving.is_some() {
            self.set_status(tr("Still saving…", "아직 저장하는 중…"));
            return;
        }
        if !same && self.preview.as_ref().is_some_and(|p| p.dirty) {
            self.pending = Some(Pending::Select(Item::of(&self.shown, self.hits[row])));
            return;
        }
        self.select(row);
    }

    fn forget_several(&mut self) {
        self.several.clear();
        self.range_start = None;
    }

    fn path_in(&self, row: usize) -> String {
        let hit = self.hits[row];
        self.shown.volume(hit.vol).full_path(hit.idx)
    }

    fn is_selected(&self, row: usize) -> bool {
        if self.several.is_empty() { self.selected_row == Some(row) } else { self.several.contains(&self.path_in(row)) }
    }

    /// Shift: selects from the start of the range to `row`.
    fn select_to(&mut self, row: usize) {
        let start = self.range_start.clone().or_else(|| self.selected_item.clone());
        let Some((start, first)) = start.and_then(|item| {
            let first = locate(&self.shown, &self.hits, self.answered.sort, &item, self.selected_row?)?;
            Some((item, first))
        }) else {
            return self.request_select(row);
        };
        let rows = first.min(row)..=first.max(row);
        if rows.end() - rows.start() >= RANGE_LIMIT {
            self.set_status(trf!("At most {} items can be selected at once", "한 번에 {}개까지 선택할 수 있습니다", group_digits(RANGE_LIMIT)));
            return;
        }
        self.request_select(row);
        // Unsaved changes in the preview can hold the selection where it is.
        if self.selected_row == Some(row) {
            self.several = rows.map(|row| self.path_in(row)).collect();
            self.range_start = Some(start);
        }
    }

    /// Ctrl: adds `row` to the selection, or takes it out. The last one stays.
    fn select_also(&mut self, row: usize) {
        let mut several = std::mem::take(&mut self.several);
        if several.is_empty() {
            several.extend(self.selected_item.as_ref().map(|item| item.path.clone()));
        }
        let path = self.path_in(row);
        let mut current = Some(row);
        if several.len() > 1 && several.remove(&path) {
            // The preview and the other commands go on with one that is still selected.
            current = self.selected_row.filter(|&selected| selected != row).or_else(|| (0..self.hits.len()).find(|&row| several.contains(&self.path_in(row))));
        } else {
            several.insert(path);
        }
        let start = Item::of(&self.shown, self.hits[row]);
        if let Some(current) = current {
            self.request_select(current);
            if self.selected_row == Some(current) {
                self.range_start = Some(start);
            }
        }
        self.several = several;
    }

    /// The paths Del is for: the selected rows among those shown now, and nothing that has left them.
    #[cfg(windows)]
    fn paths_to_delete(&self) -> Vec<String> {
        if self.several.is_empty() {
            return self.selected_item.iter().map(|item| item.path.clone()).collect();
        }
        // Comparing names first spares building the path of every result.
        let names: HashSet<&str> = self.several.iter().filter_map(|path| path.rsplit('\\').next()).collect();
        (0..self.hits.len())
            .filter(|&row| names.contains(self.shown.volume(self.hits[row].vol).name(self.hits[row].idx)))
            .map(|row| self.path_in(row))
            .filter(|path| self.several.contains(path))
            .collect()
    }

    fn select(&mut self, row: usize) {
        self.forget_several();
        let hit = self.hits[row];
        self.selected = Some(hit);
        self.selected_row = Some(row);
        self.selected_item = Some(Item::of(&self.shown, hit));
        self.selection_lost = false;
        self.scroll_to_selected = true;
        self.load_preview();
    }

    /// Selects the item a pending selection named, wherever the latest results put it.
    fn select_pending(&mut self, item: &Item) {
        if let Some(row) = find_row(&self.shown, &self.hits, self.answered.sort, item) {
            self.select(row);
        }
    }

    fn load_preview(&mut self) {
        if !self.show_preview {
            return;
        }
        let Some(hit) = self.selected else { return };
        let v = self.shown.volume(hit.vol);
        let path = fs_path(&v.full_path(hit.idx));
        if self.preview.as_ref().is_some_and(|p| p.path == path || p.dirty)
            || self.preview_request.as_ref() == Some(&path)
        {
            return;
        }
        self.request_preview(path, v.entry(hit.idx).is_dir());
    }

    fn request_preview(&mut self, path: PathBuf, is_dir: bool) {
        self.preview = None;
        self.edit_when_ready = false;
        self.preview_request = Some(path.clone());
        self.preview_loader.submit(path, is_dir);
    }

    /// Starts editing the loaded preview. A truncated text preview is first read in full on the
    /// preview thread (the current preview stays visible); editing starts when that arrives.
    fn start_edit(&mut self) {
        let Some(p) = self.preview.as_mut() else { return };
        if p.needs_full_read() {
            let path = p.path.clone();
            self.preview_request = Some(path.clone());
            self.preview_loader.submit_edit(path);
            self.edit_when_ready = true;
            self.set_status(tr("Reading the whole file for editing…", "편집을 위해 파일 전체를 읽는 중…"));
        } else if let Err(e) = p.begin_edit() {
            self.set_status(e);
        }
    }

    fn run_action(&mut self, action: RowAction, ctx: &egui::Context) {
        let Some(hit) = self.selected else { return };
        let v = self.shown.volume(hit.vol);
        let full = v.full_path(hit.idx);
        // File-system calls (preview, edit) use the verbatim path; the shell and external programs
        // only take plain paths, so items Win32 would resolve to another file are refused (FC-15).
        let path = fs_path(&full);
        let shell_path = if cfg!(windows) && win32_alias(&full) {
            Err(std::io::Error::other(
                tr("the name ends in a dot or space or is a device name, so Windows would open a different item", "이름이 점이나 공백으로 끝나거나 장치 이름이어서 Windows가 다른 항목을 열게 됩니다"),
            ))
        } else {
            Ok(PathBuf::from(&full))
        };
        let name = v.name(hit.idx).to_string();
        let result = match action {
            // The shell can block for seconds (slow share, placeholder, handler load): worker thread.
            RowAction::Open => shell_path.and_then(|p| self.shell_in_background(ctx, move || actions::open(&p))),
            RowAction::Reveal => shell_path.and_then(|p| self.shell_in_background(ctx, move || actions::reveal(&p))),
            RowAction::Properties => shell_path.and_then(|p| self.shell_in_background(ctx, move || actions::properties(&p))),
            RowAction::EditExternal => shell_path.and_then(|p| {
                let editor = self.editor.clone();
                if !self.indexer.elevated {
                    // Resolving looks through every PATH directory, which can hang on a dead
                    // share, so it runs on the worker thread with the launch.
                    return self.shell_in_background(ctx, move || {
                        let program = actions::editor_program(&editor)?;
                        actions::edit_with(&program, &editor, &p)
                    });
                }
                // Elevated, the editor would run as administrator: confirm the command first, once
                // it has resolved (FC-18). The program confirmed is the program launched.
                let resolved = self.editor_resolved.0.clone();
                let repaint = ctx.clone();
                actions::in_background(
                    move || {
                        let program = actions::editor_program(&editor).map_err(|e| e.to_string());
                        let _ = resolved.send(EditorConfirm { command: editor, file: p, program });
                        repaint.request_repaint();
                        Ok(())
                    },
                    |_| {},
                )
            }),
            RowAction::CopyPath => {
                ctx.copy_text(full.clone());
                self.set_status(tr("Copied full path", "전체 경로를 복사했습니다"));
                Ok(())
            }
            RowAction::CopyName => {
                ctx.copy_text(name);
                self.set_status(tr("Copied name", "이름을 복사했습니다"));
                Ok(())
            }
            RowAction::LeaveOut => {
                if let Some(folder) = folder_of(&self.shown, hit) {
                    self.set_status(trf!(
                        "Left out of the results: {folder} (undo in Settings → Index)",
                        "검색에서 제외했습니다: {folder} (설정 → 인덱스에서 되돌릴 수 있습니다)"
                    ));
                    self.leave_out(folder);
                }
                Ok(())
            }
            RowAction::EditInline => {
                if !self.show_preview {
                    self.show_preview = true;
                    self.load_preview();
                }
                if self.preview_request.as_ref() == Some(&path) {
                    self.edit_when_ready = true;
                }
                if self.preview.as_ref().is_some_and(|p| p.path == path) {
                    self.start_edit();
                }
                Ok(())
            }
            #[cfg(windows)]
            RowAction::Rename => {
                // The name without its extension is selected, ready to be typed over.
                let stem = std::path::Path::new(&name).file_stem().map_or(0, |stem| stem.to_string_lossy().chars().count());
                let length = if v.entry(hit.idx).is_dir() { name.chars().count() } else { stem };
                self.renaming = Some(Renaming { path: full, name, select: length, started: false });
                Ok(())
            }
            #[cfg(windows)]
            RowAction::Delete => {
                let paths = self.paths_to_delete();
                if paths.iter().any(|path| win32_alias(path)) {
                    Err(std::io::Error::other(
                        tr("the name ends in a dot or space or is a device name, so Windows would delete a different item", "이름이 점이나 공백으로 끝나거나 장치 이름이어서 Windows가 다른 항목을 삭제하게 됩니다"),
                    ))
                } else if paths.is_empty() {
                    Ok(())
                } else {
                    let owner = editors::front_window();
                    self.deleted = paths.iter().cloned().collect();
                    let pace = Arc::clone(&self.indexer.pace);
                    self.shell_in_background(ctx, move || {
                        let result = actions::delete(owner, &paths);
                        // Some may be gone even when it failed or was cancelled half-way.
                        pace.hurry();
                        result
                    })
                }
            }
        };
        if let Err(e) = result {
            self.set_status(trf!("Failed: {e}", "실패: {e}"));
        }
    }

    /// Runs a shell action on a worker thread; a failure reaches the status bar through
    /// [`Self::poll_shell`].
    fn shell_in_background(
        &self,
        ctx: &egui::Context,
        action: impl FnOnce() -> std::io::Result<()> + Send + 'static,
    ) -> std::io::Result<()> {
        let errors = self.shell_errors.0.clone();
        let repaint = ctx.clone();
        actions::in_background(action, move |result| {
            if let Err(e) = result {
                let _ = errors.send(e.to_string());
                repaint.request_repaint();
            }
        })
    }

    fn poll_shell(&mut self, ctx: &egui::Context) {
        while let Ok(e) = self.shell_errors.1.try_recv() {
            self.set_status(trf!("Failed: {e}", "실패: {e}"));
            // It may have been the rename: another file has that name then.
            self.renamed = None;
        }
        while let Ok(confirm) = self.editor_resolved.1.try_recv() {
            // A command that now resolves to another program is asked about again.
            let confirmed = self.editor_confirmed.as_ref().is_some_and(|(command, confirmed)| {
                *command == confirm.command && confirm.program.as_ref().is_ok_and(|p| p == confirmed)
            });
            match confirm {
                EditorConfirm { command, file, program: Ok(program) } if confirmed => {
                    if let Err(e) = self.shell_in_background(ctx, move || actions::edit_with(&program, &command, &file)) {
                        self.set_status(trf!("Failed: {e}", "실패: {e}"));
                    }
                }
                confirm => self.editor_confirm = Some(confirm),
            }
        }
        #[cfg(windows)]
        self.poll_left_out_dialog();
        while let Ok(found) = self.editors_found.1.try_recv() {
            match found {
                editors::Found::Installed(installed) => self.editors = Some(installed),
                #[cfg(windows)]
                editors::Found::Picked(picked) => {
                    self.picking_editor = false;
                    match picked {
                        Ok(Some(command)) => {
                            self.editor = command;
                            self.editor_typed = false;
                        }
                        Ok(None) => {}
                        Err(e) => self.set_status(trf!("Could not choose the editor: {e}", "편집기를 선택할 수 없습니다: {e}")),
                    }
                }
            }
        }
    }

    /// Asks for the new name of a file.
    #[cfg(windows)]
    fn rename_modal(&mut self, ctx: &egui::Context) {
        let Some(renaming) = &mut self.renaming else { return };
        let (mut rename, mut close) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("renaming")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(tr("Rename", "이름 바꾸기"));
            let field = ui.add(egui::TextEdit::singleline(&mut renaming.name).id(egui::Id::unique(RENAME_ID)).desired_width(f32::INFINITY));
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let usable = usable_name(&renaming.name);
            if !usable {
                ui.colored_label(ui.visuals().error_fg_color, tr("This cannot be a file name.", "파일 이름으로 쓸 수 없습니다."));
            }
            // Until it has the keyboard: it cannot get it while the dialog is only being measured.
            if !renaming.started && field.has_focus() {
                renaming.started = true;
                // Not earlier: getting the keyboard puts the cursor at the end.
                let selected = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(renaming.select));
                let mut state = egui::TextEdit::load_state(ctx, field.id).unwrap_or_default();
                state.cursor.set_char_range(Some(selected));
                state.store(ctx, field.id);
                ctx.request_repaint();
            }
            if !renaming.started || enter && !usable {
                field.request_focus();
            }
            ui.horizontal(|ui| {
                let button = ui.add_enabled(usable, egui::Button::new(tr("Rename", "이름 바꾸기")));
                rename = usable && (enter || button.clicked());
                close = ui.button(tr("Cancel", "취소")).clicked();
            });
        });
        if !(rename || close || modal.should_close()) {
            return;
        }
        let Some(Renaming { path, name, .. }) = self.renaming.take().filter(|_| rename) else { return };
        self.renamed = renamed_items(&path, &name);
        let pace = Arc::clone(&self.indexer.pace);
        let renaming = self.shell_in_background(ctx, move || {
            actions::rename(&fs_path(&path), &name)?;
            pace.hurry();
            Ok(())
        });
        if let Err(e) = renaming {
            self.renamed = None;
            self.set_status(trf!("Failed: {e}", "실패: {e}"));
        }
    }

    /// Re-indexes every included drive, after looking for drives again: one attached since
    /// startup is added, and one that is gone is dropped from the index and the drive list.
    fn rescan(&mut self) {
        self.find_drives(true);
        if self.drive_search.is_some() {
            self.set_status(tr("Re-indexing all drives…", "모든 드라이브를 다시 인덱싱하는 중…"));
        }
    }

    /// Starts looking for drives, unless that is still going on. [`Self::poll_drives`] then
    /// re-indexes every included drive, or indexes only those that have no index yet.
    fn find_drives(&mut self, reindex: bool) {
        if let Some(search) = &mut self.drive_search {
            search.reindex |= reindex;
            return;
        }
        let (tx, found) = std::sync::mpsc::channel();
        let repaint = self.egui_ctx.clone();
        let spawned = std::thread::Builder::new().name("find drives".into()).spawn(move || {
            let _ = tx.send(fixed_drives());
            repaint.request_repaint();
        });
        match spawned {
            Ok(_) => self.drive_search = Some(DriveSearch { found, reindex }),
            Err(e) => self.set_status(trf!("Could not look for drives: {e}", "드라이브를 찾을 수 없습니다: {e}")),
        }
    }

    fn poll_drives(&mut self) {
        let Some(search) = &self.drive_search else { return };
        let found = match search.found.try_recv() {
            Ok(found) => found,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.drive_search = None;
                self.set_status(tr("Could not look for drives", "드라이브를 찾을 수 없습니다"));
                return;
            }
        };
        let reindex = search.reindex;
        self.drive_search = None;
        self.apply_drives(found);
        let drives = if reindex { self.included_drives() } else { self.unindexed_drives() };
        self.indexer.start(drives, self.max_age(), reindex);
    }

    /// Takes over the drives found, and drops the index and status of those that are gone or that
    /// are another disk now.
    fn apply_drives(&mut self, found: Vec<Drive>) {
        let (drives, gone) = refresh_drives(&self.drives, found);
        for &letter in &gone {
            self.indexer.remove(letter);
            self.index = self.index.without_volume(letter);
        }
        self.drives = drives;
        if !gone.is_empty() {
            self.publish_index();
            self.submit_search();
        }
    }

    /// Starts the elevated NTFS helper on a background thread: through its scheduled task if there
    /// is one, else, when it may `ask`, with a UAC prompt. The window keeps running without
    /// administrator rights (FC-18); NTFS drives are re-indexed once it is up.
    fn start_fast_indexing(&mut self, ctx: &egui::Context, ask: bool) {
        if self.helper_start.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        #[cfg(windows)]
        let by_task = self.always_fast && helper_task::is_protected();
        #[cfg(not(windows))]
        let by_task = self.always_fast;
        let spawned = std::thread::Builder::new().name("start NTFS helper".into()).spawn(move || {
            let _ = tx.send(match by_task.then(MftHelper::launch_by_task) {
                Some(Err(e)) if !ask => Err(e),
                Some(Ok(helper)) => Ok(helper),
                _ => MftHelper::launch(),
            });
            repaint.request_repaint();
        });
        match spawned {
            Ok(_) => {
                self.helper_start = Some(rx);
                self.set_status(tr("Starting the NTFS helper…", "NTFS 도우미를 시작하는 중…"));
            }
            Err(e) => self.set_status(trf!("Could not start the NTFS helper: {e}", "NTFS 도우미를 시작할 수 없습니다: {e}")),
        }
    }

    fn poll_helper_start(&mut self) {
        let Some(rx) = &self.helper_start else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(std::io::Error::other("the start thread stopped")),
        };
        self.helper_start = None;
        match result {
            Ok(helper) => {
                self.indexer.set_mft_helper(helper);
                // Only NTFS drives are read differently now; the others keep their index.
                let drives: Vec<Drive> = self.included_drives().into_iter().filter(Drive::is_ntfs).collect();
                self.indexer.start(drives, self.max_age(), true);
                self.set_status(tr("Fast NTFS indexing is on: re-indexing NTFS drives…", "빠른 NTFS 인덱싱을 켰습니다. NTFS 드라이브를 다시 인덱싱하는 중…"));
            }
            Err(e) => self.set_status(trf!("Fast NTFS indexing is not available: {e}", "빠른 NTFS 인덱싱을 사용할 수 없습니다: {e}")),
        }
    }

    /// Sets up the scheduled task that starts the helper, or removes it, after a UAC prompt.
    #[cfg(windows)]
    fn set_always_fast(&mut self, on: bool, ctx: &egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new().name("set up NTFS helper".into()).spawn(move || {
            let _ = tx.send(helper_task::set_enabled(on));
            repaint.request_repaint();
        });
        match spawned {
            Ok(_) => self.always_fast_change = Some((on, rx)),
            Err(e) => self.set_status(trf!("Could not change fast NTFS indexing: {e}", "빠른 NTFS 인덱싱 설정을 바꿀 수 없습니다: {e}")),
        }
    }

    #[cfg(windows)]
    fn poll_always_fast(&mut self, ctx: &egui::Context) {
        let Some((on, rx)) = &self.always_fast_change else { return };
        let (on, result) = match rx.try_recv() {
            Ok(result) => (*on, result),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => (*on, Err(std::io::Error::other("the thread stopped"))),
        };
        self.always_fast_change = None;
        match result {
            Ok(()) => {
                self.always_fast = on;
                if on && !self.indexer.fast_indexing() {
                    self.start_fast_indexing(ctx, false);
                }
            }
            Err(e) => self.set_status(trf!("Could not change fast NTFS indexing: {e}", "빠른 NTFS 인덱싱 설정을 바꿀 수 없습니다: {e}")),
        }
    }

    /// Starts saving the edit buffer on a worker thread, so the window stays responsive while
    /// the file is checked, backed up, written and flushed (FC-13). `then` runs once the save
    /// succeeds (switching to another result, or closing).
    fn save_edit(&mut self, force: bool, then: Option<Pending>, ctx: &egui::Context) {
        if self.saving.is_some() {
            self.set_status(tr("Still saving…", "아직 저장하는 중…"));
            return;
        }
        let Some(p) = self.preview.as_ref() else { return };
        let job = p.save_job(force);
        let (tx, rx) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new().name("save".into()).spawn(move || {
            let _ = tx.send(job.run());
            repaint.request_repaint();
        });
        match spawned {
            Ok(_) => {
                self.saving = Some(Saving { done: rx, then });
                self.set_status(tr("Saving…", "저장하는 중…"));
            }
            Err(e) => self.set_status(trf!("Save failed: {e}", "저장 실패: {e}")),
        }
    }

    /// Applies a finished save, then continues with whatever waited for it.
    fn poll_save(&mut self, ctx: &egui::Context) {
        let Some(saving) = &self.saving else { return };
        let done = match saving.done.try_recv() {
            Ok(done) => done,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.saving = None;
                self.quitting = false;
                self.set_status(tr("Save failed: the save thread stopped", "저장 실패: 저장 작업이 중단되었습니다"));
                return;
            }
        };
        let then = self.saving.take().and_then(|s| s.then);
        let file_name = |path: &std::path::Path| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (name, result, dirty) = match self.preview.as_mut() {
            Some(p) => {
                let name = file_name(&p.path);
                let result = p.finish_save(done);
                (name, result, p.dirty)
            }
            // The preview went away while saving. The save still happened (or failed), and
            // whatever waited for it still has to go on.
            None => {
                let (path, result) = done.into_outcome();
                (file_name(&path), result, false)
            }
        };
        match result {
            Ok(()) => {
                self.set_status(trf!("Saved {name}", "{name} 저장됨"));
                match then {
                    // Typed while saving: ask again rather than drop those edits.
                    Some(next) if dirty => self.pending = Some(next),
                    Some(Pending::Select(item)) => {
                        self.preview = None;
                        self.select_pending(&item);
                    }
                    Some(Pending::Close) => self.close_window(ctx),
                    #[cfg(windows)]
                    Some(Pending::Update) => self.update(ctx),
                    Some(Pending::SessionEnd) => self.set_status(trf!("Saved {name}. You can sign out or shut down now.", "{name} 저장됨. 이제 로그아웃하거나 시스템을 종료해도 됩니다.")),
                    None => {}
                }
            }
            Err(SaveError::Conflict(kind)) => {
                self.quitting = false;
                let choose = if self.preview.is_some() { tr(" Choose Overwrite or Reload.", " 덮어쓰기 또는 다시 불러오기를 선택하세요.") } else { "" };
                self.set_status(trf!("Not saved. {}{choose}", "저장하지 않았습니다. {}{choose}", kind.describe()));
            }
            Err(SaveError::Io(e)) => {
                self.quitting = false;
                self.set_status(trf!("Save failed: {e}", "저장 실패: {e}"));
            }
        }
    }

    // ── Keyboard ──

    /// Takes this frame's key presses. A row action (Enter and the like) is returned, to run
    /// with [`SomethingApp::run_key_action`] once the search box has taken this frame's typing.
    fn handle_keys(&mut self, ctx: &egui::Context) -> Option<RowAction> {
        // Settings, Help and an open menu take Enter and the arrows for their own buttons, not for
        // the results, and keep egui's Tab order.
        let dialog_open = self.show_settings || self.show_help || egui::Popup::is_any_open(ctx);
        if !dialog_open {
            match take_tab(ctx) {
                Some(TabMove::ToResults) => {
                    if self.selected_row.is_none() {
                        self.request_select(0);
                    }
                }
                Some(TabMove::ToSearchBox) => select_all_text(ctx, egui::Id::unique(SEARCH_BOX_ID), &self.query),
                None => {}
            }
        }
        let editing_text = typing_in(ctx).is_some();
        // Holding the key to close a dialog does not go on to close the window.
        let esc_repeats = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Escape, repeat: true, .. })));
        let esc = take_escape(ctx, self.was_typing_in);
        let mut nav: isize = 0;
        let mut jump: Option<bool> = None; // Some(true) = end, Some(false) = start
        let mut action = None;
        let (mut f1, mut f3, mut f5, mut find, mut save) = (false, false, false, false, false);
        let page = self.visible_rows.max(1) as isize;
        let shift = ctx.input(|i| i.modifiers.shift);
        #[cfg(windows)]
        let in_text = ctx.text_edit_focused();

        ctx.input_mut(|i| {
            f1 = take_plain_key(i, Key::F1);
            f3 = take_plain_key(i, Key::F3);
            f5 = take_plain_key(i, Key::F5);
            find = i.consume_key(Modifiers::COMMAND, Key::F);
            save = i.consume_key(Modifiers::COMMAND, Key::S);
            if editing_text || dialog_open {
                return;
            }
            if take_plain_key(i, Key::ArrowDown) {
                nav = 1;
            }
            if take_plain_key(i, Key::ArrowUp) {
                nav = -1;
            }
            if take_plain_key(i, Key::PageDown) {
                nav = page;
            }
            if take_plain_key(i, Key::PageUp) {
                nav = -page;
            }
            if i.consume_key(Modifiers::COMMAND, Key::Home) {
                jump = Some(false);
            }
            if i.consume_key(Modifiers::COMMAND, Key::End) {
                jump = Some(true);
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::C) {
                action = Some(RowAction::CopyPath);
            } else if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                action = Some(RowAction::Reveal);
            } else if i.consume_key(Modifiers::ALT, Key::Enter) {
                action = Some(RowAction::Properties);
            } else if take_plain_key(i, Key::Enter) {
                action = Some(RowAction::Open);
            } else if i.consume_key(Modifiers::COMMAND, Key::E) {
                action = Some(RowAction::EditExternal);
            } else if take_plain_key(i, Key::F4) {
                action = Some(RowAction::EditInline);
            }
            #[cfg(windows)]
            if take_plain_key(i, Key::F2) {
                action = Some(RowAction::Rename);
            } else if !in_text {
                // In the search box, Del is for its text. Held down, it does not go on deleting.
                let del = |e: &egui::Event| matches!(e, egui::Event::Key { key: Key::Delete, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none());
                if i.events.iter().any(del) {
                    action = Some(RowAction::Delete);
                }
            }
        });

        if f1 {
            self.show_help = !self.show_help;
        }
        // Hiding the pane mid-edit would take Save and Discard away with it.
        if f3 && !self.pane_locked() {
            self.show_preview = !self.show_preview;
            self.load_preview();
        }
        if f5 {
            self.rescan();
        }
        // Not from Settings: its fields would lose the focus to the search box behind it.
        if find && !self.show_settings {
            select_all_text(ctx, egui::Id::unique(SEARCH_BOX_ID), &self.query);
            self.focus_search = true;
        }
        // Run once the editor has taken this frame's typing (see `ui`): saving now would leave
        // out a character typed in the same frame as Ctrl+S.
        self.save_shortcut |= save;
        if esc {
            if self.show_help || self.show_settings {
                self.show_help = false;
                self.show_settings = false;
            } else if !esc_repeats {
                self.close_by_key(ctx);
            }
            self.focus_search = true;
        }

        let len = self.hits.len();
        if len > 0 {
            if nav != 0 {
                let target = match self.selected_row {
                    Some(r) => (r as isize + nav).clamp(0, len as isize - 1) as usize,
                    None => 0,
                };
                if shift { self.select_to(target) } else { self.request_select(target) }
            }
            if let Some(end) = jump {
                let target = if end { len - 1 } else { 0 };
                if shift { self.select_to(target) } else { self.request_select(target) }
            }
            self.to_results |= nav != 0 || jump.is_some();
        }
        action
    }

    /// The rows shown answer the query in the box, though perhaps on an older index. They do not
    /// if it was typed in this same frame, is still being searched for the first time, or is
    /// invalid (an invalid query keeps the previous results visible).
    fn rows_answer_query(&self) -> bool {
        let Searched { query, options, sort } = &self.answered;
        *query == self.query && *options == self.options && *sort == self.sort
    }

    /// Runs a row action from the keyboard, unless the rows shown are those of another query.
    /// A search that only repeats this one on a newer index does not get in the way: a drive
    /// followed live causes one every few seconds.
    fn run_key_action(&mut self, a: RowAction, ctx: &egui::Context) {
        if !self.rows_answer_query() {
            return;
        }
        if self.selected.is_none() {
            // The user meant the item that was selected, not whatever is first now.
            if self.selection_lost {
                self.set_status(tr("The selected item is no longer in the results", "선택한 항목이 더 이상 결과에 없습니다"));
                return;
            }
            if !self.hits.is_empty() && matches!(a, RowAction::Open) {
                self.request_select(0);
            }
        }
        self.run_action(a, ctx);
    }

    // ── Panels ──

    fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tr("File", "파일"), |ui| {
                if ui.add(egui::Button::new(tr("Re-index all drives", "모든 드라이브 다시 인덱싱")).shortcut_text("F5")).clicked() {
                    self.rescan();
                    ui.close();
                }
                if cfg!(windows)
                    && !self.indexer.fast_indexing()
                    && ui.add_enabled(self.helper_start.is_none(), egui::Button::new(tr("Fast NTFS indexing (asks for administrator rights)", "빠른 NTFS 인덱싱 (관리자 권한 필요)"))).clicked()
                {
                    ui.close();
                    self.start_fast_indexing(ctx, true);
                }
                if ui.button(tr("Settings…", "설정…")).clicked() {
                    self.show_settings = true;
                    ui.close();
                }
                ui.separator();
                if ui.button(tr("Exit", "종료")).clicked() {
                    self.quit(ctx);
                }
            });
            ui.menu_button(tr("Search", "검색"), |ui| {
                let before = (self.options, self.sort);
                ui.checkbox(&mut self.options.match_case, tr("Match case", "대/소문자 구분"));
                ui.checkbox(&mut self.options.match_path, tr("Match full path", "전체 경로에서 찾기"));
                ui.checkbox(&mut self.options.regex, tr("Regular expression", "정규식"));
                ui.separator();
                ui.checkbox(&mut self.sort.folders_last, tr("Ignore folder sizes when sorting by size", "크기 정렬 시 폴더 크기 무시"));
                if (self.options, self.sort) != before {
                    self.submit_search();
                }
            });
            ui.menu_button(tr("View", "보기"), |ui| {
                let item = egui::Button::selectable(self.show_preview, tr("Preview pane", "미리 보기 창")).shortcut_text("F3");
                if ui.add_enabled(!self.pane_locked(), item).clicked() {
                    self.show_preview = !self.show_preview;
                    self.load_preview();
                    ui.close();
                }
            });
            ui.menu_button(tr("Help", "도움말"), |ui| {
                if ui.add(egui::Button::new(tr("Search syntax & shortcuts", "검색 문법과 단축키")).shortcut_text("F1")).clicked() {
                    self.show_help = true;
                    ui.close();
                }
                ui.separator();
                if let Some(checker) = &self.checker
                    && ui.button(tr("Check for updates", "업데이트 확인")).clicked()
                {
                    checker.check_now();
                    self.set_status(tr("Looking for a new version…", "새 버전을 확인하는 중…"));
                    ui.close();
                }
                ui.weak(format!("Something {}", update::VERSION));
            });
        });
    }

    fn search_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let row = egui::vec2(ui.available_width(), 30.0);
        ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
            let toggle = |ui: &mut egui::Ui, on: &mut bool, label: &str, tip: &str| {
                if ui.selectable_label(*on, RichText::new(label).monospace()).on_hover_text(tip).clicked() {
                    *on = !*on;
                    true
                } else {
                    false
                }
            };
            let mut changed = false;
            changed |= toggle(ui, &mut self.options.regex, ".*", tr("Regular expression", "정규식"));
            changed |= toggle(ui, &mut self.options.match_path, "\\", tr("Match full path", "전체 경로에서 찾기"));
            changed |= toggle(ui, &mut self.options.match_case, "Aa", tr("Match case", "대/소문자 구분"));
            changed |= toggle(
                ui,
                &mut self.sort.folders_last,
                "🗀",
                tr("Ignore folder sizes when sorting by size: folders come after all files", "크기 정렬 시 폴더 크기 무시: 폴더는 모든 파일 뒤에 나옵니다"),
            );

            let resp = ui.add_sized(
                [ui.available_width(), 28.0],
                egui::TextEdit::singleline(&mut self.query)
                    .id(egui::Id::unique(SEARCH_BOX_ID))
                    .hint_text(tr("Search everything…   e.g.  report ext:pdf   *.rs   size:>100mb   dm:today   folder:src", "모든 파일 검색…   예:  보고서 ext:pdf   ㅂㄱㅅ   *.hwp   size:>100mb   dm:today   folder:사진"))
                    .font(egui::TextStyle::Body)
                    .align(egui::Align2::LEFT_CENTER),
            );
            // Now that the search box has taken the typing of this pass.
            let to_results = std::mem::take(&mut self.to_results);
            if self.focus_search {
                resp.request_focus();
                self.focus_search = false;
            } else if to_results {
                ui.memory_mut(|m| {
                    if let Some(id) = m.focused() {
                        m.surrender_focus(id);
                    }
                });
            }
            if resp.changed() {
                changed = true;
            }
            if changed {
                self.submit_search();
            }
        });
        if let Some(err) = &self.search_error {
            ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {err}"));
        }
        ui.add_space(4.0);
    }

    fn status_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            let total = self.shown.total_entries();
            let count = group_digits(self.hits.len());
            let text = if self.query.trim().is_empty() {
                trf!("{count} objects", "{count}개 항목")
            } else {
                trf!("{count} of {} objects", "전체 {}개 중 {count}개", group_digits(total))
            };
            ui.label(RichText::new(text).strong());
            if self.searching {
                ui.spinner();
            } else if !self.hits.is_empty() || !self.query.is_empty() {
                ui.weak(format!("{:.0} ms", self.search_time.as_secs_f64() * 1000.0));
            }
            if memory::is_low() {
                ui.separator();
                ui.colored_label(ui.visuals().warn_fg_color, tr("Low memory", "메모리 부족"))
                    .on_hover_text(tr("The computer is almost out of memory. Save your changes and close other programs.", "컴퓨터의 메모리가 거의 다 찼습니다. 변경 내용을 저장하고 다른 프로그램을 닫으세요."));
            }
            if let Some((msg, since)) = &mut self.status {
                // This also runs for a hidden window, while the quick search bar shows: the
                // message's time only starts when the user can read it.
                let shown_for = if self.window_visible { since.get_or_insert_with(Instant::now).elapsed() } else { Duration::ZERO };
                if let Some(left) = STATUS_DURATION.checked_sub(shown_for).filter(|d| !d.is_zero()) {
                    ui.separator();
                    ui.label(RichText::new(msg.as_str()).color(ui.visuals().warn_fg_color));
                    // An idle window paints nothing on its own, and the text would stay up for
                    // good. Asked for on every pass, as a repaint can come a little early.
                    ui.ctx().request_repaint_after(left);
                }
            }
            self.update_button(ui, ctx);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if cfg!(windows)
                    && !self.indexer.fast_indexing()
                    && ui
                        .add_enabled(self.helper_start.is_none(), egui::Button::new(tr("⚡ Fast NTFS indexing", "⚡ 빠른 NTFS 인덱싱")).small())
                        .on_hover_text(tr(
                            "Starts a small helper with administrator rights (one UAC prompt) that reads the NTFS master \
                             file table: indexing takes seconds instead of minutes. Something itself keeps running without them.",
                            "NTFS 마스터 파일 테이블을 읽는 작은 도우미를 관리자 권한으로 시작합니다(권한 요청 한 번). \
                             인덱싱이 몇 분이 아니라 몇 초면 끝납니다. Something 자체는 관리자 권한 없이 계속 실행됩니다.",
                        ))
                        .clicked()
                {
                    self.start_fast_indexing(ctx, true);
                }
                let statuses: Vec<_> = self.indexer.status.lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect();
                for s in statuses.iter().rev() {
                    drive_chip(ui, s);
                }
            });
        });
    }

    fn results_table(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.hits.is_empty() {
            ui.centered_and_justified(|ui| {
                let msg = if self.index.volumes.is_empty() && self.indexer.is_busy() {
                    tr("Indexing drives…", "드라이브를 인덱싱하는 중…")
                } else if self.searching {
                    tr("Searching…", "검색하는 중…")
                } else if self.index.volumes.is_empty() {
                    tr("No drives indexed. Check File > Settings.", "인덱싱한 드라이브가 없습니다. 파일 > 설정을 확인하세요.")
                } else {
                    tr("No results", "결과 없음")
                };
                ui.weak(msg);
            });
            return;
        }

        // Whole pixels: rows of a fractional height shift against each other as the list scrolls.
        let pixels = ui.ctx().pixels_per_point();
        let row_height = ((ui.text_style_height(&egui::TextStyle::Body) + 6.0) * pixels).ceil() / pixels;
        self.visible_rows = ((ui.available_height() - 24.0) / row_height).max(1.0) as usize;
        let mut clicked: Option<usize> = None;
        let (mut double_clicked, mut right_click) = (false, false);
        let mut row_menu = self.row_menu.take();
        let mut menu_action: Option<(usize, RowAction)> = None;
        let mut header_click: Option<SortKey> = None;

        let weak = ui.visuals().weak_text_color();
        let mut table = TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .sense(egui::Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::initial(280.0).at_least(80.0).clip(true))
            .column(Column::initial(420.0).at_least(80.0).clip(true))
            .column(Column::initial(90.0).at_least(60.0))
            .column(Column::remainder().at_least(120.0))
            // An animation restarts with every repeat of a held arrow key, so the list would trail
            // behind the selection.
            .animate_scrolling(false)
            .min_scrolled_height(0.0);
        if self.scroll_to_selected {
            if let Some(row) = self.selected_row {
                table = table.scroll_to_row(row, None);
            }
            self.scroll_to_selected = false;
        }
        if std::mem::take(&mut self.scroll_to_top) {
            table = table.vertical_scroll_offset(0.0);
        }

        let sort = self.sort;
        table
            .header(24.0, |mut header| {
                for (key, title) in [
                    (SortKey::Name, tr("Name", "이름")),
                    (SortKey::Path, tr("Path", "경로")),
                    (SortKey::Size, tr("Size", "크기")),
                    (SortKey::Modified, tr("Date Modified", "수정한 날짜")),
                ] {
                    let arrow = match (sort.key == key, sort.descending) {
                        (true, false) => "⏶",
                        (true, true) => "⏷",
                        _ => "",
                    };
                    // The whole cell sorts, not only its text.
                    let (_, cell) = header.col(|ui| {
                        let label = |text: String| egui::Label::new(RichText::new(text).strong()).selectable(false);
                        if key == SortKey::Size {
                            // Above the numbers, which are right-aligned too.
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(label(format!("{arrow} {title}"))));
                        } else {
                            ui.add(label(format!("{title} {arrow}")));
                        }
                    });
                    if cell.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        header_click = Some(key);
                    }
                }
            })
            .body(|body| {
                body.rows(row_height, self.hits.len(), |mut row| {
                    let i = row.index();
                    let hit = self.hits[i];
                    let v = self.shown.volume(hit.vol);
                    let e = *v.entry(hit.idx);
                    row.set_selected(self.is_selected(i));
                    let dim = e.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0;

                    row.col(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
                        let color = if dim { weak } else { ui.visuals().text_color() };
                        let item = (v.name(hit.idx), e.is_dir());
                        self.icons.paint(ui.painter(), rect, item, || Some(v.full_path(hit.idx)), color, dim);
                        let mut text = RichText::new(v.name(hit.idx));
                        if dim {
                            text = text.color(weak);
                        }
                        ui.add(egui::Label::new(text).truncate().selectable(false));
                    });
                    row.col(|ui| {
                        ui.add(egui::Label::new(RichText::new(v.parent_path(hit.idx)).color(weak)).truncate().selectable(false));
                    });
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add(egui::Label::new(format_size(e.size)).selectable(false));
                        });
                    });
                    row.col(|ui| {
                        ui.add(egui::Label::new(format_local(e.mtime)).selectable(false));
                    });

                    let resp = row.response();
                    if resp.clicked() || resp.secondary_clicked() {
                        clicked = Some(i);
                    }
                    if resp.double_clicked() {
                        clicked = Some(i);
                        double_clicked = true;
                    }
                    if resp.secondary_clicked() {
                        right_click = true;
                        row_menu = Some(RowMenu { item: Item::of(&self.shown, hit), is_dir: e.is_dir(), folder: folder_of(&self.shown, hit) });
                    }
                    resp.context_menu(|ui| {
                        let is_dir = row_menu.as_ref().is_some_and(|menu| menu.is_dir);
                        let folder = row_menu.as_ref().and_then(|menu| menu.folder.as_ref());
                        let items = [
                            (tr("Open", "열기"), RowAction::Open),
                            (tr("Show in folder", "폴더에서 보기"), RowAction::Reveal),
                            (tr("Edit in preview pane", "미리 보기 창에서 편집"), RowAction::EditInline),
                            (tr("Open in external editor", "외부 편집기로 열기"), RowAction::EditExternal),
                            (tr("Copy full path", "전체 경로 복사"), RowAction::CopyPath),
                            (tr("Copy name", "이름 복사"), RowAction::CopyName),
                            (tr("Leave this folder out of the results", "이 폴더 검색에서 제외"), RowAction::LeaveOut),
                            (tr("Properties", "속성"), RowAction::Properties),
                        ];
                        for (label, act) in items {
                            if matches!(act, RowAction::EditInline | RowAction::EditExternal) && is_dir
                                || matches!(act, RowAction::Properties) && !cfg!(windows)
                                || matches!(act, RowAction::LeaveOut) && folder.is_none()
                            {
                                continue;
                            }
                            let mut button = ui.button(label);
                            if let (RowAction::LeaveOut, Some(folder)) = (act, folder) {
                                button = button.on_hover_text(folder);
                            }
                            if button.clicked() {
                                menu_action = Some((i, act));
                                ui.close();
                            }
                        }
                    });
                });
            });

        if let Some(key) = header_click {
            self.sort = if self.sort.key == key {
                Sort { descending: !self.sort.descending, ..self.sort }
            } else {
                Sort { key, descending: matches!(key, SortKey::Size | SortKey::Modified), ..self.sort }
            };
            self.submit_search();
        }
        if let Some(row) = clicked {
            let item = Item::of(&self.shown, self.hits[row]);
            let held = ctx.input(|i| i.modifiers);
            if right_click || !(held.shift || held.command) {
                self.request_select(row);
            } else if held.shift {
                self.select_to(row);
            } else {
                self.select_also(row);
            }
            self.scroll_to_selected = false;
            // A live update between the two clicks can put another item under the pointer.
            if double_clicked && self.several.is_empty() && self.selected_row == clicked && self.last_clicked.as_ref() == Some(&item) {
                self.run_action(RowAction::Open, ctx);
            }
            self.last_clicked = Some(item);
        }
        if let (Some((row, act)), Some(menu)) = (menu_action, &row_menu) {
            match locate(&self.shown, &self.hits, self.answered.sort, &menu.item, row) {
                Some(row) => {
                    self.request_select(row);
                    if self.selected_row == Some(row) {
                        self.run_action(act, ctx);
                    }
                }
                None => self.set_status(trf!("No longer in the results: {}", "더 이상 결과에 없습니다: {}", menu.item.path)),
            }
        }
        self.row_menu = row_menu;
    }

    /// The file in the preview pane while no result is selected. An edit with unsaved changes (or
    /// a conflict) whose result has left the list (another query, an excluded drive, a re-index
    /// after a rename) stays there with its own path, so it can still be saved, overwritten,
    /// reloaded or discarded. After Reload the file stays too, also while it is being read.
    fn detached_file(&self) -> Option<PathBuf> {
        if self.selected.is_some() {
            return None;
        }
        self.preview.as_ref().map(|p| &p.path).or(self.preview_request.as_ref()).cloned()
    }

    fn preview_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let detached_file = self.detached_file();
        let detached = detached_file.is_some();
        let (path, is_dir) = if let Some(hit) = self.selected {
            self.load_preview();
            let v = self.shown.volume(hit.vol);
            let e = *v.entry(hit.idx);
            let path = v.full_path(hit.idx);
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(v.name(hit.idx)).heading()).wrap());
            ui.add(egui::Label::new(RichText::new(&path).small().weak()).wrap());
            ui.weak(trf!("{} · {} · indexed by {}", "{} · {} · 인덱싱 방식: {}", format_size(e.size), format_local(e.mtime), v.source.label()));
            (fs_path(&path), e.is_dir())
        } else if let Some(path) = detached_file {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(name).heading()).wrap());
            ui.add(egui::Label::new(RichText::new(path.display().to_string()).small().weak()).wrap());
            let editing = self.preview.as_ref().is_some_and(|p| p.editing);
            ui.weak(if editing { tr("No longer in the results. Save or discard your changes.", "더 이상 결과에 없습니다. 변경 내용을 저장하거나 취소하세요.") } else { tr("No longer in the results.", "더 이상 결과에 없습니다.") });
            (path, false)
        } else {
            ui.add_space(12.0);
            ui.weak(tr("Select a result to preview it here.", "결과를 선택하면 여기에 미리 보기가 나옵니다."));
            return;
        };
        ui.add_space(4.0);

        let mut action = None;
        let (mut begin_edit, mut save, mut force_save, mut cancel, mut reload) = (false, false, false, false, false);
        let editing = self.preview.as_ref().is_some_and(|p| p.editing);
        let can_edit = self.preview.as_ref().is_some_and(|p| p.can_edit());
        let not_editable = self.preview.as_ref().and_then(|p| p.not_editable.clone());

        ui.horizontal_wrapped(|ui| {
            if detached {
                return;
            }
            if ui.button(tr("Open", "열기")).clicked() {
                action = Some(RowAction::Open);
            }
            if ui.button(tr("Show in folder", "폴더에서 보기")).clicked() {
                action = Some(RowAction::Reveal);
            }
            if ui.button(tr("Copy path", "경로 복사")).clicked() {
                action = Some(RowAction::CopyPath);
            }
            if !is_dir {
                if !editing {
                    let resp = ui.add_enabled(can_edit, egui::Button::new(tr("✏ Edit", "✏ 편집")));
                    let resp = match &not_editable {
                        Some(reason) => resp.on_disabled_hover_text(trf!("Cannot edit inline: {reason}", "여기서 편집할 수 없습니다: {reason}")),
                        None => resp.on_hover_text(tr("Edit this file here (F4)", "이 파일을 여기서 편집 (F4)")),
                    };
                    if resp.clicked() {
                        begin_edit = true;
                    }
                }
                if ui.button(tr("External editor", "외부 편집기")).on_hover_text(format!("{} (Ctrl+E)", self.editor)).clicked() {
                    action = Some(RowAction::EditExternal);
                }
            }
            if cfg!(windows) && ui.button(tr("Properties", "속성")).clicked() {
                action = Some(RowAction::Properties);
            }
        });

        if editing {
            let (dirty, conflict) = self.preview.as_ref().map_or((false, None), |p| (p.dirty, p.conflict));
            let saving = self.saving.is_some();
            ui.horizontal(|ui| {
                if ui.add_enabled(dirty && !saving, egui::Button::new(tr("💾 Save", "💾 저장"))).on_hover_text("Ctrl+S").clicked() {
                    save = true;
                }
                if ui.add_enabled(!saving, egui::Button::new(if dirty { tr("Discard changes", "변경 내용 취소") } else { tr("Done", "완료") })).clicked() {
                    cancel = true;
                }
                if saving {
                    ui.spinner();
                    ui.weak(tr("Saving…", "저장하는 중…"));
                } else if dirty {
                    ui.colored_label(ui.visuals().warn_fg_color, tr("⏺ modified", "⏺ 수정됨"));
                }
            });
            if let Some(style) = self.preview.as_ref().and_then(|p| p.mixed_newlines_saved_as()) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    trf!("This file mixes CRLF and LF line endings. Saving uses {style} for every line.", "이 파일에는 CRLF와 LF 줄 바꿈이 섞여 있습니다. 저장하면 모든 줄에 {style}를 사용합니다."),
                );
            }
            if let Some(kind) = conflict {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ui.visuals().error_fg_color, kind.describe());
                    if ui.add_enabled(!saving, egui::Button::new(tr("Overwrite", "덮어쓰기"))).clicked() {
                        force_save = true;
                    }
                    if ui.add_enabled(!saving, egui::Button::new(tr("Reload from disk", "디스크에서 다시 불러오기"))).clicked() {
                        reload = true;
                    }
                });
            }
        }
        ui.separator();

        if let Some(p) = self.preview.as_mut() {
            if p.editing {
                let id = egui::Id::unique(PREVIEW_EDIT_ID);
                if self.editor_session != p.edit_session {
                    self.editor_session = p.edit_session;
                    ui.ctx().data_mut(|d| d.remove::<egui::text_edit::TextEditState>(id));
                }
                egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                    let resp = ui.add(
                        egui::TextEdit::multiline(&mut p.buffer)
                            .id(id)
                            .code_editor()
                            .desired_width(f32::INFINITY)
                            .desired_rows(40)
                            .lock_focus(true),
                    );
                    if resp.changed() {
                        p.dirty = true;
                    }
                });
            } else {
                show_content(ui, &mut p.content, &self.icons);
            }
        } else if self.preview_request.is_some() {
            ui.weak(tr("Loading preview…", "미리 보기를 불러오는 중…"));
        }

        if begin_edit {
            self.start_edit();
        }
        if save {
            self.save_edit(false, None, ctx);
        }
        if force_save {
            self.save_edit(true, None, ctx);
        }
        if cancel && let Some(p) = self.preview.as_mut() {
            p.cancel_edit();
            if detached {
                self.preview = None;
            }
        }
        if reload {
            self.request_preview(path, is_dir);
        }
        if let Some(a) = action {
            self.run_action(a, ctx);
        }
    }

    fn unsaved_modal(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending else { return };
        let name = self
            .preview
            .as_ref()
            .and_then(|p| p.path.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let closing = matches!(pending, Pending::Close);
        let ending_session = matches!(pending, Pending::SessionEnd);
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("unsaved-changes")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading(tr("Unsaved changes", "저장하지 않은 변경 내용"));
            ui.label(trf!("Save your changes to {name}?", "{name}의 변경 내용을 저장할까요?"));
            if ending_session {
                ui.label(tr("They held up signing out or shutting down. Start it again afterwards.", "이 때문에 로그아웃 또는 시스템 종료가 멈췄습니다. 처리한 뒤 다시 시도하세요."));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(tr("Save", "저장")).clicked() {
                    choice = Some(0);
                }
                if ui.button(tr("Don't save", "저장 안 함")).clicked() {
                    choice = Some(1);
                }
                if ui.button(tr("Cancel", "취소")).clicked() {
                    choice = Some(2);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(2);
        }
        let Some(choice) = choice else { return };
        let pending = self.pending.take();
        match choice {
            // Saving runs in the background; the pending step follows once it succeeds.
            0 => return self.save_edit(false, pending, ctx),
            1 => {
                if let Some(p) = self.preview.as_mut() {
                    p.cancel_edit();
                }
            }
            _ => {
                self.quitting = false;
                return;
            }
        }
        match pending {
            Some(Pending::Select(item)) => {
                self.preview = None;
                self.select_pending(&item);
            }
            Some(Pending::Close) if closing => self.close_window(ctx),
            #[cfg(windows)]
            Some(Pending::Update) => self.update(ctx),
            _ => {}
        }
    }

    /// Asks before an elevated instance runs the configured editor as administrator. The command
    /// comes from saved settings or the environment, both of which unelevated programs of the same
    /// user can change, so it is shown with the program it resolved to, and confirming runs exactly
    /// that program (FC-18).
    fn editor_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(confirm) = &self.editor_confirm else { return };
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("confirm-elevated-editor")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading(tr("Run the editor as administrator?", "편집기를 관리자 권한으로 실행할까요?"));
            ui.label(tr("Something is running as administrator, so the external editor would too.", "Something이 관리자 권한으로 실행 중이어서 외부 편집기도 관리자 권한으로 실행됩니다."));
            ui.add_space(4.0);
            ui.label(RichText::new(&confirm.command).monospace());
            match &confirm.program {
                Ok(p) => ui.weak(trf!("Program: {}", "프로그램: {}", p.display())),
                Err(e) => ui.colored_label(Color32::RED, e),
            };
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(confirm.program.is_ok(), egui::Button::new(tr("Run as administrator", "관리자 권한으로 실행"))).clicked() {
                    choice = Some(true);
                }
                if ui.button(tr("Cancel", "취소")).clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        let Some(run) = choice else { return };
        let Some(EditorConfirm { command, file, program: Ok(program) }) = self.editor_confirm.take() else { return };
        if run {
            self.editor_confirmed = Some((command.clone(), program.clone()));
            if let Err(e) = self.shell_in_background(ctx, move || actions::edit_with(&program, &command, &file)) {
                self.set_status(trf!("Failed: {e}", "실패: {e}"));
            }
        }
    }

    /// Asks `find` on a worker thread; the answer arrives in [`Self::poll_shell`].
    fn find_editors(&self, ctx: &egui::Context, find: impl FnOnce() -> editors::Found + Send + 'static) -> std::io::Result<()> {
        let found = self.editors_found.0.clone();
        let repaint = ctx.clone();
        actions::in_background(
            move || {
                let _ = found.send(find());
                repaint.request_repaint();
                Ok(())
            },
            |_| {},
        )
    }

    fn editor_settings(&mut self, ui: &mut egui::Ui) {
        ui.strong(tr("External editor", "외부 편집기"));
        ui.label(tr("Opens files with “External editor” and Ctrl+E.", "“외부 편집기”와 Ctrl+E로 파일을 열 프로그램입니다."));
        let default = actions::default_editor();
        let default_label = trf!("Default ({default})", "기본값 ({default})");
        let own_label = tr("Enter a command", "직접 입력");
        let installed = self.editors.as_deref().unwrap_or_default();
        let current = if self.editor_typed { Choice::Own } else { editors::choice(&self.editor, &default, installed) };
        let selected = match current {
            Choice::Default => default_label.as_str(),
            Choice::Listed(editor) => editor.name,
            Choice::Own => own_label,
        };
        let mut chosen = None;
        let mut own = current == Choice::Own;
        #[cfg(windows)]
        let mut browse = false;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("editor").selected_text(selected).width(210.0).show_ui(ui, |ui| {
                if ui.selectable_label(current == Choice::Default, &default_label).clicked() {
                    chosen = Some(default.clone());
                }
                for editor in installed.iter().filter(|e| e.command != default.trim()) {
                    let label = ui.selectable_label(current == Choice::Listed(editor), editor.name).on_hover_text(&editor.command);
                    if label.clicked() {
                        chosen = Some(editor.command.clone());
                    }
                }
                if ui.selectable_label(own, own_label).clicked() {
                    own = true;
                    self.editor_typed = true;
                }
            });
            #[cfg(windows)]
            {
                browse = ui.add_enabled(!self.picking_editor, egui::Button::new(tr("Browse…", "찾아보기…"))).clicked();
            }
        });
        if let Some(command) = chosen {
            self.editor = command;
            self.editor_typed = false;
        } else if own && (self.editor_typed || self.editors.is_some()) {
            // Before the installed editors are known, the command can still turn out to be one.
            let field = ui.add(egui::TextEdit::singleline(&mut self.editor).desired_width(f32::INFINITY));
            if field.changed() {
                self.editor_typed = true;
            }
            ui.weak(tr("The file path is appended. Put a path with spaces in quotes.", "뒤에 파일 경로가 붙습니다. 띄어쓰기가 있는 경로는 따옴표로 묶으세요."));
        }
        #[cfg(windows)]
        if browse {
            let owner = editors::front_window();
            match self.find_editors(ui.ctx(), move || editors::Found::Picked(editors::pick(owner))) {
                Ok(()) => self.picking_editor = true,
                Err(e) => self.set_status(trf!("Failed: {e}", "실패: {e}")),
            }
        }
    }

    fn web_search_settings(&mut self, ui: &mut egui::Ui) {
        let before = self.engines.chosen().clone();
        let suggest_before = self.suggest;
        ui.strong(tr("Web search", "웹 검색"));
        ui.weak(tr("Alt+Enter in the quick search bar searches the web for the text.", "빠른 검색창에서 Alt+Enter를 누르면 입력한 말을 웹에서 검색합니다."));
        ui.horizontal(|ui| {
            ui.label(tr("Search engine", "검색 엔진"));
            let mut choice = None;
            egui::ComboBox::from_id_salt("search-engine").selected_text(before.label()).show_ui(ui, |ui| {
                for (i, engine) in self.engines.all().iter().enumerate() {
                    if ui.selectable_label(*engine == before, engine.label()).clicked() {
                        choice = Some(i);
                    }
                }
            });
            if let Some(i) = choice {
                self.engines.choose(i);
            }
        });
        if self.engines.chosen().is_google() {
            ui.checkbox(&mut self.suggest, tr("Show Google's suggestions while typing", "입력하는 동안 구글 예상 검색어 보기")).on_hover_text(tr(
                "Sends what you type in the quick search bar to Google, except paths and search operators",
                "빠른 검색창에 입력한 말을 구글로 보냅니다. 경로와 검색 연산자는 보내지 않습니다",
            ));
        }
        let mut removed = None;
        for (i, engine) in self.engines.own() {
            ui.horizontal(|ui| {
                if ui.small_button(tr("Remove", "삭제")).clicked() {
                    removed = Some(i);
                }
                ui.label(engine.label());
            });
        }
        if let Some(i) = removed {
            self.engines.remove(i);
        }
        ui.add_space(4.0);
        ui.label(tr("Add a search engine", "검색 엔진 추가"));
        ui.horizontal(|ui| {
            let (name, url) = &mut self.new_engine;
            ui.add(egui::TextEdit::singleline(name).hint_text(tr("Name", "이름")).desired_width(70.0));
            ui.add(egui::TextEdit::singleline(url).hint_text("https://…?q=%s").desired_width(170.0))
                .on_hover_text(tr("The address of a results page, with %s where the search text goes", "검색 결과 페이지의 주소에서 검색어 자리를 %s로 바꿔 넣으세요"));
            if ui.button(tr("Add", "추가")).clicked() {
                self.new_engine_error = self.engines.add(name, url).err();
                if self.new_engine_error.is_none() {
                    self.new_engine = Default::default();
                }
            }
        });
        if let Some(err) = &self.new_engine_error {
            ui.colored_label(ui.visuals().error_fg_color, err);
        }
        if *self.engines.chosen() != before || self.suggest != suggest_before {
            self.quick_bar.lock().unwrap_or_else(|e| e.into_inner()).set_engine(self.engines.chosen().clone(), self.suggest);
        }
    }

    fn left_out_settings(&mut self, ui: &mut egui::Ui) {
        let folders = Arc::clone(&self.index.left_out);
        let title = tr("Folders to leave out of the results", "검색에서 뺄 폴더");
        ui.strong(if folders.is_empty() { title.to_string() } else { format!("{title} ({})", group_digits(folders.len())) });
        // A long list can be searched.
        let mut narrowed = false;
        if folders.len() > LEFT_OUT_ROWS {
            let filter = ui.add(
                egui::TextEdit::singleline(&mut self.left_out_filter)
                    .hint_text(tr("Find in this list", "목록에서 찾기"))
                    .desired_width(f32::INFINITY),
            );
            narrowed = filter.changed();
        } else {
            self.left_out_filter.clear();
        }
        let listed = left_out_matches(&folders, &self.left_out_filter);
        let mut removed = None;
        ui.scope(|ui| {
            // Always visible, unlike elsewhere: nothing else shows that there is more.
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            let row_height = ui.spacing().interact_size.y;
            let row = row_height + ui.spacing().item_spacing.y;
            let mut list = egui::ScrollArea::vertical().id_salt("left-out").max_height(row * LEFT_OUT_ROWS as f32);
            list = list.auto_shrink([false, true]).animated(false);
            if narrowed {
                list = list.vertical_scroll_offset(0.0);
            }
            let show_last = std::mem::take(&mut self.show_last_left_out);
            // Only the rows in view are laid out.
            list.show_rows(ui, row_height, listed.len(), |ui, rows| {
                if show_last {
                    // An offset past the end of a list that was shorter until now would spring back.
                    let bottom = ui.max_rect().top() + row * (listed.len() - rows.start) as f32 - 2.0 * ui.spacing().item_spacing.y;
                    ui.scroll_to_rect(egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), bottom), egui::pos2(ui.max_rect().right(), bottom)), Some(Align::BOTTOM));
                }
                for &i in &listed[rows] {
                    ui.horizontal(|ui| {
                        if ui.small_button(tr("Remove", "삭제")).clicked() {
                            removed = Some(i);
                        }
                        ui.add(egui::Label::new(&folders[i]).truncate());
                    });
                }
            });
        });
        if listed.is_empty() && !folders.is_empty() {
            ui.weak(tr("Not in this list", "목록에 없습니다"));
        }
        if let Some(i) = removed {
            let mut folders = self.index.left_out.to_vec();
            folders.remove(i);
            self.set_left_out(folders);
        }
        ui.horizontal(|ui| {
            let example = if cfg!(windows) { r"node_modules, D:\Backup" } else { "node_modules, /home/me/backup" };
            let field = ui.add(egui::TextEdit::singleline(&mut self.new_left_out).hint_text(example).desired_width(240.0)).on_hover_text(tr(
                "A name leaves out every folder called that, a full path only that folder",
                "이름을 적으면 그 이름의 폴더를 모두, 전체 경로를 적으면 그 폴더만 뺍니다",
            ));
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button(tr("Add", "추가")).clicked() || entered {
                self.add_left_out();
            }
            #[cfg(windows)]
            if ui.add_enabled(self.picking_left_out.is_none(), egui::Button::new(tr("Browse…", "찾아보기…"))).clicked() {
                self.browse_left_out(ui.ctx());
            }
        });
        if let Some(err) = &self.new_left_out_error {
            ui.colored_label(ui.visuals().error_fg_color, err);
        }
    }

    /// Leaves out the folder in the Settings field too.
    fn add_left_out(&mut self) {
        match left_out_folder(&self.new_left_out) {
            Ok(folder) => {
                self.leave_out(folder);
                self.new_left_out.clear();
            }
            Err(e) => self.new_left_out_error = Some(e),
        }
    }

    fn leave_out(&mut self, folder: String) {
        self.new_left_out_error = None;
        let mut folders = self.index.left_out.to_vec();
        if !folders.iter().any(|f| fold_case(f) == fold_case(&folder)) {
            folders.push(folder);
            self.set_left_out(folders);
            self.left_out_filter.clear();
            self.show_last_left_out = true;
        }
    }

    /// Asks for a folder in a dialog; the answer arrives in [`Self::poll_left_out_dialog`].
    #[cfg(windows)]
    fn browse_left_out(&mut self, ctx: &egui::Context) {
        let owner = editors::front_window();
        let title = tr("Choose a folder to leave out of the results", "검색에서 뺄 폴더 선택");
        let (tx, picked) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        let started = actions::in_background(
            move || {
                let _ = tx.send(crate::folder_dialog::pick(owner, title));
                repaint.request_repaint();
                Ok(())
            },
            |_| {},
        );
        match started {
            Ok(()) => self.picking_left_out = Some(picked),
            Err(e) => self.new_left_out_error = Some(trf!("Failed: {e}", "실패: {e}")),
        }
    }

    #[cfg(windows)]
    fn poll_left_out_dialog(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(picked) = &self.picking_left_out else { return };
        let picked = match picked.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Ok(None),
            Ok(picked) => picked,
        };
        self.picking_left_out = None;
        match picked {
            Ok(None) => {}
            Ok(Some(path)) => match left_out_folder(&path) {
                Ok(folder) => self.leave_out(folder),
                // A whole drive or a network share.
                Err(_) => {
                    self.new_left_out_error = Some(trf!(
                        "{path} is not a folder on an indexed drive. To leave out a whole drive, clear its box above.",
                        "{path}은(는) 인덱싱하는 드라이브의 폴더가 아닙니다. 드라이브 전체를 빼려면 위에서 체크를 끄세요."
                    ));
                }
            },
            Err(e) => self.new_left_out_error = Some(trf!("Could not choose the folder: {e}", "폴더를 선택할 수 없습니다: {e}")),
        }
    }

    fn set_left_out(&mut self, folders: Vec<String>) {
        self.index = self.index.leaving_out(folders);
        self.publish_index();
        self.submit_search();
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        let tab_before = self.settings_tab;
        let mut changed_drives: Vec<(char, bool)> = Vec::new();
        let mut clear_cache = false;
        let (mut quick_toggled, mut hotkey_lost_focus, mut main_hotkey_lost_focus) = (false, false, false);
        #[cfg(windows)]
        let mut autostart_toggled = false;
        #[cfg(windows)]
        if open && !self.settings_shown {
            // Task Manager can change it too.
            self.autostart = autostart::is_enabled();
            self.can_always_be_fast = helper_task::is_protected();
        }
        #[cfg(windows)]
        let mut always_fast = None;
        if open && !self.settings_shown {
            self.editor_typed = false;
            // Without a thread for it, only the default and a command of one's own are offered.
            if self.find_editors(ctx, || editors::Found::Installed(editors::installed())).is_err() {
                self.editors.get_or_insert_default();
            }
        }
        // The windows keep their id, and so their place, when the language changes.
        egui::Window::new(tr("Settings", "설정"))
            .id(egui::Id::unique("settings"))
            .open(&mut open)
            .vscroll(true)
            .default_height(620.0)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_min_width(330.0);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::General, tr("General", "일반"));
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::Index, tr("Index", "인덱스"));
                    // The hotkeys, the bar and the tray icon exist on Windows only.
                    if cfg!(windows) {
                        ui.selectable_value(&mut self.settings_tab, SettingsTab::QuickSearch, tr("Quick search", "빠른 검색"));
                    }
                });
                ui.separator();
                ui.add_space(4.0);

                if self.settings_tab == SettingsTab::General {
                    ui.strong(tr("Appearance", "화면"));
                    egui::Grid::new("appearance").num_columns(2).show(ui, |ui| {
                        ui.label(tr("Theme", "테마"));
                        ui.horizontal(|ui| {
                            let before = self.theme;
                            for (theme, label) in [
                                (egui::ThemePreference::System, tr("System", "시스템 설정")),
                                (egui::ThemePreference::Light, tr("Light", "밝게")),
                                (egui::ThemePreference::Dark, tr("Dark", "어둡게")),
                            ] {
                                ui.selectable_value(&mut self.theme, theme, label);
                            }
                            if self.theme != before {
                                ctx.set_theme(self.theme);
                            }
                        });
                        ui.end_row();
                        ui.label(tr("Language", "언어"));
                        ui.horizontal(|ui| {
                            let before = self.language;
                            // Each language by its own name, for whoever cannot read the current one.
                            for (language, label) in [
                                (Language::System, tr("System", "시스템 설정")),
                                (Language::Korean, "한국어"),
                                (Language::English, "English"),
                            ] {
                                ui.selectable_value(&mut self.language, language, label);
                            }
                            if self.language != before {
                                self.language.apply();
                                ctx.request_repaint();
                            }
                        });
                        ui.end_row();
                        // Elsewhere there are only the simple ones.
                        if cfg!(windows) {
                            ui.label(tr("Icons", "아이콘"));
                            ui.horizontal(|ui| {
                                let mut style = self.icons.style();
                                ui.selectable_value(&mut style, IconStyle::System, tr("Windows icons", "실제 아이콘"));
                                ui.selectable_value(&mut style, IconStyle::Simple, tr("Simple icons", "단순 아이콘"));
                                self.icons.set_style(style);
                            });
                            ui.end_row();
                        }
                    });
                    ui.add_space(10.0);

                    #[cfg(windows)]
                    {
                        ui.strong(tr("Startup", "시작"));
                        autostart_toggled = ui
                            .checkbox(&mut self.autostart, tr("Start with Windows", "Windows 시작 시 자동 실행"))
                            .on_hover_text(tr(
                                "Starts in the notification area without opening the window. With quick search off, the window opens.",
                                "창을 열지 않고 알림 영역에서 시작합니다. 빠른 검색이 꺼져 있으면 창이 열립니다.",
                            ))
                            .changed();
                        ui.add_space(10.0);
                    }

                    self.editor_settings(ui);
                    ui.add_space(10.0);

                    ui.strong(tr("Updates", "업데이트"));
                    if ui
                        .checkbox(&mut self.check_updates, tr("Look for new versions automatically", "새 버전 자동 확인"))
                        .on_hover_text(tr(
                            "Asks GitHub for the newest version at every start and once a day. Nothing is installed without you.",
                            "켤 때마다, 그리고 하루에 한 번 GitHub에서 최신 버전을 확인합니다. 묻지 않고 설치하지는 않습니다.",
                        ))
                        .changed()
                        && let Some(checker) = &self.checker
                    {
                        checker.set_automatic(self.check_updates);
                    }
                    ui.weak(trf!("This is version {}", "현재 버전 {}", update::VERSION));
                }

                if self.settings_tab == SettingsTab::Index {
                    ui.strong(tr("Drives", "드라이브"));
                    for d in &self.drives {
                        let mut on = !self.excluded.contains(&d.letter);
                        let mut label = volume_name(d.letter);
                        if !d.label.is_empty() {
                            label.push_str(&format!("  {}", d.label));
                        }
                        if !d.filesystem.is_empty() {
                            label.push_str(&format!("  ({})", d.filesystem));
                        }
                        if ui.checkbox(&mut on, label).changed() {
                            changed_drives.push((d.letter, on));
                        }
                    }
                    ui.add_space(10.0);

                    self.left_out_settings(ui);
                    ui.add_space(10.0);

                    ui.strong(tr("Index", "인덱스"));
                    ui.horizontal(|ui| {
                        ui.label(tr("Re-index on startup when older than", "시작할 때 이보다 오래된 인덱스는 다시 만들기:"));
                        ui.add(egui::DragValue::new(&mut self.max_age_minutes).range(0..=MAX_AGE_LIMIT_MINUTES).suffix(tr(" min", "분")));
                    });
                    #[cfg(windows)]
                    {
                        // While Windows asks, the box shows what was asked for.
                        let mut on = self.always_fast_change.as_ref().map_or(self.always_fast, |(on, _)| *on);
                        let usable = self.always_fast_change.is_none() && (self.always_fast || self.can_always_be_fast);
                        let toggled = ui
                            .add_enabled(usable, egui::Checkbox::new(&mut on, tr("Always use fast NTFS indexing", "빠른 NTFS 인덱싱 항상 사용")))
                            .on_hover_text(tr(
                                "Starts the NTFS helper with Something without asking each time. Windows asks once now. \
                                 Something itself keeps running without administrator rights.",
                                "Something을 켤 때 NTFS 도우미도 묻지 않고 시작합니다. Windows가 지금 한 번만 묻습니다. \
                                 Something 자체는 관리자 권한 없이 계속 실행됩니다.",
                            ))
                            .changed();
                        always_fast = toggled.then_some(on);
                        if !self.always_fast && !self.can_always_be_fast {
                            ui.weak(tr("Only when Something is installed for all users.", "Something을 모든 사용자용으로 설치했을 때만 쓸 수 있습니다."));
                        }
                    }
                    ui.weak(trf!("Cache: {}", "캐시: {}", data_dir().join("index").display()));
                    if ui.button(tr("Delete cached indexes", "저장된 인덱스 삭제")).clicked() {
                        clear_cache = true;
                    }
                }

                if self.settings_tab == SettingsTab::QuickSearch {
                    ui.strong(tr("Quick search", "빠른 검색"));
                    quick_toggled = ui
                        .checkbox(&mut self.quick_search, tr("Search from anywhere with a hotkey", "단축키로 어디서나 검색"))
                        .on_hover_text(tr("Closing the window then keeps Something running in the notification area; use Exit to quit.", "켜 두면 창을 닫아도 Something이 알림 영역에서 계속 실행됩니다. 끝내려면 종료를 누르세요."))
                        .changed();
                    ui.add_enabled_ui(self.quick_search, |ui| {
                        egui::Grid::new("hotkeys").num_columns(2).show(ui, |ui| {
                            ui.label(tr("Quick search hotkey", "빠른 검색창 단축키"));
                            let resp = ui.add(egui::TextEdit::singleline(&mut self.hotkey_text).desired_width(140.0));
                            hotkey_lost_focus = resp.lost_focus();
                            ui.end_row();
                            ui.label(tr("Main window hotkey", "메인 창 단축키"));
                            let resp = ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.main_hotkey_text)
                                        .hint_text(tr("e.g. Ctrl+Alt+Space", "예: Ctrl+Alt+Space"))
                                        .desired_width(140.0),
                                )
                                .on_hover_text(tr("Opens this window from anywhere, and closes it when it is in front. Leave it empty for none.", "어디서나 이 창을 열고, 창이 맨 앞에 있으면 닫습니다. 쓰지 않으려면 비워 두세요."));
                            main_hotkey_lost_focus = resp.lost_focus();
                            ui.end_row();
                        });
                    });
                    let errors = [
                        self.hotkey_text_error.as_ref().or(self.hotkey_error.as_ref()),
                        self.main_hotkey_text_error.as_ref().or(self.main_hotkey_error.as_ref()),
                    ];
                    for err in errors.into_iter().flatten() {
                        ui.colored_label(ui.visuals().error_fg_color, err);
                    }
                    ui.add_space(10.0);
                    self.web_search_settings(ui);
                }
            });
        self.show_settings = open;
        // However Settings closed (its button, Esc), the field went with it without losing focus.
        // So it does when another tab is chosen.
        let settings_closed = std::mem::replace(&mut self.settings_shown, open) && !open || self.settings_tab != tab_before;

        #[cfg(windows)]
        if let Some(on) = always_fast {
            self.set_always_fast(on, ctx);
        }

        #[cfg(windows)]
        if autostart_toggled {
            if let Err(e) = autostart::set_enabled(self.autostart) {
                self.set_status(trf!("Could not change the startup setting: {e}", "자동 실행 설정을 바꿀 수 없습니다: {e}"));
            }
            self.autostart = autostart::is_enabled();
        }

        if quick_toggled {
            // A half-typed hotkey gives way to the one that will actually be registered, so the
            // field never shows something other than what is in effect.
            if let Ok(hotkey) = Hotkey::parse(&self.hotkey_text) {
                self.hotkey = hotkey;
            }
            self.hotkey_text = self.hotkey.to_string();
            self.hotkey_text_error = None;
            self.hotkey_error = None;
            // The background thread starts with this one, or is about to go.
            self.apply_main_hotkey_text(false, true);
            self.main_hotkey_error = None;
            if self.quick_search {
                self.start_background(ctx);
            } else {
                self.background = None;
            }
        } else {
            self.apply_hotkey_text(hotkey_lost_focus, settings_closed);
            self.apply_main_hotkey_text(main_hotkey_lost_focus, settings_closed);
        }

        for (letter, on) in changed_drives {
            if on {
                self.excluded.remove(&letter);
                // Nothing followed the drive while it was left out: it can be another disk now.
                self.find_drives(false);
            } else {
                self.excluded.insert(letter);
                self.indexer.remove(letter);
                self.index = self.index.without_volume(letter);
                self.publish_index();
                self.submit_search();
            }
        }
        if clear_cache {
            match crate::index::remove_own_dir(&data_dir().join("index")) {
                Ok(()) => self.set_status(tr("Deleted cached indexes; they are rebuilt on the next re-index", "저장된 인덱스를 삭제했습니다. 다음에 인덱싱할 때 다시 만들어집니다")),
                Err(e) => self.set_status(trf!("Could not delete cache: {e}", "캐시를 삭제할 수 없습니다: {e}")),
            }
        }
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_help;
        egui::Window::new(tr("Search syntax & shortcuts", "검색 문법과 단축키"))
            .id(egui::Id::unique("help"))
            .open(&mut open)
            .collapsible(false)
            .fixed_size([560.0, 640.0_f32.min(ctx.content_rect().height() - 60.0)])
            .show(ctx, |ui| {
                // As wide as the window, so that the scroll bar is at its edge.
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    let rows: &[(&str, &str)] = &[
                        ("foo bar", tr("names containing foo and bar", "foo와 bar가 모두 들어 있는 이름")),
                        ("\"foo bar\"", tr("names containing the exact text foo bar", "foo bar가 그대로 들어 있는 이름")),
                        ("ㅂㅎㄱ   보허", tr("Korean initials or unfinished text, both find 보험금", "초성이나 입력 중인 글자. 둘 다 보험금을 찾음")),
                        ("!foo", tr("names not containing foo", "foo가 들어 있지 않은 이름")),
                        ("foo|bar", tr("names containing foo or bar", "foo나 bar가 들어 있는 이름")),
                        ("*.rs   a?c", tr("wildcards, matched against the whole name", "와일드카드. 이름 전체와 비교")),
                        ("src\\main", tr("a term with \\ or / matches the full path", "\\ 나 / 가 있으면 전체 경로와 비교")),
                        ("ext:pdf;docx", tr("file extension", "파일 확장자")),
                        ("file:   folder:", tr("only files / only folders (folder:src works too)", "파일만 / 폴더만 (folder:src처럼도 사용)")),
                        ("size:>100mb", tr("size; also >=, <, <=, 1mb..10mb, empty", "크기. >=, <, <=, 1mb..10mb, empty도 가능")),
                        ("dm:today", tr("modified: today, yesterday, 24h, 7d, 2w, 1y", "수정한 날: today(오늘), yesterday(어제), 24h, 7d, 2w, 1y")),
                        ("dm:2026-01-31", tr("modified that day; also >date, <date, a..b", "그날 수정함. >날짜, <날짜, a..b도 가능")),
                        ("regex:^a.*z$", tr("regular expression on the name", "이름에 정규식 적용")),
                        ("path:foo", tr("match this term against the full path", "이 단어를 전체 경로와 비교")),
                    ];
                    ui.strong(tr("Search", "검색"));
                    egui::Grid::new("syntax").striped(true).num_columns(2).show(ui, |ui| {
                        for (q, d) in rows {
                            ui.monospace(*q);
                            ui.label(*d);
                            ui.end_row();
                        }
                    });
                    ui.add_space(10.0);
                    ui.strong(tr("Keyboard", "키보드"));
                    let keys: &[(&str, &str)] = &[
                        ("⬆ ⬇  PgUp PgDn", tr("move the selection", "선택 이동")),
                        (tr("Enter / double-click", "Enter / 두 번 클릭"), tr("open", "열기")),
                        ("Ctrl+Enter", tr("show in folder", "폴더에서 보기")),
                        ("Alt+Enter", tr("properties", "속성")),
                        ("F4", tr("edit in the preview pane", "미리 보기 창에서 편집")),
                        ("Ctrl+S", tr("save the file being edited", "편집 중인 파일 저장")),
                        ("Ctrl+E", tr("open in the external editor", "외부 편집기로 열기")),
                        ("Ctrl+Shift+C", tr("copy full path", "전체 경로 복사")),
                        ("Ctrl+F", tr("focus the search box and select its text", "검색창으로 이동하고 검색어 선택")),
                        ("Esc", tr("close the window", "창 닫기")),
                        ("Tab", tr("switch between the search box and the results", "검색창과 결과 사이 이동")),
                        (tr("Shift+⬆ ⬇ / click", "Shift+⬆ ⬇ / 클릭"), tr("select several in a row", "이어진 여러 개 선택")),
                        (tr("Ctrl+click", "Ctrl+클릭"), tr("add to the selection or take out", "선택에 더하거나 빼기")),
                        #[cfg(windows)]
                        ("Del", tr("delete the selected results", "선택한 결과 삭제")),
                        #[cfg(windows)]
                        ("F2", tr("rename", "이름 바꾸기")),
                        ("F3", tr("toggle the preview pane", "미리 보기 창 켜기/끄기")),
                        ("F5", tr("re-index all drives", "모든 드라이브 다시 인덱싱")),
                    ];
                    egui::Grid::new("keys").striped(true).num_columns(2).show(ui, |ui| {
                        for (k, d) in keys {
                            ui.monospace(*k);
                            ui.label(*d);
                            ui.end_row();
                        }
                    });
                    // The hotkey and the bar exist on Windows only.
                    if cfg!(windows) {
                        ui.add_space(10.0);
                        ui.strong(tr("Quick search bar", "빠른 검색창"));
                        ui.label(trf!("{} opens it from anywhere (File > Settings to change or turn off).", "어디서나 {} 키로 엽니다. (파일 > 설정에서 변경하거나 끌 수 있음)", self.hotkey));
                        let bar_keys: &[(&str, &str)] = &[
                            ("Up / Down", tr("move the selection", "선택 이동")),
                            ("Enter", tr("open", "열기")),
                            ("Ctrl+Enter", tr("show in folder", "폴더에서 보기")),
                            ("Shift+Enter", tr("show all results in this window", "이 창에서 모든 결과 보기")),
                            ("Alt+Enter", tr("search the web for the text", "입력한 말을 웹에서 검색")),
                            ("Ctrl+Shift+C", tr("copy full path", "전체 경로 복사")),
                            ("Esc", tr("close the bar", "검색창 닫기")),
                        ];
                        egui::Grid::new("bar-keys").striped(true).num_columns(2).show(ui, |ui| {
                            for (k, d) in bar_keys {
                                ui.monospace(*k);
                                ui.label(*d);
                                ui.end_row();
                            }
                        });
                    }
                });
            });
        self.show_help = open;
    }
}

fn show_content(ui: &mut egui::Ui, content: &mut Content, icons: &Icons) {
    // Uploaded once; the texture is freed when the preview is replaced.
    if let Content::Image(image) = content
        && let Some(pixels) = image.pixels.take()
    {
        image.texture = Some(ui.ctx().load_texture("preview-image", pixels, egui::TextureOptions::LINEAR));
    }
    match &*content {
        Content::Text { text, truncated } => {
            if *truncated {
                ui.weak(tr("Showing the beginning of the file.", "파일의 앞부분만 표시합니다."));
            }
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                let mut view: &str = text;
                ui.add(
                    egui::TextEdit::multiline(&mut view)
                        .id(egui::Id::unique(PREVIEW_TEXT_ID))
                        .code_editor()
                        .desired_width(f32::INFINITY),
                );
            });
        }
        Content::Image(image) => {
            if let Some(texture) = &image.texture {
                egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                    ui.add(egui::Image::new(texture).max_size(ui.available_size()).maintain_aspect_ratio(true));
                });
            }
        }
        Content::Binary(dump) => {
            ui.weak(tr("Binary file", "바이너리 파일"));
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(dump).monospace()).extend());
            });
        }
        Content::Directory { entries, total } => {
            ui.weak(trf!("{} items", "{}개 항목", group_digits(*total)));
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for (is_dir, name) in entries {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
                        if ui.is_rect_visible(rect) {
                            icons.paint(ui.painter(), rect, (name.as_str(), *is_dir), || None, ui.visuals().text_color(), false);
                        }
                        ui.label(name);
                    });
                }
                if *total > entries.len() {
                    ui.weak(trf!("… {} more", "… 외 {}개", total - entries.len()));
                }
            });
        }
        Content::Message(msg) => {
            ui.weak(msg);
        }
    }
}

/// Which of the left-out `folders` contain `filter`, in any case.
fn left_out_matches(folders: &[String], filter: &str) -> Vec<usize> {
    let filter = fold_case(&native_separators(filter.trim())).into_owned();
    (0..folders.len()).filter(|&i| filter.is_empty() || fold_case(&folders[i]).contains(&filter)).collect()
}

/// The folder that is `hit`, or that `hit` is in, as one to leave out of the results. None in the
/// root of a drive.
fn folder_of(index: &Index, hit: Hit) -> Option<String> {
    let v = index.volume(hit.vol);
    let path = if v.entry(hit.idx).is_dir() { v.full_path(hit.idx) } else { v.parent_path(hit.idx) };
    // A name the setting cannot hold, such as one ending in a space, would come back as another.
    left_out_folder(&path).ok().filter(|folder| *folder == path)
}

/// Another volume took `drive`'s letter: its details replace the old volume's in `drives` (so a
/// later re-index is of the new volume), and the old volume's files leave the index, which is
/// returned.
fn replace_drive(drives: &mut [Drive], index: &Index, drive: Drive) -> Index {
    let letter = drive.letter;
    if let Some(d) = drives.iter_mut().find(|d| d.letter == letter) {
        *d = drive;
    }
    index.without_volume(letter)
}

/// The drives there are now, given those known before and those just found, and the letters of
/// the known ones that are gone. A letter that belongs to another disk now is one of these too,
/// so that nothing of the old disk is kept for the new one. A drive whose volume could not be
/// read just now stays as it was known.
fn refresh_drives(known: &[Drive], found: Vec<Drive>) -> (Vec<Drive>, Vec<char>) {
    let mut gone: Vec<char> = known.iter().map(|d| d.letter).filter(|&l| !found.iter().any(|d| d.letter == l)).collect();
    let drives = found
        .into_iter()
        .map(|drive| match known.iter().find(|k| k.letter == drive.letter) {
            Some(k) if k.volume_id != 0 && drive.volume_id == 0 => k.clone(),
            Some(k) if k.volume_id != 0 && k.volume_id != drive.volume_id => {
                gone.push(drive.letter);
                drive
            }
            _ => drive,
        })
        .collect();
    (drives, gone)
}

fn drive_chip(ui: &mut egui::Ui, s: &crate::indexer::VolumeStatus) {
    use std::sync::atomic::Ordering;
    let letter = volume_name(s.drive.letter);
    let progress = s.progress.load(Ordering::Relaxed);
    let total = s.total.load(Ordering::Relaxed);
    let (text, color, tip) = match &s.phase {
        Phase::Waiting => (format!("{letter} …"), None, tr("Waiting", "대기 중").to_string()),
        Phase::Indexing(Source::Mft) => {
            let pct = (progress * 100).checked_div(total).unwrap_or(0);
            (format!("{letter} {pct}%"), None, tr("Reading the NTFS master file table", "NTFS 마스터 파일 테이블을 읽는 중").to_string())
        }
        Phase::Indexing(Source::Walk) => (
            format!("{letter} {}", group_digits(progress)),
            None,
            if cfg!(windows) { tr("Scanning folders (run as administrator for much faster indexing)", "폴더를 검사하는 중 (관리자 권한으로 실행하면 훨씬 빠름)") } else { tr("Scanning folders", "폴더를 검사하는 중") }.to_string(),
        ),
        Phase::Ready => {
            let mut tip = trf!("{} entries", "{}개 항목", group_digits(s.entries));
            if let Some(src) = s.source {
                tip.push_str(&format!(" · {}", src.label()));
            }
            if let Some(at) = s.built_at {
                tip.push_str(&trf!(" · indexed {}", " · {} 인덱싱", ago(at)));
            }
            if let Some(t) = s.build_time {
                tip.push_str(&trf!(" in {:.1} s", " ({:.1}초 걸림)", t.as_secs_f64()));
            }
            if s.refreshing {
                tip.push_str(tr(" · refreshing now", " · 지금 새로 고치는 중"));
            }
            if s.watching {
                tip.push_str(tr(
                    "\nNew, changed and deleted files are picked up as they happen",
                    "\n새로 만들거나 변경, 삭제한 파일이 바로 반영됩니다",
                ));
                if let Some(at) = s.updated_at {
                    tip.push_str(&trf!(" (last update {})", " (마지막 반영: {})", ago(at)));
                }
            } else if let Some(err) = &s.watch_error {
                tip.push_str(&trf!("\nChanges are not followed right now ({err}); Something keeps trying", "\n지금은 변경 내용을 따라가지 못합니다 ({err}). 계속 다시 시도합니다"));
            }
            if s.skipped > 0 {
                tip.push_str(&trf!("\n{} items could not be read and are missing", "\n{}개 항목은 읽을 수 없어 빠졌습니다", group_digits(s.skipped)));
            }
            if s.not_followed > 0 {
                tip.push_str(&trf!(
                    "\n{} folders (links, mounted drives, system folders, repeated paths) were not entered", "\n폴더 {}개(링크, 연결된 드라이브, 시스템 폴더, 중복 경로)는 들어가지 않았습니다",
                    group_digits(s.not_followed)
                ));
            }
            if let Some(err) = &s.cache_error {
                tip.push_str(&trf!("\nThe index could not be cached: {err}", "\n인덱스를 저장할 수 없습니다: {err}"));
            }
            if let Some(err) = s.refresh_error.as_ref().filter(|_| !s.refreshing) {
                tip.push_str(&trf!("\nRe-indexing failed, so these results may be out of date: {err}", "\n다시 인덱싱하지 못해 결과가 최신이 아닐 수 있습니다: {err}"));
                (format!("{letter} ⚠"), Some(ui.visuals().warn_fg_color), tip)
            } else {
                let mark = if s.refreshing { "⟳" } else { "✔" };
                (format!("{letter} {mark}"), Some(Color32::from_rgb(90, 170, 90)), tip)
            }
        }
        Phase::Failed(err) => (format!("{letter} ✖"), Some(ui.visuals().error_fg_color), trf!("Indexing failed: {err}", "인덱싱 실패: {err}")),
    };
    let mut rt = RichText::new(text).small();
    if let Some(c) = color {
        rt = rt.color(c);
    }
    ui.label(rt).on_hover_text(tip);
    if matches!(s.phase, Phase::Indexing(_)) || s.refreshing {
        ui.spinner();
    }
}

fn ago(t: SystemTime) -> String {
    let secs = t.elapsed().unwrap_or_default().as_secs();
    match secs {
        0..=59 => tr("just now", "방금").into(),
        60..=3599 => trf!("{} min ago", "{}분 전", secs / 60),
        3600..=86_399 => trf!("{} h ago", "{}시간 전", secs / 3600),
        _ => trf!("{} days ago", "{}일 전", secs / 86_400),
    }
}

fn encode_theme(theme: egui::ThemePreference) -> &'static str {
    match theme {
        egui::ThemePreference::System => "system",
        egui::ThemePreference::Light => "light",
        egui::ThemePreference::Dark => "dark",
    }
}

fn decode_theme(s: &str) -> egui::ThemePreference {
    match s {
        "light" => egui::ThemePreference::Light,
        "dark" => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    }
}

fn encode_sort(s: Sort) -> String {
    let key = match s.key {
        SortKey::Name => "name",
        SortKey::Path => "path",
        SortKey::Size => "size",
        SortKey::Modified => "modified",
    };
    format!("{key}:{}", if s.descending { "desc" } else { "asc" })
}

fn decode_sort(s: &str) -> Sort {
    let (key, dir) = s.split_once(':').unwrap_or((s, "asc"));
    let key = match key {
        "path" => SortKey::Path,
        "size" => SortKey::Size,
        "modified" => SortKey::Modified,
        _ => SortKey::Name,
    };
    Sort { key, descending: dir == "desc", ..Sort::default() }
}

impl eframe::App for SomethingApp {
    /// Also runs while the window is hidden, when `ui` does not: everything that has to keep going
    /// then (the tray icon, indexing for the bar, closing) belongs here.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.window_visible = self.on_screen(ctx);
        self.indexer.pace.set_visible(self.window_visible || self.bar_signals.is_shown());
        // Hidden by now, so nothing flashes up when the window may be drawn again.
        #[cfg(windows)]
        if !self.start_hidden && ctx.input(|i| i.viewport().visible()) == Some(false) {
            self.cloak = None;
        }
        if !memory::refill() {
            // Tried again until there is memory for it.
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        self.continue_hiding(ctx);
        self.handle_close_request(ctx);
        self.poll_background(ctx);
        self.poll();
        self.poll_save(ctx);
        self.poll_helper_start();
        self.poll_updates();
        #[cfg(windows)]
        self.poll_always_fast(ctx);
        self.poll_drives();
        self.poll_shell(ctx);
        self.handle_session_end(ctx);
        self.update_session_end();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        if self.background.is_some() {
            quick_bar::register(&ctx, &self.quick_bar);
        }
        // Whatever has the focus and also with a dialog open, like the menu item it replaces.
        if cfg!(target_os = "macos") && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Q)) {
            self.quit(&ctx);
        }
        let asking = self.pending.is_some() || self.editor_confirm.is_some() || self.close_notice;
        #[cfg(windows)]
        let asking = asking || self.renaming.is_some();
        let key_action = if asking { None } else { self.handle_keys(&ctx) };
        self.poll();
        if self.indexer.is_busy() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui, &ctx));
        egui::Panel::top("search").show(ui, |ui| self.search_bar(ui));
        if let Some(a) = key_action {
            self.run_key_action(a, &ctx);
        }
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui, &ctx));
        if self.show_preview {
            egui::Panel::right("preview")
                .resizable(true)
                .default_size(420.0)
                .min_size(240.0)
                .show(ui, |ui| self.preview_panel(ui, &ctx));
        }
        egui::CentralPanel::default().show(ui, |ui| self.results_table(ui, &ctx));
        // Like the Save button: nothing to write without changes, so no backup and rewrite.
        if std::mem::take(&mut self.save_shortcut) && self.saving.is_none() && self.preview.as_ref().is_some_and(|p| p.editing && p.dirty) {
            self.save_edit(false, None, &ctx);
        }

        self.settings_window(&ctx);
        self.help_window(&ctx);
        self.unsaved_modal(&ctx);
        self.editor_confirm_modal(&ctx);
        self.close_notice_modal(&ctx);
        #[cfg(windows)]
        self.rename_modal(&ctx);
        self.was_typing_in = typing_in(&ctx);
        #[cfg(windows)]
        if std::mem::take(&mut self.start_hidden) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        self.finish_hiding(&ctx);
        // Windows can ask before the next pass, right after the first character typed.
        self.update_session_end();
    }

    /// Also called with the input of the quick search bar.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        if self.hiding.is_some() && input.viewport_id == egui::ViewportId::ROOT {
            drop_typing(input);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(KEY_EDITOR, editor_to_save(&self.editor, &actions::default_editor()).to_string());
        storage.set_string(KEY_LANGUAGE, self.language.key().into());
        storage.set_string(KEY_THEME, encode_theme(self.theme).into());
        storage.set_string(KEY_ALWAYS_FAST, if self.always_fast { "1" } else { "0" }.into());
        storage.set_string(KEY_ICONS, self.icons.style().key().into());
        storage.set_string(KEY_EXCLUDED, self.excluded.iter().collect());
        storage.set_string(KEY_LEFT_OUT, self.index.left_out.join("\n"));
        storage.set_string(KEY_MAX_AGE, self.max_age_minutes.to_string());
        storage.set_string(KEY_PREVIEW, if self.show_preview { "1" } else { "0" }.into());
        let options = options_to_save(self.options, self.options_before_bar);
        let mut flags = String::new();
        if options.match_case {
            flags.push('c');
        }
        if options.match_path {
            flags.push('p');
        }
        if options.regex {
            flags.push('r');
        }
        storage.set_string(KEY_OPTIONS, flags);
        storage.set_string(KEY_SORT, encode_sort(self.sort));
        storage.set_string(KEY_FOLDERS_LAST, if self.sort.folders_last { "1" } else { "0" }.into());
        storage.set_string(KEY_QUICK_SEARCH, if self.quick_search { "1" } else { "0" }.into());
        // Not the field's text, which may be half-typed.
        storage.set_string(KEY_HOTKEY, self.hotkey.to_string());
        storage.set_string(KEY_ENGINES, self.engines.own_to_save());
        storage.set_string(KEY_ENGINE, self.engines.chosen_to_save());
        storage.set_string(KEY_CHECK_UPDATES, if self.check_updates { "1" } else { "0" }.into());
        storage.set_string(KEY_SUGGEST, if self.suggest { "1" } else { "0" }.into());
        storage.set_string(KEY_MAIN_HOTKEY, self.main_hotkey.map(|h| h.to_string()).unwrap_or_default());
        storage.set_string(KEY_CLOSE_NOTICE_SHOWN, if self.close_notice_shown { "1" } else { "0" }.into());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Asks the background thread to remove the tray icon; main waits briefly for it to finish.
        self.background = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_are_stored_and_read_back() {
        for theme in [egui::ThemePreference::System, egui::ThemePreference::Light, egui::ThemePreference::Dark] {
            assert_eq!(decode_theme(encode_theme(theme)), theme);
        }
        assert_eq!(decode_theme("?"), egui::ThemePreference::System);
    }

    /// A disk that took a drive's letter: the old disk's files stayed searchable, and a later
    /// re-index (F5, excluding and including the drive) used the old disk's serial.
    #[test]
    fn a_replaced_drive_drops_the_old_volume() {
        let drive = |letter, volume_id| Drive { letter, filesystem: "NTFS".into(), label: String::new(), volume_id };
        let mut drives = vec![drive('C', 1), drive('D', 5)];
        let mut d = crate::index::tests::sample();
        d.letter = 'D';
        let index = Index::default().with_volume(Arc::new(crate::index::tests::sample())).with_volume(Arc::new(d));
        let index = replace_drive(&mut drives, &index, drive('C', 2));
        assert_eq!(drives, [drive('C', 2), drive('D', 5)]);
        assert_eq!(index.volumes.iter().map(|v| v.letter).collect::<Vec<_>>(), ['D']);
    }

    #[test]
    fn a_new_version_is_offered_and_only_an_asked_check_is_answered() {
        let mut app = app_showing(&[], "");
        let (tx, checker) = update::Checker::answering();
        app.checker = Some(checker);
        let mut after = |asked, newer: Result<Option<&str>, &str>| {
            let newer = newer.map(|v| v.map(Release::test)).map_err(std::io::Error::other);
            tx.send(update::Checked { asked, newer }).unwrap();
            app.status = None;
            app.poll_updates();
            (app.newer.as_ref().map(|r| r.version.to_string()), app.status.as_ref().map(|(text, _)| text.clone()))
        };
        assert_eq!(after(false, Err("offline")), (None, None));
        assert!(after(true, Err("offline")).1.unwrap().contains("offline"));
        assert_eq!(after(false, Ok(None)), (None, None));
        assert!(after(true, Ok(None)).1.unwrap().contains(update::VERSION));
        assert_eq!(after(false, Ok(Some("99.1.2"))), (Some("99.1.2".into()), None));
        assert_eq!(after(false, Err("offline")).0.unwrap(), "99.1.2", "what was found stays");
        assert!(after(true, Ok(Some("99.1.3"))).1.unwrap().contains("99.1.3"));
    }

    /// The app without drives, showing the results of `query` on an index with these files in `C:\`.
    fn app_showing(files: &[&str], query: &str) -> SomethingApp {
        let mut app = SomethingApp::with_drives(&eframe::CreationContext::_new_kittest(egui::Context::default()), Vec::new());
        app.query = query.into();
        update_index(&mut app, files);
        app
    }

    /// An index with only these files arrives, and the search has run on it.
    fn update_index(app: &mut SomethingApp, files: &[&str]) {
        let mut b = crate::index::VolumeBuilder::new('C');
        for (size, name) in files.iter().enumerate() {
            b.push(name, 0, 0, size as u64, 0);
        }
        app.index = Index::default().with_volume(Arc::new(b.finish(Source::Walk, Duration::ZERO).unwrap()));
        search(app);
    }

    fn search(app: &mut SomethingApp) {
        app.submit_search();
        let start = Instant::now();
        while app.needs_search || app.searching {
            app.poll();
            assert!(start.elapsed() < Duration::from_secs(10), "the search never answered");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn selected_name(app: &SomethingApp) -> Option<&str> {
        app.selected.map(|hit| app.shown.volume(hit.vol).name(hit.idx))
    }

    #[test]
    fn a_folder_left_out_in_settings_leaves_the_results_at_once() {
        let mut app = app_showing(&["a1.txt"], "a");
        let mut b = crate::index::VolumeBuilder::new('C');
        let dir = b.push("Cache", 0, crate::index::ATTR_DIRECTORY, 0, 0);
        b.push("a1.txt", dir, 0, 0, 0);
        b.push("a2.txt", 0, 0, 0, 0);
        let volume = Arc::new(b.finish(Source::Walk, Duration::ZERO).unwrap());
        app.index = app.index.with_volume(Arc::clone(&volume));
        search(&mut app);
        assert_eq!(app.hits.len(), 3);

        app.new_left_out = "cache".into();
        app.add_left_out();
        search(&mut app);
        assert_eq!((app.hits.len(), app.new_left_out.as_str()), (1, ""));
        app.new_left_out = "CACHE".into();
        app.add_left_out();
        assert_eq!(*app.index.left_out, ["cache".to_string()], "it is there already");
        app.new_left_out = "a/b".into();
        app.add_left_out();
        assert!(app.new_left_out_error.is_some() && app.new_left_out == "a/b");

        // The same from the dialog, which keeps what is typed in the field.
        #[cfg(windows)]
        {
            let mut pick = |answer| {
                let (tx, picked) = std::sync::mpsc::channel();
                app.picking_left_out = Some(picked);
                app.poll_left_out_dialog();
                assert!(app.picking_left_out.is_some(), "the dialog is still open");
                tx.send(answer).unwrap();
                app.poll_left_out_dialog();
                assert!(app.picking_left_out.is_none());
                (app.index.left_out.to_vec(), app.new_left_out_error.is_some())
            };
            let folders = |all: &[&str]| all.iter().map(|f| f.to_string()).collect::<Vec<_>>();
            assert_eq!(pick(Ok(Some(r"C:\Docs".into()))), (folders(&["cache", r"C:\Docs"]), false));
            assert_eq!(pick(Ok(Some(r"D:\".into()))), (folders(&["cache", r"C:\Docs"]), true));
            assert_eq!(pick(Ok(None)).0.len(), 2);
            assert_eq!(app.new_left_out, "a/b");
        }

        // From the menu of a result: its folder, or the folder it is.
        app.set_left_out(Vec::new());
        search(&mut app);
        let ctx = egui::Context::default();
        let row_of = |app: &SomethingApp, path: &str| (0..app.hits.len()).find(|&row| app.path_in(row) == crate::util::native(path)).unwrap();
        for path in [r"C:\Cache\a1.txt", r"C:\Cache"] {
            let row = row_of(&app, path);
            app.request_select(row);
            app.run_action(RowAction::LeaveOut, &ctx);
            assert_eq!(*app.index.left_out, [crate::util::native(r"C:\Cache")], "{path}");
            search(&mut app);
            assert_eq!(app.hits.len(), 1);
            app.set_left_out(Vec::new());
            search(&mut app);
        }
        // The list in Settings, narrowed.
        let folders = [crate::util::native(r"C:\Work\Old"), "old".into(), "Cache".into()];
        assert_eq!(left_out_matches(&folders, ""), [0, 1, 2]);
        assert_eq!(left_out_matches(&folders, " OLD "), [0, 1]);
        assert_eq!(left_out_matches(&folders, "work/old"), [0]);
        assert!(left_out_matches(&folders, "none").is_empty());
        // Not the whole drive.
        let row = row_of(&app, r"C:\a2.txt");
        assert_eq!(folder_of(&app.shown, app.hits[row]), None);
        app.set_left_out(vec!["cache".into()]);

        // Also of a drive that is indexed again.
        app.index = app.index.without_volume('C').with_volume(volume);
        search(&mut app);
        assert_eq!(app.hits.len(), 1);
        app.set_left_out(Vec::new());
        search(&mut app);
        assert_eq!(app.hits.len(), 3);
    }

    /// Enter just after a live update had removed the selected file opened the first result.
    #[test]
    fn a_key_for_an_item_that_has_just_gone_does_nothing() {
        let ctx = egui::Context::default();
        let mut app = app_showing(&["a1.txt", "a2.txt", "a3.txt"], "a");
        app.request_select(1);
        update_index(&mut app, &["a0.txt", "a1.txt", "a2.txt", "a3.txt"]);
        assert_eq!((app.selected_row, selected_name(&app)), (Some(2), Some("a2.txt")));

        update_index(&mut app, &["a1.txt", "a3.txt"]);
        assert_eq!(app.selected_row, None);
        // Later updates do not forget it.
        update_index(&mut app, &["a1.txt", "a3.txt", "a4.txt"]);
        app.run_key_action(RowAction::Open, &ctx);
        assert_eq!(app.selected_row, None);
        assert!(app.status.is_some());
    }

    /// The search thread finds the row of the item selected when the search started; the user can
    /// select another one before the results come.
    #[test]
    fn a_selection_made_during_a_search_is_kept() {
        let mut app = app_showing(&["a1.txt", "a2.txt", "a3.txt"], "a");
        app.request_select(0);
        app.sort = Sort { key: SortKey::Size, descending: true, ..Sort::default() };
        app.submit_search();
        app.poll();
        assert!(app.searching);
        app.request_select(1);
        while app.searching {
            app.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        // Largest first: a3, a2, a1.
        assert_eq!((app.selected_row, selected_name(&app)), (Some(1), Some("a2.txt")));
        app.request_select(2);
        assert_eq!(selected_name(&app), Some("a1.txt"));
    }

    /// Typing something else starts over: Enter opens the first result, wherever the selection was.
    #[test]
    fn a_selection_left_behind_by_a_new_query_is_not_missed() {
        let mut app = app_showing(&["a1.txt", "b1.txt"], "a");
        app.request_select(0);
        app.query = "b".into();
        search(&mut app);
        assert_eq!(app.selected_row, None);
        assert!(!app.selection_lost);
    }

    /// A failure to open a result from quick search is reported in the main window, which is often
    /// hidden then: the message had expired by the time the window was shown.
    #[test]
    fn a_status_message_waits_for_a_window_to_show_it() {
        let ctx = egui::Context::default();
        let mut app = app_showing(&[], "");
        app.set_status("Failed");
        let since = |app: &mut SomethingApp, visible| {
            app.window_visible = visible;
            let mut output = ctx.run_ui(Default::default(), |ui| app.status_bar(ui, &ctx));
            output.textures_delta.clear();
            app.status.as_ref().and_then(|(_, since)| *since)
        };
        assert_eq!(since(&mut app, false), None);
        let first_shown = since(&mut app, true);
        assert!(first_shown.is_some());
        assert_eq!(since(&mut app, true), first_shown);
    }

    /// "Reload from disk" on an edit whose file was no longer in the results emptied the pane.
    #[test]
    fn a_reloaded_file_that_left_the_results_stays_in_the_pane() {
        let mut app = app_showing(&["a1.txt", "a2.txt"], "a");
        app.request_select(0);
        let path = app.preview_request.clone().expect("the preview is being read");
        let wait_for_preview = |app: &mut SomethingApp| {
            let start = Instant::now();
            while app.preview.is_none() {
                app.poll();
                assert!(start.elapsed() < Duration::from_secs(10), "the preview never came");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        wait_for_preview(&mut app);
        assert_eq!(app.detached_file(), None);
        if let Some(p) = app.preview.as_mut() {
            (p.editing, p.dirty) = (true, true);
        }
        update_index(&mut app, &["a2.txt"]);
        assert_eq!(app.detached_file().as_ref(), Some(&path));

        app.request_preview(path.clone(), false);
        assert_eq!(app.detached_file().as_ref(), Some(&path), "while it is read");
        wait_for_preview(&mut app);
        update_index(&mut app, &["a2.txt", "a3.txt"]);
        assert_eq!(app.detached_file().as_ref(), Some(&path));
    }

    /// F5 compared only the letters, so the old disk's files stayed in the results and its status
    /// passed for the new disk's.
    #[test]
    fn a_swapped_disk_is_gone_and_new() {
        let drive = |letter, volume_id| Drive { letter, filesystem: "NTFS".into(), label: String::new(), volume_id };
        let known = [drive('C', 1), drive('D', 5), drive('E', 6), drive('F', 0)];
        // C is the same, D another disk, E gone, F readable for the first time and G attached.
        let found = vec![drive('C', 1), drive('D', 7), drive('F', 8), drive('G', 9)];
        let (drives, gone) = refresh_drives(&known, found.clone());
        assert_eq!(drives, found);
        assert_eq!(gone, ['E', 'D']);
    }

    /// The drives found in the background are taken over once they arrive; F5 pressed again until
    /// then starts nothing new.
    #[test]
    fn drives_found_in_the_background_replace_the_known_ones() {
        let drive = |volume_id| Drive { letter: 'C', filesystem: "NTFS".into(), label: String::new(), volume_id };
        let mut app = app_showing(&["a.txt"], "");
        app.drives = vec![drive(1)];
        // Left out, so that the test indexes nothing.
        app.excluded.insert('C');
        let (tx, found) = std::sync::mpsc::channel();
        app.drive_search = Some(DriveSearch { found, reindex: false });
        app.rescan();
        app.poll_drives();
        assert!(app.drive_search.as_ref().is_some_and(|search| search.reindex));
        assert_eq!(app.index.volumes.len(), 1, "nothing was found yet");

        tx.send(vec![drive(2)]).unwrap();
        app.poll_drives();
        assert!(app.drive_search.is_none());
        assert_eq!(app.drives, [drive(2)]);
        assert!(app.index.volumes.is_empty(), "the files of the old disk");
    }

    /// Forgetting the disk's serial would hide that another disk takes its place later.
    #[test]
    fn a_disk_that_cannot_be_read_for_now_stays_known() {
        let known = [Drive { letter: 'D', filesystem: "NTFS".into(), label: "Data".into(), volume_id: 5 }];
        let unread = Drive { letter: 'D', filesystem: String::new(), label: String::new(), volume_id: 0 };
        assert_eq!(refresh_drives(&known, vec![unread]), (known.to_vec(), vec![]));
    }

    /// A live update that moved the rows used to make the open context menu act on the item that
    /// had taken the row it was opened on.
    #[test]
    fn a_menu_command_goes_to_the_item_the_menu_was_opened_on() {
        let index = Index::default().with_volume(Arc::new(crate::index::tests::sample()));
        let hits: Vec<Hit> = index.volumes[0].by_name.iter().map(|&idx| Hit { vol: 0, idx }).collect();
        let item = Item::of(&index, hits[1]);
        assert_eq!(locate(&index, &hits, Sort::default(), &item, 1), Some(1));
        assert_eq!(locate(&index, &hits[1..], Sort::default(), &item, 1), Some(0));
        assert_eq!(locate(&index, &hits[2..], Sort::default(), &item, 1), None);
    }

    #[test]
    fn the_notice_comes_once_before_the_first_hide() {
        assert_eq!(close_step(true, false, false, true), CloseStep::NoticeThenHide);
        assert_eq!(close_step(true, false, true, true), CloseStep::Hide);
    }

    #[test]
    fn exiting_never_stops_for_the_notice() {
        assert_eq!(close_step(true, true, false, true), CloseStep::Exit);
        assert_eq!(close_step(false, false, false, true), CloseStep::Exit);
    }

    /// An outside close of a hidden window must not use up the notice where nobody can see it.
    #[test]
    fn a_hidden_window_does_not_use_up_the_notice() {
        assert_eq!(close_step(true, false, false, false), CloseStep::Hide);
    }

    #[test]
    fn an_unchanged_working_hotkey_is_not_registered_again() {
        let alt_space = Hotkey::parse("Alt+Space").unwrap();
        assert_eq!(hotkey_edit("alt+space", alt_space, true, true, false), HotkeyEdit::Keep);
        assert_eq!(hotkey_edit("Alt+Space", alt_space, true, false, true), HotkeyEdit::Keep);
    }

    #[test]
    fn a_hotkey_that_failed_is_registered_again() {
        let alt_space = Hotkey::parse("Alt+Space").unwrap();
        assert_eq!(hotkey_edit("Alt+Space", alt_space, false, true, false), HotkeyEdit::Apply(alt_space));
        // Not each time Settings closes, though, only when the user leaves the field with it.
        assert_eq!(hotkey_edit("Alt+Space", alt_space, false, false, true), HotkeyEdit::Keep);
    }

    #[test]
    fn a_new_hotkey_is_registered_and_a_wrong_one_explained() {
        let alt_space = Hotkey::parse("Alt+Space").unwrap();
        let ctrl_k = Hotkey::parse("Ctrl+K").unwrap();
        assert_eq!(hotkey_edit("Ctrl+K", alt_space, true, true, false), HotkeyEdit::Apply(ctrl_k));
        assert!(matches!(hotkey_edit("Ctrl+", alt_space, true, true, false), HotkeyEdit::Invalid(_)));
    }

    #[test]
    fn the_hotkey_waits_while_it_is_typed() {
        let alt_space = Hotkey::parse("Alt+Space").unwrap();
        assert_eq!(hotkey_edit("Ctrl+K", alt_space, true, false, false), HotkeyEdit::Wait);
    }

    /// Closing Settings with the caret still in the field never produces a lost focus.
    #[test]
    fn closing_settings_registers_the_typed_hotkey() {
        let alt_space = Hotkey::parse("Alt+Space").unwrap();
        let ctrl_k = Hotkey::parse("Ctrl+K").unwrap();
        assert_eq!(hotkey_edit("Ctrl+K", alt_space, true, false, true), HotkeyEdit::Apply(ctrl_k));
    }

    #[test]
    fn closing_settings_on_a_half_typed_hotkey_shows_the_one_in_effect() {
        let alt_space = Hotkey::parse("Alt+Space").unwrap();
        assert_eq!(hotkey_edit("Ctrl+", alt_space, true, false, true), HotkeyEdit::Keep);
        assert_eq!(hotkey_edit("Ctrl+", alt_space, false, false, true), HotkeyEdit::Keep);
    }

    #[test]
    fn the_main_window_hotkey_is_optional_and_not_the_one_of_the_bar() {
        let bar = Hotkey::parse("Alt+Space").unwrap();
        let ctrl_k = Hotkey::parse("Ctrl+K").unwrap();
        let left = |text, in_effect| main_hotkey_edit(text, in_effect, bar, true, true, false);
        assert_eq!(left("", None), HotkeyEdit::Keep);
        assert_eq!(left("Ctrl+K", None), HotkeyEdit::Apply(ctrl_k));
        assert_eq!(left("ctrl+k", Some(ctrl_k)), HotkeyEdit::Keep);
        assert_eq!(left(" ", Some(ctrl_k)), HotkeyEdit::Clear);
        assert!(matches!(left("Ctrl+", None), HotkeyEdit::Invalid(_)));
        assert!(matches!(left("Alt+Space", Some(ctrl_k)), HotkeyEdit::Invalid(_)));
        assert_eq!(main_hotkey_edit("Ctrl+K", None, bar, true, false, false), HotkeyEdit::Wait);
        assert_eq!(main_hotkey_edit("Alt+Space", None, bar, true, false, true), HotkeyEdit::Keep);
        assert_eq!(main_hotkey_edit("Ctrl+", None, bar, true, false, true), HotkeyEdit::Keep);
    }

    /// `Shift+Enter` from the bar used to overwrite the saved options with the defaults.
    #[test]
    fn a_query_from_the_bar_does_not_replace_the_saved_options() {
        let own = SearchOptions { regex: true, match_case: true, ..Default::default() };
        assert_eq!(options_to_save(SearchOptions::default(), Some(own)), own);
        assert_eq!(options_to_save(own, None), own);
    }

    /// The default used to be stored as if it had been chosen, so `EDITOR` and the like were
    /// never looked at again after the first run.
    #[test]
    fn a_default_editor_is_not_remembered_as_chosen() {
        let some = |s: &str| Some(s.to_string());
        assert_eq!(editor_to_save("code -n", "code -n"), "");
        assert_eq!(editor_to_save("notepad++", "code -n"), "notepad++");
        assert_eq!(chosen_editor(some(""), None), None);
        // Stored by 0.1.0.
        assert_eq!(chosen_editor(None, some(actions::FALLBACK_EDITOR)), None);
        assert_eq!(chosen_editor(None, some("code")), some("code"));
        // The user prefers the platform's editor to the one in the environment.
        assert_eq!(chosen_editor(some(actions::FALLBACK_EDITOR), some("code")), some(actions::FALLBACK_EDITOR));
        assert_eq!(chosen_editor(some(""), some("code")), None);
    }

    #[test]
    fn options_chosen_after_a_query_from_the_bar_are_saved() {
        let own = SearchOptions { regex: true, ..Default::default() };
        let chosen = SearchOptions { match_path: true, ..Default::default() };
        assert_eq!(options_to_save(chosen, Some(own)), chosen);
    }

    /// Moves the mouse to `pos` and clicks there, on a 1200 x 800 screen showing only `add`.
    fn click(ctx: &egui::Context, pos: egui::Pos2, mut add: impl FnMut(&mut egui::Ui)) {
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for events in [vec![], vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)]] {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
            let mut output = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, &mut add);
            output.textures_delta.clear();
        }
    }

    /// Only the text of a header used to sort.
    #[test]
    fn a_click_beside_the_text_of_a_column_header_sorts() {
        let mut app = app_showing(&["a1.txt", "a2.txt"], "a");
        let ctx = egui::Context::default();
        for (x, key, descending) in [
            (250.0, SortKey::Name, true),
            (650.0, SortKey::Path, false),
            (725.0, SortKey::Size, true),
            (725.0, SortKey::Size, false),
            (1100.0, SortKey::Modified, true),
        ] {
            click(&ctx, egui::pos2(x, 14.0), |ui| app.results_table(ui, &ctx));
            assert_eq!((app.sort.key, app.sort.descending), (key, descending), "click at {x}");
        }
    }

    #[test]
    fn the_folder_toggle_searches_again_without_folder_sizes() {
        let mut app = app_showing(&["a1.txt", "a2.txt"], "a");
        let ctx = egui::Context::default();
        // Leftmost of the toggles, which end at the right edge.
        let mut x = 1195.0;
        while !app.sort.folders_last {
            assert!(x > 900.0, "no toggle found");
            click(&ctx, egui::pos2(x, 21.0), |ui| app.search_bar(ui));
            x -= 10.0;
        }
        search(&mut app);
        assert!(app.answered.sort.folders_last);
    }

    #[test]
    fn the_main_hotkey_closes_only_a_window_in_front() {
        let mut app = app_showing(&["a1.txt"], "a");
        let ctx = egui::Context::default();
        let mut commands = |focused, minimized| {
            let mut input = egui::RawInput::default();
            let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            (window.focused, window.minimized) = (Some(focused), Some(minimized));
            let mut output = ctx.run_ui(input, |_| app.toggle_main(&ctx));
            output.textures_delta.clear();
            output.viewport_output[&egui::ViewportId::ROOT].commands.clone()
        };
        let in_front = commands(true, false);
        assert!(in_front.contains(&egui::ViewportCommand::Close), "{in_front:?}");
        assert!(!in_front.contains(&egui::ViewportCommand::Focus), "{in_front:?}");
        for (focused, minimized) in [(false, false), (false, true), (true, true)] {
            let commands = commands(focused, minimized);
            assert!(commands.contains(&egui::ViewportCommand::Focus), "{commands:?}");
            assert!(!commands.contains(&egui::ViewportCommand::Close), "{commands:?}");
        }
    }

    #[test]
    fn a_closed_window_comes_back_with_an_empty_search() {
        let mut app = app_showing(&["a1.txt", "b1.txt"], "a");
        let ctx = egui::Context::default();
        app.request_select(0);
        assert_eq!((app.hits.len(), app.selected_row), (1, Some(0)));

        let hides = |app: &mut SomethingApp, step: fn(&mut SomethingApp, &egui::Context)| {
            let mut output = ctx.run_ui(Default::default(), |_| step(app, &ctx));
            output.textures_delta.clear();
            output.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Visible(false))
        };
        // The frame painted while the window leaves the screen still has the old search.
        assert!(!hides(&mut app, |app, ctx| {
            app.hide_window(ctx);
            app.finish_hiding(ctx);
        }));
        assert_eq!((app.query.as_str(), app.hits.len()), ("a", 1));
        // Then it is emptied, and hides once the whole list can be painted.
        assert!(!hides(&mut app, |app, ctx| {
            app.continue_hiding(ctx);
            app.finish_hiding(ctx);
        }));
        let start = Instant::now();
        while app.searching {
            app.poll();
            assert!(start.elapsed() < Duration::from_secs(10), "the search never answered");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!((app.query.as_str(), app.hits.len(), app.selected_row), ("", 2, None));
        assert!(app.preview.is_none() && app.preview_request.is_none());
        assert!(hides(&mut app, |app, ctx| app.finish_hiding(ctx)));
        assert_eq!(app.hiding, Some(Hiding::Hidden));
        app.window_visible = false;
        app.continue_hiding(&ctx);
        assert_eq!(app.hiding, None);
    }

    /// The syllable being typed came back into the emptied search box when the window hid.
    #[test]
    fn typing_does_not_reach_a_window_being_hidden() {
        let ime = |text: &str| egui::Event::Ime(egui::ImeEvent::Commit(text.into()));
        let released = egui::Event::Key { key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
        let mut input = press(Key::A);
        input.events.extend([ime("카"), egui::Event::Text("a".into()), released.clone()]);
        drop_typing(&mut input);
        assert_eq!(input.events, [released]);
    }

    /// Nothing could be typed into the bar once the main window had been closed.
    #[test]
    fn typing_reaches_the_quick_search_bar_while_the_main_window_is_hidden() {
        let mut app = app_showing(&["a1.txt"], "");
        let ctx = egui::Context::default();
        app.hiding = Some(Hiding::Hidden);
        let mut typed_into = |viewport_id| {
            let mut input = egui::RawInput { viewport_id, events: vec![egui::Event::Text("a".into())], ..Default::default() };
            eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
            input.events.len()
        };
        assert_eq!(typed_into(quick_bar::viewport_id()), 1);
        assert_eq!(typed_into(egui::ViewportId::ROOT), 0);
    }

    #[test]
    fn a_window_wanted_again_while_it_hides_is_empty_and_stays() {
        let mut app = app_showing(&["a1.txt", "b1.txt"], "a");
        let ctx = egui::Context::default();
        app.hide_window(&ctx);
        app.show_main(&ctx);
        assert_eq!((app.query.as_str(), app.hiding), ("", None));
        // Minimized, there is no frame to wait for.
        app.query = "a".into();
        app.window_visible = false;
        app.hide_window(&ctx);
        assert_eq!((app.query.as_str(), app.hiding), ("", Some(Hiding::Hidden)));
    }

    #[test]
    fn an_editor_is_chosen_from_the_list_or_typed() {
        fn find(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect().center()),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        let mut app = app_showing(&[], "");
        let ctx = egui::Context::default();
        let default = actions::default_editor();
        let default_label = format!("Default ({default})");
        app.editor = default.clone();
        app.editors = Some(vec![Editor { name: "Some Editor", command: "\"C:\\Some Editor\\some.exe\"".into() }]);
        let frame = |app: &mut SomethingApp, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 600.0)));
            let mut output = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| app.editor_settings(ui));
            output.textures_delta.clear();
            output.shapes
        };
        // The last one of that text: the open list is painted over the box.
        let position = |app: &mut SomethingApp, text: &str| {
            frame(app, vec![]);
            frame(app, vec![]).iter().rev().find_map(|s| find(&s.shape, text))
        };
        let click = |app: &mut SomethingApp, text: &str| {
            let pos = position(app, text).unwrap_or_else(|| panic!("“{text}” is not shown"));
            frame(app, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(app, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
            }
        };

        click(&mut app, &default_label);
        click(&mut app, "Some Editor");
        assert_eq!(app.editor, "\"C:\\Some Editor\\some.exe\"");
        let hint = "The file path is appended. Put a path with spaces in quotes.";
        assert!(position(&mut app, hint).is_none(), "nothing to type for a listed editor");

        // Typing starts from the command in use.
        click(&mut app, "Some Editor");
        click(&mut app, "Enter a command");
        assert_eq!(app.editor, "\"C:\\Some Editor\\some.exe\"");
        assert!(position(&mut app, hint).is_some());

        click(&mut app, "Enter a command");
        click(&mut app, &default_label);
        assert_eq!(app.editor, default);
        assert!(position(&mut app, hint).is_none());

        // A command stored earlier stays, and can be edited.
        app.editor = "code -n".into();
        assert!(position(&mut app, "code -n").is_some());
        assert_eq!(app.editor, "code -n");
    }

    /// Adding a folder while the list was narrowed left it scrolling up by itself, as egui sprang
    /// back to where the short list ended, and made it narrower.
    #[test]
    fn a_long_list_of_left_out_folders_shows_the_one_just_added() {
        fn texts(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) if clip.contains(t.visual_bounding_rect().center()) => {
                    out.push((t.galley.text().to_string(), t.visual_bounding_rect()));
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, clip, out)),
                _ => {}
            }
        }
        let mut app = app_showing(&[], "");
        app.set_left_out((0..3000).map(|i| format!("folder{i}")).collect());
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut width = 0.0;
        let mut frames = |app: &mut SomethingApp, count| {
            let mut shown = Vec::new();
            for _ in 0..count {
                time += 1.0 / 60.0;
                let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 600.0)));
                let input = egui::RawInput { screen_rect, time: Some(time), ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| {
                    app.left_out_settings(ui);
                    width = ui.min_rect().width();
                });
                output.textures_delta.clear();
                shown.clear();
                output.shapes.iter().for_each(|s| texts(&s.shape, s.clip_rect, &mut shown));
            }
            shown.iter().map(|(text, _)| text.clone()).filter(|text| text.starts_with("folder")).collect::<Vec<_>>()
        };
        let shown = frames(&mut app, 30);
        assert_eq!((shown.len(), shown[0].as_str()), (LEFT_OUT_ROWS, "folder0"));

        app.left_out_filter = "R299".into();
        let shown = frames(&mut app, 30);
        assert_eq!((shown.len(), shown[0].as_str()), (LEFT_OUT_ROWS, "folder299"));

        app.new_left_out = "folder-new".into();
        app.add_left_out();
        for wait in [30, 120] {
            let shown = frames(&mut app, wait);
            assert_eq!((shown.len(), shown.last().unwrap().as_str()), (LEFT_OUT_ROWS, "folder-new"));
        }

        // Narrowed from there, the list starts at the top again.
        app.left_out_filter = "folder1".into();
        assert_eq!(frames(&mut app, 30)[0], "folder1");
    }

    /// The names of the selected results, as the list highlights them.
    fn highlighted(app: &SomethingApp) -> Vec<&str> {
        let name = |row: usize| app.shown.volume(app.hits[row].vol).name(app.hits[row].idx);
        (0..app.hits.len()).filter(|&row| app.is_selected(row)).map(name).collect()
    }

    /// Presses and releases a key in the main window's search box and results.
    fn hit_key(app: &mut SomethingApp, ctx: &egui::Context, key: Key, modifiers: Modifiers) -> Option<RowAction> {
        let mut action = None;
        for pressed in [true, false] {
            let event = egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            let events = vec![egui::Event::ModifiersChanged(modifiers), event];
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                action = action.take().or(app.handle_keys(ctx));
                app.search_bar(ui);
            });
            output.textures_delta.clear();
        }
        action
    }

    #[test]
    fn the_down_key_moves_the_keyboard_into_the_results() {
        let mut app = app_showing(&["a1.txt", "a2.txt", "a3.txt"], "a");
        let ctx = egui::Context::default();
        app.focus_search = true;
        hit_key(&mut app, &ctx, Key::F9, Modifiers::NONE);
        assert_eq!(focused(&ctx), Some(egui::Id::unique(SEARCH_BOX_ID)));
        assert!(hit_key(&mut app, &ctx, Key::Delete, Modifiers::NONE).is_none(), "that is for the text");

        hit_key(&mut app, &ctx, Key::ArrowDown, Modifiers::NONE);
        assert_eq!((focused(&ctx), highlighted(&app)), (None, vec!["a1.txt"]));
        hit_key(&mut app, &ctx, Key::ArrowDown, Modifiers::SHIFT);
        assert_eq!(highlighted(&app), ["a1.txt", "a2.txt"]);
        #[cfg(windows)]
        {
            assert!(matches!(hit_key(&mut app, &ctx, Key::Delete, Modifiers::NONE), Some(RowAction::Delete)));
            assert!(matches!(hit_key(&mut app, &ctx, Key::F2, Modifiers::NONE), Some(RowAction::Rename)));
        }
        let shown = app.show_preview;
        hit_key(&mut app, &ctx, Key::F3, Modifiers::NONE);
        assert_ne!(app.show_preview, shown);
    }

    #[test]
    fn shift_and_ctrl_select_several_results() {
        let mut app = app_showing(&["a1.txt", "a2.txt", "a3.txt", "a4.txt"], "a");
        app.request_select(1);
        app.select_to(3);
        assert_eq!(highlighted(&app), ["a2.txt", "a3.txt", "a4.txt"]);
        app.select_to(0);
        assert_eq!(highlighted(&app), ["a1.txt", "a2.txt"], "from the same start");
        app.select_also(3);
        assert_eq!(highlighted(&app), ["a1.txt", "a2.txt", "a4.txt"]);
        app.select_also(3);
        assert_eq!((highlighted(&app), selected_name(&app)), (vec!["a1.txt", "a2.txt"], Some("a1.txt")));
        app.select_also(0);
        app.select_also(1);
        assert_eq!(highlighted(&app), ["a2.txt"], "the last one stays");
        app.request_select(2);
        assert_eq!(highlighted(&app), ["a3.txt"]);
    }

    /// Nothing the user does not see selected may be deleted.
    #[cfg(windows)]
    #[test]
    fn only_selected_results_still_shown_are_deleted() {
        let mut app = app_showing(&["a1.txt", "a2.txt", "a3.txt", "b1.txt"], "a");
        app.request_select(1);
        assert_eq!(app.paths_to_delete(), [r"C:\a2.txt"]);
        app.request_select(0);
        app.select_to(2);
        app.request_select(0);
        app.select_also(2);
        app.select_also(1);
        update_index(&mut app, &["a0.txt", "a2.txt", "a3.txt", "b1.txt"]);
        assert_eq!(app.paths_to_delete(), [r"C:\a2.txt", r"C:\a3.txt"]);
        app.query = "a3".into();
        search(&mut app);
        assert!(app.paths_to_delete().len() <= 1, "another query");
    }

    /// Renaming used to leave nothing selected.
    #[cfg(windows)]
    #[test]
    fn a_renamed_file_stays_selected() {
        let mut app = app_showing(&["a1.txt", "a2.txt", "a3.txt"], "a");
        app.request_select(1);
        app.renamed = renamed_items(r"C:\a2.txt", "A9.txt");
        update_index(&mut app, &["a1.txt", "a2.txt", "a3.txt", "a4.txt"]);
        assert_eq!(selected_name(&app), Some("a2.txt"), "the index does not have the new name yet");
        update_index(&mut app, &["a1.txt", "a3.txt", "A9.txt"]);
        assert_eq!((selected_name(&app), highlighted(&app)), (Some("A9.txt"), vec!["A9.txt"]));
        assert!(app.renamed.is_none());

        // Another one selected meanwhile stays, and the renamed one stays among several.
        app.renamed = renamed_items(r"C:\A9.txt", "a0.txt");
        app.select_also(0);
        update_index(&mut app, &["a0.txt", "a1.txt", "a3.txt"]);
        assert_eq!((selected_name(&app), highlighted(&app)), (Some("a1.txt"), vec!["a0.txt", "a1.txt"]));
    }

    #[cfg(windows)]
    #[test]
    fn the_next_result_is_selected_after_a_deletion() {
        let mut app = app_showing(&["a1.txt", "a2.txt", "a3.txt", "a4.txt", "a5.txt"], "a");
        let delete = |app: &mut SomethingApp, names: &[&str]| app.deleted = names.iter().map(|name| format!(r"C:\{name}")).collect();
        app.request_select(1);
        delete(&mut app, &["a2.txt"]);
        update_index(&mut app, &["a1.txt", "a2.txt", "a3.txt", "a4.txt", "a5.txt", "a6.txt"]);
        assert_eq!(selected_name(&app), Some("a2.txt"), "not deleted yet");
        update_index(&mut app, &["a1.txt", "a3.txt", "a4.txt", "a5.txt"]);
        assert_eq!((selected_name(&app), highlighted(&app)), (Some("a3.txt"), vec!["a3.txt"]));

        // Several, of which one is still there for a moment: it is not the next one.
        app.select_to(2);
        app.request_select(1);
        app.select_also(2);
        delete(&mut app, &["a3.txt", "a4.txt"]);
        app.request_select(1);
        update_index(&mut app, &["a1.txt", "a4.txt", "a5.txt"]);
        assert_eq!(highlighted(&app), ["a5.txt"]);
        // The last one: the one before it.
        delete(&mut app, &["a5.txt"]);
        update_index(&mut app, &["a1.txt"]);
        assert_eq!(selected_name(&app), Some("a1.txt"));
        // Gone, but not by Del.
        update_index(&mut app, &["a7.txt"]);
        assert_eq!(selected_name(&app), None);
    }

    /// Saving an edit after a rename must reach the renamed file.
    #[cfg(windows)]
    #[test]
    fn an_edit_goes_on_in_the_renamed_file() {
        let mut app = app_showing(&["a1.txt", "a2.txt"], "a");
        app.request_select(0);
        let start = Instant::now();
        while app.preview.is_none() {
            app.poll();
            assert!(start.elapsed() < Duration::from_secs(10), "the preview never came");
            std::thread::sleep(Duration::from_millis(1));
        }
        if let Some(p) = app.preview.as_mut() {
            (p.editing, p.dirty) = (true, true);
        }
        app.renamed = renamed_items(r"C:\a1.txt", "a5.txt");
        update_index(&mut app, &["a2.txt", "a5.txt"]);
        assert_eq!(app.preview.as_ref().map(|p| (p.path.clone(), p.dirty)), Some((fs_path(r"C:\a5.txt"), true)));
        assert_eq!(app.detached_file(), None);
    }

    /// Updates that come faster than the search answers must not keep it from ever answering.
    #[test]
    fn a_new_index_does_not_cancel_a_running_search() {
        let mut app = app_showing(&["a1.txt"], "a");
        app.submit_search();
        app.poll();
        let running = app.latest_generation;
        app.index_changed = true;
        while app.searching && app.latest_generation == running {
            app.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        let start = Instant::now();
        while app.index_changed || app.searching {
            app.poll();
            assert!(start.elapsed() < Duration::from_secs(10), "the new index was never searched");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(app.latest_generation, running + 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_new_name_is_typed_over_the_old_one_but_not_the_extension() {
        let mut app = app_showing(&["old.name.txt"], "");
        let ctx = egui::Context::default();
        app.request_select(0);
        app.run_action(RowAction::Rename, &ctx);
        let pass = |app: &mut SomethingApp, events| {
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |_| app.rename_modal(&ctx));
            output.textures_delta.clear();
        };
        for events in [vec![], vec![], vec![], vec![egui::Event::Text("보고서".into())]] {
            pass(&mut app, events);
        }
        assert_eq!(app.renaming.as_ref().map(|r| r.name.as_str()), Some("보고서.txt"));
        pass(&mut app, press(Key::Escape).events);
        assert!(app.renaming.is_none());
        for name in ["", "a/b", "a\\b", "a:b", "a?", "a.", "a ", "nul"] {
            assert!(!usable_name(name), "{name:?}");
        }
        assert!(usable_name("보고서 (1).txt"));
    }

    #[test]
    fn esc_closes_a_dialog_first_and_then_the_window() {
        let mut app = app_showing(&["a1.txt"], "a");
        let ctx = egui::Context::default();
        let closes = |app: &mut SomethingApp, input| {
            let mut output = ctx.run_ui(input, |_| {
                app.handle_keys(&ctx);
            });
            output.textures_delta.clear();
            output.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Close)
        };
        app.show_settings = true;
        assert!(!closes(&mut app, press(Key::Escape)));
        assert!(!app.show_settings);
        assert!(!closes(&mut app, press(Key::Escape)), "the key is still held");
        let mut release = press(Key::Escape);
        if let egui::Event::Key { pressed, .. } = &mut release.events[0] {
            *pressed = false;
        }
        assert!(!closes(&mut app, release));
        assert!(closes(&mut app, press(Key::Escape)));
        assert_eq!(app.query, "a");
    }

    fn tab() -> egui::RawInput {
        press(Key::Tab)
    }

    fn press(key: Key) -> egui::RawInput {
        egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        }
    }

    /// One frame of the search box, a button after it and another text field, with Tab taken as
    /// `handle_keys` takes it.
    fn frame(ctx: &egui::Context, input: egui::RawInput, query: &mut String, other: &mut String) -> Option<TabMove> {
        let mut moved = None;
        let mut output = ctx.run_ui(input, |ui| {
            moved = take_tab(ui.ctx());
            if moved == Some(TabMove::ToSearchBox) {
                select_all_text(ui.ctx(), egui::Id::unique(SEARCH_BOX_ID), query);
            }
            ui.add(egui::TextEdit::singleline(&mut *query).id(egui::Id::unique(SEARCH_BOX_ID)));
            let _ = ui.button("Next");
            ui.add(egui::TextEdit::singleline(&mut *other).id(egui::Id::unique("other")));
        });
        // No renderer takes the font texture here.
        output.textures_delta.clear();
        moved
    }

    fn focused(ctx: &egui::Context) -> Option<egui::Id> {
        ctx.memory(|m| m.focused())
    }

    /// Tab used to hand the focus from the search box to the next widget in egui's order.
    #[test]
    fn tab_moves_from_the_search_box_to_the_results() {
        let ctx = egui::Context::default();
        let (mut query, mut other) = ("report".to_string(), String::new());
        let _ = frame(&ctx, Default::default(), &mut query, &mut other);
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique(SEARCH_BOX_ID)));
        let _ = frame(&ctx, Default::default(), &mut query, &mut other);

        assert_eq!(frame(&ctx, tab(), &mut query, &mut other), Some(TabMove::ToResults));
        assert_eq!(focused(&ctx), None);
        let _ = frame(&ctx, Default::default(), &mut query, &mut other);
        assert_eq!(focused(&ctx), None);
    }

    #[test]
    fn tab_from_the_results_selects_the_whole_query() {
        let ctx = egui::Context::default();
        let (mut query, mut other) = ("report".to_string(), String::new());
        let _ = frame(&ctx, Default::default(), &mut query, &mut other);

        assert_eq!(frame(&ctx, tab(), &mut query, &mut other), Some(TabMove::ToSearchBox));
        let _ = frame(&ctx, Default::default(), &mut query, &mut other);
        assert_eq!(focused(&ctx), Some(egui::Id::unique(SEARCH_BOX_ID)));
        let range = egui::TextEdit::load_state(&ctx, egui::Id::unique(SEARCH_BOX_ID)).and_then(|s| s.cursor.char_range());
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(6));
        assert_eq!(range.map(|r| r.as_sorted_char_range()), Some(all.as_sorted_char_range()));
    }

    /// egui takes the focus from the field before the app sees the key, so an Esc in the inline
    /// editor or in Settings also cleared the search or closed Settings.
    #[test]
    fn esc_in_a_text_field_only_leaves_the_field() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        let mut was_typing_in = None;
        // One pass of the field, as `ui` does it: whether Esc was taken for the window.
        let mut pass = |input| {
            let mut taken = false;
            let mut output = ctx.run_ui(input, |ui| {
                taken = take_escape(ui.ctx(), was_typing_in);
                ui.add(egui::TextEdit::singleline(&mut text).id(egui::Id::unique("field")));
                was_typing_in = typing_in(ui.ctx());
            });
            output.textures_delta.clear();
            taken
        };
        assert!(pass(press(Key::Escape)), "no field has the focus");
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("field")));
        pass(Default::default());
        assert!(!pass(press(Key::Escape)));
        assert_eq!(focused(&ctx), None);
        assert!(pass(press(Key::Escape)), "the field was left by the first Esc");
    }

    /// Alt+F4 also started editing the selected file, which then held up closing the window.
    #[test]
    fn a_plain_key_does_not_count_with_alt_held() {
        for (modifiers, taken) in [(Modifiers::NONE, true), (Modifiers::ALT, false), (Modifiers::COMMAND, false)] {
            let mut input = egui::InputState::default();
            input.events = vec![egui::Event::Key { key: Key::F4, physical_key: None, pressed: true, repeat: false, modifiers }];
            assert_eq!(take_plain_key(&mut input, Key::F4), taken, "{modifiers:?}");
            assert_eq!(input.events.is_empty(), taken);
        }
    }

    #[test]
    fn esc_with_a_menu_open_is_left_to_the_menu() {
        let ctx = egui::Context::default();
        egui::Popup::open_id(&ctx, egui::Id::unique("menu"));
        let mut taken = true;
        let mut output = ctx.run_ui(press(Key::Escape), |ui| {
            taken = take_escape(ui.ctx(), None);
            assert!(ui.input(|i| i.key_pressed(Key::Escape)), "the menu needs the key to close");
        });
        output.textures_delta.clear();
        assert!(!taken);
    }

    #[test]
    fn other_text_fields_keep_tab() {
        let ctx = egui::Context::default();
        let (mut query, mut other) = ("report".to_string(), String::new());
        let _ = frame(&ctx, Default::default(), &mut query, &mut other);
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("other")));
        let _ = frame(&ctx, Default::default(), &mut query, &mut other);

        assert_eq!(frame(&ctx, tab(), &mut query, &mut other), None);
    }
}
