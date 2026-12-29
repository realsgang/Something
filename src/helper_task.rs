//! Starting the NTFS helper (`crate::mft_helper`) without a UAC prompt each time: a scheduled task
//! that runs it with administrator rights, set up with one prompt in Settings.
//!
//! Any program of the user can start the task, so it takes no arguments, and the helper it runs
//! only answers a window of the very same executable. That executable must be where only
//! administrators can replace it: anywhere else, a program that replaced it would get
//! administrator rights without anyone being asked.

use crate::i18n::tr;
use crate::trf;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

/// Runs the helper from the task.
pub const TASK_ARG: &str = "--mft-helper-task";
/// Creates the task for the user whose SID follows. Needs administrator rights, as does the next.
pub const REGISTER_ARG: &str = "--register-helper-task";
/// Removes the task of the user whose SID follows, or everyone's without one (the uninstaller).
pub const UNREGISTER_ARG: &str = "--unregister-helper-task";

const NAME: &str = "Something NTFS helper ";
const FAILED: i32 = 1;
const OTHER_ACCOUNT: i32 = 10;
const UNPROTECTED: i32 = 11;

fn text(units: &[u16]) -> String {
    String::from_utf16_lossy(&units[..units.iter().position(|&c| c == 0).unwrap_or(units.len())])
}

/// Whether this executable is in `Program Files`, where only administrators can change it.
pub fn is_protected() -> bool {
    program_files().and_then(|folder| Ok(is_below(&std::env::current_exe()?, &folder))).unwrap_or(false)
}

/// Compared with links resolved: one in `Program Files` could lead anywhere, and the other way.
fn is_below(exe: &Path, folder: &Path) -> bool {
    matches!((exe.canonicalize(), folder.canonicalize()), (Ok(exe), Ok(folder)) if exe != folder && exe.starts_with(&folder))
}

/// Asked of Windows, as the user's environment variables can say anything.
fn program_files() -> io::Result<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath};
    let mut path = std::ptr::null_mut();
    // SAFETY: a valid folder id and a writable pointer.
    let result = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, std::ptr::null_mut(), &mut path) };
    let folder = (result >= 0).then(|| {
        // SAFETY: on success `path` is NUL-terminated.
        let len = (0..).take_while(|&i| unsafe { *path.add(i) } != 0).count();
        // SAFETY: `len` units were just read.
        PathBuf::from(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(path, len) }))
    });
    // SAFETY: the path is ours to free, also when it is null.
    unsafe { CoTaskMemFree(path.cast()) };
    folder.ok_or_else(|| io::Error::from_raw_os_error(result))
}

/// The SID of the user this process runs as.
fn user_sid() -> io::Result<String> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = std::ptr::null_mut();
    // SAFETY: the current process and a writable handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid handle that nothing else owns.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    // A TOKEN_USER and the longest SID, aligned for the pointer in it.
    let mut buffer = [0u64; 32];
    let mut size = 0;
    // SAFETY: `buffer` is writable for the size given.
    if unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, buffer.as_mut_ptr().cast(), size_of_val(&buffer) as u32, &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut sid = std::ptr::null_mut();
    // SAFETY: the call above stored a TOKEN_USER, whose SID points into `buffer`.
    if unsafe { ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `sid` is NUL-terminated and ours to free, once it was copied.
    unsafe {
        let len = (0..).take_while(|&i| *sid.add(i) != 0).count();
        let copy = String::from_utf16_lossy(std::slice::from_raw_parts(sid, len));
        LocalFree(sid.cast());
        Ok(copy)
    }
}

fn is_sid(sid: &str) -> bool {
    sid.starts_with("S-1-") && sid.len() < 190 && sid[4..].bytes().all(|b| b.is_ascii_digit() || b == b'-')
}

/// The task's definition. Unlike what `schtasks` sets on its own, it also runs on battery, for as
/// long as it takes, and at normal priority.
fn definition(exe: &str, sid: &str, level: &str) -> String {
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Reads the NTFS master file table for Something with administrator rights. Turn it off in Something's settings.</Description>
  </RegistrationInfo>
  <Principals>
    <Principal id="Author">
      <UserId>{sid}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>{level}</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{exe}"</Command>
      <Arguments>{TASK_ARG}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

fn system_folder() -> io::Result<PathBuf> {
    let mut path = [0u16; 260];
    // SAFETY: `path` is writable for the length given.
    match unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(PathBuf::from(text(&path))),
    }
}

fn schtasks(args: &[&str]) -> io::Result<()> {
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    let output = std::process::Command::new(system_folder()?.join("schtasks.exe")).args(args).creation_flags(CREATE_NO_WINDOW).output()?;
    // What it prints is in the console's code page.
    if output.status.success() { Ok(()) } else { Err(io::Error::other(format!("schtasks {} failed ({})", args[0], output.status))) }
}

/// Starts the helper through the task.
pub fn start() -> io::Result<()> {
    schtasks(&["/run", "/tn", &format!("{NAME}{}", user_sid()?)])
}

/// Sets up the task or removes it, with one UAC prompt. Blocks until that is done.
pub fn set_enabled(on: bool) -> io::Result<()> {
    let arg = if on { REGISTER_ARG } else { UNREGISTER_ARG };
    match crate::mft_helper::run_elevated(&format!("{arg} {}", user_sid()?))? {
        0 => Ok(()),
        OTHER_ACCOUNT => Err(io::Error::other(tr(
            "this Windows account is not an administrator",
            "이 Windows 계정은 관리자 계정이 아닙니다",
        ))),
        UNPROTECTED => Err(io::Error::other(tr(
            "Something is not installed for all users",
            "Something이 모든 사용자용으로 설치되어 있지 않습니다",
        ))),
        code => Err(io::Error::other(trf!("Task Scheduler refused it (code {code})", "작업 스케줄러가 거부했습니다 (코드 {code})"))),
    }
}

