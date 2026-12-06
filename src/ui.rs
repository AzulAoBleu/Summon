//! Tray icon, settings window, hotkey registration. Built on native-windows-gui (plain Win32).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use native_windows_gui as nwg;
use windows_sys::Win32::Foundation::{GetLastError, HWND};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

use crate::config::{self, AppEntry, Config, SoundSet, WhenRunning};
use crate::hotkey::{self, HotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN};
use crate::launcher::{self, Outcome};
use crate::scanner::{self, Found};
use crate::sounds::{self, SoundKind};
use crate::startup;

const WM_KEYDOWN: u32 = 0x0100;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_HOTKEY: u32 = 0x0312;
const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;
const ICON_BYTES: &[u8] = include_bytes!("../assets/icon.ico");
const BUILTIN_TEXT: &str = "(built-in tone)";
const SOUND_TITLES: [&str; 3] = ["Success sound", "Conflict sound", "Failure sound"];

#[derive(Default)]
struct SoundRow {
    label: nwg::Label,
    path: nwg::TextInput,
    browse: nwg::Button,
    clear: nwg::Button,
}

#[derive(Default)]
pub struct App {
    // --- window, tray ---
    window: nwg::Window,
    icon: nwg::Icon,
    tray: nwg::TrayNotification,
    tray_menu: nwg::Menu,
    mi_open: nwg::MenuItem,
    mi_pause: nwg::MenuItem,
    mi_sep: nwg::MenuSeparator,
    mi_quit: nwg::MenuItem,
    notice: nwg::Notice,

    // --- app list (left) ---
    lbl_apps: nwg::Label,
    list: nwg::ListBox<String>,
    btn_scan: nwg::Button,
    btn_folder: nwg::Button,
    btn_manual: nwg::Button,
    btn_remove: nwg::Button,

    // --- selected app form (right) ---
    lbl_name: nwg::Label,
    in_name: nwg::TextInput,
    lbl_target: nwg::Label,
    in_target: nwg::TextInput,
    btn_browse_target: nwg::Button,
    lbl_args: nwg::Label,
    in_args: nwg::TextInput,
    lbl_match: nwg::Label,
    in_match: nwg::TextInput,
    lbl_hotkey: nwg::Label,
    lbl_hotkey_value: nwg::Label,
    btn_record: nwg::Button,
    btn_hk_clear: nwg::Button,
    lbl_when: nwg::Label,
    cmb_when: nwg::ComboBox<&'static str>,
    chk_admin: nwg::CheckBox,
    chk_preload: nwg::CheckBox,
    chk_override: nwg::CheckBox,
    app_rows: [SoundRow; 3],
    btn_apply: nwg::Button,

    // --- global settings (bottom) ---
    lbl_global: nwg::Label,
    chk_sounds: nwg::CheckBox,
    chk_notify: nwg::CheckBox,
    chk_autostart: nwg::CheckBox,
    btn_export: nwg::Button,
    btn_import: nwg::Button,
    lbl_global_sounds: nwg::Label,
    global_rows: [SoundRow; 3],

    // --- scan results dialog ---
    scan_win: nwg::Window,
    scan_hint: nwg::Label,
    scan_list: nwg::ListBox<String>,
    scan_add: nwg::Button,
    scan_cancel: nwg::Button,

    // --- hotkey recorder dialog ---
    rec_win: nwg::Window,
    rec_label: nwg::Label,

    // --- state ---
    cfg: RefCell<Config>,
    editing: Cell<Option<usize>>,
    pending_hotkey: Cell<Option<HotKey>>,
    editing_sounds: RefCell<SoundSet>,
    found: RefCell<Vec<Found>>,
    scan_slot: Arc<Mutex<Option<Result<Vec<Found>, String>>>>,
    hk_map: RefCell<HashMap<i32, u64>>,
    paused: Cell<bool>,
    show_msg: Cell<u32>,
}

// ---------- small builders ----------

type R = Result<(), nwg::NwgError>;

fn mk_label(parent: &nwg::Window, l: &mut nwg::Label, text: &str, pos: (i32, i32), size: (i32, i32)) -> R {
    nwg::Label::builder().text(text).position(pos).size(size).parent(parent).build(l)
}

fn mk_button(parent: &nwg::Window, b: &mut nwg::Button, text: &str, pos: (i32, i32), size: (i32, i32)) -> R {
    nwg::Button::builder().text(text).position(pos).size(size).parent(parent).build(b)
}

