// Settings window: hotkey capture control + translation preferences.

use std::cell::{Cell, RefCell};
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::{SS_CENTERIMAGE, SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, SetFocus,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, Config};
use crate::util;

pub const CLASS_NAME: &str = "SnapTranslateSettings";
const HE_CLASS: &str = "SnapHotkeyEdit";

const WM_APP_HOTKEY_CHANGE: u32 = WM_APP + 21;
const HE_SET_MSG: u32 = WM_APP + 22;
const WM_APP_HOTKEY_INVALID: u32 = WM_APP + 23;
const WM_APP_HOTKEY_CLEAR: u32 = WM_APP + 24;
const WM_APP_SAVE: u32 = WM_APP + 25;

const DM_GETDEFID_MSG: u32 = 0x0400;
const DC_HASDEFID_VAL: isize = 0x534B;

const HE_ID: usize = 101;
const BTN_RESET: usize = 102;
const CB_TARGET: usize = 103;
const CB_PROVIDER: usize = 104;
const BTN_TEST: usize = 105;
const ED_API_BASE: usize = 106;
const ED_MODEL: usize = 107;
const ED_API_KEY: usize = 108;
const ID_SAVE: usize = 1;
const ID_CANCEL: usize = 2;

const VK_TAB: u32 = 0x09;
const VK_SHIFT: u32 = 0x10;
const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;

const fn rgbc(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

const C_TEXT: u32 = rgbc(0x0F, 0x17, 0x2A);
const C_MUTED: u32 = rgbc(0x64, 0x74, 0x8B);
const C_RED: u32 = rgbc(0xDC, 0x26, 0x26);
const C_GREEN: u32 = rgbc(0x16, 0xA3, 0x4A);
const C_HOTKEY_MUTED: u32 = rgbc(0x94, 0xA3, 0xB8);
const C_ACCENT: u32 = rgbc(0x25, 0x63, 0xEB);
const C_BORDER: u32 = rgbc(0xCB, 0xD5, 0xE1);
const C_WHITE: u32 = rgbc(0xFF, 0xFF, 0xFF);
const C_FOCUS_BG: u32 = rgbc(0xF5, 0xF8, 0xFF);
const C_BG: u32 = rgbc(0xF5, 0xF7, 0xFA);

#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusKind {
    None,
    Muted,
    Ok,
    Error,
}

struct Fonts {
    base: HFONT,
    bold: HFONT,
    small: HFONT,
    edit: HFONT,
    he: HFONT,
    btn: HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Fonts {
        let s = |v: i32| -> i32 { util::scale_px(v, dpi) };
        Fonts {
            base: util::ui_font(s(13), false),
            bold: util::ui_font(s(14), true),
            small: util::ui_font(s(12), false),
            edit: util::ui_font(s(14), false),
            he: util::ui_font(s(15), true),
            btn: util::ui_font(s(13), false),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.base, self.bold, self.small, self.edit, self.he, self.btn,
            ] {
                if !f.is_null() {
                    DeleteObject(f as HGDIOBJ);
                }
            }
        }
    }
}

struct Controls {
    lbl_title_hotkey: HWND,
    hotkey_edit: HWND,
    btn_reset: HWND,
    lbl_hint: HWND,
    lbl_warn: HWND,
    lbl_title_trans: HWND,
    lbl_target: HWND,
    cb_target: HWND,
    lbl_provider: HWND,
    cb_provider: HWND,
    lbl_api_base: HWND,
    ed_api_base: HWND,
    lbl_model: HWND,
    ed_model: HWND,
    lbl_api_key: HWND,
    ed_api_key: HWND,
    lbl_api_hint: HWND,
    btn_test: HWND,
    lbl_status: HWND,
    btn_close: HWND,
    btn_save: HWND,
}

/// Cosmetic data the message handlers need. Kept separately from `Settings`
/// so paints triggered while `Settings` is temporarily taken out of `ST`
/// (during layout changes) still draw with the right colors.
#[derive(Clone, Copy)]
struct Theme {
    bg_brush: HBRUSH,
    lbl_warn: HWND,
    lbl_status: HWND,
    lbl_hint: HWND,
    lbl_api_hint: HWND,
    cb_target: HWND,
    cb_provider: HWND,
    status_kind: StatusKind,
}

const EMPTY_THEME: Theme = Theme {
    bg_brush: std::ptr::null_mut(),
    lbl_warn: std::ptr::null_mut(),
    lbl_status: std::ptr::null_mut(),
    lbl_hint: std::ptr::null_mut(),
    lbl_api_hint: std::ptr::null_mut(),
    cb_target: std::ptr::null_mut(),
    cb_provider: std::ptr::null_mut(),
    status_kind: StatusKind::None,
};

thread_local! {
    static THEME: Cell<Theme> = Cell::new(EMPTY_THEME);
}

struct Settings {
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    ctrl: Controls,
    mods: u32,
    vk: u32,
    provider: String,
    target_lang: String,
    openai_visible: bool,
    testing: bool,
    status_kind: StatusKind,
    bg_brush: HBRUSH,
    small_icon: HICON,
    big_icon: HICON,
}

impl Drop for Settings {
    fn drop(&mut self) {
        THEME.with(|c| c.set(EMPTY_THEME));
        unsafe {
            if !self.bg_brush.is_null() {
                DeleteObject(self.bg_brush as HGDIOBJ);
            }
        }
        util::destroy_icon(self.small_icon);
        util::destroy_icon(self.big_icon);
    }
}

