// Small Win32 helpers shared by the UI modules.

use std::ffi::c_void;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Threading::AttachThreadInput;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CF_UNICODETEXT_VAL: u32 = 13;

/// UTF-16 string with a trailing NUL, ready for Win32 `*W` APIs.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Read a NUL-terminated UTF-16 buffer (e.g. a Win32 fixed-size string field).
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Copy a string into a fixed-size Win32 UTF-16 buffer, always NUL-terminated.
pub fn fill_wstr<const N: usize>(dst: &mut [u16; N], s: &str) {
    dst.fill(0);
    let mut i = 0;
    for u in s.encode_utf16() {
        if i + 1 >= N {
            break;
        }
        dst[i] = u;
        i += 1;
    }
}

pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

// ---------------------------------------------------------------------------
// Clipboard
// ---------------------------------------------------------------------------

pub fn set_clipboard_text(owner: HWND, text: &str) -> Result<(), String> {
    unsafe {
        let mut opened = false;
        for _ in 0..12 {
            if OpenClipboard(owner) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if !opened {
            return Err("无法访问剪贴板，请稍后重试".to_string());
        }
        EmptyClipboard();
        let w = wide(text);
        let bytes = w.len() * 2;
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if h.is_null() {
            CloseClipboard();
            return Err("内存不足，无法写入剪贴板".to_string());
        }
        let p = GlobalLock(h);
        if p.is_null() {
            GlobalFree(h);
            CloseClipboard();
            return Err("无法写入剪贴板".to_string());
        }
        std::ptr::copy_nonoverlapping(w.as_ptr(), p as *mut u16, w.len());
        GlobalUnlock(h);
        if SetClipboardData(CF_UNICODETEXT_VAL, h).is_null() {
            GlobalFree(h);
            CloseClipboard();
            return Err("写入剪贴板失败".to_string());
        }
        CloseClipboard();
        Ok(())
    }
}

#[allow(dead_code)]
pub fn get_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT_VAL);
        if h.is_null() {
            CloseClipboard();
            return None;
        }
        let p = GlobalLock(h);
        let mut out = None;
        if !p.is_null() {
            let ptr = p as *const u16;
            let mut len = 0usize;
            while len < 1_000_000 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            out = Some(String::from_utf16_lossy(slice));
            GlobalUnlock(h);
        }
        CloseClipboard();
        out
    }
}

// ---------------------------------------------------------------------------
// Hotkey naming
// ---------------------------------------------------------------------------

pub const VK_RETURN: u32 = 0x0D;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_SPACE: u32 = 0x20;
pub const VK_PRIOR: u32 = 0x21;
pub const VK_NEXT: u32 = 0x22;
pub const VK_END: u32 = 0x23;
pub const VK_HOME: u32 = 0x24;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_SNAPSHOT: u32 = 0x2C;
pub const VK_INSERT: u32 = 0x2D;
pub const VK_DELETE: u32 = 0x2E;

pub fn vk_name(vk: u32) -> String {
    match vk {
        0x08 => "Backspace".to_string(),
        0x09 => "Tab".to_string(),
        VK_RETURN => "Enter".to_string(),
        VK_ESCAPE => "Esc".to_string(),
        VK_SPACE => "Space".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        VK_END => "End".to_string(),
        VK_HOME => "Home".to_string(),
        VK_LEFT => "←".to_string(),
        VK_UP => "↑".to_string(),
        VK_RIGHT => "→".to_string(),
        VK_DOWN => "↓".to_string(),
        0x2C => "PrintScreen".to_string(),
        VK_INSERT => "Insert".to_string(),
        VK_DELETE => "Delete".to_string(),
        0x13 => "Pause".to_string(),
        0x14 => "CapsLock".to_string(),
        0x90 => "NumLock".to_string(),
        0x91 => "ScrollLock".to_string(),
        0x6A => "*".to_string(),
        0x6B => "+".to_string(),
        0x6D => "-".to_string(),
        0x6E => ".".to_string(),
        0x6F => "/".to_string(),
        0xBA => ";".to_string(),
        0xBB => "=".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        0xC0 => "`".to_string(),
        0xDB => "[".to_string(),
        0xDC => "\\".to_string(),
        0xDD => "]".to_string(),
        0xDE => "'".to_string(),
        0x30..=0x39 => ((b'0' + (vk - 0x30) as u8) as char).to_string(),
        0x41..=0x5A => ((b'A' + (vk - 0x41) as u8) as char).to_string(),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        other => format!("VK{:02X}", other),
    }
}