fn mk_input(parent: &nwg::Window, t: &mut nwg::TextInput, pos: (i32, i32), size: (i32, i32), readonly: bool) -> R {
    nwg::TextInput::builder().position(pos).size(size).readonly(readonly).parent(parent).build(t)
}

fn mk_check(parent: &nwg::Window, c: &mut nwg::CheckBox, text: &str, pos: (i32, i32), size: (i32, i32)) -> R {
    nwg::CheckBox::builder()
        .text(text)
        .check_state(nwg::CheckBoxState::Unchecked)
        .position(pos)
        .size(size)
        .parent(parent)
        .build(c)
}

fn mk_sound_row(parent: &nwg::Window, row: &mut SoundRow, title: &str, x0: i32, y: i32, input_w: i32) -> R {
    mk_label(parent, &mut row.label, title, (x0, y + 3), (120, 22))?;
    mk_input(parent, &mut row.path, (x0 + 125, y), (input_w, 24), true)?;
    mk_button(parent, &mut row.browse, "Browse…", (x0 + 130 + input_w, y), (60, 24))?;
    mk_button(parent, &mut row.clear, "Reset", (x0 + 195 + input_w, y), (55, 24))?;
    Ok(())
}

fn show_sound_path(row: &SoundRow, p: Option<&str>) {
    let text = match p {
        Some(p) => Path::new(p)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(p)
            .to_string(),
        None => BUILTIN_TEXT.to_string(),
    };
    row.path.set_text(&text);
}

fn checked(c: &nwg::CheckBox) -> bool {
    c.check_state() == nwg::CheckBoxState::Checked
}

fn set_checked(c: &nwg::CheckBox, v: bool) {
    c.set_check_state(if v { nwg::CheckBoxState::Checked } else { nwg::CheckBoxState::Unchecked });
}

// ---------- entry point ----------

pub fn run(startup_flag: bool, show_msg: u32) -> Result<(), nwg::NwgError> {
    nwg::init()?;
    let _ = nwg::Font::set_global_family("Segoe UI");

    let mut app = App::default();
    app.build()?;
    app.cfg.replace(config::load());
    app.show_msg.set(show_msg);
    let app = Rc::new(app);

    // Window/control events
    let ui = app.clone();
    let _h1 = nwg::full_bind_event_handler(&app.window.handle, move |evt, data, handle| {
        ui.on_main_event(evt, data, handle);
    });

    // Scan dialog events
    let ui = app.clone();
    let _h2 = nwg::full_bind_event_handler(&app.scan_win.handle, move |evt, data, handle| {
        ui.on_scan_event(evt, data, handle);
    });

    // Recorder dialog: close just hides it
    let ui = app.clone();
    let _h3 = nwg::full_bind_event_handler(&app.rec_win.handle, move |evt, data, handle| {
        if evt == nwg::Event::OnWindowClose && handle == ui.rec_win.handle {
            if let nwg::EventData::OnWindowClose(d) = &data {
                d.close(false);
            }
            ui.rec_win.set_visible(false);
        }
    });

    // Raw messages on the main window: hotkeys + "show settings" from a second launch.
    let ui = app.clone();
    let _r1 = nwg::bind_raw_event_handler(&app.window.handle, 0x10001, move |_h, msg, w, _l| {
        if msg == WM_HOTKEY {
            ui.trigger_hotkey(w as i32);
            return Some(0);
        }
        let show = ui.show_msg.get();
        if show != 0 && msg == show {
            ui.show_settings();
            return Some(0);
        }
        None
    });

    // Raw key capture on the recorder dialog.
    let ui = app.clone();
    let _r2 = nwg::bind_raw_event_handler(&app.rec_win.handle, 0x10002, move |_h, msg, w, _l| {
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            ui.on_record_key(w as u32);
            return Some(0);
        }
        None
    });

    app.refresh_all();
    app.register_all();

    if startup_flag {
        app.start_preload();
    }

    nwg::dispatch_thread_events();
    app.unregister_all();
    Ok(())
}