thread_local! {
    static ST: RefCell<Option<Settings>> = RefCell::new(None);
}

fn take_state() -> Option<Settings> {
    ST.with(|c| c.borrow_mut().take())
}

fn put_state(s: Settings) {
    ST.with(|c| {
        *c.borrow_mut() = Some(s);
    });
}

fn with_state<R>(default: R, f: impl FnOnce(&mut Settings) -> R) -> R {
    match take_state() {
        Some(mut s) => {
            let r = f(&mut s);
            put_state(s);
            r
        }
        None => default,
    }
}

fn publish_theme(s: &Settings) {
    let t = Theme {
        bg_brush: s.bg_brush,
        lbl_warn: s.ctrl.lbl_warn,
        lbl_status: s.ctrl.lbl_status,
        lbl_hint: s.ctrl.lbl_hint,
        lbl_api_hint: s.ctrl.lbl_api_hint,
        cb_target: s.ctrl.cb_target,
        cb_provider: s.ctrl.cb_provider,
        status_kind: s.status_kind,
    };
    THEME.with(|c| c.set(t));
}

// ---------------------------------------------------------------------------
// Hotkey capture control
// ---------------------------------------------------------------------------

struct HeState {
    parent: HWND,
    mods: u32,
    vk: u32,
    font: HFONT,
}

thread_local! {
    static HE: RefCell<HeState> = RefCell::new(HeState {
        parent: null_mut(),
        mods: 0,
        vk: 0,
        font: null_mut(),
    });
}

fn he_get() -> (HWND, u32, u32, HFONT) {
    HE.with(|c| {
        let h = c.borrow();
        (h.parent, h.mods, h.vk, h.font)
    })
}

fn he_set(mods: u32, vk: u32) {
    HE.with(|c| {
        let mut h = c.borrow_mut();
        h.mods = mods;
        h.vk = vk;
    });
}

fn modifier_state() -> u32 {
    unsafe {
        let mut m = 0u32;
        if GetKeyState(VK_CONTROL as i32) < 0 {
            m |= config::MOD_CONTROL;
        }
        if GetKeyState(VK_MENU as i32) < 0 {
            m |= config::MOD_ALT;
        }
        if GetKeyState(VK_SHIFT as i32) < 0 {
            m |= config::MOD_SHIFT;
        }
        if GetKeyState(VK_LWIN as i32) < 0 || GetKeyState(VK_RWIN as i32) < 0 {
            m |= config::MOD_WIN;
        }
        m
    }
}

fn mods_name(m: u32) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if m & config::MOD_CONTROL != 0 {
        parts.push("Ctrl");
    }
    if m & config::MOD_ALT != 0 {
        parts.push("Alt");
    }
    if m & config::MOD_SHIFT != 0 {
        parts.push("Shift");
    }
    if m & config::MOD_WIN != 0 {
        parts.push("Win");
    }
    parts.join(" + ")
}

unsafe fn paint_he(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    GetClientRect(hwnd, &mut rc);
    let dpi = util::dpi_for_window(hwnd);
    let focused = GetFocus() == hwnd;

    let bg = if focused { C_FOCUS_BG } else { C_WHITE };
    let bg_brush = CreateSolidBrush(bg);
    if !bg_brush.is_null() {
        FillRect(hdc, &rc, bg_brush);
        DeleteObject(bg_brush as HGDIOBJ);
    }

    let pen_w = if focused {
        util::scale_px(2, dpi).max(1)
    } else {
        1
    };
    let pen_color = if focused { C_ACCENT } else { C_BORDER };
    let pen = CreatePen(PS_SOLID, pen_w, pen_color);
    let old_pen = SelectObject(hdc, pen as HGDIOBJ);
    let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH) as HGDIOBJ);
    let inset = pen_w / 2;
    let radius = util::scale_px(10, dpi);
    RoundRect(
        hdc,
        inset,
        inset,
        rc.right - inset,
        rc.bottom - inset,
        radius,
        radius,
    );
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    DeleteObject(pen as HGDIOBJ);

    let (_, mods, vk, font) = he_get();
    let text: String;
    let color: u32;
    let live = if focused { modifier_state() } else { 0 };
    if focused && live != 0 {
        text = format!("{} + …", mods_name(live));
        color = C_ACCENT;
    } else if mods == 0 && vk == 0 {
        text = "点击后按下快捷键".to_string();
        color = C_HOTKEY_MUTED;
    } else {
        text = util::hotkey_name(mods, vk);
        color = C_TEXT;
    }

    let old_font = if !font.is_null() {
        SelectObject(hdc, font as HGDIOBJ)
    } else {
        null_mut()
    };
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, color);
    let pad_x = util::scale_px(14, dpi);
    let mut trc = RECT {
        left: rc.left + pad_x,
        top: rc.top,
        right: rc.right - pad_x,
        bottom: rc.bottom,
    };
    let w = util::wide(&text);
    DrawTextW(
        hdc,
        w.as_ptr(),
        -1,
        &mut trc,
        DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    if !old_font.is_null() {
        SelectObject(hdc, old_font);
    }
    EndPaint(hwnd, &ps);
}