pub fn hotkey_name(mods: u32, vk: u32) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if mods & crate::config::MOD_CONTROL != 0 {
        parts.push("Ctrl");
    }
    if mods & crate::config::MOD_ALT != 0 {
        parts.push("Alt");
    }
    if mods & crate::config::MOD_SHIFT != 0 {
        parts.push("Shift");
    }
    if mods & crate::config::MOD_WIN != 0 {
        parts.push("Win");
    }
    let key = vk_name(vk);
    if parts.is_empty() {
        key
    } else {
        format!("{}+{}", parts.join("+"), key)
    }
}

// ---------------------------------------------------------------------------
// DPI helpers
// ---------------------------------------------------------------------------

pub fn dpi_for_window(hwnd: HWND) -> u32 {
    unsafe {
        let d = GetDpiForWindow(hwnd);
        if d == 0 {
            96
        } else {
            d
        }
    }
}

pub fn dpi_for_system() -> u32 {
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return 96;
        }
        let d = GetDeviceCaps(screen, LOGPIXELSX as i32);
        ReleaseDC(std::ptr::null_mut(), screen);
        if d <= 0 {
            96
        } else {
            d as u32
        }
    }
}

pub fn scale_px(px: i32, dpi: u32) -> i32 {
    ((px as i64 * dpi as i64 + 48) / 96) as i32
}

pub fn pt_to_px(pt_tenths: i32, dpi: u32) -> i32 {
    // pt_tenths: font height in tenths of a point (e.g. -115 for 11.5pt)
    ((pt_tenths as i64 * dpi as i64) / 720) as i32
}

/// UI font (Microsoft YaHei UI with Chinese fallback) at the given pixel height.
pub fn ui_font(px: i32, bold: bool) -> HFONT {
    unsafe {
        let face = wide("Microsoft YaHei UI");
        CreateFontW(
            -px.max(1),
            0,
            0,
            0,
            if bold { 700 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        )
    }
}

// ---------------------------------------------------------------------------
// Off-screen 32bpp top-down DIB + memory DC
// ---------------------------------------------------------------------------

pub struct MemDib {
    pub hdc: HDC,
    pub bmp: HBITMAP,
    old: HGDIOBJ,
    pub bits: *mut u32,
    pub width: i32,
    pub height: i32,
}

impl MemDib {
    pub fn new(width: i32, height: i32) -> Option<MemDib> {
        if width <= 0 || height <= 0 || width > 32767 || height > 32767 {
            return None;
        }
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
            let hdc = CreateCompatibleDC(screen);
            ReleaseDC(std::ptr::null_mut(), screen);
            if hdc.is_null() {
                return None;
            }
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width;
            bmi.bmiHeader.biHeight = -height; // top-down
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = 0; // BI_RGB
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp as HGDIOBJ);
                }
                DeleteDC(hdc);
                return None;
            }
            let old = SelectObject(hdc, bmp as HGDIOBJ);
            Some(MemDib {
                hdc,
                bmp,
                old,
                bits: bits as *mut u32,
                width,
                height,
            })
        }
    }

    pub fn pixels(&self) -> &[u32] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.width as usize) * (self.height as usize)) }
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.width as usize) * (self.height as usize)) }
    }
}