impl App {
    fn build(&mut self) -> R {
        nwg::Icon::builder().source_bin(Some(ICON_BYTES)).build(&mut self.icon)?;

        // ----- main window (starts hidden; lives in the tray) -----
        nwg::Window::builder()
            .size((880, 690))
            .center(true)
            .title("Summon — hotkey launcher")
            .icon(Some(&self.icon))
            .flags(nwg::WindowFlags::WINDOW)
            .build(&mut self.window)?;

        // ----- tray -----
        nwg::TrayNotification::builder()
            .parent(&self.window)
            .icon(Some(&self.icon))
            .tip(Some("Summon"))
            .build(&mut self.tray)?;
        nwg::Menu::builder().popup(true).parent(&self.window).build(&mut self.tray_menu)?;
        nwg::MenuItem::builder().text("Open settings").parent(&self.tray_menu).build(&mut self.mi_open)?;
        nwg::MenuItem::builder().text("Pause hotkeys").parent(&self.tray_menu).build(&mut self.mi_pause)?;
        nwg::MenuSeparator::builder().parent(&self.tray_menu).build(&mut self.mi_sep)?;
        nwg::MenuItem::builder().text("Quit Summon").parent(&self.tray_menu).build(&mut self.mi_quit)?;
        nwg::Notice::builder().parent(&self.window).build(&mut self.notice)?;

        let w = &self.window;

        // ----- left: app list -----
        mk_label(w, &mut self.lbl_apps, "Your apps", (10, 10), (200, 20))?;
        nwg::ListBox::<String>::builder()
            .position((10, 32))
            .size((310, 380))
            .collection(Vec::new())
            .parent(w)
            .build(&mut self.list)?;
        mk_button(w, &mut self.btn_scan, "Scan apps…", (10, 420), (100, 28))?;
        mk_button(w, &mut self.btn_folder, "Add folder…", (115, 420), (100, 28))?;
        mk_button(w, &mut self.btn_manual, "Add manual", (220, 420), (100, 28))?;
        mk_button(w, &mut self.btn_remove, "Remove selected", (10, 454), (310, 28))?;

        // ----- right: selected app -----
        let lx = 340;
        let ix = 475;
        mk_label(w, &mut self.lbl_name, "Name", (lx, 13), (130, 20))?;
        mk_input(w, &mut self.in_name, (ix, 10), (385, 24), false)?;
        mk_label(w, &mut self.lbl_target, "Target (exe / URL)", (lx, 47), (130, 20))?;
        mk_input(w, &mut self.in_target, (ix, 44), (295, 24), false)?;
        mk_button(w, &mut self.btn_browse_target, "Browse…", (775, 44), (85, 24))?;
        mk_label(w, &mut self.lbl_args, "Arguments", (lx, 81), (130, 20))?;
        mk_input(w, &mut self.in_args, (ix, 78), (385, 24), false)?;
        mk_label(w, &mut self.lbl_match, "Match process (optional)", (lx, 115), (135, 20))?;
        mk_input(w, &mut self.in_match, (ix, 112), (385, 24), false)?;

        mk_label(w, &mut self.lbl_hotkey, "Hotkey", (lx, 149), (130, 20))?;
        mk_label(w, &mut self.lbl_hotkey_value, "None", (ix, 149), (150, 20))?;
        mk_button(w, &mut self.btn_record, "Record…", (635, 144), (100, 28))?;
        mk_button(w, &mut self.btn_hk_clear, "Clear", (740, 144), (60, 28))?;

        mk_label(w, &mut self.lbl_when, "If already running", (lx, 185), (130, 20))?;
        nwg::ComboBox::<&'static str>::builder()
            .collection(vec![
                "Focus the existing window",
                "Focus it, or minimize if already focused",
                "Always open a new window",
            ])
            .selected_index(Some(0))
            .position((ix, 182))
            .size((385, 28))
            .parent(w)
            .build(&mut self.cmb_when)?;

        mk_check(w, &mut self.chk_admin, "Run as administrator", (ix, 220), (385, 22))?;
        mk_check(w, &mut self.chk_preload, "Preload minimized at login (uses RAM, opens instantly)", (ix, 246), (385, 22))?;
        mk_check(w, &mut self.chk_override, "Use custom sounds for this app", (ix, 282), (385, 22))?;
        for i in 0..3 {
            mk_sound_row(w, &mut self.app_rows[i], SOUND_TITLES[i], lx, 312 + 30 * i as i32, 250)?;
        }
        mk_button(w, &mut self.btn_apply, "Apply changes to this app", (ix, 412), (385, 32))?;

        // ----- bottom: global -----
        mk_label(w, &mut self.lbl_global, "Global settings", (10, 500), (200, 20))?;
        mk_check(w, &mut self.chk_sounds, "Play sounds", (10, 526), (110, 22))?;
        mk_check(w, &mut self.chk_notify, "Show notifications", (130, 526), (150, 22))?;
        mk_check(w, &mut self.chk_autostart, "Start with Windows", (290, 526), (150, 22))?;
        mk_button(w, &mut self.btn_export, "Export config…", (640, 522), (110, 28))?;
        mk_button(w, &mut self.btn_import, "Import config…", (755, 522), (105, 28))?;
        mk_label(w, &mut self.lbl_global_sounds, "Default sounds (used by every app unless it overrides them)", (10, 562), (500, 20))?;
        for i in 0..3 {
            mk_sound_row(w, &mut self.global_rows[i], SOUND_TITLES[i], 10, 588 + 30 * i as i32, 400)?;
        }

        // ----- scan results dialog -----
        nwg::Window::builder()
            .size((440, 500))
            .center(true)
            .title("Add apps")
            .icon(Some(&self.icon))
            .flags(nwg::WindowFlags::WINDOW)
            .build(&mut self.scan_win)?;
        let sw = &self.scan_win;
        mk_label(sw, &mut self.scan_hint, "Select the apps to add (Ctrl/Shift-click for several):", (10, 10), (420, 20))?;
        nwg::ListBox::<String>::builder()
            .position((10, 34))
            .size((420, 380))
            .collection(Vec::new())
            .flags(nwg::ListBoxFlags::VISIBLE | nwg::ListBoxFlags::MULTI_SELECT)
            .parent(sw)
            .build(&mut self.scan_list)?;
        mk_button(sw, &mut self.scan_add, "Add selected", (10, 425), (205, 32))?;
        mk_button(sw, &mut self.scan_cancel, "Cancel", (225, 425), (205, 32))?;

        // ----- hotkey recorder dialog -----
        nwg::Window::builder()
            .size((360, 110))
            .center(true)
            .title("Record hotkey")
            .icon(Some(&self.icon))
            .flags(nwg::WindowFlags::WINDOW)
            .build(&mut self.rec_win)?;
        mk_label(
            &self.rec_win,
            &mut self.rec_label,
            "Press the key combination you want…\n(Esc to cancel)",
            (20, 25),
            (320, 60),
        )?;

        Ok(())
    }