unsafe fn he_handle_key(hwnd: HWND, vk: u32) -> LRESULT {
    // Modifier keys alone only update the live preview.
    if matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
        InvalidateRect(hwnd, std::ptr::null(), 0);
        return 0;
    }
    let (parent, _, _, _) = he_get();
    let mods = modifier_state();
    if vk == VK_TAB && (mods & !config::MOD_SHIFT) == 0 {
        if !parent.is_null() {
            let prev = if (mods & config::MOD_SHIFT) != 0 { 1 } else { 0 };
            let next = GetNextDlgTabItem(parent, hwnd, prev);
            if !next.is_null() {
                SetFocus(next);
            }
        }
        return 0;
    }
    if vk == util::VK_ESCAPE && mods == 0 {
        if !parent.is_null() {
            PostMessageW(parent, WM_APP_HOTKEY_CLEAR, 0, 0);
        }
        InvalidateRect(hwnd, std::ptr::null(), 0);
        return 0;
    }
    // Alt+F4 closes the settings window instead of being captured as a hotkey.
    if vk == 0x73 && mods == config::MOD_ALT {
        if !parent.is_null() {
            const WM_SYSCOMMAND_MSG: u32 = 0x0112;
            const SC_CLOSE_CMD: usize = 0xF060;
            PostMessageW(parent, WM_SYSCOMMAND_MSG, SC_CLOSE_CMD, 0);
        }
        return 0;
    }
    // Plain Enter in the hotkey box behaves like pressing "保存".
    if vk == util::VK_RETURN && mods == 0 {
        if !parent.is_null() {
            PostMessageW(parent, WM_APP_SAVE, 0, 0);
        }
        return 0;
    }
    let is_fkey = (0x70..=0x87).contains(&vk);
    if mods == 0 && !is_fkey {
        if !parent.is_null() {
            PostMessageW(parent, WM_APP_HOTKEY_INVALID, 0, 0);
        }
        InvalidateRect(hwnd, std::ptr::null(), 0);
        return 0;
    }
    let commit_mods = mods
        & (config::MOD_CONTROL | config::MOD_ALT | config::MOD_SHIFT | config::MOD_WIN);
    he_set(commit_mods, vk);
    if !parent.is_null() {
        SendMessageW(
            parent,
            WM_APP_HOTKEY_CHANGE,
            commit_mods as usize,
            vk as isize,
        );
    }
    InvalidateRect(hwnd, std::ptr::null(), 0);
    0
}

