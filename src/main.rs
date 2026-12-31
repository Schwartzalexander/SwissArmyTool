#![windows_subsystem = "windows"]
#![allow(static_mut_refs)]

use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    mem::zeroed,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::PathBuf,
    ptr::null_mut,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{Com::*, Power::*, Registry::*},
    UI::{Controls::*, Shell::*, WindowsAndMessaging::*},
};
mod i18n;
mod ica;
use i18n::{Language, Theme};

const WM_TRAY: u32 = WM_USER + 1;
const WM_APP_EXIT: u32 = WM_APP + 10;
const ID_TIMER: usize = 1;
const ID_INPUT: i32 = 100;
const ID_START: i32 = 101;
const ID_STOP: i32 = 102;
const ID_EXIT: i32 = 104;
const ID_SAVE: i32 = 105;
const ID_SETTINGS: i32 = 106;
const ID_AUTOSTART: i32 = 107;
const ID_HUE: i32 = 108;
const ID_DISPLAY: i32 = 109;
const ID_COUNTDOWN: i32 = 110;
const ID_ACTION: i32 = 111;
const ID_MINUTES_LABEL: i32 = 112;
const ID_DISPLAY_ONE: i32 = 113;
const ID_DISPLAY_DEFAULT: i32 = 114;
const ID_TABS: i32 = 130;
const ID_THEME: i32 = 201;
const ID_LANGUAGE: i32 = 202;
const ID_ICA_ENABLED: i32 = 240;
const ID_FOLDERS: i32 = 241;
const ID_ADD_FOLDER: i32 = 242;
const ID_REMOVE_FOLDER: i32 = 243;
const ID_MAX_AGE: i32 = 244;
const ID_DELETE_OLD: i32 = 245;
const ID_DELETE_AGE: i32 = 246;
const ID_ICA_POPUP: i32 = 247;
const BST_CHECKED: isize = 1;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const VK_ESCAPE: u32 = 0x1B;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PowerAction {
    #[default]
    Sleep,
    Hibernate,
    Shutdown,
}
impl PowerAction {
    const ALL: [Self; 3] = [Self::Sleep, Self::Hibernate, Self::Shutdown];
    fn label(self) -> &'static str {
        match self {
            Self::Sleep => tr("Energiesparen", "Sleep"),
            Self::Hibernate => tr("Ruhezustand", "Hibernate"),
            Self::Shutdown => tr("Herunterfahren", "Shutdown"),
        }
    }
    fn suspend_mode(self) -> Option<bool> {
        match self {
            Self::Sleep => Some(false),
            Self::Hibernate => Some(true),
            Self::Shutdown => None,
        }
    }
}
fn countdown_text(remain: u64, action: PowerAction) -> String {
    format!(
        "{:02}:{:02}:{:02} {} {}",
        remain / 3600,
        (remain / 60) % 60,
        remain % 60,
        tr("bis", "until"),
        action.label()
    )
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    default_display_minutes: u32,
    run_at_startup: bool,
    disable_hue_sync: bool,
    last_timer_minutes: u32,
    last_power_action: PowerAction,
    language: Language,
    theme: Theme,
    ica: ica::Settings,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            default_display_minutes: 10,
            run_at_startup: false,
            disable_hue_sync: false,
            last_timer_minutes: 30,
            last_power_action: PowerAction::Sleep,
            language: Language::default(),
            theme: Theme::default(),
            ica: ica::Settings::default(),
        }
    }
}

struct App {
    main_hwnd: HWND,
    hwnd: HWND,
    icon: HICON,
    config: Config,
    config_path: PathBuf,
    display_timeout: Option<u32>,
    running: bool,
    deadline: Option<Instant>,
    settings_hwnd: HWND,
    pages: Vec<Vec<HWND>>,
    selected_tab: usize,
    tab_icons: [HICON; 3],
    watcher: ica::Worker,
    building: bool,
    dark: bool,
    dark_brush: HBRUSH,
    title_font: HFONT,
    body_font: HFONT,
    timer_font: HFONT,
    input_brush: HBRUSH,
    hue_was_syncing: bool,
}
static mut APP: Option<App> = None;
fn tr(de: &'static str, en: &'static str) -> &'static str {
    unsafe {
        APP.as_ref()
            .map(|a| a.config.language)
            .unwrap_or_default()
            .text(de, en)
    }
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}
fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default()
}
fn load_config(path: &PathBuf) -> Config {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn save_config() -> bool {
    unsafe {
        let Some(a) = APP.as_ref() else {
            return false;
        };
        let temporary = a
            .config_path
            .with_extension(format!("json.{}.tmp", std::process::id()));
        let saved = serde_json::to_vec_pretty(&a.config)
            .ok()
            .is_some_and(|data| {
                std::fs::write(&temporary, data)
                    .and_then(|_| std::fs::rename(&temporary, &a.config_path))
                    .is_ok()
            });
        if !saved {
            let _ = std::fs::remove_file(temporary);
            notify_error(tr(
                "Die config.json neben der EXE konnte nicht gespeichert werden. Bitte Schreibrechte im Programmordner prüfen.",
                "Could not save config.json next to the executable. Please check write permissions in the application folder.",
            ));
        }
        saved
    }
}

fn text(hwnd: HWND, value: &str) {
    unsafe {
        SetWindowTextW(hwnd, wide(value).as_ptr());
    }
}
#[allow(clippy::too_many_arguments)] // Mirrors native CreateWindowEx coordinates and control parameters.
unsafe fn child(
    parent: HWND,
    class: &str,
    label: &str,
    style: u32,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> HWND {
    unsafe {
        CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            w,
            h,
            parent,
            id as HMENU,
            GetModuleHandleW(null_mut()),
            null_mut(),
        )
    }
}
unsafe fn button(hwnd: HWND, label: &str, id: i32, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        child(
            hwnd,
            "BUTTON",
            label,
            WS_TABSTOP | BS_OWNERDRAW as u32,
            id,
            x,
            y,
            w,
            h,
        );
    }
}
unsafe fn input(hwnd: HWND, value: u32, id: i32, x: i32, y: i32, w: i32) -> HWND {
    unsafe {
        child(hwnd, "STATIC", "", 0x000D, 120, x, y, w, 40);
        let edit = child(
            hwnd,
            "EDIT",
            &value.to_string(),
            ES_NUMBER as u32 | WS_TABSTOP,
            id,
            x + 8,
            y + 6,
            w - 16,
            28,
        );
        SendMessageW(
            edit,
            WM_SETFONT,
            APP.as_ref().unwrap().body_font as usize,
            1,
        );
        SendMessageW(edit, 0x00C5, 9, 0);
        edit
    }
}
unsafe fn create_controls(hwnd: HWND, _settings: bool) {
    unsafe {
        let title_font = APP.as_ref().unwrap().title_font;
        {
            let app_icon = child(hwnd, "STATIC", "", 0x0003, 0, 20, 17, 30, 30);
            SendMessageW(
                app_icon,
                STM_SETIMAGE,
                IMAGE_ICON as usize,
                APP.as_ref().unwrap().icon as isize,
            );
            let title = child(hwnd, "STATIC", "Swiss Army Tool", 0, 0, 58, 17, 320, 40);
            SendMessageW(title, WM_SETFONT, title_font as usize, 1);
            label(hwnd, "Sleep In X", 20, 62, 350, 28);
            let a = APP.as_ref().unwrap();
            if a.running {
                let remain = a
                    .deadline
                    .map(|d| d.saturating_duration_since(Instant::now()).as_secs())
                    .unwrap_or(0);
                let s = countdown_text(remain, a.config.last_power_action);
                let count = child(hwnd, "STATIC", &s, 0, ID_COUNTDOWN, 20, 102, 350, 42);
                let timer_font = APP.as_ref().unwrap().timer_font;
                SendMessageW(count, WM_SETFONT, timer_font as usize, 1);
                button(hwnd, tr("Stoppen", "Stop"), ID_STOP, 120, 151, 150, 40);
            } else {
                let edit = input(
                    hwnd,
                    a.config.last_timer_minutes.clamp(1, 10080),
                    ID_INPUT,
                    20,
                    104,
                    76,
                );
                SetWindowSubclass(edit, Some(edit_subclass), 1, hwnd as usize);
                let unit = child(
                    hwnd,
                    "STATIC",
                    "min",
                    0x0200,
                    ID_MINUTES_LABEL,
                    102,
                    104,
                    32,
                    40,
                );
                SendMessageW(unit, WM_SETFONT, a.body_font as usize, 1);
                let select = child(
                    hwnd,
                    "COMBOBOX",
                    "",
                    WS_TABSTOP
                        | WS_VSCROLL
                        | CBS_DROPDOWNLIST as u32
                        | CBS_OWNERDRAWFIXED as u32
                        | CBS_HASSTRINGS as u32,
                    ID_ACTION,
                    140,
                    104,
                    150,
                    180,
                );
                SendMessageW(select, WM_SETFONT, a.body_font as usize, 1);
                for action in PowerAction::ALL {
                    SendMessageW(
                        select,
                        CB_ADDSTRING,
                        0,
                        wide(action.label()).as_ptr() as isize,
                    );
                }
                SendMessageW(select, CB_SETITEMHEIGHT, 0, 30);
                SendMessageW(select, CB_SETITEMHEIGHT, usize::MAX, 34);
                let mut bounds: RECT = zeroed();
                GetWindowRect(select, &mut bounds);
                // Native combo borders vary with the Windows theme.
                SendMessageW(
                    select,
                    CB_SETITEMHEIGHT,
                    usize::MAX,
                    (34 + 40 - (bounds.bottom - bounds.top)) as isize,
                );
                SendMessageW(select, CB_SETCURSEL, a.config.last_power_action as usize, 0);
                button(hwnd, tr("Starten", "Start"), ID_START, 298, 104, 76, 40);
                SetFocus(edit);
            }
        }
        let default_display = APP.as_ref().unwrap().config.default_display_minutes;
        let display_y = if APP.as_ref().unwrap().running {
            205
        } else {
            164
        };
        let watcher_y = if APP.as_ref().unwrap().running {
            257
        } else {
            216
        };
        label(
            hwnd,
            tr("Display-Ruhemodus nach", "Display sleep after"),
            20,
            display_y,
            204,
            34,
        );
        button(hwnd, "1 min", ID_DISPLAY_ONE, 230, display_y - 2, 68, 38);
        button(
            hwnd,
            &format!("{default_display} min"),
            ID_DISPLAY_DEFAULT,
            306,
            display_y - 2,
            72,
            38,
        );
        label(hwnd, "ICA Watcher", 20, watcher_y, 350, 28);
        checkbox(
            hwnd,
            tr("Überwachung aktiv", "Monitoring enabled"),
            ID_ICA_POPUP,
            20,
            watcher_y + 36,
            350,
            APP.as_ref().unwrap().config.ica.enabled,
        );
    }
}