    // ---------- tray / window helpers ----------

    fn hwnd(&self) -> HWND {
        self.window
            .handle
            .hwnd()
            .map(|h| h as HWND)
            .unwrap_or(std::ptr::null_mut())
    }

    fn show_settings(&self) {
        self.refresh_all();
        self.window.set_visible(true);
        unsafe {
            SetForegroundWindow(self.hwnd());
        }
    }

    fn notify(&self, title: &str, text: &str, flags: nwg::TrayNotificationFlags) {
        if self.cfg.borrow().notifications_enabled {
            self.tray.show(text, Some(title), Some(flags), None);
        }
    }

    fn error_box(&self, msg: &str) {
        nwg::modal_error_message(&self.window, "Summon", msg);
    }

    fn save(&self) {
        if let Err(e) = config::save(&self.cfg.borrow()) {
            self.error_box(&format!("Could not save settings:\n{e}"));
        }
    }

    // ---------- event routing ----------

    fn on_main_event(self: &Rc<Self>, evt: nwg::Event, data: nwg::EventData, h: nwg::ControlHandle) {
        use nwg::Event as E;
        match evt {
            E::OnWindowClose => {
                if h == self.window.handle {
                    if let nwg::EventData::OnWindowClose(d) = &data {
                        d.close(false);
                    }
                    self.window.set_visible(false);
                }
            }
            E::OnContextMenu => {
                if h == self.tray.handle {
                    let (x, y) = nwg::GlobalCursor::position();
                    self.tray_menu.popup(x, y);
                }
            }
            E::OnMousePress(nwg::MousePressEvent::MousePressLeftUp) => {
                if h == self.tray.handle {
                    self.show_settings();
                }
            }
            E::OnMenuItemSelected => self.on_menu(h),
            E::OnNotice => {
                if h == self.notice.handle {
                    self.on_scan_finished();
                }
            }
            E::OnListBoxSelect => {
                if h == self.list.handle {
                    self.load_selected();
                }
            }
            E::OnButtonClick => self.on_click(h),
            _ => {}
        }
    }

