// Full-screen dimmed selection overlay: user drags a rectangle to capture.
#![allow(static_mut_refs)]

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::{self, rgb, wide, MemDib};

pub const CLASS_NAME: &str = "SnapTranslateOverlay";

struct OverlayState {
    hwnd: HWND,
    shot: MemDib,
    dim: MemDib,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
    dragging: bool,
    start: POINT,
    cur: POINT,
    hint_mon: isize,
    font_hint: HFONT,
    font_badge: HFONT,
}

static mut OV: Option<OverlayState> = None;

impl Drop for OverlayState {
    fn drop(&mut self) {
        unsafe {
            if !self.font_hint.is_null() {
                DeleteObject(self.font_hint as HGDIOBJ);
            }
            if !self.font_badge.is_null() {
                DeleteObject(self.font_badge as HGDIOBJ);
            }
        }
    }
}

pub fn register_class(hinstance: HINSTANCE) {
    unsafe {
        let cursor = LoadCursorW(std::ptr::null_mut(), IDC_CROSS);
        let cls = wide(CLASS_NAME);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(overlay_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: cursor,
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);
    }
}

pub fn is_open() -> bool {
    unsafe { OV.is_some() }
}

fn lparam_point(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam & 0xFFFF) as i16 as i32,
        y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
    }
}

pub fn start() {
    unsafe {
        if OV.is_some() {
            return;
        }
        // Close any old result popup so the screen capture does not include it.
        crate::result::close();

        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw <= 0 || vh <= 0 {
            return;
        }
        let shot = match MemDib::new(vw, vh) {
            Some(d) => d,
            None => return,
        };
        let mut dim = match MemDib::new(vw, vh) {
            Some(d) => d,
            None => return,
        };

        // 1. Capture the whole virtual screen.
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return;
        }
        let ok = BitBlt(shot.hdc, 0, 0, vw, vh, screen_dc, vx, vy, SRCCOPY | CAPTUREBLT);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        if ok == 0 {
            return;
        }

        // 2. Build the dimmed copy (~45% dark).
        {
            let src = shot.pixels();
            let dst = dim.pixels_mut();
            for i in 0..src.len() {
                let p = src[i];
                let r = p & 0xFF;
                let g = (p >> 8) & 0xFF;
                let b = (p >> 16) & 0xFF;
                let r = (r * 140) / 255;
                let g = (g * 140) / 255;
                let b = (b * 140) / 255;
                dst[i] = r | (g << 8) | (b << 16);
            }
        }

        let dpi = util::dpi_for_system();
        let face = wide("Microsoft YaHei UI");
        // pt_size is expressed in tenths of a point (e.g. 105 = 10.5pt).
        let mk_font = |pt_size: i32, weight: i32| -> HFONT {
            CreateFontW(
                util::pt_to_px(-pt_size, dpi),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_DONTCARE) as u32,
                face.as_ptr(),
            )
        };
        let font_hint = mk_font(105, 400);
        let font_badge = mk_font(100, 700);

        let hinstance = GetModuleHandleW(std::ptr::null());
        let mut cur = POINT { x: vw / 2, y: vh / 2 };
        GetCursorPos(&mut cur);
        let cx = (cur.x - vx).clamp(0, vw - 1);
        let cy = (cur.y - vy).clamp(0, vh - 1);

        let cls = wide(CLASS_NAME);
        let empty = wide("");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            empty.as_ptr(),
            WS_POPUP,
            vx,
            vy,
            vw,
            vh,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            DeleteObject(font_hint as HGDIOBJ);
            DeleteObject(font_badge as HGDIOBJ);
            return;
        }

        let mon = MonitorFromPoint(POINT { x: cur.x, y: cur.y }, MONITOR_DEFAULTTONEAREST);
        OV = Some(OverlayState {
            hwnd,
            shot,
            dim,
            vx,
            vy,
            vw,
            vh,
            dragging: false,
            start: POINT { x: cx, y: cy },
            cur: POINT { x: cx, y: cy },
            hint_mon: mon as isize,
            font_hint,
            font_badge,
        });

        ShowWindow(hwnd, SW_SHOW);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        util::force_foreground(hwnd);
    }
}

pub fn close() {
    unsafe {
        if let Some(st) = OV.take() {
            let hwnd = st.hwnd;
            DestroyWindow(hwnd);
            drop(st);
        }
    }
}