unsafe fn label(hwnd: HWND, value: &str, x: i32, y: i32, w: i32, h: i32) -> HWND {
    unsafe {
        let control = child(hwnd, "STATIC", value, 0, 0, x, y, w, h);
        SendMessageW(
            control,
            WM_SETFONT,
            APP.as_ref().unwrap().body_font as usize,
            1,
        );
        control
    }
}

unsafe fn checkbox(hwnd: HWND, value: &str, id: i32, x: i32, y: i32, w: i32, checked: bool) {
    unsafe {
        let control = child(
            hwnd,
            "BUTTON",
            value,
            WS_TABSTOP | BS_AUTOCHECKBOX,
            id,
            x,
            y,
            w,
            30,
        );
        SendMessageW(
            control,
            WM_SETFONT,
            APP.as_ref().unwrap().body_font as usize,
            1,
        );
        SendMessageW(control, BM_SETCHECK, usize::from(checked), 0);
    }
}

unsafe fn combo(hwnd: HWND, id: i32, values: &[&str], selected: usize, y: i32) {
    unsafe {
        let control = child(
            hwnd,
            "COMBOBOX",
            "",
            WS_TABSTOP
                | CBS_DROPDOWNLIST as u32
                | CBS_OWNERDRAWFIXED as u32
                | CBS_HASSTRINGS as u32,
            id,
            34,
            y,
            350,
            190,
        );
        SendMessageW(
            control,
            WM_SETFONT,
            APP.as_ref().unwrap().body_font as usize,
            1,
        );
        for value in values {
            SendMessageW(control, CB_ADDSTRING, 0, wide(value).as_ptr() as isize);
        }
        SendMessageW(control, CB_SETITEMHEIGHT, 0, 30);
        SendMessageW(control, CB_SETITEMHEIGHT, usize::MAX, 30);
        SendMessageW(control, CB_SETCURSEL, selected, 0);
    }
}

unsafe fn children(hwnd: HWND) -> Vec<HWND> {
    unsafe {
        let mut result = vec![];
        let mut current = GetWindow(hwnd, GW_CHILD);
        while !current.is_null() {
            result.push(current);
            current = GetWindow(current, GW_HWNDNEXT);
        }
        result
    }
}