    fn on_menu(&self, h: nwg::ControlHandle) {
        if h == self.mi_open.handle {
            self.show_settings();
        } else if h == self.mi_pause.handle {
            let p = !self.paused.get();
            self.paused.set(p);
            self.mi_pause.set_checked(p);
            self.register_all();
            if p {
                self.notify("Summon", "Hotkeys paused.", nwg::TrayNotificationFlags::INFO_ICON);
            }
        } else if h == self.mi_quit.handle {
            nwg::stop_thread_dispatch();
        }
    }

    fn on_click(self: &Rc<Self>, h: nwg::ControlHandle) {
        if h == self.btn_scan.handle {
            self.start_scan();
        } else if h == self.btn_folder.handle {
            self.add_folder();
        } else if h == self.btn_manual.handle {
            self.add_manual();
        } else if h == self.btn_remove.handle {
            self.remove_selected();
        } else if h == self.btn_apply.handle {
            self.apply();
        } else if h == self.btn_browse_target.handle {
            if let Some(p) = self.pick("Choose a program", "Programs(*.exe;*.bat;*.cmd;*.lnk)|Any(*.*)", nwg::FileDialogAction::Open) {
                self.in_target.set_text(&p);
                if self.in_name.text().trim().is_empty() {
                    if let Some(stem) = Path::new(&p).file_stem().and_then(|s| s.to_str()) {
                        self.in_name.set_text(stem);
                    }
                }
            }
        } else if h == self.btn_record.handle {
            self.rec_label.set_text("Press the key combination you want…\n(Esc to cancel)");
            self.rec_win.set_visible(true);
            self.rec_win.set_focus();
        } else if h == self.btn_hk_clear.handle {
            self.pending_hotkey.set(None);
            self.lbl_hotkey_value.set_text("None");
        } else if h == self.chk_sounds.handle {
            self.cfg.borrow_mut().sounds_enabled = checked(&self.chk_sounds);
            self.save();
        } else if h == self.chk_notify.handle {
            self.cfg.borrow_mut().notifications_enabled = checked(&self.chk_notify);
            self.save();
        } else if h == self.chk_autostart.handle {
            if let Err(e) = startup::set(checked(&self.chk_autostart)) {
                self.error_box(&format!("Could not change the startup setting:\n{e}"));
            }
            set_checked(&self.chk_autostart, startup::enabled());
        } else if h == self.btn_export.handle {
            self.export_config();
        } else if h == self.btn_import.handle {
            self.import_config();
        } else {
            for i in 0..3 {
                if h == self.app_rows[i].browse.handle {
                    self.pick_sound(i, false);
                    return;
                }
                if h == self.app_rows[i].clear.handle {
                    self.editing_sounds.borrow_mut().set(i, None);
                    show_sound_path(&self.app_rows[i], None);
                    return;
                }
                if h == self.global_rows[i].browse.handle {
                    self.pick_sound(i, true);
                    return;
                }
                if h == self.global_rows[i].clear.handle {
                    self.cfg.borrow_mut().sounds.set(i, None);
                    self.save();
                    show_sound_path(&self.global_rows[i], None);
                    return;
                }
            }
        }
    }

    fn on_scan_event(&self, evt: nwg::Event, data: nwg::EventData, h: nwg::ControlHandle) {
        use nwg::Event as E;
        match evt {
            E::OnWindowClose => {
                if h == self.scan_win.handle {
                    if let nwg::EventData::OnWindowClose(d) = &data {
                        d.close(false);
                    }
                    self.scan_win.set_visible(false);
                }
            }
            E::OnButtonClick => {
                if h == self.scan_cancel.handle {
                    self.scan_win.set_visible(false);
                } else if h == self.scan_add.handle {
                    self.add_found();
                }
            }
            _ => {}
        }
    }

    // ---------- file dialogs ----------

    fn pick(&self, title: &str, filters: &str, action: nwg::FileDialogAction) -> Option<String> {
        let mut dlg = nwg::FileDialog::default();
        let mut b = nwg::FileDialog::builder().title(title).action(action);
        if !filters.is_empty() {
            b = b.filters(filters);
        }
        b.build(&mut dlg).ok()?;
        if dlg.run(Some(&self.window)) {
            dlg.get_selected_item().ok().map(|s| s.to_string_lossy().into_owned())
        } else {
            None
        }
    }

