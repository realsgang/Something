//! The external editors Settings offers: those found installed, and any program picked in a file
//! dialog (Windows).
//!
//! Only names and commands come from here. [`crate::actions`] resolves and runs the command, and
//! an elevated instance still asks before the first run, wherever the command came from.

#[cfg(windows)]
use crate::actions::wide;
#[cfg(any(windows, target_os = "macos", test))]
use std::path::Path;

/// An installed editor and the command line that starts it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    pub name: &'static str,
    pub command: String,
}

/// What a worker thread found out for Settings.
pub enum Found {
    Installed(Vec<Editor>),
    /// The program picked in the file dialog, as a command; none when it was cancelled.
    #[cfg(windows)]
    Picked(std::io::Result<Option<String>>),
}

/// The editor the setting stands for, among those Settings lists.
#[derive(Debug, PartialEq, Eq)]
pub enum Choice<'a> {
    Default,
    Listed(&'a Editor),
    /// A command of the user's own.
    Own,
}

pub fn choice<'a>(command: &str, default: &str, installed: &'a [Editor]) -> Choice<'a> {
    let command = command.trim();
    if command.is_empty() || command == default.trim() {
        return Choice::Default;
    }
    installed.iter().find(|e| e.command == command).map_or(Choice::Own, Choice::Listed)
}

/// `program` as a command line: quoted, as its path can contain spaces.
#[cfg(any(windows, test))]
fn command_for(program: &Path) -> String {
    format!("\"{}\"", program.display())
}

/// Name, program, and where its installers put it below `%LOCALAPPDATA%\Programs` or
/// `%ProgramFiles%`. Installed elsewhere, it is found if it registered its path with Windows.
#[cfg(windows)]
const KNOWN: &[(&str, &str, &[&str])] = &[
    ("Visual Studio Code", "Code.exe", &["Microsoft VS Code"]),
    ("Visual Studio Code Insiders", "Code - Insiders.exe", &["Microsoft VS Code Insiders"]),
    ("Cursor", "Cursor.exe", &["cursor"]),
    ("Windsurf", "Windsurf.exe", &["Windsurf"]),
    ("Antigravity", "Antigravity.exe", &["Antigravity"]),
    ("Zed", "Zed.exe", &["Zed"]),
    ("Notepad++", "notepad++.exe", &["Notepad++"]),
    ("Sublime Text", "sublime_text.exe", &["Sublime Text", "Sublime Text 3"]),
    ("Notepad3", "Notepad3.exe", &["Notepad3"]),
    ("EmEditor", "EmEditor.exe", &["EmEditor"]),
    ("EditPlus", "editplus.exe", &["EditPlus"]),
];

/// The editors installed on this computer. Reads the disk: not for the UI thread.
#[cfg(windows)]
pub fn installed() -> Vec<Editor> {
    use std::path::PathBuf;
    let mut roots: Vec<PathBuf> = Vec::new();
    roots.extend(std::env::var_os("LOCALAPPDATA").map(|dir| Path::new(&dir).join("Programs")));
    roots.extend(["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(std::env::var_os).map(PathBuf::from));
    roots.retain(|dir| dir.is_absolute());
    let mut found = installed_in(&roots, registered_path);
    found.push(Editor { name: crate::i18n::tr("Notepad", "메모장"), command: crate::actions::FALLBACK_EDITOR.into() });
    found
}

#[cfg(windows)]
fn installed_in(roots: &[std::path::PathBuf], registered: impl Fn(&str) -> Option<std::path::PathBuf>) -> Vec<Editor> {
    KNOWN
        .iter()
        .filter_map(|&(name, exe, dirs)| {
            let usual = roots.iter().flat_map(|root| dirs.iter().map(move |dir| root.join(dir).join(exe)));
            let program = usual.chain(registered(exe)).find(|p| p.is_file())?;
            Some(Editor { name, command: command_for(&program) })
        })
        .collect()
}

/// The full path `exe` was registered with under Windows' `App Paths`, for the user or everyone.
#[cfg(windows)]
fn registered_path(exe: &str) -> Option<std::path::PathBuf> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let key = wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}"));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| {
        let mut text = [0u16; 1024];
        let mut size = size_of_val(&text) as u32;
        // SAFETY: the key is NUL-terminated and outlives the call, a null name is the key's
        // default value, and `size` is the size of `text` in bytes.
        let result = unsafe {
            RegGetValueW(root, key.as_ptr(), std::ptr::null(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut size)
        };
        if result != ERROR_SUCCESS {
            return None;
        }
        let path = std::path::PathBuf::from(from_wide(&text).trim().trim_matches('"'));
        path.is_absolute().then_some(path)
    })
}

/// The text up to the first NUL.
#[cfg(windows)]
fn from_wide(text: &[u16]) -> String {
    String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())])
}