unsafe fn build_settings(hwnd: HWND) {
    unsafe {
        APP.as_mut().unwrap().building = true;
        let config = APP.as_ref().unwrap().config.clone();
        let heading = label(hwnd, tr("Einstellungen", "Settings"), 22, 18, 600, 40);
        SendMessageW(
            heading,
            WM_SETFONT,
            APP.as_ref().unwrap().title_font as usize,
            1,
        );
        let tabs = child(
            hwnd,
            "SysTabControl32",
            "",
            WS_TABSTOP | WS_CLIPSIBLINGS | TCS_OWNERDRAWFIXED | TCS_FIXEDWIDTH,
            ID_TABS,
            20,
            70,
            620,
            510,
        );
        SetWindowSubclass(tabs, Some(tab_subclass), 1, hwnd as usize);
        SendMessageW(
            tabs,
            WM_SETFONT,
            APP.as_ref().unwrap().body_font as usize,
            1,
        );
        SendMessageW(tabs, TCM_SETITEMSIZE, 0, ((42 << 16) | 200) as isize);
        for (index, name) in [tr("Allgemein", "General"), "SleepInX", "ICA Watcher"]
            .iter()
            .enumerate()
        {
            let mut value = wide(name);
            let item = TCITEMW {
                mask: TCIF_TEXT,
                pszText: value.as_mut_ptr(),
                ..zeroed()
            };
            SendMessageW(tabs, TCM_INSERTITEMW, index, &item as *const _ as isize);
        }
        SendMessageW(tabs, TCM_SETCURSEL, APP.as_ref().unwrap().selected_tab, 0);
        let mut pages = vec![];
        for page in 0..3 {
            let before = children(hwnd);
            match page {
                0 => {
                    checkbox(
                        hwnd,
                        tr("Mit Windows starten", "Start with Windows"),
                        ID_AUTOSTART,
                        34,
                        138,
                        580,
                        config.run_at_startup,
                    );
                    label(hwnd, tr("Erscheinungsbild", "Appearance"), 34, 192, 560, 28);
                    combo(
                        hwnd,
                        ID_THEME,
                        &[
                            tr("Systemeinstellung folgen", "Follow system setting"),
                            tr("Hell", "Light"),
                            tr("Dunkel", "Dark"),
                        ],
                        config.theme as usize,
                        226,
                    );
                    label(hwnd, tr("Sprache", "Language"), 34, 286, 560, 28);
                    combo(
                        hwnd,
                        ID_LANGUAGE,
                        &[tr("Deutsch", "German"), tr("Englisch", "English")],
                        config.language as usize,
                        320,
                    );
                    label(
                        hwnd,
                        tr(
                            "Sprache und Erscheinungsbild werden sofort übernommen.",
                            "Language and appearance changes take effect immediately.",
                        ),
                        34,
                        386,
                        580,
                        56,
                    );
                }
                1 => {
                    label(
                        hwnd,
                        tr(
                            "Display-Ruhemodus nach dem Timer (Minuten)",
                            "Display sleep timeout after the timer (minutes)",
                        ),
                        34,
                        140,
                        580,
                        30,
                    );
                    input(
                        hwnd,
                        config.default_display_minutes,
                        ID_DISPLAY,
                        34,
                        180,
                        90,
                    );
                    label(hwnd, "min", 132, 187, 80, 28);
                    checkbox(
                        hwnd,
                        tr(
                            "Philips Hue Sync während des Timers pausieren",
                            "Pause Philips Hue Sync while the timer is running",
                        ),
                        ID_HUE,
                        34,
                        250,
                        580,
                        config.disable_hue_sync,
                    );
                    label(
                        hwnd,
                        tr(
                            "In Hue Sync: Einstellungen > Allgemein > App-Konnektivität >\nFernsteuerung aktivieren. Diese Integration ist optional.",
                            "In Hue Sync: Settings > General > App connectivity >\nEnable remote control. This integration is optional.",
                        ),
                        34,
                        300,
                        580,
                        90,
                    );
                }
                _ => {
                    checkbox(
                        hwnd,
                        tr("Überwachung aktiv", "Monitoring enabled"),
                        ID_ICA_ENABLED,
                        34,
                        126,
                        580,
                        config.ica.enabled,
                    );
                    label(
                        hwnd,
                        tr(
                            "Überwachte Ordner (ohne Unterordner)",
                            "Monitored folders (excluding subfolders)",
                        ),
                        34,
                        164,
                        580,
                        28,
                    );
                    let list = child(
                        hwnd,
                        "LISTBOX",
                        "",
                        WS_BORDER | WS_VSCROLL | WS_HSCROLL | WS_TABSTOP | LBS_NOTIFY as u32,
                        ID_FOLDERS,
                        34,
                        198,
                        580,
                        100,
                    );
                    SendMessageW(
                        list,
                        WM_SETFONT,
                        APP.as_ref().unwrap().body_font as usize,
                        1,
                    );
                    for folder in &config.ica.folders {
                        SendMessageW(
                            list,
                            LB_ADDSTRING,
                            0,
                            wide(&folder.to_string_lossy()).as_ptr() as isize,
                        );
                    }
                    SendMessageW(list, LB_SETHORIZONTALEXTENT, 1600, 0);
                    button(
                        hwnd,
                        tr("Ordner hinzufügen…", "Add folder…"),
                        ID_ADD_FOLDER,
                        34,
                        308,
                        278,
                        36,
                    );
                    button(
                        hwnd,
                        tr("Ordner entfernen", "Remove folder"),
                        ID_REMOVE_FOLDER,
                        326,
                        308,
                        288,
                        36,
                    );
                    label(
                        hwnd,
                        tr(
                            "Maximales Dateialter zum Öffnen (Sekunden)",
                            "Maximum file age for opening (seconds)",
                        ),
                        34,
                        358,
                        580,
                        28,
                    );
                    input(hwnd, config.ica.max_age_seconds, ID_MAX_AGE, 34, 390, 124);
                    checkbox(
                        hwnd,
                        tr(
                            "Alte .ica-Dateien automatisch löschen",
                            "Automatically delete old .ica files",
                        ),
                        ID_DELETE_OLD,
                        34,
                        441,
                        580,
                        config.ica.delete_old,
                    );
                    label(
                        hwnd,
                        tr(
                            "Mindestalter für Löschung (Sekunden)",
                            "Minimum age for deletion (seconds)",
                        ),
                        34,
                        480,
                        580,
                        28,
                    );
                    let edit = input(
                        hwnd,
                        config.ica.delete_age_seconds,
                        ID_DELETE_AGE,
                        34,
                        515,
                        124,
                    );
                    EnableWindow(edit, i32::from(config.ica.delete_old));
                }
            }
            pages.push(
                children(hwnd)
                    .into_iter()
                    .filter(|h| !before.contains(h))
                    .collect::<Vec<_>>(),
            );
        }
        APP.as_mut().unwrap().pages = pages;
        show_page();
        button(hwnd, tr("Speichern", "Save"), ID_SAVE, 330, 600, 148, 40);
        button(
            hwnd,
            tr("Schließen", "Close"),
            ID_EXIT + 500,
            492,
            600,
            148,
            40,
        );
        SetWindowPos(
            tabs,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        APP.as_mut().unwrap().building = false;
        apply_window_theme(hwnd);
    }
}

unsafe fn show_page() {
    unsafe {
        let a = APP.as_ref().unwrap();
        for (index, page) in a.pages.iter().enumerate() {
            for control in page {
                ShowWindow(
                    *control,
                    if index == a.selected_tab {
                        SW_SHOW
                    } else {
                        SW_HIDE
                    },
                );
            }
        }
        InvalidateRect(a.settings_hwnd, null_mut(), 1);
        InvalidateRect(GetDlgItem(a.settings_hwnd, ID_TABS), null_mut(), 1);
    }
}

unsafe extern "system" fn tab_subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    parent: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_ERASEBKGND {
            let mut rect = zeroed();
            GetClientRect(hwnd, &mut rect);
            FillRect(wp as HDC, &rect, APP.as_ref().unwrap().dark_brush);
            return 1;
        }
        if msg == WM_PAINT || msg == WM_PRINTCLIENT || msg == WM_PRINT {
            let mut paint: PAINTSTRUCT = zeroed();
            let dc = if msg == WM_PAINT {
                BeginPaint(hwnd, &mut paint)
            } else {
                wp as HDC
            };
            let mut rect = zeroed();
            GetClientRect(hwnd, &mut rect);
            let a = APP.as_ref().unwrap();
            FillRect(dc, &rect, a.dark_brush);
            for index in 0..3 {
                let mut bounds: RECT = zeroed();
                SendMessageW(hwnd, TCM_GETITEMRECT, index, &mut bounds as *mut _ as isize);
                let item = DRAWITEMSTRUCT {
                    CtlType: ODT_TAB,
                    CtlID: ID_TABS as u32,
                    itemID: index as u32,
                    itemAction: ODA_DRAWENTIRE,
                    hwndItem: hwnd,
                    hDC: dc,
                    rcItem: bounds,
                    ..zeroed()
                };
                SendMessageW(
                    parent as HWND,
                    WM_DRAWITEM,
                    ID_TABS as usize,
                    &item as *const _ as isize,
                );
            }
            if msg == WM_PAINT {
                EndPaint(hwnd, &paint);
            }
            return 0;
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

unsafe fn open_settings() {
    unsafe {
        let existing = APP.as_ref().unwrap().settings_hwnd;
        if !existing.is_null() {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
            return;
        }
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 660,
            bottom: 660,
        };
        AdjustWindowRectEx(&mut rect, style, 0, 0);
        let hwnd = CreateWindowExW(
            0,
            wide("SwissArmyToolWindow").as_ptr(),
            wide(&format!(
                "Swiss Army Tool – {}",
                tr("Einstellungen", "Settings")
            ))
            .as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        APP.as_mut().unwrap().settings_hwnd = hwnd;
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_BIG as usize,
            APP.as_ref().unwrap().icon as isize,
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_SMALL as usize,
            APP.as_ref().unwrap().icon as isize,
        );
        build_settings(hwnd);
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
    }
}

unsafe fn checked(hwnd: HWND, id: i32) -> bool {
    unsafe { SendMessageW(GetDlgItem(hwnd, id), BM_GETCHECK, 0, 0) == BST_CHECKED }
}

unsafe fn number(hwnd: HWND, id: i32, max: u32) -> Option<u32> {
    unsafe {
        let mut buffer = [0u16; 32];
        GetWindowTextW(GetDlgItem(hwnd, id), buffer.as_mut_ptr(), 32);
        String::from_utf16_lossy(&buffer)
            .trim_matches('\0')
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=max).contains(n))
    }
}

