#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(dead_code)]

mod config;
mod hotkey;
mod scanner;
mod sounds;

#[cfg(windows)]
mod launcher;
#[cfg(windows)]
mod startup;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod winutil;

#[cfg(windows)]
fn main() {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, RegisterWindowMessageW};
    use winutil::wide;

    let startup = std::env::args().any(|a| a == "--startup");

    let show_msg = unsafe { RegisterWindowMessageW(wide("SummonShowSettings").as_ptr()) };

    // Single instance: a second launch just asks the first one to show its window.
    let _mutex = unsafe { CreateMutexW(std::ptr::null(), 0, wide("Local\\SummonHotkeyLauncher").as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            PostMessageW(0xffff as usize as *mut c_void as HWND, show_msg, 0, 0);
        }
        return;
    }

    if let Err(e) = ui::run(startup, show_msg) {
        native_windows_gui::simple_message("Summon", &format!("Summon could not start:\n{e}"));
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Summon only runs on Windows.");
}