/// Runs [`REGISTER_ARG`] or [`UNREGISTER_ARG`], elevated; returns the process exit code.
pub fn run_command(on: bool, sid: Option<&str>) -> i32 {
    let result = match (on, sid) {
        (true, Some(sid)) => {
            // Another administrator's password was typed: the task would run without the rights of
            // one, as it runs as the user of the window.
            if !user_sid().is_ok_and(|own| own == sid) {
                return OTHER_ACCOUNT;
            }
            if !is_protected() {
                return UNPROTECTED;
            }
            std::env::current_exe().and_then(|exe| register(&exe, sid, "HighestAvailable"))
        }
        (true, None) => return FAILED,
        (false, Some(sid)) if is_sid(sid) => unregister(sid),
        (false, Some(_)) => return FAILED,
        (false, None) => registered().and_then(|sids| sids.iter().try_for_each(|sid| unregister(sid))),
    };
    if result.is_ok() { 0 } else { FAILED }
}

fn register(exe: &Path, sid: &str, level: &str) -> io::Result<()> {
    // Next to the executable, where no other program can change it before `schtasks` reads it.
    let file = exe.with_file_name("helper-task.xml");
    let exe = exe.to_str().ok_or_else(|| io::Error::other("the path is not valid Unicode"))?;
    let xml = format!("\u{FEFF}{}", definition(exe, sid, level));
    std::fs::write(&file, xml.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>())?;
    let result = schtasks(&["/create", "/tn", &format!("{NAME}{sid}"), "/xml", &file.to_string_lossy(), "/f"]);
    let _ = std::fs::remove_file(&file);
    result
}

fn unregister(sid: &str) -> io::Result<()> {
    let name = format!("{NAME}{sid}");
    // Already gone is fine.
    if schtasks(&["/query", "/tn", &name]).is_err() { Ok(()) } else { schtasks(&["/delete", "/tn", &name, "/f"]) }
}

/// The SIDs of the users who have the task.
fn registered() -> io::Result<Vec<String>> {
    let names = std::fs::read_dir(system_folder()?.join("Tasks"))?.flatten().filter_map(|e| e.file_name().into_string().ok());
    Ok(names.filter_map(|name| name.strip_prefix(NAME).filter(|sid| is_sid(sid)).map(str::to_owned)).collect())
}

/// Whether process `pid` runs this very executable.
pub fn runs_this_program(pid: u32) -> bool {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    // SAFETY: plain call; the handle is checked.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    // SAFETY: a valid handle that nothing else owns.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let mut path = vec![0u16; 32 << 10];
    let mut len = path.len() as u32;
    // SAFETY: `path` is writable for `len` units.
    if unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len) } == 0 {
        return false;
    }
    let same = |own: PathBuf| Some(own.canonicalize().ok()? == Path::new(&text(&path)).canonicalize().ok()?);
    std::env::current_exe().ok().and_then(same).unwrap_or(false)
}

/// The pipe of the window in this process's session, where the task's helper looks for it.
pub fn pipe_suffix() -> io::Result<String> {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let mut session = 0;
    // SAFETY: a writable u32.
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(format!("task-{session}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_in_the_protected_folder_is_accepted() {
        let root = std::env::temp_dir().join(format!("something-protected-{}", std::process::id()));
        let (inside, outside) = (root.join("Files").join("App"), root.join("Files Else"));
        for folder in [&inside, &outside] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("a.exe"), "").unwrap();
        }
        let folder = root.join("Files");
        assert!(is_below(&inside.join("a.exe"), &folder));
        assert!(!is_below(&outside.join("a.exe"), &folder));
        assert!(!is_below(&inside.join("..").join("..").join("Files Else").join("a.exe"), &folder));
        assert!(!is_below(&inside.join("missing.exe"), &folder));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(program_files().unwrap().is_dir());
        // The test runs from the build folder.
        assert!(!is_protected());
    }

    #[test]
    fn a_task_is_only_set_up_for_the_own_account_from_a_protected_place() {
        let own = user_sid().unwrap();
        assert!(is_sid(&own), "{own}");
        assert_eq!(run_command(true, Some("S-1-5-21-1-2-3-1001")), OTHER_ACCOUNT);
        assert_eq!(run_command(true, Some(&own)), UNPROTECTED);
        assert_eq!(run_command(true, None), FAILED);
        for sid in ["", "x", "S-1-5 /f", "S-1-5\\x"] {
            assert_eq!(run_command(false, Some(sid)), FAILED, "{sid:?}");
        }
    }

    #[test]
    fn the_path_is_escaped_in_the_definition() {
        let xml = definition(r"C:\Program Files\A & B\Something.exe", "S-1-5-21-1", "HighestAvailable");
        assert!(xml.contains(r#"<Command>"C:\Program Files\A &amp; B\Something.exe"</Command>"#));
        assert!(xml.contains("<UserId>S-1-5-21-1</UserId>"));
    }

    #[test]
    fn a_process_of_another_program_is_told_apart() {
        assert!(runs_this_program(std::process::id()));
        let mut other = std::process::Command::new(system_folder().unwrap().join("ping.exe"))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let same = runs_this_program(other.id());
        other.kill().unwrap();
        other.wait().unwrap();
        assert!(!same);
        assert!(!runs_this_program(0));
    }
}