unsafe fn apply_settings() -> bool {
    unsafe {
        let hwnd = APP.as_ref().unwrap().settings_hwnd;
        for (id, max, tab) in [
            (ID_DISPLAY, 120, 0),
            (ID_MAX_AGE, 999_999_999, 2),
            (ID_DELETE_AGE, 999_999_999, 2),
        ] {
            if id == ID_DELETE_AGE && !checked(hwnd, ID_DELETE_OLD) {
                continue;
            }
            if number(hwnd, id, max).is_none() {
                APP.as_mut().unwrap().selected_tab = tab;
                SendMessageW(GetDlgItem(hwnd, ID_TABS), TCM_SETCURSEL, tab, 0);
                show_page();
                SetFocus(GetDlgItem(hwnd, id));
                MessageBoxW(
                    hwnd,
                    wide(&format!(
                        "{} 1–{max}.",
                        tr(
                            "Bitte eine ganze Zahl eingeben:",
                            "Please enter a whole number:"
                        )
                    ))
                    .as_ptr(),
                    wide(tr("Ungültige Eingabe", "Invalid input")).as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
                return false;
            }
        }
        let a = APP.as_mut().unwrap();
        a.config.default_display_minutes = number(hwnd, ID_DISPLAY, 120).unwrap();
        a.config.disable_hue_sync = checked(hwnd, ID_HUE);
        let autostart = checked(hwnd, ID_AUTOSTART);
        let startup_changed = a.config.run_at_startup != autostart;
        a.config.run_at_startup = autostart;
        a.config.ica.max_age_seconds = number(hwnd, ID_MAX_AGE, 999_999_999).unwrap();
        a.config.ica.delete_old = checked(hwnd, ID_DELETE_OLD);
        if let Some(value) = number(hwnd, ID_DELETE_AGE, 999_999_999) {
            a.config.ica.delete_age_seconds = value;
        }
        if startup_changed {
            set_autostart(a.config.run_at_startup);
        }
        a.watcher.update(&a.config.ica);
        save_config()
    }
}

unsafe fn set_monitoring(enabled: bool) {
    unsafe {
        let a = APP.as_mut().unwrap();
        a.config.ica.enabled = enabled;
        for (hwnd, id) in [(a.hwnd, ID_ICA_POPUP), (a.settings_hwnd, ID_ICA_ENABLED)] {
            if !hwnd.is_null() {
                SendMessageW(GetDlgItem(hwnd, id), BM_SETCHECK, usize::from(enabled), 0);
            }
        }
        a.watcher.update(&a.config.ica);
        save_config();
    }
}

unsafe fn choose_folder(hwnd: HWND) {
    unsafe {
        let title = wide(tr(
            "Ordner für ICA Watcher auswählen",
            "Select a folder for ICA Watcher",
        ));
        let info = BROWSEINFOW {
            hwndOwner: hwnd,
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
            ..zeroed()
        };
        let item = SHBrowseForFolderW(&info);
        if item.is_null() {
            return;
        }
        let mut path = [0u16; 260];
        let ok = SHGetPathFromIDListW(item, path.as_mut_ptr());
        CoTaskMemFree(item as *const _);
        if ok == 0 {
            return;
        }
        let end = path.iter().position(|v| *v == 0).unwrap_or(path.len());
        use std::os::windows::ffi::OsStringExt;
        let folder = PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
        let a = APP.as_mut().unwrap();
        if a.config.ica.folders.iter().any(|p| {
            p.to_string_lossy()
                .eq_ignore_ascii_case(&folder.to_string_lossy())
        }) {
            return;
        }
        SendMessageW(
            GetDlgItem(hwnd, ID_FOLDERS),
            LB_ADDSTRING,
            0,
            wide(&folder.to_string_lossy()).as_ptr() as isize,
        );
        a.config.ica.folders.push(folder);
        a.watcher.update(&a.config.ica);
        save_config();
    }
}

unsafe fn context_menu(hwnd: HWND) {
    unsafe {
        let popup = APP.as_ref().unwrap().hwnd;
        if !popup.is_null() {
            DestroyWindow(popup);
        }
        let menu = CreatePopupMenu();
        AppendMenuW(
            menu,
            MF_STRING,
            ID_SETTINGS as usize,
            wide(tr("Einstellungen", "Settings")).as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            ID_EXIT as usize,
            wide(tr("Beenden", "Exit")).as_ptr(),
        );
        let mut point: POINT = zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            null_mut(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        if command != 0 {
            PostMessageW(hwnd, WM_COMMAND, command as usize, 0);
        }
    }
}

unsafe fn apply_window_theme(hwnd: HWND) {
    unsafe {
        let dark: i32 = i32::from(APP.as_ref().unwrap().dark);
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark as *const _ as *const _,
            4,
        );
        InvalidateRect(hwnd, null_mut(), 1);
    }
}

unsafe fn refresh_palette() {
    unsafe {
        let a = APP.as_mut().unwrap();
        a.dark = match a.config.theme {
            Theme::System => system_is_dark(),
            Theme::Light => false,
            Theme::Dark => true,
        };
        DeleteObject(a.dark_brush);
        DeleteObject(a.input_brush);
        a.dark_brush = CreateSolidBrush(if a.dark { 0x00202020 } else { 0x00FAFAFA });
        a.input_brush = CreateSolidBrush(if a.dark { 0x00303030 } else { 0x00F2F2F2 });
        for hwnd in [a.settings_hwnd, a.hwnd] {
            if !hwnd.is_null() {
                apply_window_theme(hwnd);
                RedrawWindow(
                    hwnd,
                    null_mut(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                );
            }
        }
    }
}

unsafe fn refresh_ui() {
    unsafe {
        refresh_palette();
        let a = APP.as_mut().unwrap();
        let settings = a.settings_hwnd;
        let popup = a.hwnd;
        if !settings.is_null() {
            a.building = true;
            for control in children(settings) {
                DestroyWindow(control);
            }
            text(
                settings,
                &format!("Swiss Army Tool – {}", tr("Einstellungen", "Settings")),
            );
            build_settings(settings);
        }
        if !popup.is_null() {
            rebuild_timer(popup);
        }
    }
}

unsafe fn popup(settings: bool) {
    unsafe {
        popup_at(settings, None);
    }
}
unsafe fn popup_at(settings: bool, position: Option<(i32, i32)>) {
    unsafe {
        if settings {
            open_settings();
            return;
        }
        let Some(a) = APP.as_mut() else { return };
        if !a.hwnd.is_null() {
            DestroyWindow(a.hwnd);
            a.hwnd = null_mut();
        }
        let (w, h) = (396, 350);
        let mut p: POINT = zeroed();
        GetCursorPos(&mut p);
        let mut work: RECT = zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as *mut _, 0);
        let (x, y) = position.unwrap_or((
            (p.x - w / 2).clamp(work.left, (work.right - w).max(work.left)),
            (p.y - h - 8).clamp(work.top, (work.bottom - h).max(work.top)),
        ));
        a.display_timeout = current_display_timeout();
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            wide("SwissArmyToolWindow").as_ptr(),
            wide("Swiss Army Tool").as_ptr(),
            WS_POPUP | WS_BORDER | WS_SYSMENU,
            x,
            y,
            w,
            h,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        a.hwnd = hwnd;
        create_controls(hwnd, false);
        RegisterHotKey(hwnd, 1, 0, VK_ESCAPE);
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
    }
}

unsafe fn rebuild_timer(hwnd: HWND) {
    unsafe {
        loop {
            let control = GetWindow(hwnd, GW_CHILD);
            if control.is_null() {
                break;
            }
            DestroyWindow(control);
        }
        create_controls(hwnd, false);
        InvalidateRect(hwnd, null_mut(), 1);
    }
}
unsafe extern "system" fn edit_subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    parent: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_KEYDOWN && wp as u32 == 0x0D {
            PostMessageW(parent as HWND, WM_COMMAND, ID_START as usize, 0);
            return 0;
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

fn powercfg(minutes: u32) {
    for mode in ["ac", "dc"] {
        let _ = std::process::Command::new("powercfg.exe")
            .args([
                "/change",
                &format!("monitor-timeout-{mode}"),
                &minutes.to_string(),
            ])
            .creation_flags(0x08000000)
            .status();
    }
    let active = current_display_timeout();
    unsafe {
        if let Some(app) = APP.as_mut() {
            app.display_timeout = active;
            for id in [ID_DISPLAY_ONE, ID_DISPLAY_DEFAULT] {
                let control = GetDlgItem(app.hwnd, id);
                if !control.is_null() {
                    InvalidateRect(control, null_mut(), 1);
                }
            }
        }
    }
}

fn current_display_timeout() -> Option<u32> {
    const VIDEO_SUBGROUP: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x7516_b95f,
        data2: 0xf776,
        data3: 0x4464,
        data4: [0x8c, 0x53, 0x06, 0x16, 0x7f, 0x40, 0xcc, 0x99],
    };
    const VIDEO_IDLE: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x3c0b_c021,
        data2: 0xc8a8,
        data3: 0x4e07,
        data4: [0xa9, 0x73, 0x6b, 0x14, 0xcb, 0xcb, 0x2b, 0x7e],
    };
    unsafe {
        let mut scheme = null_mut();
        if PowerGetActiveScheme(HKEY_LOCAL_MACHINE, &mut scheme) != ERROR_SUCCESS
            || scheme.is_null()
        {
            return None;
        }
        let mut ac = 0;
        let mut dc = 0;
        let ac_ok = PowerReadACValueIndex(
            HKEY_LOCAL_MACHINE,
            scheme,
            &VIDEO_SUBGROUP,
            &VIDEO_IDLE,
            &mut ac,
        ) == ERROR_SUCCESS;
        let dc_ok = PowerReadDCValueIndex(
            HKEY_LOCAL_MACHINE,
            scheme,
            &VIDEO_SUBGROUP,
            &VIDEO_IDLE,
            &mut dc,
        ) == ERROR_SUCCESS;
        LocalFree(scheme as HLOCAL);
        if !ac_ok || !dc_ok {
            return None;
        }
        let mut status: SYSTEM_POWER_STATUS = zeroed();
        if GetSystemPowerStatus(&mut status) == 0 {
            return None;
        }
        match status.ACLineStatus {
            1 => Some(ac),
            0 => Some(dc),
            _ if ac == dc => Some(ac),
            _ => None,
        }
    }
}

