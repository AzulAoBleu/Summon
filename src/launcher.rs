//! Launch-or-focus logic.

use std::ffi::c_void;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
};

use crate::config::{AppEntry, Kind, WhenRunning};
use crate::winutil::wide;

const SW_SHOWNORMAL: i32 = 1;
const SW_MINIMIZE: i32 = 6;
const SW_SHOWMINNOACTIVE: i32 = 7;
const SW_RESTORE: i32 = 9;
const GW_OWNER: u32 = 4;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_APPWINDOW: u32 = 0x0004_0000;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Launched,
    Focused,
    Minimized,
}

struct Search {
    exe_name: String, // lower-case file name, e.g. "chrome.exe"
    found: HWND,
}

fn file_name_lower(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
        .to_ascii_lowercase()
}

fn process_exe_name(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Some(file_name_lower(&full))
    }
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam as *mut Search);
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    // Skip owned windows (dialogs, popups) and tool windows: we want main windows.
    if !GetWindow(hwnd, GW_OWNER).is_null() {
        return 1;
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if ex & WS_EX_TOOLWINDOW != 0 && ex & WS_EX_APPWINDOW == 0 {
        return 1;
    }
    let mut title = [0u16; 4];
    if GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) == 0 {
        return 1; // no title -> not a real app window
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if let Some(name) = process_exe_name(pid) {
        if name == search.exe_name {
            search.found = hwnd;
            return 0; // stop enumerating
        }
    }
    1
}

/// Find a visible main window belonging to this app's process, if any.
/// Only desktop (.exe) apps are matched; Store apps and URLs are re-activated by Windows itself.
pub fn find_window(app: &AppEntry) -> Option<HWND> {
    if app.kind != Kind::Exe {
        return None;
    }
    let wanted = match app.match_exe.as_deref().map(str::trim) {
        Some(m) if !m.is_empty() => file_name_lower(m),
        _ => file_name_lower(&app.target),
    };
    let mut search = Search { exe_name: wanted, found: std::ptr::null_mut() };
    unsafe {
        EnumWindows(Some(enum_cb), &mut search as *mut Search as LPARAM);
    }
    if search.found.is_null() {
        None
    } else {
        Some(search.found)
    }
}

pub fn is_running(app: &AppEntry) -> bool {
    find_window(app).is_some()
}

fn focus(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

fn opt_wide(s: &str) -> Option<Vec<u16>> {
    if s.trim().is_empty() {
        None
    } else {
        Some(wide(s))
    }
}

/// Start the app. `minimized` is used for login preloading.
pub fn launch(app: &AppEntry, minimized: bool) -> Result<(), String> {
    let (file, params, verb) = match app.kind {
        Kind::Exe => (
            app.target.clone(),
            app.args.clone(),
            if app.run_as_admin { "runas" } else { "open" },
        ),
        Kind::Url => (app.target.clone(), String::new(), "open"),
        Kind::Store => (
            "explorer.exe".to_string(),
            format!("shell:AppsFolder\\{}", app.target),
            "open",
        ),
    };
    if file.trim().is_empty() {
        return Err(format!("{} has no target set.", app.name));
    }

    let dir = if app.kind == Kind::Exe {
        Path::new(&app.target)
            .parent()
            .filter(|p| p.is_dir())
            .map(|p| p.to_string_lossy().into_owned())
    } else {
        None
    };

    let verb_w = wide(verb);
    let file_w = wide(&file);
    let params_w = opt_wide(&params);
    let dir_w = dir.as_deref().and_then(opt_wide);
    let show = if minimized { SW_SHOWMINNOACTIVE } else { SW_SHOWNORMAL };

    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut::<c_void>(),
            verb_w.as_ptr(),
            file_w.as_ptr(),
            params_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            dir_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            show,
        )
    } as isize;

    if ret > 32 {
        return Ok(());
    }
    Err(match ret {
        2 | 3 => format!("Couldn't find {} (is the path still correct?)", app.name),
        5 if app.run_as_admin => format!("Admin launch of {} was cancelled.", app.name),
        5 => format!("Windows denied access to {}.", app.name),
        code => format!("Windows couldn't start {} (error {code}).", app.name),
    })
}

/// What the hotkey does: focus a running window, or start the app.
pub fn activate(app: &AppEntry) -> Result<Outcome, String> {
    if app.when_running != WhenRunning::NewWindow {
        if let Some(hwnd) = find_window(app) {
            let already_front = unsafe { GetForegroundWindow() } == hwnd;
            if app.when_running == WhenRunning::FocusToggle && already_front {
                unsafe {
                    ShowWindow(hwnd, SW_MINIMIZE);
                }
                return Ok(Outcome::Minimized);
            }
            focus(hwnd);
            return Ok(Outcome::Focused);
        }
    }
    launch(app, false)?;
    Ok(Outcome::Launched)
}