unsafe fn draw_rounded_label(hdc: HDC, font: HFONT, text: &str, x: i32, y: i32, bg: u32, pad_x: i32, pad_y: i32) -> (i32, i32) {
    let mut tw: Vec<u16> = text.encode_utf16().collect();
    let old_font = SelectObject(hdc, font as HGDIOBJ);
    let mut sz = SIZE { cx: 0, cy: 0 };
    GetTextExtentPoint32W(hdc, tw.as_ptr(), tw.len() as i32, &mut sz);
    let bw = sz.cx + pad_x * 2;
    let bh = sz.cy + pad_y * 2;
    let null_pen = GetStockObject(NULL_PEN);
    let old_pen = SelectObject(hdc, null_pen);
    let br = CreateSolidBrush(bg);
    let old_br = SelectObject(hdc, br as HGDIOBJ);
    RoundRect(hdc, x, y, x + bw, y + bh, 12, 12);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(br as HGDIOBJ);
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, rgb(255, 255, 255));
    let mut tr = RECT { left: x, top: y, right: x + bw, bottom: y + bh };
    DrawTextW(
        hdc,
        tw.as_mut_ptr(),
        tw.len() as i32,
        &mut tr,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(hdc, old_font);
    (bw, bh)
}

fn selection_rect(st: &OverlayState, end: POINT) -> RECT {
    let l = st.start.x.min(end.x).clamp(0, st.vw);
    let r = st.start.x.max(end.x).clamp(0, st.vw);
    let t = st.start.y.min(end.y).clamp(0, st.vh);
    let b = st.start.y.max(end.y).clamp(0, st.vh);
    RECT { left: l, top: t, right: r, bottom: b }
}

unsafe fn on_paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }
    let st = match OV.as_ref() {
        Some(s) if s.hwnd == hwnd => s,
        _ => {
            EndPaint(hwnd, &ps);
            return;
        }
    };
    let (vw, vh) = (st.vw, st.vh);
    BitBlt(hdc, 0, 0, vw, vh, st.dim.hdc, 0, 0, SRCCOPY);

    if st.dragging {
        let sel = selection_rect(st, st.cur);
        let w = sel.right - sel.left;
        let h = sel.bottom - sel.top;
        if w > 0 && h > 0 {
            // Bright original pixels inside the selection.
            BitBlt(hdc, sel.left, sel.top, w, h, st.shot.hdc, sel.left, sel.top, SRCCOPY);
        }
        // Accent border (2px, drawn outside the selection so it stays visible).
        let br = CreateSolidBrush(rgb(0x3B, 0x82, 0xF6));
        let l = (sel.left - 2).max(0);
        let t = (sel.top - 2).max(0);
        let r = (sel.right + 2).min(vw);
        let b = (sel.bottom + 2).min(vh);
        let fill = |x0: i32, y0: i32, x1: i32, y1: i32| {
            if x1 > x0 && y1 > y0 {
                let rc = RECT { left: x0, top: y0, right: x1, bottom: y1 };
                FillRect(hdc, &rc, br);
            }
        };
        fill(l, t, r, t + 2);
        fill(l, b - 2, r, b);
        fill(l, t, l + 2, b);
        fill(r - 2, t, r, b);
        DeleteObject(br as HGDIOBJ);

        if w >= 5 && h >= 5 {
            let text = format!("{} × {}", w, h);
            let mut tw: Vec<u16> = text.encode_utf16().collect();
            let old_font = SelectObject(hdc, st.font_badge as HGDIOBJ);
            let mut sz = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(hdc, tw.as_ptr(), tw.len() as i32, &mut sz);
            SelectObject(hdc, old_font);
            let bw = sz.cx + 20;
            let bh = sz.cy + 10;
            let mut bx = sel.left;
            let mut by = sel.top - bh - 10;
            if by < 4 {
                by = sel.top + 10;
            }
            if bx + bw > vw - 4 {
                bx = vw - bw - 4;
            }
            if bx < 4 {
                bx = 4;
            }
            draw_rounded_label(hdc, st.font_badge, &text, bx, by, rgb(17, 24, 39), 10, 5);
            // Center the badge on the selection edge when there is room.
            let _ = &mut tw;
        }
    } else {
        // Hint capsule at top-center of the monitor under the cursor.
        let mon = MonitorFromPoint(POINT { x: st.vx + st.cur.x, y: st.vy + st.cur.y }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            let text = "拖动鼠标框选要翻译的区域　·　右键或 Esc 取消";
            let mut tw: Vec<u16> = text.encode_utf16().collect();
            let old_font = SelectObject(hdc, st.font_hint as HGDIOBJ);
            let mut sz = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(hdc, tw.as_ptr(), tw.len() as i32, &mut sz);
            SelectObject(hdc, old_font);
            let bw = sz.cx + 36;
            let bh = sz.cy + 18;
            let mut x = mi.rcMonitor.left + (mi.rcMonitor.right - mi.rcMonitor.left - bw) / 2 - st.vx;
            let y = mi.rcMonitor.top + 44 - st.vy;
            if x < 8 {
                x = 8;
            }
            let _ = &mut tw;
            draw_rounded_label(hdc, st.font_hint, text, x, y, rgb(17, 24, 39), 18, 9);
            let _ = bh;
        }
    }
    EndPaint(hwnd, &ps);
}

