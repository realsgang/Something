//! New versions of Something: looks for them on GitHub on a worker thread and, on Windows, installs
//! one with its installer when the user asks for it.
//!
//! All that is asked of GitHub is the newest release's `SHA256SUMS`, whose file names tell the
//! version. That a checksum fits shows that the download is whole; both come from the same place,
//! so what they are trusted for is GitHub's https and the account the releases are made with.

use crate::http;
#[cfg(windows)]
use crate::i18n::tr;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use std::io;
use std::time::{Duration, Instant};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Tells the installer that Something started it: it asks Something to exit, and starts it again.
#[cfg(windows)]
const INSTALLER_ARGS: [&str; 4] = ["/SP-", "/SILENT", "/NORESTART", "/UPDATE=1"];

const HOST: &str = "github.com";
const RELEASES: &str = "/realsgang/Something/releases";
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// After a check that failed: right after signing in there is often no network yet.
const RETRY_INTERVAL: Duration = Duration::from_secs(15 * 60);
const PATIENCE: Duration = Duration::from_secs(20);
/// The list has a line for each platform's file.
const MAX_LIST: usize = 64 * 1024;
#[cfg(windows)]
const MAX_INSTALLER: usize = 200 << 20;

/// How the file for this platform ends.
const FILE_END: &str = if cfg!(windows) {
    "-windows-x64-setup.exe"
} else if cfg!(target_os = "macos") {
    "-macos-universal.dmg"
} else {
    "-linux-x64.deb"
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Version(u32, u32, u32);

impl Version {
    /// Digits only, as the version ends up in a path and an address.
    fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.').map(|part| part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse().ok()).flatten());
        let version = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// A release with a file for this platform.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Release {
    pub version: Version,
    #[cfg_attr(not(windows), allow(dead_code))]
    sha256: String,
}

impl Release {
    /// The release a `SHA256SUMS` belongs to: lines of a checksum and a file name.
    fn from_sums(sums: &str) -> Option<Release> {
        sums.lines().find_map(|line| {
            let (sha256, name) = line.split_once(char::is_whitespace)?;
            let version = name.trim_start_matches([' ', '*']).trim_end().strip_prefix("something-v")?.strip_suffix(FILE_END)?;
            let valid = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
            Some(Release { version: Version::parse(version)?, sha256: valid.then(|| sha256.to_ascii_lowercase())? })
        })
    }

    #[cfg(test)]
    pub fn test(version: &str) -> Release {
        Release { version: Version::parse(version).unwrap(), sha256: String::new() }
    }

    /// Where to read about the release and download it by hand.
    pub fn page(&self) -> String {
        format!("https://{HOST}{RELEASES}/tag/v{}", self.version)
    }

    fn is_newer(&self) -> bool {
        Version::parse(VERSION).is_some_and(|current| self.version > current)
    }
}

/// The newest release, if it is newer than this program.
fn latest() -> io::Result<Option<Release>> {
    let sums = http::get(HOST, &format!("{RELEASES}/latest/download/SHA256SUMS"), MAX_LIST, PATIENCE)?;
    // One without a file for this platform is as good as none.
    Ok(Release::from_sums(&String::from_utf8_lossy(&sums)).filter(Release::is_newer))
}

/// What a check found.
pub struct Checked {
    /// The user asked for it, and wants to know also when there is nothing new.
    pub asked: bool,
    pub newer: io::Result<Option<Release>>,
}

enum Ask {
    Now,
    Automatic(bool),
}

/// The worker that looks for new versions, when asked and, if `automatic`, now and then.
pub struct Checker {
    ask: Sender<Ask>,
    pub results: Receiver<Checked>,
}

impl Checker {
    /// `notify` is called when there is a result.
    pub fn start(automatic: bool, notify: impl Fn() + Send + 'static) -> io::Result<Checker> {
        let (ask, asked) = unbounded();
        let (to_window, results) = unbounded();
        std::thread::Builder::new().name("update-check".into()).spawn(move || {
            #[cfg(windows)]
            let _ = crate::index::remove_own_dir(&download_dir());
            work(&asked, automatic, latest, |checked| {
                let sent = to_window.send(checked).is_ok();
                notify();
                sent
            });
        })?;
        Ok(Checker { ask, results })
    }

    /// One without a worker, and where its answers come from.
    #[cfg(test)]
    pub fn answering() -> (Sender<Checked>, Checker) {
        let (answers, results) = unbounded();
        (answers, Checker { ask: unbounded().0, results })
    }

    pub fn check_now(&self) {
        let _ = self.ask.send(Ask::Now);
    }

    pub fn set_automatic(&self, on: bool) {
        let _ = self.ask.send(Ask::Automatic(on));
    }
}

fn work(asked: &Receiver<Ask>, mut automatic: bool, latest: impl Fn() -> io::Result<Option<Release>>, send: impl Fn(Checked) -> bool) {
    let mut next = Instant::now();
    loop {
        let ask = if automatic { asked.recv_deadline(next) } else { asked.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        let by_user = match ask {
            Ok(Ask::Now) => true,
            Ok(Ask::Automatic(on)) => {
                automatic = on;
                continue;
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let newer = latest();
        next = Instant::now() + if newer.is_ok() { CHECK_INTERVAL } else { RETRY_INTERVAL };
        if !send(Checked { asked: by_user, newer }) {
            return;
        }
    }
}

/// Whether the installer put this copy where it is, and can replace it: its uninstaller is there.
/// Elsewhere than on Windows the user installs the new version.
pub fn can_install() -> bool {
    cfg!(windows) && std::env::current_exe().is_ok_and(|exe| exe.with_file_name("unins000.exe").is_file())
}

#[cfg(windows)]
fn download_dir() -> std::path::PathBuf {
    crate::index::data_dir().join("update")
}

/// Downloads the installer of `release` and runs it. It makes this program exit, so this only
/// returns when that did not come to pass: Windows' question was declined, or it failed.
#[cfg(windows)]
pub fn install(release: &Release) -> io::Result<()> {
    let name = format!("something-v{}{FILE_END}", release.version);
    let content = http::get(HOST, &format!("{RELEASES}/download/v{}/{name}", release.version), MAX_INSTALLER, PATIENCE)?;
    let dir = download_dir();
    crate::index::remove_own_dir(&dir)?;
    crate::index::ensure_own_dir(&dir)?;
    let path = dir.join(name);
    std::fs::write(&path, content)?;
    // Held until the installer is done, so that no other program puts another file in its place
    // before the user lets it have administrator rights.
    let _held = open_checked(&path, &release.sha256)?;
    let status = std::process::Command::new(&path).args(INSTALLER_ARGS).status()?;
    if status.success() {
        return Ok(());
    }
    Err(io::Error::other(tr("the installer was cancelled or failed", "설치가 취소되었거나 실패했습니다")))
}

/// Opens the file so that nothing can change, rename or delete it, and checks what is in it.
#[cfg(windows)]
fn open_checked(path: &std::path::Path, expected: &str) -> io::Result<std::fs::File> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    let mut file = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(path)?;
    let mut content = Vec::new();
    file.read_to_end(&mut content)?;
    if sha256(&content)? != expected {
        return Err(io::Error::other(tr("the download is damaged (wrong checksum)", "내려받은 파일이 손상되었습니다(체크섬 불일치)")));
    }
    Ok(file)
}

/// The checksum as lowercase hexadecimal digits.
#[cfg(windows)]
fn sha256(data: &[u8]) -> io::Result<String> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let len = u32::try_from(data.len()).map_err(io::Error::other)?;
    let mut hash = [0u8; 32];
    // SAFETY: the buffers are as large as stated and there is no secret.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), len, hash.as_mut_ptr(), 32) };
    if status != 0 {
        return Err(io::Error::other(format!("BCryptHash: {status:#x}")));
    }
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sums(version: &str) -> String {
        let hash = "AB".repeat(32);
        ["-linux-x64.deb", "-linux-x64.rpm", "-macos-universal.dmg", "-windows-x64-setup.exe"]
            .map(|end| format!("{hash}  something-v{version}{end}\n"))
            .concat()
    }

    #[test]
    fn versions_are_compared_by_number() {
        let version = |text| Version::parse(text).unwrap();
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert_eq!(version("0.7.0").to_string(), "0.7.0");
        assert!(Version::parse(VERSION).is_some(), "{VERSION}");
        for text in ["", "1", "1.2", "1.2.3.4", "1.2.x", "+1.2.3", "1.2.3-rc1", "1..3", r"..\1.2.3", "1.2.99999999999"] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
    }

    #[test]
    fn the_release_is_read_from_its_checksums() {
        let release = Release::from_sums(&sums("12.3.4")).unwrap();
        assert_eq!((release.version, release.sha256.as_str()), (Version(12, 3, 4), "ab".repeat(32).as_str()));
        assert_eq!(release.page(), "https://github.com/realsgang/Something/releases/tag/v12.3.4");
        // As sha256sum writes it for binary files, and with Windows' line ends.
        assert_eq!(Release::from_sums(&sums("12.3.4").replace("  ", " *").replace('\n', "\r\n")), Some(release.clone()));
        assert!(release.is_newer());
        assert!(!Release::from_sums(&sums(VERSION)).unwrap().is_newer());
        assert!(!Release::from_sums(&sums("0.0.1")).unwrap().is_newer());
    }

    #[test]
    fn a_list_without_a_valid_file_for_this_platform_has_no_release() {
        let hash = "ab".repeat(32);
        for list in [
            String::new(),
            "<html>Not found</html>".into(),
            format!("{hash}  something-v1.2.3-other.zip"),
            format!("{hash}  something-v1.2.x{FILE_END}"),
            format!("{hash}  something-v../../x{FILE_END}"),
            format!("ab  something-v1.2.3{FILE_END}"),
            format!("{}  something-v1.2.3{FILE_END}", "xy".repeat(32)),
        ] {
            assert_eq!(Release::from_sums(&list), None, "{list}");
        }
    }

    /// Runs the worker on these messages, then ends it; whether each check was asked for.
    fn checks(automatic: bool, asks: Vec<Ask>) -> Vec<bool> {
        let (ask, asked) = unbounded();
        let (tx, rx) = unbounded();
        let worker = std::thread::spawn(move || work(&asked, automatic, || Ok(None), |checked| tx.send(checked.asked).is_ok()));
        // An automatic check comes at once, before anything is asked.
        let first = automatic.then(|| rx.recv().unwrap());
        asks.into_iter().for_each(|a| ask.send(a).unwrap());
        drop(ask);
        worker.join().unwrap();
        first.into_iter().chain(rx.try_iter()).collect()
    }

    #[test]
    fn it_checks_by_itself_only_when_that_is_on() {
        assert_eq!(checks(true, vec![]), [false]);
        assert_eq!(checks(true, vec![Ask::Now]), [false, true]);
        assert!(checks(false, vec![]).is_empty());
        assert_eq!(checks(false, vec![Ask::Now]), [true]);
    }

    #[cfg(windows)]
    #[test]
    fn an_installer_is_checked_and_cannot_be_replaced_meanwhile() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let path = std::env::temp_dir().join(format!("something-update-test-{}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        assert!(open_checked(&path, &"0".repeat(64)).is_err());
        let held = open_checked(&path, &sha256(b"abc").unwrap()).unwrap();
        assert!(std::fs::write(&path, b"other").is_err());
        assert!(std::fs::remove_file(&path).is_err());
        drop(held);
        std::fs::remove_file(&path).unwrap();
    }

    /// Asks GitHub: `cargo test github_answers -- --ignored`.
    #[test]
    #[ignore = "needs the internet"]
    fn github_answers() {
        let sums = http::get(HOST, &format!("{RELEASES}/latest/download/SHA256SUMS"), MAX_LIST, PATIENCE).unwrap();
        assert!(Release::from_sums(&String::from_utf8(sums).unwrap()).is_some());
        assert!(http::get(HOST, &format!("{RELEASES}/download/v0.0.0/none"), MAX_LIST, PATIENCE).is_err());
    }
}