unsafe extern "system" fn he_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let parent = GetParent(hwnd);
            HE.with(|c| {
                c.borrow_mut().parent = parent;
            });
            0
        }
        WM_PAINT => {
            paint_he(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_LBUTTONDOWN => {
            SetFocus(hwnd);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_SETCURSOR => {
            if ((lparam as u32) & 0xFFFF) == HTCLIENT {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                1
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_GETDLGCODE => DLGC_WANTALLKEYS as isize,
        WM_SETFONT => {
            HE.with(|c| {
                c.borrow_mut().font = wparam as HFONT;
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        HE_SET_MSG => {
            he_set(wparam as u32, lparam as u32);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => he_handle_key(hwnd, wparam as u32),
        WM_KEYUP | WM_SYSKEYUP => {
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_CHAR | WM_SYSCHAR => 0,
        WM_SETFOCUS | WM_KILLFOCUS => {
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_NCDESTROY => {
            HE.with(|c| {
                let mut h = c.borrow_mut();
                h.parent = null_mut();
                h.mods = 0;
                h.vk = 0;
                h.font = null_mut();
            });
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------
// Registration / window lifecycle
// ---------------------------------------------------------------------------

pub fn register_class(hinstance: HINSTANCE) {
    unsafe {
        let cursor = LoadCursorW(null_mut(), IDC_ARROW);
        let cls = util::wide(CLASS_NAME);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: cursor,
            hbrBackground: null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);

        let he_cls = util::wide(HE_CLASS);
        let wc_he = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(he_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: cursor,
            hbrBackground: null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: he_cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc_he);
    }
}

pub fn is_open() -> bool {
    ST.with(|c| c.borrow().is_some())
}

pub fn hwnd() -> HWND {
    ST.with(|c| {
        c.borrow()
            .as_ref()
            .map(|s| s.hwnd)
            .unwrap_or(null_mut())
    })
}

pub fn destroy() {
    if let Some(s) = take_state() {
        unsafe {
            DestroyWindow(s.hwnd);
        }
        drop(s);
    }
}

pub fn open() {
    if let Some(s) = take_state() {
        unsafe {
            ShowWindow(s.hwnd, SW_RESTORE);
            util::force_foreground(s.hwnd);
        }
        put_state(s);
        return;
    }
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut dpi = util::dpi_for_system();
        let mut dx: u32 = 0;
        let mut dy: u32 = 0;
        if !mon.is_null()
            && GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) >= 0
            && dx >= 48
        {
            dpi = dx;
        }
        let cls = util::wide(CLASS_NAME);
        let title = util::wide("随手译 - 设置");
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
            0,
            0,
            util::scale_px(520, dpi),
            util::scale_px(420, dpi),
            null_mut(),
            null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        let ctrl = match create_controls(hinst, hwnd) {
            Some(c) => c,
            None => {
                DestroyWindow(hwnd);
                return;
            }
        };
        let bg_brush = CreateSolidBrush(C_BG);
        let small_icon = util::create_app_icon(GetSystemMetrics(SM_CXSMICON));
        let big_icon = util::create_app_icon(GetSystemMetrics(SM_CXICON));
        if !small_icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small_icon as isize);
        }
        if !big_icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, big_icon as isize);
        }
        let st = Settings {
            hwnd,
            dpi,
            fonts: Fonts::new(dpi),
            ctrl,
            mods: 0,
            vk: 0,
            provider: String::new(),
            target_lang: String::new(),
            openai_visible: false,
            testing: false,
            status_kind: StatusKind::None,
            bg_brush,
            small_icon,
            big_icon,
        };
        publish_theme(&st);
        put_state(st);
        let cfg = crate::current_config();
        with_state((), |s| {
            s.populate(&cfg);
            s.apply_fonts();
            s.relayout();
        });
        center_window(hwnd, pt);
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
        util::force_foreground(hwnd);
        with_state((), |s| {
            SetFocus(s.ctrl.hotkey_edit);
        });
    }
}

unsafe fn center_window(hwnd: HWND, pt: POINT) {
    let mut wr = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if GetWindowRect(hwnd, &mut wr) == 0 {
        return;
    }
    let w = wr.right - wr.left;
    let h = wr.bottom - wr.top;
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let mut x = 0;
    let mut y = 0;
    if !mon.is_null() && GetMonitorInfoW(mon, &mut mi) != 0 {
        let wa = mi.rcWork;
        x = wa.left + ((wa.right - wa.left - w) / 2).max(0);
        y = wa.top + ((wa.bottom - wa.top - h) / 3).max(0);
    }
    SetWindowPos(
        hwnd,
        null_mut(),
        x,
        y,
        0,
        0,
        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

unsafe fn make_child(
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    id: usize,
    hinst: HINSTANCE,
) -> HWND {
    let cls = util::wide(class);
    let txt = util::wide(text);
    CreateWindowExW(
        ex_style,
        cls.as_ptr(),
        txt.as_ptr(),
        style,
        0,
        0,
        10,
        10,
        parent,
        id as HMENU,
        hinst,
        std::ptr::null(),
    )
}

unsafe fn create_controls(hinst: HINSTANCE, parent: HWND) -> Option<Controls> {
    let lbl = (WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX) as u32;
    let lbl_center = (WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX | SS_CENTERIMAGE) as u32;
    let edit_style = (WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32) as u32;
    let combo_style =
        (WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32) as u32;
    let btn_style = (WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32) as u32;
    let def_btn_style = (WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32) as u32;

    let make = |class: &str,
                    text: &str,
                    style: u32,
                    ex_style: u32,
                    id: usize|
     -> Option<HWND> {
        let h = make_child(parent, class, text, style, ex_style, id, hinst);
        if h.is_null() {
            None
        } else {
            Some(h)
        }
    };

    let c = (|| -> Option<Controls> {
        Some(Controls {
            lbl_title_hotkey: make("STATIC", "截图翻译快捷键", lbl, 0, 0)?,
            hotkey_edit: make(
                HE_CLASS,
                "",
                (WS_CHILD | WS_VISIBLE | WS_TABSTOP) as u32,
                0,
                HE_ID,
            )?,
            btn_reset: make("BUTTON", "恢复默认", btn_style, 0, BTN_RESET)?,
            lbl_hint: make(
                "STATIC",
                "点击输入框后按下新的组合键。组合键需包含 Ctrl、Alt、Shift 或 Win 之一；F1–F24 可直接使用。",
                lbl,
                0,
                0,
            )?,
            lbl_warn: make("STATIC", "", lbl, 0, 0)?,
            lbl_title_trans: make("STATIC", "翻译设置", lbl, 0, 0)?,
            lbl_target: make("STATIC", "目标语言", lbl, 0, 0)?,
            cb_target: make("COMBOBOX", "", combo_style, 0, CB_TARGET)?,
            lbl_provider: make("STATIC", "翻译服务", lbl, 0, 0)?,
            cb_provider: make("COMBOBOX", "", combo_style, 0, CB_PROVIDER)?,
            lbl_api_base: make("STATIC", "API 地址（API Base）", lbl, 0, 0)?,
            ed_api_base: make("EDIT", "", edit_style, WS_EX_CLIENTEDGE, ED_API_BASE)?,
            lbl_model: make("STATIC", "模型名称", lbl, 0, 0)?,
            ed_model: make("EDIT", "", edit_style, WS_EX_CLIENTEDGE, ED_MODEL)?,
            lbl_api_key: make("STATIC", "API Key", lbl, 0, 0)?,
            ed_api_key: make(
                "EDIT",
                "",
                edit_style | ES_PASSWORD as u32,
                WS_EX_CLIENTEDGE,
                ED_API_KEY,
            )?,
            lbl_api_hint: make(
                "STATIC",
                "支持 OpenAI 兼容接口（如 DeepSeek、硅基流动、OpenAI 等）。API Key 仅保存在本机配置文件中。",
                lbl,
                0,
                0,
            )?,
            btn_test: make("BUTTON", "测试翻译", btn_style, 0, BTN_TEST)?,
            lbl_status: make("STATIC", "", lbl_center, 0, 0)?,
            btn_close: make("BUTTON", "取消", btn_style, 0, ID_CANCEL)?,
            btn_save: make("BUTTON", "保存", def_btn_style, 0, ID_SAVE)?,
        })
    })();
    c
}

// ---------------------------------------------------------------------------
// Settings behaviour
// ---------------------------------------------------------------------------

impl Settings {
    fn populate(&mut self, cfg: &Config) {
        unsafe {
            self.mods = cfg.hotkey_mods
                & (config::MOD_CONTROL | config::MOD_ALT | config::MOD_SHIFT | config::MOD_WIN);
            self.vk = cfg.hotkey_vk;
            self.target_lang = cfg.target_lang.clone();
            self.provider = cfg.provider.clone();

            let cb_t = self.ctrl.cb_target;
            SendMessageW(cb_t, CB_RESETCONTENT, 0, 0);
            let mut t_sel = 0isize;
            for (i, (code, name)) in config::TARGETS.iter().enumerate() {
                let txt = util::wide(&format!("{}  ({})", name, code));
                SendMessageW(cb_t, CB_ADDSTRING, 0, txt.as_ptr() as isize);
                if *code == self.target_lang {
                    t_sel = i as isize;
                }
            }
            SendMessageW(cb_t, CB_SETCURSEL, t_sel as usize, 0);

            let cb_p = self.ctrl.cb_provider;
            SendMessageW(cb_p, CB_RESETCONTENT, 0, 0);
            let mut p_sel = 0isize;
            for (i, (code, name)) in config::PROVIDERS.iter().enumerate() {
                let txt = util::wide(name);
                SendMessageW(cb_p, CB_ADDSTRING, 0, txt.as_ptr() as isize);
                if *code == self.provider {
                    p_sel = i as isize;
                }
            }
            SendMessageW(cb_p, CB_SETCURSEL, p_sel as usize, 0);

            set_window_text(self.ctrl.ed_api_base, &cfg.api_base);
            set_window_text(self.ctrl.ed_model, &cfg.model);
            set_window_text(self.ctrl.ed_api_key, &cfg.api_key);
            set_window_text(self.ctrl.lbl_warn, "");
            set_window_text(self.ctrl.lbl_status, "");
            self.status_kind = StatusKind::None;
            self.testing = false;
            SendMessageW(
                self.ctrl.hotkey_edit,
                HE_SET_MSG,
                self.mods as usize,
                self.vk as isize,
            );
            self.set_openai_visible(self.provider == "openai");
        }
    }

    fn set_openai_visible(&mut self, show: bool) {
        unsafe {
            let cmd = if show { SW_SHOW } else { SW_HIDE };
            for h in [
                self.ctrl.lbl_api_base,
                self.ctrl.ed_api_base,
                self.ctrl.lbl_model,
                self.ctrl.ed_model,
                self.ctrl.lbl_api_key,
                self.ctrl.ed_api_key,
                self.ctrl.lbl_api_hint,
            ] {
                ShowWindow(h, cmd);
            }
        }
        self.openai_visible = show;
    }

    fn apply_fonts(&self) {
        unsafe {
            let set = |h: HWND, f: HFONT| {
                SendMessageW(h, WM_SETFONT, f as usize, 1);
            };
            let c = &self.ctrl;
            let f = &self.fonts;
            set(c.lbl_title_hotkey, f.bold);
            set(c.lbl_title_trans, f.bold);
            for h in [
                c.lbl_target,
                c.lbl_provider,
                c.lbl_api_base,
                c.lbl_model,
                c.lbl_api_key,
            ] {
                set(h, f.base);
            }
            set(c.cb_target, f.base);
            set(c.cb_provider, f.base);
            for h in [c.lbl_hint, c.lbl_warn, c.lbl_api_hint, c.lbl_status] {
                set(h, f.small);
            }
            set(c.hotkey_edit, f.he);
            for h in [c.ed_api_base, c.ed_model, c.ed_api_key] {
                set(h, f.edit);
            }
            for h in [c.btn_reset, c.btn_test, c.btn_close, c.btn_save] {
                set(h, f.btn);
            }
            let item_h = util::scale_px(26, self.dpi);
            for cb in [c.cb_target, c.cb_provider] {
                SendMessageW(cb, CB_SETITEMHEIGHT, usize::MAX, item_h as isize);
                SendMessageW(cb, CB_SETITEMHEIGHT, 0, item_h as isize);
            }
        }
    }

    fn relayout(&mut self) {
        unsafe {
            let dpi = self.dpi;
            let s = |v: i32| -> i32 { util::scale_px(v, dpi) };
            let pad = s(24);
            let width = s(520);
            let inner = width - 2 * pad;
            let c = &self.ctrl;
            let mut y = s(18);

            MoveWindow(c.lbl_title_hotkey, pad, y, inner, s(24), 1);
            y += s(26);
            let edit_h = s(42);
            let reset_w = s(96);
            let gap = s(10);
            MoveWindow(c.hotkey_edit, pad, y, inner - reset_w - gap, edit_h, 1);
            MoveWindow(c.btn_reset, pad + inner - reset_w, y, reset_w, edit_h, 1);
            y += edit_h + s(8);
            MoveWindow(c.lbl_hint, pad, y, inner, s(38), 1);
            y += s(40);
            MoveWindow(c.lbl_warn, pad, y, inner, s(20), 1);
            y += s(28);

            MoveWindow(c.lbl_title_trans, pad, y, inner, s(24), 1);
            y += s(28);
            MoveWindow(c.lbl_target, pad, y, inner, s(20), 1);
            y += s(22);
            let cb_h = s(28);
            MoveWindow(c.cb_target, pad, y, inner, s(220), 1);
            SendMessageW(c.cb_target, CB_SETDROPPEDWIDTH, inner as usize, 0);
            y += cb_h + s(8);

            MoveWindow(c.lbl_provider, pad, y, inner, s(20), 1);
            y += s(22);
            MoveWindow(c.cb_provider, pad, y, inner, s(200), 1);
            SendMessageW(c.cb_provider, CB_SETDROPPEDWIDTH, inner as usize, 0);
            y += cb_h + s(8);

            if self.openai_visible {
                for (label, edit) in [
                    (c.lbl_api_base, c.ed_api_base),
                    (c.lbl_model, c.ed_model),
                    (c.lbl_api_key, c.ed_api_key),
                ] {
                    MoveWindow(label, pad, y, inner, s(20), 1);
                    y += s(22);
                    MoveWindow(edit, pad, y, inner, s(30), 1);
                    y += s(30) + s(8);
                }
                MoveWindow(c.lbl_api_hint, pad, y, inner, s(36), 1);
                y += s(36) + s(8);
            }

            let row_h = s(36);
            let save_w = s(88);
            let close_w = s(80);
            let gap2 = s(8);
            let save_x = width - pad - save_w;
            let close_x = save_x - gap2 - close_w;
            let test_w = s(100);
            MoveWindow(c.btn_test, pad, y, test_w, row_h, 1);
            let status_x = pad + test_w + s(12);
            let status_w = (close_x - s(12) - status_x).max(s(10));
            MoveWindow(c.lbl_status, status_x, y, status_w, row_h, 1);
            MoveWindow(c.btn_close, close_x, y, close_w, row_h, 1);
            MoveWindow(c.btn_save, save_x, y, save_w, row_h, 1);
            y += row_h + s(20);
            let client_h = y;

            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
            let exstyle = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: client_h,
            };
            AdjustWindowRectExForDpi(&mut rc, style, 0, exstyle, dpi);
            let mut wr = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetWindowRect(self.hwnd, &mut wr);
            SetWindowPos(
                self.hwnd,
                null_mut(),
                wr.left,
                wr.top,
                rc.right - rc.left,
                rc.bottom - rc.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn form_config(&self) -> Config {
        let mut cfg = Config::default();
        unsafe {
            cfg.api_base = get_text(self.ctrl.ed_api_base).trim().to_string();
            cfg.model = get_text(self.ctrl.ed_model).trim().to_string();
            cfg.api_key = get_text(self.ctrl.ed_api_key).trim().to_string();
        }
        cfg.hotkey_mods = self.mods;
        cfg.hotkey_vk = self.vk;
        cfg.provider = self.provider.clone();
        cfg.target_lang = self.target_lang.clone();
        cfg
    }

    fn set_status(&mut self, text: &str, kind: StatusKind) {
        self.status_kind = kind;
        THEME.with(|c| {
            let mut t = c.get();
            t.status_kind = kind;
            c.set(t);
        });
        unsafe {
            set_window_text(self.ctrl.lbl_status, text);
            InvalidateRect(self.ctrl.lbl_status, std::ptr::null(), 1);
        }
    }

    fn set_warn(&self, text: &str) {
        unsafe {
            set_window_text(self.ctrl.lbl_warn, text);
            InvalidateRect(self.ctrl.lbl_warn, std::ptr::null(), 1);
        }
    }
}

unsafe fn set_window_text(hwnd: HWND, text: &str) {
    let w = util::wide(text);
    SetWindowTextW(hwnd, w.as_ptr());
}

unsafe fn get_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        return String::new();
    }
    buf.truncate(n as usize);
    util::from_wide(&buf)
}

unsafe fn combo_sel(hwnd: HWND) -> isize {
    SendMessageW(hwnd, CB_GETCURSEL, 0, 0)
}

unsafe fn message_box(hwnd: HWND, text: &str, caption: &str, flags: u32) {
    let t = util::wide(text);
    let c = util::wide(caption);
    MessageBoxW(hwnd, t.as_ptr(), c.as_ptr(), flags);
}

fn validate_translate(cfg: &Config) -> Result<Config, String> {
    let mut out = cfg.clone();
    out.api_base = out.api_base.trim().to_string();
    out.model = out.model.trim().to_string();
    out.api_key = out.api_key.trim().to_string();
    if out.provider == "openai" {
        if out.api_base.is_empty() {
            return Err("请填写 API 地址（API Base）".to_string());
        }
        let low = out.api_base.to_ascii_lowercase();
        if !(low.starts_with("http://") || low.starts_with("https://")) {
            return Err("API 地址需以 http:// 或 https:// 开头".to_string());
        }
        if out.model.is_empty() {
            return Err("请填写模型名称".to_string());
        }
        if out.api_key.is_empty() {
            return Err("请填写 API Key".to_string());
        }
    } else {
        if out.api_base.is_empty() {
            out.api_base = "https://api.deepseek.com".to_string();
        }
        if out.model.is_empty() {
            out.model = "deepseek-chat".to_string();
        }
    }
    Ok(out)
}

fn validate_all(cfg: &Config) -> Result<Config, String> {
    if cfg.hotkey_vk == 0 || cfg.hotkey_vk > 0xFF {
        return Err("请先设置截图翻译快捷键".to_string());
    }
    let mods = cfg.hotkey_mods
        & (config::MOD_CONTROL | config::MOD_ALT | config::MOD_SHIFT | config::MOD_WIN);
    let is_fkey = (0x70..=0x87).contains(&cfg.hotkey_vk);
    if mods == 0 && !is_fkey {
        return Err(
            "快捷键无效：需包含 Ctrl、Alt、Shift 或 Win 之一（F1–F24 可直接使用）".to_string(),
        );
    }
    validate_translate(cfg)
}

fn cmd_save() {
    let (hwnd, res) = with_state((null_mut(), Err(String::new())), |s| {
        (s.hwnd, validate_all(&s.form_config()))
    });
    if hwnd.is_null() {
        return;
    }
    let cfg = match res {
        Ok(c) => c,
        Err(e) => {
            if !e.is_empty() {
                unsafe {
                    message_box(hwnd, &e, "提醒", MB_OK | MB_ICONWARNING);
                }
            }
            return;
        }
    };
    match crate::apply_and_save_config(cfg) {
        Ok(()) => destroy(),
        Err(e) => unsafe {
            message_box(hwnd, &e, "提醒", MB_OK | MB_ICONWARNING);
        },
    }
}

fn cmd_reset() {
    with_state((), |s| {
        s.mods = config::HOTKEY_DEFAULT_MODS;
        s.vk = config::HOTKEY_DEFAULT_VK;
        s.set_warn("");
        unsafe {
            SendMessageW(
                s.ctrl.hotkey_edit,
                HE_SET_MSG,
                s.mods as usize,
                s.vk as isize,
            );
            InvalidateRect(s.ctrl.hotkey_edit, std::ptr::null(), 0);
        }
    });
}

fn cmd_test() {
    let (hwnd, res, target) = with_state((null_mut(), None, String::new()), |s| {
        if s.testing {
            return (s.hwnd, None, String::new());
        }
        let r = validate_translate(&s.form_config());
        (s.hwnd, Some(r), s.target_lang.clone())
    });
    if hwnd.is_null() {
        return;
    }
    let res = match res {
        Some(r) => r,
        None => return,
    };
    let cfg = match res {
        Ok(c) => c,
        Err(e) => {
            unsafe {
                message_box(hwnd, &e, "提醒", MB_OK | MB_ICONWARNING);
            }
            return;
        }
    };
    let sample = if target.starts_with("zh") {
        "Screenshot translation makes reading foreign documents effortless."
    } else {
        "截图翻译让阅读外文文档变得轻松。"
    };
    with_state((), |s| {
        s.testing = true;
        s.set_status("正在测试翻译…", StatusKind::Muted);
        unsafe {
            EnableWindow(s.ctrl.btn_test, 0);
        }
    });
    crate::start_test_job(cfg, sample);
}

fn cmd_target_change() {
    with_state((), |s| {
        let idx = unsafe { combo_sel(s.ctrl.cb_target) };
        if idx >= 0 && (idx as usize) < config::TARGETS.len() {
            s.target_lang = config::TARGETS[idx as usize].0.to_string();
        }
        s.set_status("", StatusKind::None);
    });
}

fn cmd_provider_change() {
    with_state((), |s| {
        let idx = unsafe { combo_sel(s.ctrl.cb_provider) };
        if idx >= 0 && (idx as usize) < config::PROVIDERS.len() {
            let new_provider = config::PROVIDERS[idx as usize].0.to_string();
            if new_provider != s.provider {
                s.provider = new_provider;
                s.set_openai_visible(s.provider == "openai");
                s.relayout();
            }
        }
        s.set_status("", StatusKind::None);
    });
}

/// Called from the message loop before `IsDialogMessageW`: pressing Enter
/// inside a single-line edit (or the hotkey box) submits the settings form.
pub fn pre_dispatch(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN || msg.wParam != util::VK_RETURN as usize {
        return false;
    }
    let hwnd = msg.hwnd;
    let target = with_state(null_mut(), |s| {
        if hwnd == s.ctrl.hotkey_edit
            || hwnd == s.ctrl.ed_api_base
            || hwnd == s.ctrl.ed_model
            || hwnd == s.ctrl.ed_api_key
        {
            s.hwnd
        } else {
            null_mut()
        }
    });
    if target.is_null() {
        return false;
    }
    unsafe {
        PostMessageW(target, WM_APP_SAVE, 0, 0);
    }
    true
}

/// Called on the main thread when a settings "test translation" job completes.
pub fn on_test_result(res: &crate::JobResult) {
    let hwnd = with_state(null_mut(), |s| {
        s.testing = false;
        unsafe {
            EnableWindow(s.ctrl.btn_test, 1);
        }
        if res.ok {
            s.set_status(&format!("测试通过 · {} ms", res.total_ms), StatusKind::Ok);
        } else {
            s.set_status("测试失败", StatusKind::Error);
        }
        s.hwnd
    });
    if hwnd.is_null() {
        return;
    }
    if res.ok {
        let body = format!(
            "原文：\n{}\n\n译文：\n{}\n\n服务：{}\n耗时：{} ms",
            res.source_text, res.translated, res.engine_label, res.total_ms
        );
        unsafe {
            message_box(
                hwnd,
                &body,
                "测试翻译",
                MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND,
            );
        }
    } else {
        let body = format!("测试失败：\n{}", res.error);
        unsafe {
            message_box(
                hwnd,
                &body,
                "测试翻译",
                MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Window procedure
// ---------------------------------------------------------------------------

unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // No default push button: Enter is handled explicitly so that picking
        // an item in a combo box with Enter never submits the form.
        DM_GETDEFID_MSG => 0,
        WM_APP_HOTKEY_CHANGE => {
            let mods = (wparam as u32)
                & (config::MOD_CONTROL | config::MOD_ALT | config::MOD_SHIFT | config::MOD_WIN);
            let vk = lparam as u32;
            with_state((), |s| {
                s.mods = mods;
                s.vk = vk;
                s.set_warn("");
            });
            0
        }
        WM_APP_HOTKEY_INVALID => {
            with_state((), |s| {
                s.set_warn("需包含 Ctrl / Alt / Shift / Win 之一；F1–F24 可直接使用");
            });
            0
        }
        WM_APP_HOTKEY_CLEAR => {
            with_state((), |s| {
                s.set_warn("");
            });
            0
        }
        WM_APP_SAVE => {
            cmd_save();
            0
        }
        WM_ERASEBKGND => {
            let hdc = wparam as HDC;
            let t = THEME.with(|c| c.get());
            if t.bg_brush.is_null() {
                return 0;
            }
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(hwnd, &mut rc);
            FillRect(hdc, &rc, t.bg_brush);
            1
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            let ctl = lparam as HWND;
            let t = THEME.with(|c| c.get());
            if ctl == t.cb_target || ctl == t.cb_provider {
                SetBkMode(hdc, OPAQUE as i32);
                SetBkColor(hdc, C_WHITE);
                SetTextColor(hdc, C_TEXT);
                return GetSysColorBrush(COLOR_WINDOW) as isize;
            }
            if t.bg_brush.is_null() {
                return 0;
            }
            SetBkMode(hdc, TRANSPARENT as i32);
            let color = if ctl == t.lbl_warn {
                C_RED
            } else if ctl == t.lbl_status {
                match t.status_kind {
                    StatusKind::Ok => C_GREEN,
                    StatusKind::Error => C_RED,
                    _ => C_MUTED,
                }
            } else if ctl == t.lbl_hint || ctl == t.lbl_api_hint {
                C_MUTED
            } else {
                C_TEXT
            };
            SetTextColor(hdc, color);
            t.bg_brush as isize
        }
        WM_CTLCOLORLISTBOX => {
            let hdc = wparam as HDC;
            SetBkMode(hdc, OPAQUE as i32);
            SetBkColor(hdc, C_WHITE);
            SetTextColor(hdc, C_TEXT);
            GetSysColorBrush(COLOR_WINDOW) as isize
        }
        WM_CTLCOLOREDIT => {
            let hdc = wparam as HDC;
            SetBkMode(hdc, OPAQUE as i32);
            SetBkColor(hdc, C_WHITE);
            SetTextColor(hdc, C_TEXT);
            GetSysColorBrush(COLOR_WINDOW) as isize
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as usize;
            let code = ((wparam >> 16) & 0xFFFF) as u32;
            if code == BN_CLICKED {
                match id {
                    ID_SAVE => {
                        // The dialog manager synthesizes an IDOK command on
                        // Enter with the save button handle as lParam, so tell
                        // the real click / Enter-in-edit apart by who has the
                        // keyboard focus (picking a combo item with Enter must
                        // not submit the form).
                        let (btn_save, e1, e2, e3) = with_state(
                            (null_mut(), null_mut(), null_mut(), null_mut()),
                            |s| {
                                (
                                    s.ctrl.btn_save,
                                    s.ctrl.ed_api_base,
                                    s.ctrl.ed_model,
                                    s.ctrl.ed_api_key,
                                )
                            },
                        );
                        let focus = GetFocus();
                        if focus == btn_save || focus == e1 || focus == e2 || focus == e3 {
                            cmd_save();
                        }
                    }
                    ID_CANCEL => destroy(),
                    BTN_RESET => cmd_reset(),
                    BTN_TEST => cmd_test(),
                    _ => {}
                }
            } else if code == CBN_SELCHANGE {
                match id {
                    CB_TARGET => cmd_target_change(),
                    CB_PROVIDER => cmd_provider_change(),
                    _ => {}
                }
            }
            0
        }
        WM_CLOSE => {
            destroy();
            0
        }
        WM_DESTROY => 0,
        WM_DPICHANGED => {
            let new_dpi = ((wparam >> 16) & 0xFFFF) as u32;
            let sugg = lparam as *const RECT;
            with_state(0, |s| {
                if new_dpi >= 48 {
                    let old = std::mem::replace(&mut s.fonts, Fonts::new(new_dpi));
                    s.dpi = new_dpi;
                    s.apply_fonts();
                    drop(old);
                    s.relayout();
                }
                if !sugg.is_null() {
                    let r = *sugg;
                    SetWindowPos(
                        s.hwnd,
                        null_mut(),
                        r.left,
                        r.top,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                0
            })
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