unsafe fn finish_selection(hwnd: HWND) {
    let (pixels, sw, sh, anchor) = {
        let st = match OV.as_ref() {
            Some(s) if s.hwnd == hwnd => s,
            _ => return,
        };
        let sel = selection_rect(st, st.cur);
        let sw = sel.right - sel.left;
        let sh = sel.bottom - sel.top;
        if sw < 5 || sh < 5 {
            // Defer closing until after the borrow ends.
            (Vec::new(), 0, 0, RECT { left: 0, top: 0, right: 0, bottom: 0 })
        } else {
            let src = st.shot.pixels();
            let mut out: Vec<u8> = Vec::with_capacity((sw as usize) * (sh as usize) * 4);
            for y in sel.top..sel.bottom {
                let row = (y as usize) * (st.vw as usize);
                for x in sel.left..sel.right {
                    let p = src[row + x as usize] | 0xFF00_0000;
                    out.extend_from_slice(&p.to_le_bytes());
                }
            }
            (
                out,
                sw,
                sh,
                RECT {
                    left: st.vx + sel.left,
                    top: st.vy + sel.top,
                    right: st.vx + sel.right,
                    bottom: st.vy + sel.bottom,
                },
            )
        }
    };
    close();
    if sw >= 5 && sh >= 5 {
        crate::start_job(pixels, sw, sh, anchor);
    }
}

extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                on_paint(hwnd);
                0
            }
            WM_SETCURSOR => {
                if (lparam & 0xFFFF) as u32 == HTCLIENT {
                    let cur = LoadCursorW(std::ptr::null_mut(), IDC_CROSS);
                    SetCursor(cur);
                    return 1;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_LBUTTONDOWN => {
                let pt = lparam_point(lparam);
                if let Some(st) = OV.as_mut() {
                    if st.hwnd == hwnd {
                        st.dragging = true;
                        st.start = pt;
                        st.cur = pt;
                        SetCapture(hwnd);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                0
            }
            WM_MOUSEMOVE => {
                let pt = lparam_point(lparam);
                let mut invalidate = false;
                let mut hint_changed = false;
                if let Some(st) = OV.as_mut() {
                    if st.hwnd == hwnd {
                        if st.dragging {
                            st.cur = pt;
                            invalidate = true;
                        } else {
                            st.cur = pt;
                            let mon = MonitorFromPoint(
                                POINT { x: st.vx + pt.x, y: st.vy + pt.y },
                                MONITOR_DEFAULTTONEAREST,
                            );
                            if mon as isize != st.hint_mon {
                                st.hint_mon = mon as isize;
                                hint_changed = true;
                            }
                        }
                    }
                }
                if invalidate || hint_changed {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                let pt = lparam_point(lparam);
                {
                    if let Some(st) = OV.as_mut() {
                        if st.hwnd == hwnd && st.dragging {
                            st.cur = pt;
                            st.dragging = false;
                        }
                    }
                }
                ReleaseCapture();
                finish_selection(hwnd);
                0
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP => {
                close();
                0
            }
            WM_KEYDOWN => {
                if wparam as u32 == util::VK_ESCAPE {
                    close();
                }
                0
            }
            WM_CAPTURECHANGED => {
                if let Some(st) = OV.as_mut() {
                    if st.hwnd == hwnd && st.dragging {
                        st.dragging = false;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                0
            }
            WM_DESTROY => {
                let mut drop_state = false;
                if let Some(st) = OV.as_ref() {
                    if st.hwnd == hwnd {
                        drop_state = true;
                    }
                }
                if drop_state {
                    if let Some(st) = OV.take() {
                        drop(st);
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