    fn pick_sound(&self, i: usize, global: bool) {
        let Some(src) = self.pick("Choose a sound (.wav)", "WAV audio(*.wav)", nwg::FileDialogAction::Open) else {
            return;
        };
        match sounds::import_custom(&src) {
            Ok(dest) => {
                if global {
                    self.cfg.borrow_mut().sounds.set(i, Some(dest.clone()));
                    self.save();
                    show_sound_path(&self.global_rows[i], Some(&dest));
                } else {
                    self.editing_sounds.borrow_mut().set(i, Some(dest.clone()));
                    show_sound_path(&self.app_rows[i], Some(&dest));
                }
                sounds::preview_file(&dest);
            }
            Err(e) => self.error_box(&e),
        }
    }

    // ---------- list + form ----------

    fn app_label(a: &AppEntry) -> String {
        match a.hotkey {
            Some(hk) => format!("{}    [{}]", a.name, hk.label()),
            None => format!("{}    [no hotkey]", a.name),
        }
    }

    fn refresh_list(&self, select: Option<usize>) {
        let labels: Vec<String> = self.cfg.borrow().apps.iter().map(Self::app_label).collect();
        let n = labels.len();
        self.list.set_collection(labels);
        let sel = select.filter(|&i| i < n);
        if let Some(i) = sel {
            self.list.set_selection(Some(i));
        }
        self.load_selected();
    }

    fn refresh_all(&self) {
        {
            let cfg = self.cfg.borrow();
            set_checked(&self.chk_sounds, cfg.sounds_enabled);
            set_checked(&self.chk_notify, cfg.notifications_enabled);
            for i in 0..3 {
                show_sound_path(&self.global_rows[i], cfg.sounds.get(i));
            }
        }
        set_checked(&self.chk_autostart, startup::enabled());
        let keep = self.list.selection();
        self.refresh_list(keep);
    }

    fn load_selected(&self) {
        let sel = self.list.selection();
        self.editing.set(sel);
        let cfg = self.cfg.borrow();
        match sel.and_then(|i| cfg.apps.get(i)) {
            Some(a) => {
                self.in_name.set_text(&a.name);
                self.in_target.set_text(&a.target);
                self.in_args.set_text(&a.args);
                self.in_match.set_text(a.match_exe.as_deref().unwrap_or(""));
                self.pending_hotkey.set(a.hotkey);
                self.lbl_hotkey_value.set_text(&a.hotkey.map(|h| h.label()).unwrap_or_else(|| "None".into()));
                self.cmb_when.set_selection(Some(a.when_running.index()));
                set_checked(&self.chk_admin, a.run_as_admin);
                set_checked(&self.chk_preload, a.preload);
                set_checked(&self.chk_override, a.override_sounds);
                *self.editing_sounds.borrow_mut() = a.sounds.clone();
                for i in 0..3 {
                    show_sound_path(&self.app_rows[i], a.sounds.get(i));
                }
            }
            None => {
                self.in_name.set_text("");
                self.in_target.set_text("");
                self.in_args.set_text("");
                self.in_match.set_text("");
                self.pending_hotkey.set(None);
                self.lbl_hotkey_value.set_text("None");
                self.cmb_when.set_selection(Some(0));
                set_checked(&self.chk_admin, false);
                set_checked(&self.chk_preload, false);
                set_checked(&self.chk_override, false);
                *self.editing_sounds.borrow_mut() = SoundSet::default();
                for i in 0..3 {
                    show_sound_path(&self.app_rows[i], None);
                }
            }
        }
    }

    fn apply(&self) {
        let Some(i) = self.editing.get() else {
            self.error_box("Select an app in the list first (or use Scan / Add manual).");
            return;
        };
        {
            let mut cfg = self.cfg.borrow_mut();
            let Some(a) = cfg.apps.get_mut(i) else { return };
            a.name = self.in_name.text().trim().to_string();
            if a.name.is_empty() {
                a.name = "Untitled".into();
            }
            a.target = self.in_target.text().trim().to_string();
            a.kind = config::infer_kind(&a.target);
            a.args = self.in_args.text().trim().to_string();
            let m = self.in_match.text().trim().to_string();
            a.match_exe = if m.is_empty() { None } else { Some(m) };
            a.hotkey = self.pending_hotkey.get();
            a.when_running = WhenRunning::from_index(self.cmb_when.selection().unwrap_or(0));
            a.run_as_admin = checked(&self.chk_admin);
            a.preload = checked(&self.chk_preload);
            a.override_sounds = checked(&self.chk_override);
            a.sounds = self.editing_sounds.borrow().clone();
        }
        self.save();
        self.refresh_list(Some(i));
        self.register_all();
    }