impl Drop for MemDib {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_null() {
                SelectObject(self.hdc, self.old);
            }
            if !self.bmp.is_null() {
                DeleteObject(self.bmp as HGDIOBJ);
            }
            if !self.hdc.is_null() {
                DeleteDC(self.hdc);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Runtime app icon (blue rounded square with a white "译" glyph)
// ---------------------------------------------------------------------------

pub fn create_app_icon(requested: i32) -> HICON {
    unsafe {
        let target = requested.clamp(16, 64);
        let ss: i32 = 4;
        let big = target * ss;
        let dib = match MemDib::new(big, big) {
            Some(d) => d,
            None => return std::ptr::null_mut(),
        };

        // Rounded blue square
        let bg = CreateSolidBrush(rgb(0x25, 0x63, 0xEB));
        let old_brush = SelectObject(dib.hdc, bg as HGDIOBJ);
        let null_pen = GetStockObject(NULL_PEN);
        let old_pen = SelectObject(dib.hdc, null_pen);
        let radius = (big as f32 * 0.46) as i32;
        RoundRect(dib.hdc, 0, 0, big, big, radius, radius);
        SelectObject(dib.hdc, old_pen);
        SelectObject(dib.hdc, old_brush);
        DeleteObject(bg as HGDIOBJ);

        // White glyph
        let face = wide("Microsoft YaHei UI");
        let font = CreateFontW(
            -((big as f32 * 0.62) as i32),
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        );
        if !font.is_null() {
            let old_font = SelectObject(dib.hdc, font as HGDIOBJ);
            SetBkMode(dib.hdc, TRANSPARENT as i32);
            SetTextColor(dib.hdc, rgb(0xFF, 0xFF, 0xFF));
            let text: Vec<u16> = "译".encode_utf16().collect();
            let mut rect = RECT {
                left: 0,
                top: -(big / 40),
                right: big,
                bottom: big - (big / 40),
            };
            DrawTextW(
                dib.hdc,
                text.as_ptr(),
                text.len() as i32,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP,
            );
            SelectObject(dib.hdc, old_font);
            DeleteObject(font as HGDIOBJ);
        }

        // Downsample with a box filter, producing straight-alpha BGRA. GDI does
        // not touch the alpha byte of a DIB, so coverage comes from non-black RGB.
        let s = ss as usize;
        let t = target as usize;
        let bw = big as usize;
        let src = dib.pixels();
        let mut pixels = vec![0u32; t * t];
        for y in 0..t {
            for x in 0..t {
                let mut sum_a: u32 = 0;
                let mut sr: u32 = 0;
                let mut sg: u32 = 0;
                let mut sb: u32 = 0;
                let mut cnt: u32 = 0;
                for dy in 0..s {
                    for dx in 0..s {
                        let p = src[(y * s + dy) * bw + (x * s + dx)];
                        let r = p & 0xFF;
                        let g = (p >> 8) & 0xFF;
                        let b = (p >> 16) & 0xFF;
                        if (r | g | b) != 0 {
                            sum_a += 1;
                            sr += r;
                            sg += g;
                            sb += b;
                            cnt += 1;
                        }
                    }
                }
                if cnt > 0 {
                    let a = sum_a * 255 / (s * s) as u32;
                    let r = sr / cnt;
                    let g = sg / cnt;
                    let b = sb / cnt;
                    pixels[y * t + x] = (a << 24) | (b << 16) | (g << 8) | r;
                }
            }
        }
        drop(dib);

        let color = CreateBitmap(
            target,
            target,
            1,
            32,
            pixels.as_ptr() as *const c_void,
        );
        if color.is_null() {
            return std::ptr::null_mut();
        }
        let mask_stride = (((target + 15) / 16) * 2) as usize;
        let mask_bits = vec![0u8; mask_stride * t];
        let mask = CreateBitmap(
            target,
            target,
            1,
            1,
            mask_bits.as_ptr() as *const c_void,
        );
        if mask.is_null() {
            DeleteObject(color as HGDIOBJ);
            return std::ptr::null_mut();
        }
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color as HGDIOBJ);
        DeleteObject(mask as HGDIOBJ);
        icon
    }
}

pub fn destroy_icon(icon: HICON) {
    if !icon.is_null() {
        unsafe {
            DestroyIcon(icon);
        }
    }
}

/// Bring a window to the foreground (works around the Windows foreground lock).
pub fn force_foreground(hwnd: HWND) {
    unsafe {
        let fg = GetForegroundWindow();
        let tid_cur = windows_sys::Win32::System::Threading::GetCurrentThreadId();
        let tid_fg = if !fg.is_null() {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        } else {
            0
        };
        if tid_fg != 0 && tid_fg != tid_cur {
            AttachThreadInput(tid_cur, tid_fg, 1);
            SetForegroundWindow(hwnd);
            BringWindowToTop(hwnd);
            AttachThreadInput(tid_cur, tid_fg, 0);
        } else {
            SetForegroundWindow(hwnd);
            BringWindowToTop(hwnd);
        }
        SetFocus(hwnd);
    }
}
