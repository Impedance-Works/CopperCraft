//! Updates on Windows. The feed and the installer come over HTTPS through Windows' own HTTP client,
//! with its certificate checks and the user's proxy. The installer is kept in a folder only this user
//! can write, and runs after CopperCraft has quit.

use std::ffi::{OsStr, OsString, c_void};
use std::io::Read;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation};
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION, SetFileSecurityW, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath};

use crate::{Channel, feed};

/// The public key every feed and package is signed with. build.rs makes sure a packaged copy has it.
const KEY: Option<&str> = option_env!("COPPERCRAFT_UPDATE_KEY");
const FEED_LIMIT: usize = 1 << 20;
const INSTALLER_LIMIT: usize = 1 << 30;
/// How often a download tells how far it is.
const STEP: usize = 256 * 1024;

/// Whether the installer put this copy here, so that it can also replace it.
pub fn installed() -> bool {
    folder().is_some_and(|f| f.join("Uninstall.exe").is_file())
}

fn folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

/// A downloaded installer that was genuine when it was saved.
pub struct Installer {
    path: PathBuf,
    package: feed::Package,
}

/// The newest build on this channel, downloaded and checked, if it is newer than this copy.
/// Takes as long as the download, and tells `news` its version, the bytes so far and all of them.
/// `stop` is asked now and then whether anybody still waits.
pub fn fetch(channel: Channel, stop: &dyn Fn() -> bool, news: &dyn Fn(&str, usize, usize)) -> Result<Option<Installer>, String> {
    let (key, ours) = KEY.zip(crate::build()).ok_or("this copy was not built to update itself")?;
    let Some(package) = feed::newer(&get(channel.feed(), FEED_LIMIT, stop, &|_| {})?, key, "windows", ours)? else { return Ok(None) };
    if package.length > INSTALLER_LIMIT {
        return Err(format!("the update {} is too large", package.title));
    }
    let folder = private_folder().map_err(|e| format!("could not make a folder for the update: {e}"))?;
    let path = folder.join(format!("CopperCraft-{}-Setup.exe", package.number()));
    if !std::fs::read(&path).is_ok_and(|data| package.is_genuine(&data, key)) {
        let data = get(&package.url, package.length, stop, &|got| news(&package.version(), got, package.length))?;
        if !package.is_genuine(&data, key) {
            return Err(format!("the download of {} is not signed by CopperCraft, so it was not installed", package.title));
        }
        // Nothing else belongs here: older downloads, or a file beside the installer it might load.
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let _ = if entry.path().is_dir() { std::fs::remove_dir_all(entry.path()) } else { std::fs::remove_file(entry.path()) };
        }
        std::fs::write(&path, data).map_err(|e| format!("could not save the update: {e}"))?;
    }
    Ok(Some(Installer { path, package }))
}

impl Installer {
    pub fn version(&self) -> String {
        self.package.version()
    }

