//! Getting a file from the web over https.

use crate::trf;
use std::io;
use std::time::Duration;

/// The content of `https://{host}{path}`, at most `max` bytes. Redirections are followed, to https
/// only. `patience` is how long the server may keep silent.
#[cfg(windows)]
pub fn get(host: &str, path: &str, max: usize, patience: Duration) -> io::Result<Vec<u8>> {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_COOKIES, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    };

    struct Handle(*mut c_void);
    impl Handle {
        fn new(handle: *mut c_void) -> io::Result<Self> {
            if handle.is_null() { Err(io::Error::last_os_error()) } else { Ok(Self(handle)) }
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
    // Windows has no text for WinHTTP's error numbers.
    let failed = || io::Error::other(trf!("no connection to {host} ({})", "{host}에 연결할 수 없습니다 ({})", io::Error::last_os_error().raw_os_error().unwrap_or(0)));

    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (agent, server_name, verb, path) = (wide("Something"), wide(host), wide("GET"), wide(path));
    let patience = patience.as_millis() as i32;
    // SAFETY: the strings are NUL-terminated and outlive the calls, the handles are open (and are
    // closed in reverse order), and the buffers are as large as stated.
    unsafe {
        let session = Handle::new(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, patience, patience, patience, patience);
        let server = Handle::new(WinHttpConnect(session.0, server_name.as_ptr(), 443, 0))?;
        let request =
            Handle::new(WinHttpOpenRequest(server.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE))?;
        let cookies = WINHTTP_DISABLE_COOKIES;
        WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const cookies).cast(), 4);
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(failed());
        }
        let (mut status, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        if WinHttpQueryHeaders(request.0, what, null(), (&raw mut status).cast(), &mut size, null_mut()) == 0 {
            return Err(failed());
        }
        if status != 200 {
            return Err(io::Error::other(format!("{host}: HTTP {status}")));
        }
        let mut reply = Vec::new();
        let mut part = [0u8; 16 * 1024];
        loop {
            let mut read = 0;
            if WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut read) == 0 {
                return Err(failed());
            }
            if read == 0 {
                return Ok(reply);
            }
            if reply.len() + read as usize > max {
                return Err(io::Error::other(format!("{host}: more than {max} bytes")));
            }
            reply.extend_from_slice(&part[..read as usize]);
        }
    }
}

/// `curl` does it: macOS and nearly every Linux have it.
#[cfg(not(windows))]
pub fn get(host: &str, path: &str, max: usize, patience: Duration) -> io::Result<Vec<u8>> {
    let seconds = |time: Duration| time.as_secs().max(1).to_string();
    let output = std::process::Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--user-agent", "Something"])
        .args(["--connect-timeout", &seconds(patience), "--max-time", &seconds(patience * 10), "--max-filesize", &max.to_string()])
        .arg(format!("https://{host}{path}"))
        .output()?;
    if output.status.success() && output.stdout.len() <= max {
        return Ok(output.stdout);
    }
    let why = String::from_utf8_lossy(&output.stderr);
    Err(io::Error::other(trf!("no connection to {host} ({})", "{host}에 연결할 수 없습니다 ({})", why.trim())))
}