    fn add_manual(&self) {
        let idx = {
            let mut cfg = self.cfg.borrow_mut();
            cfg.apps.push(AppEntry::new("New app", config::Kind::Exe, "", ""));
            cfg.apps.len() - 1
        };
        self.refresh_list(Some(idx));
        self.in_name.set_focus();
    }

    fn remove_selected(&self) {
        let Some(i) = self.list.selection() else { return };
        {
            let mut cfg = self.cfg.borrow_mut();
            if i < cfg.apps.len() {
                cfg.apps.remove(i);
            }
        }
        self.save();
        self.refresh_list(None);
        self.register_all();
    }

    // ---------- scanning ----------

    fn start_scan(&self) {
        self.btn_scan.set_enabled(false);
        self.btn_scan.set_text("Scanning…");
        let slot = self.scan_slot.clone();
        let sender = self.notice.sender();
        std::thread::spawn(move || {
            let result = scanner::scan_start_menu();
            if let Ok(mut g) = slot.lock() {
                *g = Some(result);
            }
            sender.notice();
        });
    }

    fn on_scan_finished(&self) {
        self.btn_scan.set_enabled(true);
        self.btn_scan.set_text("Scan apps…");
        let result = self.scan_slot.lock().ok().and_then(|mut g| g.take());
        match result {
            Some(Ok(found)) => self.show_found(found),
            Some(Err(e)) => self.error_box(&e),
            None => {}
        }
    }

    fn add_folder(&self) {
        let Some(dir) = self.pick("Choose a folder to scan for programs", "", nwg::FileDialogAction::OpenDirectory) else {
            return;
        };
        let found = scanner::scan_folder(Path::new(&dir), 2);
        if found.is_empty() {
            self.error_box("No .exe files found in that folder.");
        } else {
            self.show_found(found);
        }
    }

    fn show_found(&self, found: Vec<Found>) {
        if found.is_empty() {
            self.error_box("No apps found.");
            return;
        }
        self.scan_list.set_collection(found.iter().map(Found::label).collect());
        *self.found.borrow_mut() = found;
        self.scan_win.set_visible(true);
        self.scan_win.set_focus();
    }

    fn add_found(&self) {
        let picks = self.scan_list.multi_selection();
        if picks.is_empty() {
            return;
        }
        let first_new;
        {
            let found = self.found.borrow();
            let mut cfg = self.cfg.borrow_mut();
            first_new = cfg.apps.len();
            for i in picks {
                if let Some(f) = found.get(i) {
                    let dup = cfg
                        .apps
                        .iter()
                        .any(|a| a.target.eq_ignore_ascii_case(&f.target) && a.args == f.args);
                    if !dup {
                        cfg.apps.push(f.into_entry());
                    }
                }
            }
        }
        self.save();
        self.scan_win.set_visible(false);
        self.refresh_list(Some(first_new));
        self.window.set_visible(true);
    }

    // ---------- import / export ----------

    fn export_config(&self) {
        let Some(mut p) = self.pick("Export Summon config", "Summon config(*.json)", nwg::FileDialogAction::Save) else {
            return;
        };
        if !p.to_ascii_lowercase().ends_with(".json") {
            p.push_str(".json");
        }
        if let Err(e) = config::write_to(&self.cfg.borrow(), Path::new(&p)) {
            self.error_box(&format!("Export failed:\n{e}"));
        }
    }

    fn import_config(&self) {
        let Some(p) = self.pick("Import Summon config", "Summon config(*.json)|Any(*.*)", nwg::FileDialogAction::Open) else {
            return;
        };
        match config::read_from(Path::new(&p)) {
            Ok(cfg) => {
                self.cfg.replace(cfg);
                self.save();
                self.refresh_all();
                self.register_all();
            }
            Err(e) => self.error_box(&e),
        }
    }

    // ---------- hotkey recording ----------