    /// Start it in place of this copy, without questions; `reopen` opens CopperCraft when it is done.
    /// Call it last: it replaces this program.
    pub fn run(&self, reopen: bool) -> Result<(), String> {
        let refused = || format!("the installer of {} was changed after its download, so it was not run", self.package.title);
        // Others may read the file but not write, rename or delete it while this handle is open. The
        // installer inherits the handle, so the file that was checked is the one that runs, to its end.
        let mut file = std::fs::OpenOptions::new().read(true).share_mode(1).open(&self.path).map_err(|_| refused())?;
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(|_| refused())?;
        if !KEY.is_some_and(|key| self.package.is_genuine(&data, key)) {
            return Err(refused());
        }
        let folder = folder().ok_or("could not find the folder CopperCraft is in")?;
        // SAFETY: the handle belongs to `file`, which outlives both calls.
        if unsafe { SetHandleInformation(file.as_raw_handle(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(last("could not hold the installer"));
        }
        // NSIS takes the rest of the line after /D= as the folder, without quotes.
        let mut to = OsString::from("/D=");
        to.push(folder);
        let started = std::process::Command::new(&self.path).arg("/S").args(reopen.then_some("/REOPEN")).raw_arg(to).current_dir(self.path.parent().unwrap_or(Path::new("."))).spawn();
        started.map(drop).map_err(|e| format!("could not start the installer: {e}"))
    }
}

fn last(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// # Safety
/// `text` points to a string that ends in a zero.
unsafe fn string(text: *const u16) -> OsString {
    unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        OsString::from_wide(std::slice::from_raw_parts(text, len))
    }
}

/// `CopperCraft\Updates` in the user's local data, which only the user, Windows and administrators can open.
fn private_folder() -> Result<PathBuf, String> {
    let mut folder = {
        let mut text = null_mut();
        // SAFETY: on success `text` is a string that is ours to free.
        unsafe {
            let failed = SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, null_mut(), &mut text) != 0;
            let path = if failed { None } else { Some(PathBuf::from(string(text))) };
            CoTaskMemFree(text.cast());
            path.ok_or("Windows did not say where")?
        }
    };
    for name in ["CopperCraft", "Updates"] {
        folder.push(name);
        // A link here could lead to a folder that others can write.
        if std::fs::symlink_metadata(&folder).is_ok_and(|m| !m.is_dir() || m.file_type().is_symlink()) {
            return Err(format!("{} is not a plain folder", folder.display()));
        }
    }
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let user = user()?.to_string_lossy().into_owned();
    let rights = wide(format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"));
    // SAFETY: `rights` and the path end in a zero, and the descriptor is ours to free.
    unsafe {
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(rights.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) == 0 {
            return Err(last("rights"));
        }
        let set = SetFileSecurityW(wide(&folder).as_ptr(), DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, descriptor);
        let error = last("rights");
        LocalFree(descriptor);
        if set == 0 { Err(error) } else { Ok(folder) }
    }
}

/// The user this program runs as, as Windows writes it in access rights.
fn user() -> Result<OsString, String> {
    // SAFETY: the buffer is aligned for TOKEN_USER and larger than one with the longest identifier.
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(last("user"));
        }
        let (mut buffer, mut size) = ([0u64; 32], 0);
        let got = GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), size_of_val(&buffer) as u32, &mut size);
        let error = last("user");
        CloseHandle(token);
        if got == 0 {
            return Err(error);
        }
        let mut text = null_mut();
        if ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) == 0 {
            return Err(last("user"));
        }
        let user = string(text);
        LocalFree(text.cast());
        Ok(user)
    }
}

/// A WinHTTP handle, closed when it goes.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: made by WinHTTP and closed once; closing none is an error it only reports.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self, String> {
        if handle.is_null() { Err(last("could not connect")) } else { Ok(Self(handle)) }
    }

    fn set(&self, option: u32, value: u32) -> bool {
        // SAFETY: every option used here takes one u32.
        unsafe { WinHttpSetOption(self.0, option, (&raw const value).cast(), 4) != 0 }
    }
}

/// The file at an https address, of at most `limit` bytes. Never over plain HTTP, never from a cache
/// (one may keep the feed for hours), and without any name, password or cookie. `news` gets
/// the bytes so far, at the start and every [`STEP`].
fn get(url: &str, limit: usize, stop: &dyn Fn() -> bool, news: &dyn Fn(usize)) -> Result<Vec<u8>, String> {
    let (host, path) = url.strip_prefix("https://").and_then(|u| u.split_once('/')).ok_or("updates only come over https")?;
    let (agent, host, path, verb) = (wide(concat!("CopperCraft/", env!("CARGO_PKG_VERSION"))), wide(host), wide(format!("/{path}")), wide("GET"));
    let headers = wide("Cache-Control: no-cache\r\n");
    // SAFETY: each string ends in a zero and outlives the calls, and each handle is checked before use.
    unsafe {
        let session = Handle::new(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        // Older Windows 10 has no TLS 1.3 and refuses to hear of it.
        let tls = [WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2];
        if !tls.into_iter().any(|t| session.set(WINHTTP_OPTION_SECURE_PROTOCOLS, t)) {
            return Err(last("could not ask for TLS 1.2"));
        }
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 30_000);
        let server = Handle::new(WinHttpConnect(session.0, host.as_ptr(), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(server.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH))?;
        if !request.set(WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP)
            || !request.set(WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION)
        {
            return Err(last("could not set up the connection"));
        }
        if WinHttpSendRequest(request.0, headers.as_ptr(), u32::MAX, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(last("could not connect"));
        }
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), (&raw mut status).cast(), &mut size, null_mut());
        if status != 200 {
            return Err(format!("the server answered {status}"));
        }
        let (mut data, mut part) = (Vec::new(), vec![0u8; 1 << 16]);
        news(0);
        loop {
            let mut read = 0;
            if WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut read) == 0 {
                return Err(last("the connection was lost"));
            }
            if read == 0 {
                return Ok(data);
            }
            let before = data.len();
            data.extend_from_slice(&part[..read as usize]);
            if before / STEP != data.len() / STEP {
                news(data.len());
            }
            if data.len() > limit {
                return Err("the server sent more than expected".into());
            }
            if stop() {
                return Err("stopped".into());
            }
        }
    }
}
