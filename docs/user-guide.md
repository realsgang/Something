# User guide

Something indexes every file and folder on your fixed drives and finds them as you type,
like [Everything](https://www.voidtools.com/). Start `Something.exe`. Its one command-line option, `--background`, starts it in the
notification area without opening the window (Something starts its own NTFS helper with an
internal one). When it is already running in the notification area, starting the
same `Something.exe` again shows its window; a copy elsewhere on disk starts on its own. With quick
search off, a second start opens another window after about 3 seconds.

## On Linux

Something also runs on Linux (`./Something`). There are no drive letters: the one volume is the
file system root `/`, shown as `/` in the status bar and in Settings. It is always indexed with a
folder scan, which also enters the file systems mounted below `/` but not `/proc`, `/sys`, `/dev`
and `/run`; symbolic links are listed but not followed. The status bar's hover text counts those
folders and folder links as not entered. A folder mounted a second time (a bind mount) is entered
once. Paths use `/` (`etc/host` is a path term),
and `\` and `:` are ordinary characters of names. The cache is kept in
`$XDG_CACHE_HOME/something/index`, by default `~/.cache/something/index`. Open, Show in folder and
the default external editor use `xdg-open`; set `SOMETHING_EDITOR` (or the setting) to use another
editor. Fast NTFS indexing, the quick search bar, the notification area icon and Properties exist
on Windows only and are not shown.

## On macOS

Something runs on macOS too, much as on Linux: the one volume is `/`, indexed with a folder scan,
and paths use `/`. The scan does not enter `/System/Volumes` (the data volume there already
appears at `/`, as `/Users`, `/Applications` and so on, so it would list every file twice) or
`/dev`. The cache is kept in `~/Library/Caches/Something/index`. **Open** uses the default
application, **Show in folder** selects the item in the Finder, and the default external editor is
the default text editor (`open -t`) unless `SOMETHING_EDITOR` (or the setting) names another.
Folders that macOS privacy protection guards (such as Mail or Messages data) are only indexed when
Something has Full Disk Access; otherwise they count as items that could not be read. Fast NTFS
indexing, the quick search bar, the notification area icon and Properties are not shown. `Cmd+Q`
and **Quit** in the Dock's menu quit, asking first about unsaved edits. Unsaved edits also hold up
logging out and shutting down: answer the question, then log out again.

## Window

- **Search box** — results update on every keystroke. The toggles on the right are
  **Aa** (match case), **\\** (match the full path instead of the name) and **.\*** (treat the whole
  query as a regular expression). **🗀** ignores folder sizes when sorting by size: folders then come
  after all files. The same options are in the **Search** menu.
- **Results** — Name, Path (containing folder), Size and Date Modified. Click anywhere in a column header
  to sort; click it again to reverse. Folder sizes are the total size of everything inside them.
  Hidden and system items (on Linux and macOS, names that start with a dot) are shown dimmed.
- **Preview pane** (F2) — shows the selected item: text files with an editor, images, a hex dump
  for binary files, or a folder's contents. Drag its left edge to resize it.
- **Status bar** — number of results, search time, and one indicator per drive:
  `…` waiting, `45%` reading the MFT, `1,234,567` entries found by a folder scan so far,
  `✔` ready, `⟳` refreshing in the background, `✖` failed (hover for details). The hover text
  also says how many items a folder scan could not read, how many linked folders (junctions,
  symbolic links, drives mounted into a folder) it listed without entering, whether changes on
  the drive are being followed (Windows, see [Live updates](#live-updates)), and whether the
  index could not be cached. The contents of a drive mounted into a folder are only indexed when
  it also has a drive letter.

## Quick search bar

Press **Alt+Space** anywhere in Windows to open a small search box in the middle of the screen you
are working on. It takes the same search syntax as the main window, and shows the best eight
results: names that match what you typed most closely come first, and programs and shortcuts before
other files. It always searches with the default options (not the **Search** menu's), and
`Shift+Enter` switches the main window to those options too, so it shows the same results. That
lasts until Something restarts: your own options are still the ones remembered, unless you change
an option yourself in the meantime.

| Key | Action |
| --- | --- |
| `↑` `↓` | Move the selection |
| `Enter` / click | Open with the default application |
| `Ctrl+Enter` | Show in folder |
| `Shift+Enter` | Show all results in the main window |
| `Alt+Enter` | Search the web for the text, in the default browser |
| `Ctrl+Shift+C` | Copy the full path |
| `Esc`, the hotkey, or clicking elsewhere | Close the bar |

While Google is the search engine (the default), up to four of its suggestions for what you type are
shown below the results: select one with the arrow keys and press `Enter`, or click it, to search
for it. For this, what you type is sent to Google when you pause. Text with a path or a search
operator in it (any of `: * ? \ / | ! "`) is not sent, and neither is text over 100 characters.
Without an internet connection there are just no suggestions. Turn them off in Settings → Quick
search; then, and with other search engines, what you type goes to the search engine only when you
press `Alt+Enter`.

Opening or showing a result in Explorer closes the bar at once. If Windows then fails to open it,
the main window's status bar says why.

The rows on screen can still belong to the previous keystroke while a search runs. `Enter`, a
click, `Ctrl+Enter` and `Ctrl+Shift+C` do nothing until the results for what you typed have
arrived, so they never act on an older result; try again once the footer shows the results. When
files change on a drive meanwhile, the results update by themselves: the selection stays on its
item, and the keys keep working. When the query is invalid, the old rows are cleared and the
footer shows the error.

While quick search is on, Something keeps running in the notification area: closing the window only
hides it, and the indexes stay in memory. Click the icon or start Something again to bring the
window back, and right-click the icon or use **File → Exit** to quit. The first time you close the
window, Something says this once and offers to exit instead.
The hotkey works once Something runs; to have it from sign-in on, turn on **Start with Windows** in
**Settings**.

Change the hotkey or turn all this off in **Settings**. If another program already uses the hotkey,
Settings says so.

## Indexing

On start, each drive's index is loaded from the cache in `%LOCALAPPDATA%\Something\index`,
so the window is searchable in about a second. A drive is then re-indexed in the background when
its cache is older than the configured age (default 60 minutes); **File → Re-index all drives**
(F5) forces it. Results stay searchable while re-indexing runs. F5 also looks for drives again:
a drive attached since Something started is added, and one that is gone, or whose letter another
disk has now, is removed from the results. A cache is only used for the disk it was built from,
not for another disk that now has the same letter.

| Mode | When | Speed |
| --- | --- | --- |
| **NTFS MFT** | Fast NTFS indexing is on (or Something runs as administrator), NTFS drive | Reads the master file table directly: seconds per drive |
| **Folder scan** | Otherwise (or if the MFT read fails) | Parallel directory walk: ~20 s for 4 million files on an SSD, longer on hard disks |

Click **⚡ Fast NTFS indexing** in the status bar (or **File → Fast NTFS indexing**) to turn it
on. Windows asks once for administrator rights, for a small helper that only reads the master
file tables and hands the results to Something. Something itself keeps running without
administrator rights, so opening files, editing and the external editor never run elevated. The
helper ends when Something closes. A folder scan cannot see into folders your account cannot open; the MFT read sees
everything on the volume. A heavily fragmented master file table is read in full too; if its
layout cannot be read consistently, Something uses the folder scan instead of a partial index.

Use Fast NTFS indexing only when Something is installed for all users, the installer's default. The
helper is `Something.exe` itself, started with administrator rights. In `Program Files` only an
administrator can change that file; in an install only for you (or a copy you built or put in a
folder of your own), any program you run could replace it and would get administrator rights the
next time you confirm the prompt. An update keeps the kind of install you have, so to switch,
uninstall Something and install it again for all users; your settings and indexes are kept.

### Live updates

On Windows, while Something runs, it follows the changes on every indexed drive, whichever mode
built the index: files and folders that are created, deleted, renamed, moved or modified show up
in the results without a re-index, and the open search updates by itself. A folder that is copied
or unpacked in is read in full. This needs no administrator rights. Changes are applied at most
once a second, usually a second or two after they happen. When a drive changes all the time,
Something waits longer between updates, up to 30 seconds, so that keeping up never takes more than
a small share of the processor. While the window is hidden or minimized, the open search is run
again only when it is shown. The drive's hover text says when the index was last updated this way.

- Changes made while Something was closed appear on the next re-index (the cache age setting
  above, or F5). The updated index is written to the cache from time to time (ten minutes after
  a change on drives with up to a few hundred thousand files, up to six hours on the biggest), so
  changes Something followed survive a restart.
- When so much changes at once that Windows drops some notifications, Something re-indexes the
  drive in the background, at most every five minutes, and keeps trying until a re-index
  succeeds.
- If a drive cannot be watched (it was unplugged, locked or dismounted), its hover text says why.
  Something tries again, at first after 30 seconds, and re-indexes the drive once it can watch it
  again. When another disk has taken the drive letter meanwhile, the old disk's files leave the
  results at once and the new disk is indexed as a new drive.

On Linux and macOS the index does not follow changes live: files created or deleted after the
last index appear on the next re-index.

## Search syntax

Terms separated by spaces must all match. Matching is case-insensitive unless **Match case** is on.

| Query | Finds |
| --- | --- |
| `foo bar` | names containing `foo` and `bar` |
| `"foo bar"` | names containing the exact text `foo bar` |
| `ㅂㅎㄱ`, `보허` | Korean initial consonants, or a syllable still being typed: both find `보험금` |
| `!foo` | names not containing `foo` |
| `foo\|bar` | names containing `foo` or `bar` |
| `*.rs`, `a?c` | wildcards, matched against the whole name: `*` is any text, `?` is one character |
| `src\main`, `c:/users/` | a term with `\` or `/` matches the full path |
| `ext:pdf;docx` | files with these extensions |
| `file:` / `folder:` | only files / only folders; `folder:src` = folders containing `src`, `!folder:src` = everything else |
| `size:>100mb` | file size; also `>=`, `<`, `<=`, `size:1mb..10mb`, `size:empty` |
| `dm:today` | modified today; also `yesterday`, `30min`, `24h`, `7d`, `2w`, `1y` |
| `dm:2026-01-31` | modified that day; also `dm:>2026-01-01`, `dm:<2026-01-01`, `dm:2026-01-01..2026-02-01` |
| `regex:^IMG_\d+\.jpg$` | regular expression on the name |
| `path:foo` | match this term against the full path |

Prefixes combine with everything else: `report ext:pdf dm:7d !draft`. They also apply to a
quoted phrase written right after them: `!"old copy"` excludes names containing `old copy`, and
`folder:"my docs"` finds folders containing `my docs`. Inside the quotes everything is literal
text, so `"!draft"` searches for `!draft`; `|`, `*` and `?` outside them keep their meaning, as in
`"old copy"|"new copy"` or `*"my report"*.pdf`. In the values of `ext:`, `size:`, `dm:` and
`regex:`, quotes only keep spaces: `regex:"^my .*\.pdf$"`.

Accented letters match however the name stores them: a file from a Mac may hold `ü` as `u` and a
separate `¨`, and typing `ü` finds it. Regular expressions see the name exactly as it is stored.

Korean names are found while you type them. A consonant on its own stands for any syllable that
starts with it, and the last syllable of a term may be unfinished, so `ㅂ`, `보`, `보허` and `보험ㄱ`
all find `보험금`. In the quick search bar, names that contain exactly what you typed come first.
Quoted text (`"보허"`), excluded text (`!보허`), wildcards and regular expressions match Hangul only
as it is written.

## Reading and editing files

Select a file to preview it. Text files show their first 512 KB. Images (PNG, JPEG, GIF, BMP,
ICO, WebP) up to 64 MB and 16,384 pixels per side are shown scaled to fit, and photos the way up
the camera recorded (EXIF orientation); animations show their first frame.

- **✏ Edit** (or F4) turns the preview into an editor for files up to 1 MB that are UTF-8 text;
  open larger files in the external editor (Ctrl+E).
  **Ctrl+S** saves. The file's byte-order mark and Windows (`CRLF`) line endings are kept. A file
  that mixes `CRLF` and `LF` shows a notice while editing: saving uses its more common ending for
  every line.
  A file longer than the preview is first read in full in the background, and editing starts
  when that is done. If it has grown past 1 MB by then, editing is refused. Saving runs in the
  background, so the window stays responsive; while it runs, switching to another result or
  closing waits for it. A file that grew while you were editing it is reported as changed on disk
  without being read, and Overwrite still saves it, however large it has become.
- If the file was changed, replaced or deleted on disk after you started editing, saving stops
  and offers **Overwrite** or **Reload from disk**. The message says which of the three happened
  and what Overwrite does: replace the other changes, write into the file that replaced yours,
  or create a deleted file again. Overwrite applies only to the situation shown: if the file
  changes identity again before you click it (another file replaces it, or one is created where
  it was deleted), saving stops with a new message instead.
- On Linux and macOS nothing stops another program from saving over the file while Something
  writes it. If another editor replaces the file during a save, Something reports the file as
  replaced instead of saved, and your text stays in the editor.
- Saving writes into the existing file, so its permissions, attributes and hard links are kept.
  A copy of the original is kept in `%LOCALAPPDATA%\Something\backup` until the write finishes;
  if a save fails and the original cannot be restored, the error names that copy. Copies older
  than 7 days are deleted when Something starts, so recover one before then. On Linux and macOS the
  copies are in `backup` next to the `index` folder, and only your user can read them.
- Saving fails with "being used by another process" while another program has the file open
  for writing.
- Switching to another result or closing the window with unsaved changes asks whether to save.
  Signing out of Windows or shutting it down asks too: Windows then says that Something holds it
  up. Cancel there, answer the question, and sign out or shut down again. Choosing to go ahead
  anyway discards the changes.
- **External editor** (Ctrl+E) opens the file in the editor set in **Settings** (default: the
  `SOMETHING_EDITOR`, `VISUAL` or `EDITOR` environment variable, else Notepad). For VS Code use `code`.
  When Something runs as administrator the editor would too, so the first launch of each editor
  command in a session shows the command and its program and asks before running it. Confirming
  runs exactly the program shown; if the command later resolves to a different program, Something
  asks again.
- Something refuses to save its cache or a backup copy, or to delete cached indexes, when its data
  folder (`%LOCALAPPDATA%\Something`, `index` or `backup`) is a junction or symbolic link, so
  those writes and deletions cannot be redirected to another folder; it does not create a missing
  folder through one either.

## Actions

Right-click a result, use the preview pane buttons, or the keyboard:

| Key | Action |
| --- | --- |
| `↑` `↓` `PgUp` `PgDn`, `Ctrl+Home` `Ctrl+End` | Move the selection |
| `Enter` / double-click | Open with the default application |
| `Ctrl+Enter` | Show in folder |
| `Alt+Enter` | Properties |
| `F4` | Edit in the preview pane |
| `Ctrl+S` | Save the file being edited |
| `Ctrl+E` | Open in the external editor |
| `Ctrl+Shift+C` | Copy the full path |
| `Ctrl+F` | Focus the search box and select the query |
| `Esc` | Close Settings or Help, otherwise the window, like its close button |
| `Tab` | From the search box: move to the results. From the results: back to the search box, with the query selected |
| `F1` | Search syntax and shortcuts |
| `F2` | Toggle the preview pane (not while editing in it) |
| `F5` | Re-index all drives |

The selection keys, the `Enter` keys, `F4`, `Ctrl+E`, `Ctrl+Shift+C` and `Esc` act on the results
while the search box or the preview text has focus. In the inline editor and the fields of
**Settings** they act on the text instead (`Esc` leaves the field). While a menu is open they act
on the menu (`Esc` closes it). `Tab` keeps its usual meaning there and in the preview text, moving
to the next control.

Windows rewrites some names when a program opens them: a trailing dot or space is dropped, and
`CON`, `NUL`, `CONIN$`, `COM1`, `COM¹` and similar are devices. Something previews and edits such
items themselves. It refuses to open them, show them in Explorer, show their properties or pass
them to the external editor, since those would act on a different item.

## Settings

**File → Settings…**, on the tabs **General**, **Index** and **Quick search** (Windows).

- **Theme** — light, dark, or whichever the system uses.
- **Icons** (Windows) — *Windows icons* are those Explorer shows: of the program that opens the file,
  and programs' and shortcuts' own. *Simple icons* have one colour and tell documents, pictures,
  videos, music, archives and programs apart; folders are yellow.
- **Language** — Korean, English, or the language of the system. Rare technical errors are always
  in English.
- **Start with Windows** (Windows, off by default) — starts Something in the notification area when
  you sign in, without opening its window; with quick search off, the window opens. It is an entry
  for this copy of `Something.exe` among your own startup programs, so Task Manager's **Startup
  apps** shows it and can turn it off too. After moving the program, turn it on again.

- **External editor** — command line used by Ctrl+E; the file path is appended. While it is the
  default, or empty, Something follows the environment variables named above. The program must
  be an `.exe`, `.com`, `.bat` or `.cmd` on `PATH` or a full path (quote paths with spaces, e.g.
  `"C:\Program Files\Editor\editor.exe" -n`). It runs directly, not through a shell. It is never
  looked up in the current folder: relative paths are refused, and empty or relative `PATH`
  entries are skipped.
- **Drives** — untick a drive to stop indexing and searching it.
- **Re-index on startup when older than** — cache age in minutes, up to 10,080 (one week); 0
  re-indexes on every start.
- **Delete cached indexes** — removes the cache files; drives are rebuilt on the next re-index.
- **Quick search** — the hotkeys and the notification area icon. *Quick search hotkey* opens the bar;
  *Main window hotkey* opens this window, or closes it when it is in front, and is off while empty. Write a hotkey as modifiers and a
  key, like `Alt+Space` or `Ctrl+Shift+K`; the key is a letter, digit, `F1`–`F24`, `Space`, `Tab`,
  `Enter`, `Insert`, `Delete`, `Home`, `End`, `PageUp`, `PageDown` or `` ` ``. Only function keys
  work without Ctrl, Alt or Win; Shift alone does not count, since the hotkey would take capital
  letters away from every other program. A new hotkey takes effect when you leave the field or
  close Settings; if what you typed is not a hotkey, closing Settings goes back to the one in
  effect. Turned off, closing the window exits Something.
- **Web search** — where `Alt+Enter` in the quick search bar searches: Google, Naver, Daum, Bing,
  YouTube, or one you add. To add one, search for something on its site, copy the address of the
  results page and put `%s` where your search text is, e.g. `https://github.com/search?q=%s`.
  *Show Google's suggestions while typing* is there while Google is chosen, and on by default.

Settings, the window size, sort order and search options are remembered between sessions.
