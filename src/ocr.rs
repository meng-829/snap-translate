// Windows built-in OCR (Windows.Media.Ocr) worker. Runs on a dedicated thread.

use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::{OcrEngine, OcrLine};
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

pub struct OcrWorker {
    ro_ok: bool,
    engine: Option<OcrEngine>,
    max_dim: u32,
}

impl OcrWorker {
    pub fn new() -> OcrWorker {
        let ro_ok = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        OcrWorker {
            ro_ok,
            engine: None,
            max_dim: 10000,
        }
    }

    fn ensure_engine(&mut self) -> Result<(), String> {
        if self.engine.is_some() {
            return Ok(());
        }
        let mut last_err: Option<String> = None;
        let mut engine: Option<OcrEngine> = None;
        // Prefer Simplified Chinese: that recognizer handles both Chinese and
        // Latin scripts well.
        for tag in ["zh-Hans-CN", "zh-Hans", "en-US"] {
            let lang = match Language::CreateLanguage(&HSTRING::from(tag)) {
                Ok(l) => l,
                Err(_) => continue,
            };
            match OcrEngine::TryCreateFromLanguage(&lang) {
                Ok(e) => {
                    engine = Some(e);
                    break;
                }
                Err(e) => last_err = Some(e.message()),
            }
        }
        if engine.is_none() {
            if let Ok(lines) = OcrEngine::AvailableRecognizerLanguages() {
                let n = lines.Size().unwrap_or(0);
                for i in 0..n {
                    if let Ok(lang) = lines.GetAt(i) {
                        if let Ok(e) = OcrEngine::TryCreateFromLanguage(&lang) {
                            engine = Some(e);
                            break;
                        }
                    }
                }
            }
        }
        if engine.is_none() {
            if let Ok(e) = OcrEngine::TryCreateFromUserProfileLanguages() {
                engine = Some(e);
            }
        }
        match engine {
            Some(e) => {
                self.max_dim = OcrEngine::MaxImageDimension()
                    .unwrap_or(10000)
                    .clamp(1000, 20000);
                self.engine = Some(e);
                Ok(())
            }
            None => {
                let detail = last_err
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("（{}）", s))
                    .unwrap_or_default();
                Err(format!(
                    "未找到可用的 Windows 文字识别引擎{}。请打开 Windows 设置 → 时间和语言 → 语言和区域，为系统安装“中文(简体)”语言包（含光学字符识别功能）后重试。",
                    detail
                ))
            }
        }
    }

    /// Recognize text in a top-down BGRA8 image. Lines are joined with '\n'.
    pub fn recognize(&mut self, bgra: &[u8], width: i32, height: i32) -> Result<String, String> {
        if width <= 0 || height <= 0 {
            return Err("截图区域无效".to_string());
        }
        let w = width as usize;
        let h = height as usize;
        let expected = w * h * 4;
        if bgra.len() < expected {
            return Err("截图数据不完整".to_string());
        }
        self.ensure_engine()?;
        let max_dim = self.max_dim as usize;

        // Normalize to u32 pixels (BGRA little-endian, opaque) for resampling.
        let mut pixels: Vec<u32> = bgra[..expected]
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) | 0xFF00_0000)
            .collect();
        let mut cw = w;
        let mut ch = h;

        // Downscale huge captures so the longest side fits the OCR engine limit.
        let longest = cw.max(ch);
        if longest > max_dim {
            let s = max_dim as f64 / longest as f64;
            let nw = ((cw as f64 * s).floor() as usize).max(1);
            let nh = ((ch as f64 * s).floor() as usize).max(1);
            pixels = resize_bilinear(&pixels, cw as i32, ch as i32, nw as i32, nh as i32);
            cw = nw;
            ch = nh;
        }

        // Upscale small crops (single lines / tiny UI text): Windows OCR does
        // noticeably better on text roughly 30-80px tall.
        let longest = cw.max(ch);
        let factor: usize = if longest <= 300 {
            3
        } else if longest <= 700 {
            2
        } else {
            1
        };
        if factor > 1 {
            let nw = cw * factor;
            let nh = ch * factor;
            if nw.max(nh) <= max_dim && nw.saturating_mul(nh) <= 16_000_000 {
                pixels = resize_bilinear(&pixels, cw as i32, ch as i32, nw as i32, nh as i32);
                cw = nw;
                ch = nh;
            }
        }

        // Add a white border so text touching the crop edge is still read.
        let mut pad = 14 * factor.min(2);
        let room = max_dim.saturating_sub(cw.max(ch)) / 2;
        pad = pad.min(room);
        let (padded, pw, ph) = pad_white(&pixels, cw, ch, pad, 64, 64);
        let mut bytes: Vec<u8> = Vec::with_capacity(pw * ph * 4);
        for p in &padded {
            bytes.extend_from_slice(&p.to_le_bytes());
        }
        let result = recognize_with_engine(self.engine.as_ref().unwrap(), &bytes, pw as i32, ph as i32)?;
        if result.trim().is_empty() {
            Err("未识别到文字，请框选包含清晰文字的区域后重试".to_string())
        } else {
            Ok(result)
        }
    }
}

fn pad_white(
    src: &[u32],
    sw: usize,
    sh: usize,
    pad: usize,
    min_w: usize,
    min_h: usize,
) -> (Vec<u32>, usize, usize) {
    let mut dw = sw + pad * 2;
    let mut dh = sh + pad * 2;
    if dw < min_w {
        dw = min_w;
    }
    if dh < min_h {
        dh = min_h;
    }
    let mut out = vec![0xFFFF_FFFFu32; dw * dh];
    let ox = (dw - sw) / 2;
    let oy = (dh - sh) / 2;
    for y in 0..sh {
        let dst = (oy + y) * dw + ox;
        out[dst..dst + sw].copy_from_slice(&src[y * sw..(y + 1) * sw]);
    }
    (out, dw, dh)
}