fn display_timeout_is_active(current: Option<u32>, button_minutes: u32) -> bool {
    current == Some(button_minutes.saturating_mul(60))
}

fn execute_power_action(action: PowerAction) -> Result<(), String> {
    if let Some(hibernate) = action.suspend_mode() {
        suspend(hibernate).map_err(|error| {
            format!(
                "{} {}: {error}",
                action.label(),
                tr("fehlgeschlagen", "failed")
            )
        })
    } else {
        let status = std::process::Command::new("shutdown.exe")
            .args(["/s", "/t", "0"])
            .creation_flags(0x08000000)
            .status()
            .map_err(|error| {
                format!(
                    "{}: {error}",
                    tr("Herunterfahren fehlgeschlagen", "Shutdown failed")
                )
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "{}: {status}",
                tr("Herunterfahren fehlgeschlagen", "Shutdown failed")
            ))
        }
    }
}

fn suspend(hibernate: bool) -> Result<(), std::io::Error> {
    use windows_sys::Win32::{Security::*, System::Threading::*};
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let result = (|| {
            let mut luid = zeroed();
            if LookupPrivilegeValueW(null_mut(), wide("SeShutdownPrivilege").as_ptr(), &mut luid)
                == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            let privileges = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            let mut previous: TOKEN_PRIVILEGES = zeroed();
            let mut size = 0;
            if AdjustTokenPrivileges(
                token,
                0,
                &privileges,
                std::mem::size_of_val(&previous) as u32,
                &mut previous,
                &mut size,
            ) == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            let error = GetLastError();
            if error != ERROR_SUCCESS {
                return Err(std::io::Error::from_raw_os_error(error as i32));
            }
            // Never force suspension and never fall back to shutdown on failure.
            let result = if SetSuspendState(hibernate, false, false) {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            };
            AdjustTokenPrivileges(token, 0, &previous, 0, null_mut(), null_mut());
            result
        })();
        CloseHandle(token);
        result
    }
}

fn set_autostart(enabled: bool) {
    unsafe {
        let keypath = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let name = wide("SwissArmyTool");
        let mut key: HKEY = null_mut();
        let mut result = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            keypath.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        );
        if result == ERROR_SUCCESS {
            // Migrate only the legacy entry belonging to this executable or its
            // predecessor in the same folder; never remove an unrelated installation.
            let legacy = wide("SleepInX");
            let mut previous = [0u16; 32768];
            let mut size = (previous.len() * 2) as u32;
            if RegGetValueW(
                HKEY_CURRENT_USER,
                keypath.as_ptr(),
                legacy.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                previous.as_mut_ptr() as *mut _,
                &mut size,
            ) == ERROR_SUCCESS
            {
                let value = String::from_utf16_lossy(&previous)
                    .trim_matches('\0')
                    .to_owned();
                let current = std::env::current_exe().unwrap_or_default();
                if [
                    current,
                    exe_dir().join("SleepInX.exe"),
                    exe_dir().join("sleep-in-x.exe"),
                ]
                .iter()
                .any(|path| {
                    value
                        .trim_matches('"')
                        .eq_ignore_ascii_case(&path.to_string_lossy())
                }) {
                    RegDeleteValueW(key, legacy.as_ptr());
                }
            }
            result = if enabled {
                let exe = std::env::current_exe().unwrap_or_default();
                let value = wide(&format!("\"{}\"", exe.display()));
                RegSetValueExW(
                    key,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    value.as_ptr() as *const u8,
                    (value.len() * 2) as u32,
                )
            } else {
                let result = RegDeleteValueW(key, name.as_ptr());
                if result == ERROR_FILE_NOT_FOUND {
                    ERROR_SUCCESS
                } else {
                    result
                }
            };
            RegCloseKey(key);
        }
        if result != ERROR_SUCCESS {
            notify_error(&format!(
                "{}: {}",
                tr(
                    "Autostart konnte nicht aktualisiert werden",
                    "Could not update startup setting"
                ),
                std::io::Error::from_raw_os_error(result as i32)
            ));
        }
    }
}

mod hue;