/// The applications `open -a` can start.
#[cfg(target_os = "macos")]
pub fn installed() -> Vec<Editor> {
    let home = std::env::var_os("HOME").map(|home| Path::new(&home).join("Applications"));
    let roots: Vec<_> = home.into_iter().chain([Path::new("/Applications").to_path_buf()]).collect();
    ["Visual Studio Code", "Cursor", "Windsurf", "Zed", "Sublime Text", "BBEdit", "CotEditor"]
        .into_iter()
        .filter(|name| roots.iter().any(|root| root.join(format!("{name}.app")).is_dir()))
        .map(|name| Editor { name, command: format!("/usr/bin/open -a \"{name}\"") })
        .collect()
}

/// The editors with a window of their own that are on `PATH`.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn installed() -> Vec<Editor> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<_> = std::env::split_paths(&path).filter(|dir| dir.is_absolute()).collect();
    [
        ("Visual Studio Code", "code"),
        ("Cursor", "cursor"),
        ("Zed", "zed"),
        ("Sublime Text", "subl"),
        ("GNOME Text Editor", "gnome-text-editor"),
        ("gedit", "gedit"),
        ("Kate", "kate"),
        ("Mousepad", "mousepad"),
    ]
    .into_iter()
    .filter(|(_, program)| dirs.iter().any(|dir| dir.join(program).is_file()))
    .map(|(name, program)| Editor { name, command: program.into() })
    .collect()
}

/// The window in front, which the file dialog is to belong to.
#[cfg(windows)]
pub fn front_window() -> isize {
    // SAFETY: plain call.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as isize }
}

/// Asks for a program in Windows' file dialog and returns it as a command; none if cancelled.
/// Blocks until the dialog closes, and needs COM on this thread ([`crate::actions::in_background`]).
/// `owner` takes no input meanwhile.
#[cfg(windows)]
pub fn pick(owner: isize) -> std::io::Result<Option<String>> {
    use crate::i18n::tr;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR,
        OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let title = wide(tr("Choose an editor", "편집기 선택"));
    // Pairs of a label and its patterns, each NUL-terminated; `wide` adds the NUL ending the list.
    let filter = wide(&format!("{}\0*.exe;*.com;*.bat;*.cmd\0", tr("Programs", "프로그램")));
    let folder = std::env::var("ProgramFiles").ok().map(|dir| wide(&dir));
    let mut file = vec![0u16; 32 * 1024];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrInitialDir: folder.as_ref().map_or(std::ptr::null(), |dir| dir.as_ptr()),
        lpstrTitle: title.as_ptr(),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    // SAFETY: every string is NUL-terminated and outlives the call, `file` has the length given,
    // and the fields left zero are optional.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        // SAFETY: plain call; zero means the user cancelled.
        return match unsafe { CommDlgExtendedError() } {
            0 => Ok(None),
            code => Err(std::io::Error::other(format!("file dialog error {code:#x}"))),
        };
    }
    let program = std::path::PathBuf::from(from_wide(&file));
    // A name can be typed into the dialog whatever the filter says.
    if !crate::actions::is_program(&program) {
        return Err(std::io::Error::other(tr("not a program (.exe, .com, .bat or .cmd)", "프로그램이 아닙니다 (.exe, .com, .bat, .cmd 파일이어야 함)")));
    }
    Ok(Some(command_for(&program)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_is_found_in_the_list() {
        let code = Editor { name: "Visual Studio Code", command: command_for(Path::new(r"C:\VS Code\Code.exe")) };
        let installed = [code.clone(), Editor { name: "Notepad", command: "notepad".into() }];
        assert_eq!(code.command, r#""C:\VS Code\Code.exe""#);
        assert_eq!(choice(&code.command, "notepad", &installed), Choice::Listed(&code));
        // The default goes first, also when it is one of the editors.
        assert_eq!(choice("notepad", "notepad", &installed), Choice::Default);
        assert_eq!(choice("notepad", "code", &installed), Choice::Listed(&installed[1]));
        assert_eq!(choice("  ", "notepad", &installed), Choice::Default);
        // With arguments it is the user's own command.
        assert_eq!(choice(&format!("{} -n", code.command), "notepad", &installed), Choice::Own);
    }

    #[cfg(windows)]
    #[test]
    fn editors_are_found_where_they_are_installed_or_registered() {
        let root = std::env::temp_dir().join(format!("something-editors-{}", std::process::id()));
        let usual = root.join("Programs").join("Microsoft VS Code").join("Code.exe");
        let elsewhere = root.join("My tools").join("notepad++.exe");
        for program in [&usual, &elsewhere] {
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            std::fs::write(program, "").unwrap();
        }
        let registered = |exe: &str| match exe {
            "notepad++.exe" => Some(elsewhere.clone()),
            // Uninstalled, but still registered.
            "EmEditor.exe" => Some(root.join("gone").join("EmEditor.exe")),
            _ => None,
        };
        let found = installed_in(&[root.join("missing"), root.join("Programs")], registered);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            found,
            [
                Editor { name: "Visual Studio Code", command: command_for(&usual) },
                Editor { name: "Notepad++", command: command_for(&elsewhere) },
            ]
        );
    }
}