fn is_cjk(c: char) -> bool {
    let u = c as u32;
    (0x2E80..=0x9FFF).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFF00..=0xFFEF).contains(&u)
        || (0x3000..=0x303F).contains(&u)
        || (0xAC00..=0xD7AF).contains(&u)
}

/// Decide whether two adjacent OCR word tokens need a space between them.
/// The Chinese recognizer emits one token per character for CJK text, so
/// those must be glued together while Latin words keep their spaces.
fn should_space(prev_last: char, cur_first: char) -> bool {
    let prev_latin_end = prev_last.is_ascii_alphanumeric()
        || matches!(
            prev_last,
            ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\'' | '%'
        );
    if prev_latin_end && cur_first.is_ascii_alphanumeric() {
        return true;
    }
    if prev_last.is_ascii_alphanumeric() && is_cjk(cur_first) {
        return true;
    }
    if is_cjk(prev_last) && cur_first.is_ascii_alphanumeric() {
        return true;
    }
    if matches!(prev_last, '。' | '，' | '！' | '？' | '；' | '：')
        && cur_first.is_ascii_alphanumeric()
    {
        return true;
    }
    false
}

fn line_text(line: &OcrLine) -> String {
    let mut text = String::new();
    if let Ok(words) = line.Words() {
        let n = words.Size().unwrap_or(0);
        for i in 0..n {
            if let Ok(word) = words.GetAt(i) {
                if let Ok(wt) = word.Text() {
                    let ws = wt.to_string_lossy();
                    let t = ws.trim();
                    if t.is_empty() {
                        continue;
                    }
                    if let (Some(pl), Some(fc)) = (text.chars().last(), t.chars().next()) {
                        if should_space(pl, fc) {
                            text.push(' ');
                        }
                    }
                    text.push_str(t);
                }
            }
        }
    }
    if text.trim().is_empty() {
        if let Ok(t) = line.Text() {
            text = t.to_string_lossy().trim().to_string();
        }
    }
    text.trim().to_string()
}

fn recognize_with_engine(engine: &OcrEngine, bgra: &[u8], w: i32, h: i32) -> Result<String, String> {
    let buffer = CryptographicBuffer::CreateFromByteArray(bgra)
        .map_err(|e| format!("准备图像数据失败：{}", e.message()))?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w, h)
        .map_err(|e| format!("创建图像失败：{}", e.message()))?;
    let future = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("启动文字识别失败：{}", e.message()))?;
    let result = future
        .get()
        .map_err(|e| format!("文字识别失败：{}", e.message()))?;
    let lines = result
        .Lines()
        .map_err(|e| format!("读取识别结果失败：{}", e.message()))?;
    let mut out: Vec<String> = Vec::new();
    let n = lines.Size().unwrap_or(0);
    for i in 0..n {
        if let Ok(line) = lines.GetAt(i) {
            let t = line_text(&line);
            if !t.is_empty() {
                out.push(t);
            }
        }
    }
    Ok(out.join("\n"))
}

impl Drop for OcrWorker {
    fn drop(&mut self) {
        self.engine = None;
        if self.ro_ok {
            unsafe {
                RoUninitialize();
            }
        }
    }
}

/// Bilinear resample of 32bpp pixels (top-down). Used only for OCR input.
fn resize_bilinear(src: &[u32], sw: i32, sh: i32, dw: i32, dh: i32) -> Vec<u32> {
    let sw = sw as usize;
    let sh = sh as usize;
    let dwu = dw as usize;
    let dhu = dh as usize;
    let mut out = vec![0u32; dwu * dhu];
    if sw == 0 || sh == 0 || dwu == 0 || dhu == 0 {
        return out;
    }
    let x_ratio = sw as f64 / dwu as f64;
    let y_ratio = sh as f64 / dhu as f64;
    for dy in 0..dhu {
        let fy = ((dy as f64 + 0.5) * y_ratio - 0.5).max(0.0);
        let y0 = (fy.floor() as usize).min(sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let wy = (fy - y0 as f64).clamp(0.0, 1.0);
        for dx in 0..dwu {
            let fx = ((dx as f64 + 0.5) * x_ratio - 0.5).max(0.0);
            let x0 = (fx.floor() as usize).min(sw - 1);
            let x1 = (x0 + 1).min(sw - 1);
            let wx = (fx - x0 as f64).clamp(0.0, 1.0);
            let p00 = src[y0 * sw + x0];
            let p10 = src[y0 * sw + x1];
            let p01 = src[y1 * sw + x0];
            let p11 = src[y1 * sw + x1];
            let mut px = 0xFF00_0000u32;
            for shift in [0u32, 8, 16] {
                let c00 = ((p00 >> shift) & 0xFF) as f64;
                let c10 = ((p10 >> shift) & 0xFF) as f64;
                let c01 = ((p01 >> shift) & 0xFF) as f64;
                let c11 = ((p11 >> shift) & 0xFF) as f64;
                let top = c00 + (c10 - c00) * wx;
                let bot = c01 + (c11 - c01) * wx;
                let v = (top + (bot - top) * wy).round().clamp(0.0, 255.0) as u32;
                px |= v << shift;
            }
            out[dy * dwu + dx] = px;
        }
    }
    out
}