fn hue_sync(enable: bool) {
    unsafe {
        if enable && !APP.as_ref().unwrap().hue_was_syncing {
            return;
        }
        match hue::set_sync(enable) {
            Ok(was_syncing) => APP.as_mut().unwrap().hue_was_syncing = !enable && was_syncing,
            Err(error) => {
                notify_error(&error);
            }
        }
    }
}
fn notify_error(error: &str) {
    unsafe {
        let Some(a) = APP.as_ref() else { return };
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = a.main_hwnd;
        data.uID = 1;
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING;
        for (out, ch) in data.szInfo.iter_mut().take(255).zip(error.encode_utf16()) {
            *out = ch;
        }
        let title = wide("Swiss Army Tool");
        data.szInfoTitle[..title.len()].copy_from_slice(&title);
        Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, RegisterHotKey, SetFocus, UnregisterHotKey,
};

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CREATE => 0,
            WM_TRAY => {
                match lp as u32 {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => popup(false),
                    WM_RBUTTONUP => context_menu(hwnd),
                    _ => {}
                }
                0
            }
            WM_COMMAND => {
                match (wp & 0xffff) as i32 {
                    ID_INPUT if (wp >> 16) as u16 == EN_CHANGE as u16 => {
                        let mut b = [0u16; 24];
                        GetWindowTextW(GetDlgItem(hwnd, ID_INPUT), b.as_mut_ptr(), 24);
                        if let Ok(value) = String::from_utf16_lossy(&b)
                            .trim_matches('\0')
                            .parse::<u32>()
                            && (1..=10080).contains(&value)
                        {
                            APP.as_mut().unwrap().config.last_timer_minutes = value;
                            save_config();
                        }
                    }
                    ID_ACTION if (wp >> 16) as u32 == CBN_SELCHANGE => {
                        let index = SendMessageW(GetDlgItem(hwnd, ID_ACTION), CB_GETCURSEL, 0, 0);
                        if let Some(action) = PowerAction::ALL.get(index as usize) {
                            APP.as_mut().unwrap().config.last_power_action = *action;
                            save_config();
                        }
                    }
                    ID_START => {
                        let mut b = [0u16; 24];
                        GetWindowTextW(GetDlgItem(hwnd, ID_INPUT), b.as_mut_ptr(), 24);
                        let mins = String::from_utf16_lossy(&b)
                            .trim_matches(char::from(0))
                            .parse::<u64>()
                            .unwrap_or(0);
                        if mins > 0 && mins <= 10080 {
                            let a = APP.as_mut().unwrap();
                            a.running = true;
                            a.deadline =
                                Some(Instant::now() + std::time::Duration::from_secs(mins * 60));
                            a.config.last_timer_minutes = mins as u32;
                            save_config();
                            powercfg(1);
                            if a.config.disable_hue_sync {
                                hue_sync(false);
                            }
                            rebuild_timer(hwnd);
                        }
                    }
                    ID_STOP => {
                        let a = APP.as_mut().unwrap();
                        a.running = false;
                        a.deadline = None;
                        powercfg(a.config.default_display_minutes);
                        if a.hue_was_syncing {
                            hue_sync(true);
                        }
                        rebuild_timer(hwnd);
                    }
                    ID_DISPLAY_ONE => powercfg(1),
                    ID_DISPLAY_DEFAULT => {
                        powercfg(APP.as_ref().unwrap().config.default_display_minutes)
                    }
                    ID_SETTINGS => open_settings(),
                    ID_AUTOSTART | ID_HUE => {}
                    ID_ICA_ENABLED | ID_ICA_POPUP => {
                        set_monitoring(checked(hwnd, (wp & 0xffff) as i32))
                    }
                    ID_DELETE_OLD => {
                        EnableWindow(
                            GetDlgItem(hwnd, ID_DELETE_AGE),
                            i32::from(checked(hwnd, ID_DELETE_OLD)),
                        );
                    }
                    ID_ADD_FOLDER => choose_folder(hwnd),
                    ID_REMOVE_FOLDER => {
                        let list = GetDlgItem(hwnd, ID_FOLDERS);
                        let index = SendMessageW(list, LB_GETCURSEL, 0, 0);
                        let a = APP.as_mut().unwrap();
                        if index >= 0 && (index as usize) < a.config.ica.folders.len() {
                            a.config.ica.folders.remove(index as usize);
                            SendMessageW(list, LB_DELETESTRING, index as usize, 0);
                            a.watcher.update(&a.config.ica);
                            save_config();
                        }
                    }
                    ID_THEME | ID_LANGUAGE
                        if (wp >> 16) as u32 == CBN_SELCHANGE
                            && !APP.as_ref().unwrap().building =>
                    {
                        let id = (wp & 0xffff) as i32;
                        let index = SendMessageW(GetDlgItem(hwnd, id), CB_GETCURSEL, 0, 0);
                        if apply_settings() {
                            let a = APP.as_mut().unwrap();
                            if id == ID_LANGUAGE {
                                a.config.language = if index == 1 {
                                    Language::English
                                } else {
                                    Language::German
                                };
                            } else {
                                a.config.theme = match index {
                                    1 => Theme::Light,
                                    2 => Theme::Dark,
                                    _ => Theme::System,
                                };
                            }
                            save_config();
                            refresh_ui();
                        } else {
                            let a = APP.as_ref().unwrap();
                            let old = if id == ID_LANGUAGE {
                                a.config.language as usize
                            } else {
                                a.config.theme as usize
                            };
                            SendMessageW(GetDlgItem(hwnd, id), CB_SETCURSEL, old, 0);
                        }
                    }
                    ID_SAVE => {
                        if apply_settings() {
                            DestroyWindow(hwnd);
                        }
                    }
                    604 => {
                        DestroyWindow(hwnd);
                    }
                    ID_EXIT => {
                        PostMessageW(APP.as_ref().unwrap().main_hwnd, WM_APP_EXIT, 0, 0);
                    }
                    _ => {}
                }
                0
            }
            WM_NOTIFY => {
                let notification = &*(lp as *const NMHDR);
                if notification.idFrom == ID_TABS as usize && notification.code == TCN_SELCHANGE {
                    APP.as_mut().unwrap().selected_tab =
                        SendMessageW(notification.hwndFrom, TCM_GETCURSEL, 0, 0).max(0) as usize;
                    show_page();
                }
                0
            }
            WM_SETTINGCHANGE => {
                if APP
                    .as_ref()
                    .is_some_and(|a| a.config.theme == Theme::System)
                {
                    // A system theme change must not discard unfinished settings edits.
                    refresh_palette();
                }
                0
            }
            WM_APP_EXIT => {
                let a = APP.as_mut().unwrap();
                if a.running {
                    a.running = false;
                    a.deadline = None;
                    powercfg(a.config.default_display_minutes);
                    if a.hue_was_syncing {
                        hue_sync(true);
                    }
                }
                PostQuitMessage(0);
                0
            }
            WM_TIMER if wp == ID_TIMER => {
                let popup = APP.as_ref().unwrap().hwnd;
                if !popup.is_null() {
                    let current = current_display_timeout();
                    let app = APP.as_mut().unwrap();
                    if app.display_timeout != current {
                        app.display_timeout = current;
                        for id in [ID_DISPLAY_ONE, ID_DISPLAY_DEFAULT] {
                            InvalidateRect(GetDlgItem(popup, id), null_mut(), 1);
                        }
                    }
                }
                while let Ok(error) = APP.as_ref().unwrap().watcher.errors.try_recv() {
                    let (message, path, detail) = match error {
                        ica::Failure::Folder(path, detail) => (
                            tr(
                                "ICA-Ordner nicht erreichbar",
                                "ICA folder is not accessible",
                            ),
                            path,
                            detail,
                        ),
                        ica::Failure::Open(path, detail) => (
                            tr(
                                "ICA-Datei konnte nicht geöffnet werden. Bitte Citrix Workspace bzw. eine .ica-Dateizuordnung prüfen",
                                "Could not open ICA file. Please check Citrix Workspace or the .ica file association",
                            ),
                            path,
                            detail,
                        ),
                        ica::Failure::Delete(path, detail) => (
                            tr(
                                "ICA-Datei konnte nicht gelöscht werden",
                                "Could not delete ICA file",
                            ),
                            path,
                            detail,
                        ),
                    };
                    notify_error(&format!("{message}: {}\n{detail}", path.display()));
                }
                let a = APP.as_mut().unwrap();
                if a.running {
                    if a.deadline.map(|d| d <= Instant::now()).unwrap_or(false) {
                        a.running = false;
                        a.deadline = None;
                        powercfg(a.config.default_display_minutes);
                        if a.hue_was_syncing {
                            hue_sync(true);
                        }
                        if !a.hwnd.is_null() {
                            DestroyWindow(a.hwnd);
                            a.hwnd = null_mut();
                        }
                        if let Err(error) = execute_power_action(a.config.last_power_action) {
                            notify_error(&error);
                        }
                    } else if !a.hwnd.is_null() {
                        let remain = a
                            .deadline
                            .unwrap()
                            .saturating_duration_since(Instant::now())
                            .as_secs();
                        let s = countdown_text(remain, a.config.last_power_action);
                        text(GetDlgItem(a.hwnd, ID_COUNTDOWN), &s);
                    }
                }
                0
            }
            WM_DRAWITEM => {
                let item = &*(lp as *const DRAWITEMSTRUCT);
                if item.CtlID == ID_TABS as u32 {
                    let a = APP.as_ref().unwrap();
                    let index = item.itemID as usize;
                    FillRect(
                        item.hDC,
                        &item.rcItem,
                        if index == a.selected_tab {
                            a.input_brush
                        } else {
                            a.dark_brush
                        },
                    );
                    if let Some(icon) = a.tab_icons.get(index) {
                        DrawIconEx(
                            item.hDC,
                            item.rcItem.left + 12,
                            item.rcItem.top + 9,
                            *icon,
                            24,
                            24,
                            0,
                            null_mut(),
                            DI_NORMAL,
                        );
                    }
                    let mut rect = item.rcItem;
                    rect.left += 44;
                    SetBkMode(item.hDC, TRANSPARENT as i32);
                    SetTextColor(item.hDC, if a.dark { 0x00F2F2F2 } else { 0x00202020 });
                    let old = SelectObject(item.hDC, a.body_font);
                    DrawTextW(
                        item.hDC,
                        wide(
                            [tr("Allgemein", "General"), "SleepInX", "ICA Watcher"]
                                .get(index)
                                .unwrap_or(&""),
                        )
                        .as_ptr(),
                        -1,
                        &mut rect,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );
                    SelectObject(item.hDC, old);
                    if index == a.selected_tab {
                        let mut underline = item.rcItem;
                        underline.top = underline.bottom - 3;
                        let accent = CreateSolidBrush(0x004033EF);
                        FillRect(item.hDC, &underline, accent);
                        DeleteObject(accent);
                    }
                    return 1;
                }
                if [ID_ACTION, ID_THEME, ID_LANGUAGE].contains(&(item.CtlID as i32)) {
                    let a = APP.as_ref().unwrap();
                    let selected = item.itemState & ODS_SELECTED != 0;
                    let brush = if selected {
                        GetSysColorBrush(COLOR_HIGHLIGHT)
                    } else {
                        a.input_brush
                    };
                    FillRect(item.hDC, &item.rcItem, brush);
                    SetBkMode(item.hDC, TRANSPARENT as i32);
                    SetTextColor(
                        item.hDC,
                        if selected {
                            GetSysColor(COLOR_HIGHLIGHTTEXT)
                        } else if a.dark {
                            0x00F2F2F2
                        } else {
                            0x00202020
                        },
                    );
                    let old = SelectObject(item.hDC, a.body_font);
                    if item.itemID != u32::MAX {
                        let mut buffer = [0u16; 256];
                        SendMessageW(
                            item.hwndItem,
                            CB_GETLBTEXT,
                            item.itemID as usize,
                            buffer.as_mut_ptr() as isize,
                        );
                        let mut rect = item.rcItem;
                        rect.left += 5;
                        DrawTextW(
                            item.hDC,
                            buffer.as_ptr(),
                            -1,
                            &mut rect,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                    SelectObject(item.hDC, old);
                    if item.itemState & ODS_FOCUS != 0 {
                        DrawFocusRect(item.hDC, &item.rcItem);
                    }
                    return 1;
                }
                let input_frame = item.CtlID == 120;
                let dark = APP.as_ref().is_none_or(|a| a.dark);
                let active_display_button = APP.as_ref().is_some_and(|app| {
                    let minutes = match item.CtlID as i32 {
                        ID_DISPLAY_ONE => Some(1),
                        ID_DISPLAY_DEFAULT => Some(app.config.default_display_minutes),
                        _ => None,
                    };
                    minutes.is_some_and(|minutes| {
                        display_timeout_is_active(app.display_timeout, minutes)
                    })
                });
                let color = if active_display_button {
                    if item.itemState & ODS_SELECTED != 0 {
                        0x00B65F12
                    } else {
                        0x00D27716
                    }
                } else if input_frame {
                    if dark { 0x00303030 } else { 0x00F2F2F2 }
                } else if item.itemState & ODS_SELECTED != 0 {
                    if dark { 0x00505050 } else { 0x00CCCCCC }
                } else if dark {
                    0x00383838
                } else {
                    0x00E8E8E8
                };
                let brush = CreateSolidBrush(color);
                FillRect(item.hDC, &item.rcItem, brush);
                DeleteObject(brush);
                let border = CreateSolidBrush(if active_display_button {
                    0x00F2A64B
                } else if input_frame {
                    0x00686868
                } else {
                    0x00585858
                });
                FrameRect(item.hDC, &item.rcItem, border);
                DeleteObject(border);
                if !input_frame {
                    SetBkMode(item.hDC, TRANSPARENT as i32);
                    SetTextColor(
                        item.hDC,
                        if active_display_button || dark {
                            0x00FFFFFF
                        } else {
                            0x00202020
                        },
                    );
                    let font = APP
                        .as_ref()
                        .map(|a| a.body_font)
                        .unwrap_or(GetStockObject(DEFAULT_GUI_FONT));
                    let old = SelectObject(item.hDC, font);
                    let mut value = [0u16; 128];
                    GetWindowTextW(item.hwndItem, value.as_mut_ptr(), 128);
                    let mut rect = item.rcItem;
                    DrawTextW(
                        item.hDC,
                        value.as_ptr(),
                        -1,
                        &mut rect,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    SelectObject(item.hDC, old);
                    if item.itemState & ODS_FOCUS != 0 {
                        InflateRect(&mut rect, -4, -4);
                        DrawFocusRect(item.hDC, &rect);
                    }
                }
                1
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN | WM_CTLCOLORLISTBOX => {
                if let Some(a) = APP.as_ref() {
                    if msg == WM_CTLCOLORBTN {
                        SetTextColor(wp as HDC, if a.dark { 0x00F2F2F2 } else { 0x00202020 });
                        SetBkColor(wp as HDC, if a.dark { 0x00202020 } else { 0x00FAFAFA });
                        return a.dark_brush as LRESULT;
                    }
                    if msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORLISTBOX {
                        if a.dark {
                            SetTextColor(wp as HDC, 0x00F2F2F2);
                            SetBkColor(wp as HDC, 0x00303030);
                            return a.input_brush as LRESULT;
                        } else {
                            SetTextColor(wp as HDC, 0x00202020);
                            SetBkColor(wp as HDC, 0x00F2F2F2);
                            return a.input_brush as LRESULT;
                        }
                    }
                    SetTextColor(wp as HDC, if a.dark { 0x00F2F2F2 } else { 0x00202020 });
                    SetBkColor(wp as HDC, if a.dark { 0x00202020 } else { 0x00FAFAFA });
                    return a.dark_brush as LRESULT;
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_ERASEBKGND => {
                if let Some(a) = APP.as_ref() {
                    let mut rect: RECT = zeroed();
                    GetClientRect(hwnd, &mut rect);
                    FillRect(wp as HDC, &rect, a.dark_brush);
                    return 1;
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_HOTKEY if hwnd == APP.as_ref().unwrap().hwnd => {
                DestroyWindow(hwnd);
                0
            }
            WM_ACTIVATE
                if (wp & 0xffff) == WA_INACTIVE as usize && hwnd == APP.as_ref().unwrap().hwnd =>
            {
                DestroyWindow(hwnd);
                0
            }
            WM_CLOSE if hwnd != APP.as_ref().unwrap().main_hwnd => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                if hwnd != APP.as_ref().map(|a| a.main_hwnd).unwrap_or(null_mut()) {
                    UnregisterHotKey(hwnd, 1);
                    if hwnd == APP.as_ref().map(|a| a.hwnd).unwrap_or(null_mut()) {
                        APP.as_mut().unwrap().hwnd = null_mut();
                    }
                    if hwnd == APP.as_ref().map(|a| a.settings_hwnd).unwrap_or(null_mut()) {
                        let a = APP.as_mut().unwrap();
                        a.settings_hwnd = null_mut();
                        a.pages.clear();
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn main() {
    unsafe {
        CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
        let controls = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&controls);
        let instance = GetModuleHandleW(null_mut());
        let class = wide("SwissArmyToolWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
            ..zeroed()
        };
        RegisterClassW(&wc);
        let icon = load_app_icon(instance);
        let config_path = exe_dir().join("config.json");
        let config = load_config(&config_path);
        let dark = match config.theme {
            Theme::System => system_is_dark(),
            Theme::Light => false,
            Theme::Dark => true,
        };
        let dark_brush = CreateSolidBrush(if dark { 0x00202020 } else { 0x00FAFAFA });
        let title_font = CreateFontW(
            -25,
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        );
        let body_font = CreateFontW(
            -18,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        );
        let timer_font = CreateFontW(
            -23,
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        );
        let input_brush = CreateSolidBrush(if dark { 0x00303030 } else { 0x00F2F2F2 });
        let tab_icons = [
            icon_from_bytes(include_bytes!("../assets/general.ico"), 24),
            icon_from_bytes(include_bytes!("../assets/sleepinx.ico"), 24),
            icon_from_bytes(include_bytes!("../assets/ica_watcher.ico"), 24),
        ];
        let watcher = ica::Worker::start(config.ica.clone());
        APP = Some(App {
            main_hwnd: null_mut(),
            hwnd: null_mut(),
            icon,
            config,
            config_path,
            display_timeout: None,
            running: false,
            deadline: None,
            settings_hwnd: null_mut(),
            pages: vec![],
            selected_tab: 0,
            tab_icons,
            watcher,
            building: false,
            dark,
            dark_brush,
            title_font,
            body_font,
            timer_font,
            input_brush,
            hue_was_syncing: false,
        });
        let hidden = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Swiss Army Tool").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        );
        APP.as_mut().unwrap().main_hwnd = hidden;
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hidden;
        data.uID = 1;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = icon;
        let tip = wide("Swiss Army Tool");
        data.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(NIM_ADD, &data);
        if APP.as_ref().unwrap().config.run_at_startup {
            set_autostart(true);
        }
        SetTimer(hidden, ID_TIMER, 1000, None);
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            let a = APP.as_ref().unwrap();
            if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
                let root = GetAncestor(msg.hwnd, GA_ROOT);
                if root == a.settings_hwnd || root == a.hwnd {
                    DestroyWindow(root);
                    continue;
                }
            }
            if !a.settings_hwnd.is_null() && IsDialogMessageW(a.settings_hwnd, &msg) != 0 {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Shell_NotifyIconW(NIM_DELETE, &data);
        let a = APP.as_ref().unwrap();
        let (popup, settings, main) = (a.hwnd, a.settings_hwnd, a.main_hwnd);
        if !popup.is_null() {
            DestroyWindow(popup);
        }
        if !settings.is_null() {
            DestroyWindow(settings);
        }
        DestroyWindow(main);
        if let Some(a) = APP.take() {
            for icon in a.tab_icons {
                if !icon.is_null() {
                    DestroyIcon(icon);
                }
            }
            if !a.icon.is_null() {
                DestroyIcon(a.icon);
            }
            if !a.dark_brush.is_null() {
                DeleteObject(a.dark_brush);
            }
            if !a.title_font.is_null() {
                DeleteObject(a.title_font);
            }
            DeleteObject(a.body_font);
            DeleteObject(a.timer_font);
            DeleteObject(a.input_brush);
        }
        CoUninitialize();
    }
}

#[allow(clippy::manual_dangling_ptr)] // MAKEINTRESOURCEW(1), not a dereferenceable pointer.
fn load_app_icon(instance: HINSTANCE) -> HICON {
    unsafe {
        let icon = icon_from_bytes(include_bytes!("../assets/SwissArmyTool.ico"), 32);
        if !icon.is_null() {
            return icon;
        }
        let icon = LoadIconW(instance, 1 as *const u16);
        if !icon.is_null() {
            icon
        } else {
            LoadIconW(null_mut(), IDI_APPLICATION)
        }
    }
}

fn icon_from_bytes(bytes: &[u8], pixels: i32) -> HICON {
    if bytes.len() < 6 {
        return null_mut();
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    for index in 0..count {
        let start = 6 + index * 16;
        if start + 16 > bytes.len() {
            break;
        }
        let width = if bytes[start] == 0 {
            256
        } else {
            bytes[start] as i32
        };
        if width != pixels {
            continue;
        }
        let size = u32::from_le_bytes(bytes[start + 8..start + 12].try_into().unwrap());
        let offset = u32::from_le_bytes(bytes[start + 12..start + 16].try_into().unwrap()) as usize;
        if offset
            .checked_add(size as usize)
            .is_some_and(|end| end <= bytes.len())
        {
            return unsafe {
                CreateIconFromResourceEx(
                    bytes[offset..].as_ptr(),
                    size,
                    1,
                    0x30000,
                    pixels,
                    pixels,
                    LR_DEFAULTCOLOR,
                )
            };
        }
    }
    null_mut()
}

fn system_is_dark() -> bool {
    unsafe {
        let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let name = wide("AppsUseLightTheme");
        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            &mut value as *mut _ as *mut _,
            &mut size,
        ) == ERROR_SUCCESS
            && value == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_keeps_last_timer_and_supports_old_files() {
        let config: Config = serde_json::from_str(r#"{"default_display_minutes":10}"#).unwrap();
        assert_eq!(config.last_timer_minutes, 30);
        assert_eq!(config.last_power_action, PowerAction::Sleep);
        let config = Config {
            last_timer_minutes: 47,
            ..Config::default()
        };
        let decoded: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(decoded.last_timer_minutes, 47);
    }
    #[test]
    fn power_actions_persist_and_map_to_distinct_operations() {
        assert_eq!(PowerAction::Sleep.suspend_mode(), Some(false));
        assert_eq!(PowerAction::Hibernate.suspend_mode(), Some(true));
        assert_eq!(PowerAction::Shutdown.suspend_mode(), None);
        for action in PowerAction::ALL {
            let config = Config {
                last_power_action: action,
                ..Config::default()
            };
            let json = serde_json::to_string(&config).unwrap();
            let decoded: Config = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded.last_power_action, action);
            assert!(json.contains(match action {
                PowerAction::Sleep => "sleep",
                PowerAction::Hibernate => "hibernate",
                PowerAction::Shutdown => "shutdown",
            }));
        }
    }
    #[test]
    fn icon_is_valid_and_loads_without_generic_fallback() {
        for bytes in [
            include_bytes!("../assets/SwissArmyTool.ico").as_slice(),
            include_bytes!("../assets/general.ico").as_slice(),
            include_bytes!("../assets/sleepinx.ico").as_slice(),
            include_bytes!("../assets/ica_watcher.ico").as_slice(),
        ] {
            for size in [16, 24, 32, 64, 256] {
                let icon = icon_from_bytes(bytes, size);
                assert!(!icon.is_null(), "embedded icon rejected by Windows");
                unsafe {
                    DestroyIcon(icon);
                }
            }
        }
    }
    #[test]
    fn buttons_paint_dark_background() {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let bitmap = CreateBitmap(100, 50, 1, 32, null_mut());
            assert!(!dc.is_null() && !bitmap.is_null());
            let old = SelectObject(dc, bitmap);
            let item = DRAWITEMSTRUCT {
                CtlType: 4,
                CtlID: ID_START as u32,
                itemID: 0,
                itemAction: 1,
                itemState: 0,
                hwndItem: null_mut(),
                hDC: dc,
                rcItem: RECT {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 50,
                },
                itemData: 0,
            };
            wndproc(
                null_mut(),
                WM_DRAWITEM,
                ID_START as usize,
                &item as *const _ as isize,
            );
            assert_eq!(GetPixel(dc, 8, 8), 0x00383838);
            assert_eq!(GetTextColor(dc), 0x00FFFFFF);
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
        }
    }
    #[test]
    fn language_and_theme_round_trip_with_watcher_settings() {
        let config = Config {
            language: Language::English,
            theme: Theme::Dark,
            ica: ica::Settings {
                enabled: true,
                folders: vec![PathBuf::from(r"C:\ICA")],
                ..Default::default()
            },
            ..Default::default()
        };
        let decoded: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(decoded.language, Language::English);
        assert_eq!(decoded.theme, Theme::Dark);
        assert_eq!(decoded.ica, config.ica);
        assert_eq!(Language::German.text("Beenden", "Exit"), "Beenden");
        assert_eq!(Language::English.text("Beenden", "Exit"), "Exit");
    }
    #[test]
    fn display_timeout_button_matches_only_the_actual_timeout() {
        assert!(display_timeout_is_active(Some(60), 1));
        assert!(display_timeout_is_active(Some(600), 10));
        assert!(!display_timeout_is_active(Some(300), 1));
        assert!(!display_timeout_is_active(Some(300), 10));
        assert!(!display_timeout_is_active(None, 1));
        assert!(!display_timeout_is_active(Some(60), 10));
    }
}
