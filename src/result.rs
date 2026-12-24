// Floating translation result card (popup window, pure Win32 GDI, double buffered).

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::{self, MemDib};

pub const CLASS_NAME: &str = "SnapTranslateResult";

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const TIMER_ANIM: usize = 1;
const TIMER_COPY: usize = 2;

const ACT_NONE: i32 = 0;
const ACT_CLOSE_X: i32 = 1;
const ACT_COPY: i32 = 2;
const ACT_CLOSE_BTN: i32 = 3;

const fn rgbc(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

const C_BG: u32 = rgbc(255, 255, 255);
const C_TEXT: u32 = rgbc(0x0F, 0x17, 0x2A);
const C_BODY: u32 = rgbc(0x1E, 0x29, 0x3B);
const C_MUTED: u32 = rgbc(0x64, 0x74, 0x8B);
const C_ACCENT: u32 = rgbc(0x25, 0x63, 0xEB);
const C_ACCENT_HOVER: u32 = rgbc(0x1D, 0x4E, 0xD8);
const C_BORDER: u32 = rgbc(0xDB, 0xE3, 0xEC);
const C_DIVIDER: u32 = rgbc(0xEE, 0xF2, 0xF7);
const C_PILL_BG: u32 = rgbc(0xEF, 0xF6, 0xFF);
const C_PILL_TEXT: u32 = rgbc(0x25, 0x63, 0xEB);
const C_BTN_BORDER: u32 = rgbc(0xCB, 0xD5, 0xE1);
const C_BTN_HOVER: u32 = rgbc(0xF1, 0xF5, 0xF9);
const C_ERROR: u32 = rgbc(0xDC, 0x26, 0x26);
const C_GREEN: u32 = rgbc(0x16, 0xA3, 0x4A);
const C_SCROLL_TRACK: u32 = rgbc(0xEE, 0xF2, 0xF6);
const C_SCROLL_THUMB: u32 = rgbc(0xC2, 0xCD, 0xDA);

const ZRECT: RECT = RECT {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Loading,
    Result,
    Error,
}

#[derive(Default)]
struct Data {
    translated: String,
    source: String,
    engine_label: String,
    ocr_ms: u64,
    translate_ms: u64,
    total_ms: u64,
}

struct Lay {
    w: i32,
    h: i32,
    title: RECT,
    pill: RECT,
    close_x: RECT,
    loading_text: RECT,
    loading_sub: RECT,
    progress: RECT,
    body: RECT,
    scrollbar: RECT,
    body_full_h: i32,
    divider_y: i32,
    src_label: RECT,
    src_rect: RECT,
    stats_rect: RECT,
    copy_btn: RECT,
    close_btn: RECT,
    err_title: RECT,
    err_rect: RECT,
    hint_rect: RECT,
}

fn zero_lay() -> Lay {
    Lay {
        w: 0,
        h: 0,
        title: ZRECT,
        pill: ZRECT,
        close_x: ZRECT,
        loading_text: ZRECT,
        loading_sub: ZRECT,
        progress: ZRECT,
        body: ZRECT,
        scrollbar: ZRECT,
        body_full_h: 0,
        divider_y: 0,
        src_label: ZRECT,
        src_rect: ZRECT,
        stats_rect: ZRECT,
        copy_btn: ZRECT,
        close_btn: ZRECT,
        err_title: ZRECT,
        err_rect: ZRECT,
        hint_rect: ZRECT,
    }
}

struct Fonts {
    title: HFONT,
    body: HFONT,
    msg: HFONT,
    small: HFONT,
    small_bold: HFONT,
    btn: HFONT,
    btn_bold: HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Fonts {
        let s = |v: i32| -> i32 { ((v as i64 * dpi as i64 + 48) / 96) as i32 };
        Fonts {
            title: util::ui_font(s(18), true),
            body: util::ui_font(s(16), false),
            msg: util::ui_font(s(14), false),
            small: util::ui_font(s(12), false),
            small_bold: util::ui_font(s(12), true),
            btn: util::ui_font(s(13), false),
            btn_bold: util::ui_font(s(13), true),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.title,
                self.body,
                self.msg,
                self.small,
                self.small_bold,
                self.btn,
                self.btn_bold,
            ] {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
        }
    }
}

struct Popup {
    hwnd: HWND,
    phase: Phase,
    request_id: u64,
    anchor: RECT,
    data: Data,
    error: String,
    dpi: u32,
    hover: i32,
    copied: bool,
    anim: u32,
    scroll: i32,
    max_scroll: i32,
    tracking: bool,
    dragging: bool,
    drag_cursor: POINT,
    drag_origin: POINT,
    fonts: Fonts,
    lay: Lay,
    pill_text: String,
    src_preview: String,
    err_preview: String,
    hint_preview: String,
}

thread_local! {
    static ST: RefCell<Option<Popup>> = RefCell::new(None);
}

fn take_popup() -> Option<Popup> {
    ST.with(|c| c.borrow_mut().take())
}

fn put_popup(p: Popup) {
    ST.with(|c| {
        *c.borrow_mut() = Some(p);
    });
}

fn with_popup<R>(default: R, f: impl FnOnce(&mut Popup) -> R) -> R {
    match take_popup() {
        Some(mut p) => {
            let r = f(&mut p);
            put_popup(p);
            r
        }
        None => default,
    }
}

pub fn register_class(hinstance: HINSTANCE) {
    unsafe {
        let cls = util::wide(CLASS_NAME);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(popup_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);
    }
}

pub fn is_open() -> bool {
    ST.with(|c| c.borrow().is_some())
}

pub fn close() {
    if let Some(p) = take_popup() {
        unsafe {
            KillTimer(p.hwnd, TIMER_ANIM);
            KillTimer(p.hwnd, TIMER_COPY);
            DestroyWindow(p.hwnd);
        }
        drop(p);
    }
}

pub fn show_loading(anchor: RECT, request_id: u64) {
    if let Some(mut p) = take_popup() {
        p.begin_loading(anchor, request_id);
        put_popup(p);
    } else if let Some(mut p) = unsafe { Popup::create(anchor, request_id) } {
        p.begin_loading(anchor, request_id);
        put_popup(p);
    }
}

pub fn on_job_done(res: &crate::JobResult) {
    if res.request_id == 0 {
        return;
    }
    if let Some(mut p) = take_popup() {
        if p.hwnd != std::ptr::null_mut()
            && p.phase == Phase::Loading
            && p.request_id == res.request_id
        {
            if res.ok {
                p.phase = Phase::Result;
                p.data = Data {
                    translated: res.translated.clone(),
                    source: res.source_text.clone(),
                    engine_label: res.engine_label.clone(),
                    ocr_ms: res.ocr_ms,
                    translate_ms: res.translate_ms,
                    total_ms: res.total_ms,
                };
                p.error.clear();
            } else {
                p.phase = Phase::Error;
                p.error = res.error.clone();
                p.data = Data::default();
            }
            p.scroll = 0;
            p.hover = ACT_NONE;
            p.copied = false;
            p.dragging = false;
            unsafe {
                KillTimer(p.hwnd, TIMER_ANIM);
                KillTimer(p.hwnd, TIMER_COPY);
            }
            p.relayout();
            p.apply_geometry();
            unsafe {
                InvalidateRect(p.hwnd, std::ptr::null(), 0);
            }
        }
        put_popup(p);
    }
}

impl Popup {
    unsafe fn create(anchor: RECT, request_id: u64) -> Option<Popup> {
        let hinst = GetModuleHandleW(std::ptr::null());
        let mon = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
        let mut dx: u32 = 0;
        let mut dy: u32 = 0;
        let mut dpi = 96u32;
        if !mon.is_null() && GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) >= 0 && dx > 0
        {
            dpi = dx;
        } else {
            let sys = GetDpiForSystem();
            if sys > 0 {
                dpi = sys;
            }
        }
        let cls = util::wide(CLASS_NAME);
        let title = util::wide("随手译");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            anchor.left,
            anchor.bottom + 10,
            10,
            10,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return None;
        }
        Some(Popup {
            hwnd,
            phase: Phase::Loading,
            request_id,
            anchor,
            data: Data::default(),
            error: String::new(),
            dpi,
            hover: ACT_NONE,
            copied: false,
            anim: 0,
            scroll: 0,
            max_scroll: 0,
            tracking: false,
            dragging: false,
            drag_cursor: POINT { x: 0, y: 0 },
            drag_origin: POINT { x: 0, y: 0 },
            fonts: Fonts::new(dpi),
            lay: zero_lay(),
            pill_text: String::new(),
            src_preview: String::new(),
            err_preview: String::new(),
            hint_preview: String::new(),
        })
    }

    fn s(&self, v: i32) -> i32 {
        ((v as i64 * self.dpi as i64 + 48) / 96) as i32
    }

    fn begin_loading(&mut self, anchor: RECT, request_id: u64) {
        self.phase = Phase::Loading;
        self.request_id = request_id;
        self.anchor = anchor;
        self.data = Data::default();
        self.error.clear();
        self.scroll = 0;
        self.hover = ACT_NONE;
        self.copied = false;
        self.anim = 0;
        self.dragging = false;
        self.tracking = false;
        self.relayout();
        self.apply_geometry();
        unsafe {
            KillTimer(self.hwnd, TIMER_COPY);
            SetTimer(self.hwnd, TIMER_ANIM, 60, None);
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
        }
    }

    fn set_dpi(&mut self, dpi: u32) {
        if dpi == self.dpi {
            return;
        }
        self.dpi = dpi;
        self.fonts = Fonts::new(dpi);
    }

    fn relayout(&mut self) {
        unsafe {
            let hdc = GetDC(self.hwnd);
            if hdc.is_null() {
                return;
            }
            let pad = self.s(20);
            let mon = MonitorFromRect(&self.anchor, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            let work = if GetMonitorInfoW(mon, &mut mi) != 0 {
                mi.rcWork
            } else {
                let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
                let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
                RECT {
                    left: vx,
                    top: vy,
                    right: vx + vw,
                    bottom: vy + vh,
                }
            };
            let mut width = self.s(500);
            let max_w = (work.right - work.left - self.s(24)).max(self.s(240));
            if width > max_w {
                width = max_w;
            }
            let inner_w = width - pad * 2;
            let mut lay = zero_lay();
            lay.w = width;

            // Header row: title + engine pill + close button.
            let header_top = self.s(14);
            let header_h = self.s(30);
            let header_bottom = header_top + header_h;
            let close_size = self.s(30);
            lay.close_x = RECT {
                left: width - pad - close_size,
                top: header_top,
                right: width - pad,
                bottom: header_bottom,
            };
            let title_w = measure_text_w(hdc, self.fonts.title, "随手译");
            lay.title = RECT {
                left: pad,
                top: header_top,
                right: pad + title_w + self.s(4),
                bottom: header_bottom,
            };

            self.pill_text = if self.phase == Phase::Result {
                self.data.engine_label.clone()
            } else {
                String::new()
            };
            lay.pill = ZRECT;
            if !self.pill_text.is_empty() {
                let x0 = pad + title_w + self.s(12);
                let avail = lay.close_x.left - self.s(8) - x0;
                if avail >= self.s(48) {
                    let tw = measure_text_w(hdc, self.fonts.small_bold, &self.pill_text) + self.s(20);
                    let pw = tw.min(avail);
                    let ph = self.s(22);
                    let pt = header_top + (header_h - ph) / 2;
                    lay.pill = RECT {
                        left: x0,
                        top: pt,
                        right: x0 + pw,
                        bottom: pt + ph,
                    };
                }
            }

            let content_top = self.s(50);
            match self.phase {
                Phase::Loading => {
                    lay.loading_text = RECT {
                        left: pad,
                        top: content_top + self.s(2),
                        right: width - pad,
                        bottom: content_top + self.s(32),
                    };
                    lay.loading_sub = RECT {
                        left: pad,
                        top: content_top + self.s(32),
                        right: width - pad,
                        bottom: content_top + self.s(54),
                    };
                    lay.progress = RECT {
                        left: pad,
                        top: content_top + self.s(66),
                        right: width - pad,
                        bottom: content_top + self.s(70),
                    };
                    lay.h = content_top + self.s(88);
                    self.max_scroll = 0;
                }
                Phase::Result => {
                    let body_left = pad;
                    let body_right = width - pad - self.s(14);
                    let body_w = (body_right - body_left).max(self.s(80));
                    let (full_h, _) = measure_text(
                        hdc,
                        self.fonts.body,
                        &self.data.translated,
                        body_w,
                        DT_WORDBREAK | DT_NOPREFIX,
                    );
                    let full_h = full_h.max(self.s(24));
                    let max_body_h = self.s(300);
                    let vis_h = full_h.min(max_body_h);
                    let mut y = content_top;
                    lay.body = RECT {
                        left: body_left,
                        top: y,
                        right: body_right,
                        bottom: y + vis_h,
                    };
                    lay.body_full_h = full_h;
                    lay.scrollbar = RECT {
                        left: width - pad - self.s(6),
                        top: y,
                        right: width - pad,
                        bottom: y + vis_h,
                    };
                    self.max_scroll = (full_h - vis_h).max(0);
                    if self.scroll > self.max_scroll {
                        self.scroll = self.max_scroll;
                    }
                    if self.scroll < 0 {
                        self.scroll = 0;
                    }
                    y += vis_h + self.s(14);
                    lay.divider_y = y;
                    y += self.s(1) + self.s(12);

                    // Source preview block
                    let flat = flatten_ws(&self.data.source);
                    if !flat.is_empty() {
                        lay.src_label = RECT {
                            left: pad,
                            top: y,
                            right: width - pad,
                            bottom: y + self.s(18),
                        };
                        y += self.s(18) + self.s(2);
                        let line_h = measure_text_h(
                            hdc,
                            self.fonts.small,
                            "国Ag",
                            inner_w,
                            DT_SINGLELINE | DT_NOPREFIX,
                        )
                        .max(self.s(14));
                        let max_src_h = line_h * 2;
                        let preview = fit_ellipsis(hdc, self.fonts.small, &flat, inner_w, max_src_h);
                        let (sh, _) = measure_text(
                            hdc,
                            self.fonts.small,
                            &preview,
                            inner_w,
                            DT_WORDBREAK | DT_NOPREFIX,
                        );
                        lay.src_rect = RECT {
                            left: pad,
                            top: y,
                            right: width - pad,
                            bottom: y + sh.max(line_h),
                        };
                        y += sh.max(line_h) + self.s(10);
                        self.src_preview = preview;
                    } else {
                        lay.src_label = ZRECT;
                        lay.src_rect = ZRECT;
                        self.src_preview.clear();
                    }

                    // Stats line
                    lay.stats_rect = RECT {
                        left: pad,
                        top: y,
                        right: width - pad,
                        bottom: y + self.s(18),
                    };
                    y += self.s(18) + self.s(12);

                    // Buttons
                    let btn_h = self.s(34);
                    let copy_w = self.s(104);
                    let close_w = self.s(76);
                    lay.copy_btn = RECT {
                        left: width - pad - copy_w,
                        top: y,
                        right: width - pad,
                        bottom: y + btn_h,
                    };
                    lay.close_btn = RECT {
                        left: lay.copy_btn.left - self.s(10) - close_w,
                        top: y,
                        right: lay.copy_btn.left - self.s(10),
                        bottom: y + btn_h,
                    };
                    lay.h = y + btn_h + self.s(16);
                }
                Phase::Error => {
                    let msg_flat = flatten_ws(&self.error);
                    lay.err_title = RECT {
                        left: pad,
                        top: content_top,
                        right: width - pad,
                        bottom: content_top + self.s(26),
                    };
                    let mut y = content_top + self.s(26) + self.s(6);
                    let max_err_h = self.s(190);
                    let preview = fit_ellipsis(hdc, self.fonts.msg, &msg_flat, inner_w, max_err_h);
                    let (eh, _) = measure_text(
                        hdc,
                        self.fonts.msg,
                        &preview,
                        inner_w,
                        DT_WORDBREAK | DT_NOPREFIX,
                    );
                    let eh = eh.max(self.s(20));
                    lay.err_rect = RECT {
                        left: pad,
                        top: y,
                        right: width - pad,
                        bottom: y + eh,
                    };
                    y += eh + self.s(10);

                    let hint = "可重新框选更清晰的文字区域，或在托盘图标右键 → 设置 中检查翻译服务与 API Key。";
                    let line_h = measure_text_h(
                        hdc,
                        self.fonts.small,
                        "国Ag",
                        inner_w,
                        DT_SINGLELINE | DT_NOPREFIX,
                    )
                    .max(self.s(14));
                    let hint_prev = fit_ellipsis(hdc, self.fonts.small, hint, inner_w, line_h * 2);
                    let (hh, _) = measure_text(
                        hdc,
                        self.fonts.small,
                        &hint_prev,
                        inner_w,
                        DT_WORDBREAK | DT_NOPREFIX,
                    );
                    lay.hint_rect = RECT {
                        left: pad,
                        top: y,
                        right: width - pad,
                        bottom: y + hh.max(line_h),
                    };
                    y += hh.max(line_h) + self.s(14);

                    let btn_h = self.s(34);
                    let close_w = self.s(84);
                    lay.close_btn = RECT {
                        left: width - pad - close_w,
                        top: y,
                        right: width - pad,
                        bottom: y + btn_h,
                    };
                    lay.h = y + btn_h + self.s(16);
                    self.err_preview = preview;
                    self.hint_preview = hint_prev;
                    self.src_preview.clear();
                    self.max_scroll = 0;
                    self.scroll = 0;
                }
            }
            ReleaseDC(self.hwnd, hdc);
            self.lay = lay;
        }
    }

    fn apply_geometry(&mut self) {
        unsafe {
            let w = self.lay.w.max(1);
            let h = self.lay.h.max(1);
            let mon = MonitorFromRect(&self.anchor, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            let work = if GetMonitorInfoW(mon, &mut mi) != 0 {
                mi.rcWork
            } else {
                let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
                let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
                RECT {
                    left: vx,
                    top: vy,
                    right: vx + vw,
                    bottom: vy + vh,
                }
            };
            let margin = self.s(10);
            let gap = self.s(8);
            let mut x = self.anchor.left;
            let mut y = self.anchor.bottom + gap;
            if y + h > work.bottom - margin {
                let above = self.anchor.top - gap - h;
                if above >= work.top + margin {
                    y = above;
                } else {
                    y = work.bottom - margin - h;
                }
            }
            if y < work.top + margin {
                y = work.top + margin;
            }
            let max_x = work.right - margin - w;
            if x > max_x {
                x = max_x;
            }
            if x < work.left + margin {
                x = work.left + margin;
            }
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let r = self.s(28);
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r, r);
            if !rgn.is_null() {
                SetWindowRgn(self.hwnd, rgn, 1);
            }
        }
    }

    fn action_at(&self, x: i32, y: i32) -> i32 {
        let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        if inside(&self.lay.close_x) {
            return ACT_CLOSE_X;
        }
        match self.phase {
            Phase::Result => {
                if inside(&self.lay.copy_btn) {
                    return ACT_COPY;
                }
                if inside(&self.lay.close_btn) {
                    return ACT_CLOSE_BTN;
                }
            }
            Phase::Error => {
                if inside(&self.lay.close_btn) {
                    return ACT_CLOSE_BTN;
                }
            }
            Phase::Loading => {}
        }
        ACT_NONE
    }

    fn scroll_to(&mut self, v: i32) -> bool {
        if self.max_scroll <= 0 {
            return false;
        }
        let nv = v.clamp(0, self.max_scroll);
        if nv != self.scroll {
            self.scroll = nv;
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
        true
    }

    fn copy_translated(&mut self) -> bool {
        if self.phase != Phase::Result || self.copied {
            return false;
        }
        let text = self.data.translated.clone();
        if crate::util::set_clipboard_text(self.hwnd, &text).is_ok() {
            self.copied = true;
            unsafe {
                SetTimer(self.hwnd, TIMER_COPY, 1600, None);
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
            true
        } else {
            false
        }
    }

    unsafe fn paint(&mut self, target: HDC) {
        let mut cr: RECT = zeroed();
        GetClientRect(self.hwnd, &mut cr);
        let cw = (cr.right - cr.left).max(1);
        let ch = (cr.bottom - cr.top).max(1);
        let Some(dib) = MemDib::new(cw, ch) else {
            return;
        };
        let dc = dib.hdc;
        let s = |v: i32| -> i32 { ((v as i64 * self.dpi as i64 + 48) / 96) as i32 };

        // Card background
        let bg = CreateSolidBrush(C_BG);
        FillRect(dc, &cr, bg);
        DeleteObject(bg);

        // Header
        draw_text(
            dc,
            self.fonts.title,
            C_TEXT,
            "随手译",
            self.lay.title,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if !self.pill_text.is_empty() {
            let r = self.lay.pill;
            if r.right > r.left + s(12) {
                let rad = ((r.bottom - r.top) / 2).max(1);
                fill_round_rect(dc, r, rad, C_PILL_BG);
                let tr = RECT {
                    left: r.left + s(10),
                    top: r.top,
                    right: r.right - s(10),
                    bottom: r.bottom,
                };
                draw_text(
                    dc,
                    self.fonts.small_bold,
                    C_PILL_TEXT,
                    &self.pill_text,
                    tr,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
        }
        // Close X
        if self.hover == ACT_CLOSE_X {
            fill_round_rect(dc, self.lay.close_x, s(7), C_BTN_HOVER);
        }
        {
            let c = self.lay.close_x;
            let cx = (c.left + c.right) / 2;
            let cy = (c.top + c.bottom) / 2;
            let d = s(5);
            let color = if self.hover == ACT_CLOSE_X {
                C_TEXT
            } else {
                C_MUTED
            };
            let pen = CreatePen(PS_SOLID, s(2).max(1), color);
            let oldp = SelectObject(dc, pen);
            MoveToEx(dc, cx - d, cy - d, std::ptr::null_mut());
            LineTo(dc, cx + d, cy + d);
            MoveToEx(dc, cx + d, cy - d, std::ptr::null_mut());
            LineTo(dc, cx - d, cy + d);
            SelectObject(dc, oldp);
            DeleteObject(pen);
        }

        match self.phase {
            Phase::Loading => {
                let n = (self.anim / 4) % 4;
                let txt = format!("正在识别并翻译{}", ".".repeat(n as usize));
                draw_text(
                    dc,
                    self.fonts.body,
                    C_BODY,
                    &txt,
                    self.lay.loading_text,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                draw_text(
                    dc,
                    self.fonts.small,
                    C_MUTED,
                    "正在识别截图文字并调用翻译服务，请稍候",
                    self.lay.loading_sub,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                // Indeterminate progress bar
                let pr = self.lay.progress;
                let pw = (pr.right - pr.left).max(1);
                let ph = (pr.bottom - pr.top).max(2);
                fill_round_rect(dc, pr, (ph / 2).max(1), rgbc(0xE2, 0xE8, 0xF0));
                let seg_w = (pw * 3 / 10).max(s(26)).min(pw);
                let span = (pw - seg_w).max(0);
                let k = (self.anim % 48) as i32;
                let t = if k <= 24 { k } else { 48 - k };
                let x0 = pr.left + span * t / 24;
                let seg = RECT {
                    left: x0,
                    top: pr.top,
                    right: x0 + seg_w,
                    bottom: pr.bottom,
                };
                fill_round_rect(dc, seg, (ph / 2).max(1), C_ACCENT);
            }
            Phase::Result => {
                // Translated body (scrollable)
                let saved = SaveDC(dc);
                if saved != 0 {
                    IntersectClipRect(
                        dc,
                        self.lay.body.left,
                        self.lay.body.top,
                        self.lay.body.right,
                        self.lay.body.bottom,
                    );
                }
                let body_rect = RECT {
                    left: self.lay.body.left,
                    top: self.lay.body.top - self.scroll,
                    right: self.lay.body.right,
                    bottom: self.lay.body.top - self.scroll + self.lay.body_full_h,
                };
                draw_text(
                    dc,
                    self.fonts.body,
                    C_BODY,
                    &self.data.translated,
                    body_rect,
                    DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX,
                );
                if saved != 0 {
                    RestoreDC(dc, saved);
                }
                // Scrollbar
                if self.max_scroll > 0 {
                    let tr = self.lay.scrollbar;
                    let rad = ((tr.right - tr.left) / 2).max(1);
                    fill_round_rect(dc, tr, rad, C_SCROLL_TRACK);
                    let vis_h = (tr.bottom - tr.top).max(1);
                    let full = self.lay.body_full_h.max(1);
                    let th = ((vis_h as i64 * vis_h as i64) / full as i64)
                        .max(s(26) as i64)
                        .min(vis_h as i64) as i32;
                    let ty = tr.top
                        + ((vis_h - th) as i64 * self.scroll as i64
                            / self.max_scroll.max(1) as i64) as i32;
                    let thumb = RECT {
                        left: tr.left,
                        top: ty,
                        right: tr.right,
                        bottom: ty + th,
                    };
                    fill_round_rect(dc, thumb, rad, C_SCROLL_THUMB);
                }
                // Divider
                let pad = s(20);
                let line = RECT {
                    left: pad,
                    top: self.lay.divider_y,
                    right: cw - pad,
                    bottom: self.lay.divider_y + s(1).max(1),
                };
                let br = CreateSolidBrush(C_DIVIDER);
                FillRect(dc, &line, br);
                DeleteObject(br);

                // Source preview
                if !self.src_preview.is_empty() {
                    draw_text(
                        dc,
                        self.fonts.small_bold,
                        C_MUTED,
                        "原文",
                        self.lay.src_label,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    draw_text(
                        dc,
                        self.fonts.small,
                        C_MUTED,
                        &self.src_preview,
                        self.lay.src_rect,
                        DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX,
                    );
                }
                // Stats
                let stats = format!(
                    "OCR {} · 翻译 {} · 总耗时 {}",
                    fmt_ms(self.data.ocr_ms),
                    fmt_ms(self.data.translate_ms),
                    fmt_ms(self.data.total_ms)
                );
                draw_text(
                    dc,
                    self.fonts.small,
                    C_MUTED,
                    &stats,
                    self.lay.stats_rect,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                // Buttons
                if self.copied {
                    fill_round_rect(dc, self.lay.copy_btn, s(8), C_GREEN);
                    draw_text(
                        dc,
                        self.fonts.btn_bold,
                        C_BG,
                        "已复制",
                        self.lay.copy_btn,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                } else {
                    draw_button(
                        dc,
                        self.fonts.btn_bold,
                        self.lay.copy_btn,
                        "复制译文",
                        true,
                        self.hover == ACT_COPY,
                        s(8),
                    );
                }
                draw_button(
                    dc,
                    self.fonts.btn,
                    self.lay.close_btn,
                    "关闭",
                    false,
                    self.hover == ACT_CLOSE_BTN,
                    s(8),
                );
            }
            Phase::Error => {
                draw_text(
                    dc,
                    self.fonts.title,
                    C_ERROR,
                    "翻译失败",
                    self.lay.err_title,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                draw_text(
                    dc,
                    self.fonts.msg,
                    C_BODY,
                    &self.err_preview,
                    self.lay.err_rect,
                    DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX,
                );
                draw_text(
                    dc,
                    self.fonts.small,
                    C_MUTED,
                    &self.hint_preview,
                    self.lay.hint_rect,
                    DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX,
                );
                draw_button(
                    dc,
                    self.fonts.btn,
                    self.lay.close_btn,
                    "关闭",
                    true,
                    self.hover == ACT_CLOSE_BTN,
                    s(8),
                );
            }
        }

        // Card border (drawn last so it sits on top)
        let border_pen = CreatePen(PS_SOLID, 1, C_BORDER);
        let old_pen = SelectObject(dc, border_pen);
        let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        let rr = s(28);
        RoundRect(dc, 0, 0, cw, ch, rr, rr);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(border_pen);

        BitBlt(target, 0, 0, cw, ch, dc, 0, 0, SRCCOPY);
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        // Fonts are released by their own Drop impl.
    }
}

unsafe fn draw_text(
    hdc: HDC,
    font: HFONT,
    color: u32,
    text: &str,
    mut rect: RECT,
    flags: u32,
) {
    if text.is_empty() {
        return;
    }
    let old = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, color);
    let w = util::wide(text);
    DrawTextW(hdc, w.as_ptr(), (w.len() - 1) as i32, &mut rect, flags);
    SelectObject(hdc, old);
}

unsafe fn measure_text(
    hdc: HDC,
    font: HFONT,
    text: &str,
    width: i32,
    flags: u32,
) -> (i32, i32) {
    if text.is_empty() {
        return (0, 0);
    }
    let old = SelectObject(hdc, font);
    let w = util::wide(text);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: width.max(1),
        bottom: 0,
    };
    DrawTextW(hdc, w.as_ptr(), (w.len() - 1) as i32, &mut r, flags | DT_CALCRECT);
    SelectObject(hdc, old);
    (r.bottom - r.top, r.right - r.left)
}

unsafe fn measure_text_h(hdc: HDC, font: HFONT, text: &str, width: i32, flags: u32) -> i32 {
    measure_text(hdc, font, text, width, flags).0
}

unsafe fn measure_text_w(hdc: HDC, font: HFONT, text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let old = SelectObject(hdc, font);
    let w = util::wide(text);
    let mut sz: SIZE = zeroed();
    GetTextExtentPoint32W(hdc, w.as_ptr(), (w.len() - 1) as i32, &mut sz);
    SelectObject(hdc, old);
    sz.cx
}

unsafe fn fill_round_rect(hdc: HDC, rect: RECT, radius: i32, color: u32) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let brush = CreateSolidBrush(color);
    let old_b = SelectObject(hdc, brush);
    let old_p = SelectObject(hdc, GetStockObject(NULL_PEN));
    let r = radius.max(0) * 2;
    RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, r, r);
    SelectObject(hdc, old_p);
    SelectObject(hdc, old_b);
    DeleteObject(brush);
}

unsafe fn draw_button(
    hdc: HDC,
    font: HFONT,
    rect: RECT,
    text: &str,
    primary: bool,
    hover: bool,
    radius: i32,
) {
    if primary {
        let bg = if hover { C_ACCENT_HOVER } else { C_ACCENT };
        fill_round_rect(hdc, rect, radius, bg);
        draw_text(
            hdc,
            font,
            C_BG,
            text,
            rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    } else {
        let bg = if hover { C_BTN_HOVER } else { C_BG };
        fill_round_rect(hdc, rect, radius, bg);
        let pen = CreatePen(PS_SOLID, 1, C_BTN_BORDER);
        let old_p = SelectObject(hdc, pen);
        let old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let r = radius * 2;
        RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, r, r);
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        DeleteObject(pen);
        draw_text(
            hdc,
            font,
            C_BODY,
            text,
            rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

fn flatten_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !last_space && !out.is_empty() {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

unsafe fn fit_ellipsis(
    hdc: HDC,
    font: HFONT,
    text: &str,
    width: i32,
    max_h: i32,
) -> String {
    let flags = DT_WORDBREAK | DT_NOPREFIX;
    if measure_text_h(hdc, font, text, width, flags) <= max_h {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut cand: String = chars[..mid].iter().collect();
        while cand.ends_with(' ') {
            cand.pop();
        }
        cand.push('…');
        if measure_text_h(hdc, font, &cand, width, flags) <= max_h {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    while out.ends_with(' ') {
        out.pop();
    }
    out.push('…');
    out
}

fn fmt_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{} ms", ms)
    } else {
        format!("{:.2} s", ms as f64 / 1000.0)
    }
}

fn lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let lp = lparam as usize;
    let x = (lp & 0xFFFF) as i16 as i32;
    let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

extern "system" fn popup_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                with_popup((), |p| {
                    if p.hwnd == hwnd {
                        p.paint(hdc);
                    }
                });
                EndPaint(hwnd, &ps);
                0
            }
            WM_TIMER => {
                match wparam {
                    TIMER_ANIM => {
                        let mut rects: Vec<RECT> = Vec::new();
                        with_popup((), |p| {
                            if p.hwnd != hwnd {
                                return;
                            }
                            p.anim = p.anim.wrapping_add(1);
                            if p.phase == Phase::Loading {
                                rects.push(p.lay.loading_text);
                                rects.push(p.lay.progress);
                            }
                        });
                        for r in rects {
                            InvalidateRect(hwnd, &r, 0);
                        }
                    }
                    TIMER_COPY => {
                        with_popup((), |p| {
                            if p.hwnd != hwnd {
                                return;
                            }
                            p.copied = false;
                            KillTimer(hwnd, TIMER_COPY);
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                        });
                    }
                    _ => {}
                }
                0
            }
            WM_MOUSEMOVE => {
                let (x, y) = lparam_xy(lparam);
                let mut need_leave = false;
                let mut changed = false;
                let mut dragging = false;
                with_popup((), |p| {
                    if p.hwnd != hwnd {
                        return;
                    }
                    if p.dragging {
                        let mut pt: POINT = zeroed();
                        GetCursorPos(&mut pt);
                        let nx = p.drag_origin.x + (pt.x - p.drag_cursor.x);
                        let ny = p.drag_origin.y + (pt.y - p.drag_cursor.y);
                        SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            nx,
                            ny,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                        dragging = true;
                        return;
                    }
                    let a = p.action_at(x, y);
                    if a != p.hover {
                        p.hover = a;
                        changed = true;
                    }
                    if !p.tracking {
                        p.tracking = true;
                        need_leave = true;
                    }
                });
                if dragging {
                    return 0;
                }
                if need_leave {
                    let mut tme: TRACKMOUSEEVENT = zeroed();
                    tme.cbSize = size_of::<TRACKMOUSEEVENT>() as u32;
                    tme.dwFlags = TME_LEAVE;
                    tme.hwndTrack = hwnd;
                    TrackMouseEvent(&mut tme);
                }
                if changed {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_MOUSELEAVE_MSG => {
                with_popup((), |p| {
                    if p.hwnd != hwnd {
                        return;
                    }
                    p.tracking = false;
                    if p.hover != ACT_NONE {
                        p.hover = ACT_NONE;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                });
                0
            }
            WM_SETCURSOR => {
                let hit = (lparam & 0xFFFF) as i32;
                let mut hand = false;
                if hit == HTCLIENT as i32 {
                    with_popup((), |p| {
                        if p.hwnd == hwnd && p.hover != ACT_NONE {
                            hand = true;
                        }
                    });
                }
                if hand {
                    SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
                    1
                } else {
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            }
            WM_LBUTTONDOWN => {
                let (x, y) = lparam_xy(lparam);
                let mut do_close = false;
                with_popup((), |p| {
                    if p.hwnd != hwnd {
                        return;
                    }
                    let act = p.action_at(x, y);
                    match act {
                        ACT_COPY => {
                            p.copy_translated();
                        }
                        ACT_CLOSE_X | ACT_CLOSE_BTN => {
                            do_close = true;
                        }
                        _ => {
                            if y < p.s(48) {
                                let mut pt: POINT = zeroed();
                                GetCursorPos(&mut pt);
                                let mut wr: RECT = zeroed();
                                GetWindowRect(p.hwnd, &mut wr);
                                p.drag_cursor = pt;
                                p.drag_origin = POINT {
                                    x: wr.left,
                                    y: wr.top,
                                };
                                p.dragging = true;
                                p.tracking = false;
                                SetCapture(p.hwnd);
                            }
                        }
                    }
                });
                if do_close {
                    close();
                }
                0
            }
            WM_LBUTTONUP => {
                let was = with_popup(false, |p| {
                    if p.hwnd == hwnd && p.dragging {
                        p.dragging = false;
                        true
                    } else {
                        false
                    }
                });
                if was {
                    ReleaseCapture();
                }
                0
            }
            WM_CAPTURECHANGED => {
                with_popup((), |p| {
                    if p.hwnd == hwnd {
                        p.dragging = false;
                    }
                });
                0
            }
            WM_MOUSEWHEEL => {
                let mut handled = false;
                with_popup((), |p| {
                    if p.hwnd != hwnd || p.phase != Phase::Result || p.max_scroll <= 0 {
                        return;
                    }
                    let delta = ((wparam >> 16) as u16 as i16) as i32;
                    let steps = delta / 120;
                    if steps != 0 {
                        let step = p.s(56);
                        p.scroll_to(p.scroll - steps * step);
                    }
                    handled = true;
                });
                if handled {
                    return 0;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_KEYDOWN => {
                let vk = wparam as u32;
                if vk == util::VK_ESCAPE {
                    close();
                    return 0;
                }
                let mut handled = false;
                with_popup((), |p| {
                    if p.hwnd != hwnd || p.phase != Phase::Result {
                        return;
                    }
                    let page = (p.lay.body.bottom - p.lay.body.top).max(p.s(40));
                    match vk {
                        util::VK_UP => handled = p.scroll_to(p.scroll - p.s(56)),
                        util::VK_DOWN => handled = p.scroll_to(p.scroll + p.s(56)),
                        util::VK_PRIOR => handled = p.scroll_to(p.scroll - page),
                        util::VK_NEXT => handled = p.scroll_to(p.scroll + page),
                        util::VK_HOME => handled = p.scroll_to(0),
                        util::VK_END => handled = p.scroll_to(p.max_scroll),
                        0x43 => {
                            // Ctrl+C copies the translation
                            if GetKeyState(0x11) < 0 {
                                handled = p.copy_translated();
                            }
                        }
                        _ => {}
                    }
                });
                if handled {
                    return 0;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_DPICHANGED => {
                let new_dpi = (wparam & 0xFFFF) as u32;
                if let Some(mut p) = take_popup() {
                    if p.hwnd == hwnd && new_dpi >= 48 {
                        p.set_dpi(new_dpi);
                        p.relayout();
                        p.apply_geometry();
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    put_popup(p);
                }
                0
            }
            WM_CLOSE => {
                close();
                0
            }
            WM_DESTROY => {
                if let Some(p) = take_popup() {
                    if p.hwnd == hwnd {
                        drop(p);
                    } else {
                        put_popup(p);
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

// Keep unused import warning away for c_void (used implicitly by Win32 types).
#[allow(dead_code)]
fn _unused(_: *mut c_void) {}