    fn on_record_key(&self, vk: u32) {
        if hotkey::is_modifier_vk(vk) || vk == 0 {
            return; // wait for a real key
        }
        if vk == 0x1B {
            self.rec_win.set_visible(false);
            return;
        }
        let down = |k: i32| unsafe { GetKeyState(k) } < 0;
        let mut mods = 0;
        if down(0x11) {
            mods |= MOD_CONTROL;
        }
        if down(0x12) {
            mods |= MOD_ALT;
        }
        if down(0x10) {
            mods |= MOD_SHIFT;
        }
        if down(0x5B) || down(0x5C) {
            mods |= MOD_WIN;
        }
        let hk = HotKey { mods, vk };
        if !hk.is_valid() {
            self.rec_label.set_text("Add Ctrl, Alt or Shift (bare F-keys are fine).\nTry again, or Esc to cancel.");
            return;
        }
        self.pending_hotkey.set(Some(hk));
        self.lbl_hotkey_value.set_text(&hk.label());
        self.rec_win.set_visible(false);
    }

    // ---------- hotkeys ----------

    fn unregister_all(&self) {
        let hwnd = self.hwnd();
        for (&id, _) in self.hk_map.borrow().iter() {
            unsafe {
                UnregisterHotKey(hwnd, id);
            }
        }
        self.hk_map.borrow_mut().clear();
    }

    fn register_all(&self) {
        self.unregister_all();
        if self.paused.get() {
            return;
        }
        let hwnd = self.hwnd();
        let mut conflicts: Vec<String> = Vec::new();
        let mut failures: Vec<String> = Vec::new();
        {
            let cfg = self.cfg.borrow();
            let mut map = self.hk_map.borrow_mut();
            for (i, a) in cfg.apps.iter().enumerate() {
                let Some(hk) = a.hotkey else { continue };
                let id = i as i32 + 1;
                let ok = unsafe { RegisterHotKey(hwnd, id, hk.mods | MOD_NOREPEAT, hk.vk) } != 0;
                if ok {
                    map.insert(id, a.id);
                } else if unsafe { GetLastError() } == ERROR_HOTKEY_ALREADY_REGISTERED {
                    conflicts.push(format!("{} ({})", hk.label(), a.name));
                } else {
                    failures.push(format!("{} ({})", hk.label(), a.name));
                }
            }
        }
        let cfg = self.cfg.borrow();
        if !conflicts.is_empty() {
            sounds::play(&cfg, None, SoundKind::Conflict);
            drop(cfg);
            self.notify(
                "Hotkey already in use",
                &format!("Another program (or Summon) owns: {}", conflicts.join(", ")),
                nwg::TrayNotificationFlags::WARNING_ICON,
            );
        } else if !failures.is_empty() {
            sounds::play(&cfg, None, SoundKind::Failure);
            drop(cfg);
            self.notify(
                "Couldn't register hotkey",
                &failures.join(", "),
                nwg::TrayNotificationFlags::ERROR_ICON,
            );
        }
    }

    fn trigger_hotkey(&self, id: i32) {
        let Some(app_id) = self.hk_map.borrow().get(&id).copied() else { return };
        let cfg = self.cfg.borrow();
        let Some(app) = cfg.apps.iter().find(|a| a.id == app_id) else { return };
        match launcher::activate(app) {
            Ok(Outcome::Launched) => {
                sounds::play(&cfg, Some(app), SoundKind::Success);
                let name = app.name.clone();
                drop(cfg);
                self.notify("Summon", &format!("Launching {name}"), nwg::TrayNotificationFlags::INFO_ICON);
            }
            Ok(_) => sounds::play(&cfg, Some(app), SoundKind::Success),
            Err(e) => {
                sounds::play(&cfg, Some(app), SoundKind::Failure);
                drop(cfg);
                self.notify("Couldn't launch", &e, nwg::TrayNotificationFlags::ERROR_ICON);
            }
        }
    }

    // ---------- login preloading ----------

    fn start_preload(&self) {
        let (apps, delay): (Vec<AppEntry>, u64) = {
            let cfg = self.cfg.borrow();
            (cfg.apps.iter().filter(|a| a.preload).cloned().collect(), cfg.preload_delay_ms)
        };
        if apps.is_empty() {
            return;
        }
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(delay));
            for a in apps {
                if !launcher::is_running(&a) {
                    let _ = launcher::launch(&a, true);
                }
                std::thread::sleep(Duration::from_millis(1500));
            }
        });
    }
}
