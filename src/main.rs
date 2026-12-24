#![windows_subsystem = "windows"]
#![allow(dead_code)]

mod config;
mod http;
mod json;
mod ocr;
mod overlay;
mod result;
mod settings;
mod translate;
mod util;

use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use config::Config;

const WM_APP_TRAY: u32 = WM_APP + 1;
const WM_APP_JOB_DONE: u32 = WM_APP + 2;
const WM_APP_SHOW_SETTINGS: u32 = WM_APP + 3;
const WM_APP_CAPTURE: u32 = WM_APP + 4;

const HOTKEY_ID: i32 = 1;
const TRAY_ID: u32 = 1;
const MAIN_CLASS: &str = "SnapTranslateMsg";

/// Result of one OCR + translation job, handed from the worker thread to the
/// main thread via `WM_APP_JOB_DONE` (boxed pointer in lParam).
pub struct JobResult {
    pub request_id: u64,
    pub test: bool,
    pub ok: bool,
    pub source_text: String,
    pub translated: String,
    pub error: String,
    pub engine_label: String,
    pub ocr_ms: u64,
    pub translate_ms: u64,
    pub total_ms: u64,
}

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

fn main_hwnd() -> HWND {
    MAIN_HWND.load(Ordering::SeqCst) as HWND
}

fn set_main_hwnd(h: HWND) {
    MAIN_HWND.store(h as isize, Ordering::SeqCst);
}

struct App {
    cfg: Config,
    tray_added: bool,
    hotkey_ok: bool,
    taskbar_created_msg: u32,
    next_request_id: u64,
    tray_icon: HICON,
    tray_icon_owned: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = RefCell::new(None);
}

fn with_app<R>(default: R, f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|cell| {
        let mut b = cell.borrow_mut();
        match b.as_mut() {
            Some(a) => f(a),
            None => default,
        }
    })
}

pub fn current_config() -> Config {
    with_app(Config::default(), |a| a.cfg.clone())
}

// ---------------------------------------------------------------------------
// Worker thread (OCR + translation)
// ---------------------------------------------------------------------------

struct WorkerJob {
    request_id: u64,
    test: bool,
    cfg: Config,
    text: Option<String>,
    image: Option<(i32, i32, Vec<u8>)>,
}

static WORKER_TX: OnceLock<Mutex<mpsc::Sender<WorkerJob>>> = OnceLock::new();

fn worker_tx() -> &'static Mutex<mpsc::Sender<WorkerJob>> {
    WORKER_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<WorkerJob>();
        let _ = std::thread::Builder::new()
            .name("snaptranslate-worker".to_string())
            .spawn(move || worker_main(rx));
        Mutex::new(tx)
    })
}

fn send_job(job: WorkerJob) {
    if let Ok(tx) = worker_tx().lock() {
        let _ = tx.send(job);
    }
}

fn worker_main(rx: mpsc::Receiver<WorkerJob>) {
    let mut ocr = ocr::OcrWorker::new();
    while let Ok(job) = rx.recv() {
        let result = process_job(&mut ocr, &job);
        let ptr = Box::into_raw(Box::new(result));
        let hwnd = main_hwnd();
        let posted = if hwnd.is_null() {
            0
        } else {
            unsafe {
                PostMessageW(
                    hwnd,
                    WM_APP_JOB_DONE,
                    job.request_id as usize,
                    ptr as isize,
                )
            }
        };
        if posted == 0 {
            unsafe {
                drop(Box::from_raw(ptr));
            }
        }
    }
}

fn engine_label(cfg: &Config) -> String {
    let provider = match cfg.provider.as_str() {
        "mymemory" => "MyMemory".to_string(),
        "openai" => "OpenAI 兼容".to_string(),
        other => config::provider_display(other),
    };
    format!("{} → {}", provider, config::target_display(&cfg.target_lang))
}

fn process_job(ocr: &mut ocr::OcrWorker, job: &WorkerJob) -> JobResult {
    let t0 = Instant::now();
    let mut res = JobResult {
        request_id: job.request_id,
        test: job.test,
        ok: false,
        source_text: String::new(),
        translated: String::new(),
        error: String::new(),
        engine_label: engine_label(&job.cfg),
        ocr_ms: 0,
        translate_ms: 0,
        total_ms: 0,
    };
    let raw = if let Some(text) = &job.text {
        text.clone()
    } else if let Some((w, h, pixels)) = &job.image {
        let t = Instant::now();
        match ocr.recognize(pixels, *w, *h) {
            Ok(text) => {
                res.ocr_ms = t.elapsed().as_millis() as u64;
                text
            }
            Err(e) => {
                res.error = e;
                res.total_ms = t0.elapsed().as_millis() as u64;
                return res;
            }
        }
    } else {
        res.error = "没有可识别的内容".to_string();
        res.total_ms = t0.elapsed().as_millis() as u64;
        return res;
    };

    let cleaned = translate::clean_ocr_text(&raw);
    if cleaned.is_empty() {
        res.error = "未识别到文字，请框选包含清晰文字的区域后重试".to_string();
        res.total_ms = t0.elapsed().as_millis() as u64;
        return res;
    }
    res.source_text = cleaned.clone();

    let t1 = Instant::now();
    match translate::translate(&job.cfg, &cleaned) {
        Ok(text) => {
            res.translate_ms = t1.elapsed().as_millis() as u64;
            res.translated = text;
            res.ok = true;
        }
        Err(e) => {
            res.translate_ms = t1.elapsed().as_millis() as u64;
            res.error = e;
        }
    }
    res.total_ms = t0.elapsed().as_millis() as u64;
    res
}

pub fn start_job(pixels: Vec<u8>, width: i32, height: i32, anchor: RECT) {
    let (id, cfg) = with_app((0u64, Config::default()), |a| {
        a.next_request_id = a.next_request_id.wrapping_add(1);
        if a.next_request_id == 0 {
            a.next_request_id = 1;
        }
        (a.next_request_id, a.cfg.clone())
    });
    if id == 0 {
        return;
    }
    result::show_loading(anchor, id);
    send_job(WorkerJob {
        request_id: id,
        test: false,
        cfg,
        text: None,
        image: Some((width, height, pixels)),
    });
}

pub fn start_test_job(cfg: Config, sample: &str) {
    send_job(WorkerJob {
        request_id: 0,
        test: true,
        cfg,
        text: Some(sample.to_string()),
        image: None,
    });
}

// ---------------------------------------------------------------------------
// Hotkey / tray / config persistence
// ---------------------------------------------------------------------------

fn specific_mods(mods: u32) -> u32 {
    mods & (config::MOD_CONTROL | config::MOD_ALT | config::MOD_SHIFT | config::MOD_WIN)
}

/// Applies a new config from the settings window: re-registers the global
/// hotkey if needed, persists the config and updates runtime state.
pub fn apply_and_save_config(new_cfg: Config) -> Result<(), String> {
    let (hwnd, old_cfg, old_ok) = with_app((null_mut(), Config::default(), false), |a| {
        (main_hwnd(), a.cfg.clone(), a.hotkey_ok)
    });
    if hwnd.is_null() {
        return Err("程序尚未就绪，请重启后再试".to_string());
    }
    let new_mods = specific_mods(new_cfg.hotkey_mods);
    let new_vk = new_cfg.hotkey_vk;
    if new_vk == 0 || new_vk > 0xFF {
        return Err("请先设置截图翻译快捷键".to_string());
    }
    let old_mods = specific_mods(old_cfg.hotkey_mods);
    let hotkey_changed = new_mods != old_mods || new_vk != old_cfg.hotkey_vk || !old_ok;
    let mut registered_new = false;

    if hotkey_changed {
        unsafe {
            if old_ok {
                UnregisterHotKey(hwnd, HOTKEY_ID);
            }
            if RegisterHotKey(hwnd, HOTKEY_ID, new_mods | config::MOD_NOREPEAT, new_vk) == 0 {
                if old_ok {
                    RegisterHotKey(
                        hwnd,
                        HOTKEY_ID,
                        old_mods | config::MOD_NOREPEAT,
                        old_cfg.hotkey_vk,
                    );
                }
                return Err(format!(
                    "快捷键 {} 注册失败，可能已被其他程序占用，请更换后重试",
                    util::hotkey_name(new_mods, new_vk)
                ));
            }
            registered_new = true;
        }
    }

    let mut saved = new_cfg.clone();
    saved.hotkey_mods = new_mods;
    saved.hotkey_vk = new_vk;
    if let Err(e) = saved.save() {
        if registered_new {
            unsafe {
                UnregisterHotKey(hwnd, HOTKEY_ID);
                if old_ok {
                    RegisterHotKey(
                        hwnd,
                        HOTKEY_ID,
                        old_mods | config::MOD_NOREPEAT,
                        old_cfg.hotkey_vk,
                    );
                }
            }
            if !old_ok {
                with_app((), |a| a.hotkey_ok = false);
            }
        }
        return Err(e);
    }

    let hotkey_text = util::hotkey_name(new_mods, new_vk);
    with_app((), |a| {
        a.cfg = saved.clone();
        a.hotkey_ok = true;
    });
    refresh_tray_tip(&hotkey_text);
    Ok(())
}

fn tray_tip_text(hotkey_text: &str) -> String {
    format!("随手译 · 截图翻译（{}）", hotkey_text)
}

fn add_tray_icon(hwnd: HWND, hotkey_text: &str) {
    let icon = with_app(null_mut(), |a| a.tray_icon);
    if icon.is_null() {
        return;
    }
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_APP_TRAY;
    nid.hIcon = icon;
    util::fill_wstr(&mut nid.szTip, &tray_tip_text(hotkey_text));
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 };
    with_app((), |a| a.tray_added = added);
}

fn refresh_tray_tip(hotkey_text: &str) {
    let hwnd = main_hwnd();
    if hwnd.is_null() {
        return;
    }
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ID;
    nid.uFlags = NIF_TIP;
    util::fill_wstr(&mut nid.szTip, &tray_tip_text(hotkey_text));
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let hotkey_text = with_app(String::new(), |a| {
        util::hotkey_name(a.cfg.hotkey_mods, a.cfg.hotkey_vk)
    });
    SetForegroundWindow(hwnd);
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let item1 = util::wide(&format!("截图翻译  ({})", hotkey_text));
    AppendMenuW(menu, MF_STRING, 1, item1.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    let item2 = util::wide("设置…");
    AppendMenuW(menu, MF_STRING, 2, item2.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    let item3 = util::wide("退出");
    AppendMenuW(menu, MF_STRING, 3, item3.as_ptr());
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    match cmd as usize {
        1 => overlay::start(),
        2 => settings::open(),
        3 => {
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe extern "system" fn main_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_msg = with_app(0u32, |a| a.taskbar_created_msg);
    if taskbar_msg != 0 && msg == taskbar_msg {
        let hotkey_text = with_app(String::new(), |a| {
            util::hotkey_name(a.cfg.hotkey_mods, a.cfg.hotkey_vk)
        });
        add_tray_icon(hwnd, &hotkey_text);
        return 0;
    }
    match msg {
        WM_APP_TRAY => {
            let ev = (lparam as u32) & 0xFFFF;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => settings::open(),
                WM_RBUTTONUP => show_tray_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_HOTKEY => {
            if wparam == HOTKEY_ID as usize {
                overlay::start();
            }
            0
        }
        WM_APP_JOB_DONE => {
            let ptr = lparam as *mut JobResult;
            if !ptr.is_null() {
                let res = Box::from_raw(ptr);
                if res.test {
                    settings::on_test_result(&res);
                } else {
                    result::on_job_done(&res);
                }
                drop(res);
            }
            0
        }
        WM_APP_SHOW_SETTINGS => {
            settings::open();
            0
        }
        WM_APP_CAPTURE => {
            overlay::start();
            0
        }
        WM_DESTROY => {
            settings::destroy();
            result::close();
            overlay::close();
            let (added, icon, owned) = with_app((false, null_mut(), false), |a| {
                (a.tray_added, a.tray_icon, a.tray_icon_owned)
            });
            if added {
                let mut nid: NOTIFYICONDATAW = zeroed();
                nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = TRAY_ID;
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            if owned && !icon.is_null() {
                util::destroy_icon(icon);
            }
            with_app((), |a| {
                a.tray_added = false;
                a.tray_icon = null_mut();
                a.tray_icon_owned = false;
            });
            PostQuitMessage(0);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn register_main_class(hinst: HINSTANCE) {
    unsafe {
        let cls = util::wide(MAIN_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(main_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
    }
}

// ---------------------------------------------------------------------------
// Command line entry points
// ---------------------------------------------------------------------------

enum Cli {
    Gui {
        capture: bool,
        settings: bool,
    },
    TestOcr {
        input: String,
        out: String,
    },
    TestTranslate {
        out: String,
        text: String,
    },
    TestScan {
        input: String,
        out: String,
    },
}

fn parse_cli() -> Cli {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a0 = args.get(0).map(|s| s.as_str()).unwrap_or("");
    match a0 {
        "--capture" => Cli::Gui {
            capture: true,
            settings: false,
        },
        "--settings" => Cli::Gui {
            capture: false,
            settings: true,
        },
        "--test-ocr" if args.len() >= 3 => Cli::TestOcr {
            input: args[1].clone(),
            out: args[2].clone(),
        },
        "--test-translate" if args.len() >= 3 => Cli::TestTranslate {
            out: args[1].clone(),
            text: args[2..].join(" "),
        },
        "--test-scan" if args.len() >= 3 => Cli::TestScan {
            input: args[1].clone(),
            out: args[2].clone(),
        },
        _ => Cli::Gui {
            capture: false,
            settings: false,
        },
    }
}

/// Minimal BMP reader for the hidden test entry points (24/32bpp BI_RGB).
fn load_bmp(path: &str) -> Result<(i32, i32, Vec<u8>), String> {
    let data = std::fs::read(path).map_err(|e| format!("读取图片失败：{}", e))?;
    if data.len() < 54 || &data[0..2] != b"BM" {
        return Err("不是有效的 BMP 文件".to_string());
    }
    let off = u32::from_le_bytes([data[10], data[11], data[12], data[13]]) as usize;
    let w = i32::from_le_bytes([data[18], data[19], data[20], data[21]]);
    let h_raw = i32::from_le_bytes([data[22], data[23], data[24], data[25]]);
    let bpp = u16::from_le_bytes([data[28], data[29]]);
    let comp = u32::from_le_bytes([data[30], data[31], data[32], data[33]]);
    if comp != 0 || (bpp != 24 && bpp != 32) {
        return Err("仅支持未压缩的 24/32 位 BMP".to_string());
    }
    let top_down = h_raw < 0;
    let h = h_raw.unsigned_abs() as i32;
    if w <= 0 || h <= 0 || w > 20000 || h > 20000 {
        return Err("图片尺寸无效".to_string());
    }
    let wu = w as usize;
    let hu = h as usize;
    let bytes_pp = (bpp / 8) as usize;
    let stride = (wu * bytes_pp + 3) & !3;
    if off + stride * hu > data.len() {
        return Err("BMP 数据不完整".to_string());
    }
    let mut out = vec![0u8; wu * hu * 4];
    for y in 0..hu {
        let sy = if top_down { y } else { hu - 1 - y };
        let src = off + sy * stride;
        for x in 0..wu {
            let p = src + x * bytes_pp;
            let (b, g, r) = (data[p], data[p + 1], data[p + 2]);
            let dst = (y * wu + x) * 4;
            out[dst] = b;
            out[dst + 1] = g;
            out[dst + 2] = r;
            out[dst + 3] = 255;
        }
    }
    Ok((w, h, out))
}

fn write_out(path: &str, body: &str) -> i32 {
    match std::fs::write(path, body) {
        Ok(()) => 0,
        Err(_) => 2,
    }
}

fn run_test_ocr(input: &str, out: &str) -> i32 {
    let (code, body) = match load_bmp(input) {
        Err(e) => (1, format!("ERR\n{}", e)),
        Ok((w, h, pixels)) => {
            let mut ocr = ocr::OcrWorker::new();
            let t = Instant::now();
            match ocr.recognize(&pixels, w, h) {
                Ok(text) => (0, format!("OK {} ms\n{}", t.elapsed().as_millis(), text)),
                Err(e) => (1, format!("ERR\n{}", e)),
            }
        }
    };
    let wc = write_out(out, &body);
    if wc != 0 {
        wc
    } else {
        code
    }
}

fn run_test_translate(out: &str, text: &str) -> i32 {
    let cfg = Config::load();
    let t = Instant::now();
    let (code, body) = match translate::translate(&cfg, text) {
        Ok(tr) => (
            0,
            format!(
                "OK {} ms\nengine={}\ntranslated:\n{}",
                t.elapsed().as_millis(),
                engine_label(&cfg),
                tr
            ),
        ),
        Err(e) => (1, format!("ERR\n{}", e)),
    };
    let wc = write_out(out, &body);
    if wc != 0 {
        wc
    } else {
        code
    }
}

fn run_test_scan(input: &str, out: &str) -> i32 {
    let cfg = Config::load();
    let (code, body) = match load_bmp(input) {
        Err(e) => (1, format!("ERR\n{}", e)),
        Ok((w, h, pixels)) => {
            let mut ocr = ocr::OcrWorker::new();
            let t0 = Instant::now();
            let t_ocr = Instant::now();
            match ocr.recognize(&pixels, w, h) {
                Err(e) => (1, format!("ERR\nocr: {}", e)),
                Ok(raw) => {
                    let ocr_ms = t_ocr.elapsed().as_millis();
                    let cleaned = translate::clean_ocr_text(&raw);
                    let t_tr = Instant::now();
                    let tr = translate::translate(&cfg, &cleaned);
                    let tr_ms = t_tr.elapsed().as_millis();
                    let total = t0.elapsed().as_millis();
                    match tr {
                        Ok(translated) => (
                            0,
                            format!(
                                "OK\ntotal_ms={}\nocr_ms={}\ntranslate_ms={}\nengine={}\n--- source ---\n{}\n--- translated ---\n{}",
                                total, ocr_ms, tr_ms, engine_label(&cfg), cleaned, translated
                            ),
                        ),
                        Err(e) => (
                            1,
                            format!(
                                "ERR\nocr_ms={}\ntranslate_ms={}\nsource:\n{}\nerror:\n{}",
                                ocr_ms, tr_ms, cleaned, e
                            ),
                        ),
                    }
                }
            }
        }
    };
    let wc = write_out(out, &body);
    if wc != 0 {
        wc
    } else {
        code
    }
}

fn run_gui(start_capture: bool, start_settings: bool) {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let mutex_name = util::wide("Local\\SnapTranslate_SingleInstance");
        let _mutex = CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let cls = util::wide(MAIN_CLASS);
            let existing = FindWindowW(cls.as_ptr(), std::ptr::null());
            if !existing.is_null() {
                let msg = if start_capture {
                    WM_APP_CAPTURE
                } else {
                    WM_APP_SHOW_SETTINGS
                };
                PostMessageW(existing, msg, 0, 0);
            }
            return;
        }

        let hinst = GetModuleHandleW(std::ptr::null());
        register_main_class(hinst);
        overlay::register_class(hinst);
        result::register_class(hinst);
        settings::register_class(hinst);

        let cls = util::wide(MAIN_CLASS);
        let title = util::wide("随手译");
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        set_main_hwnd(hwnd);

        let cfg = Config::load();
        let mut tray_icon = util::create_app_icon(GetSystemMetrics(SM_CXSMICON));
        let mut tray_icon_owned = !tray_icon.is_null();
        if tray_icon.is_null() {
            tray_icon = LoadIconW(null_mut(), IDI_APPLICATION);
            tray_icon_owned = false;
        }
        let taskbar_msg = {
            let name = util::wide("TaskbarCreated");
            RegisterWindowMessageW(name.as_ptr())
        };
        let app = App {
            cfg,
            tray_added: false,
            hotkey_ok: false,
            taskbar_created_msg: taskbar_msg,
            next_request_id: 0,
            tray_icon,
            tray_icon_owned,
        };
        APP.with(|c| {
            *c.borrow_mut() = Some(app);
        });

        let (mods, vk, hotkey_text) = with_app((0u32, 0u32, String::new()), |a| {
            (
                specific_mods(a.cfg.hotkey_mods),
                a.cfg.hotkey_vk,
                util::hotkey_name(a.cfg.hotkey_mods, a.cfg.hotkey_vk),
            )
        });
        let ok = RegisterHotKey(hwnd, HOTKEY_ID, mods | config::MOD_NOREPEAT, vk);
        with_app((), |a| a.hotkey_ok = ok != 0);
        add_tray_icon(hwnd, &hotkey_text);

        if ok == 0 {
            let msg = format!(
                "快捷键 {} 注册失败，可能已被其他程序占用。\n点击“确定”后可在设置中更换快捷键。",
                hotkey_text
            );
            let t = util::wide(&msg);
            let c = util::wide("随手译");
            MessageBoxW(
                hwnd,
                t.as_ptr(),
                c.as_ptr(),
                MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
            );
            settings::open();
        } else if start_settings {
            PostMessageW(hwnd, WM_APP_SHOW_SETTINGS, 0, 0);
        }
        if start_capture {
            PostMessageW(hwnd, WM_APP_CAPTURE, 0, 0);
        }

        let mut msg: MSG = zeroed();
        loop {
            let r = GetMessageW(&mut msg, null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            let sh = settings::hwnd();
            if !sh.is_null() {
                if settings::pre_dispatch(&msg) {
                    continue;
                }
                if IsDialogMessageW(sh, &msg) != 0 {
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn main() {
    match parse_cli() {
        Cli::TestOcr { input, out } => {
            let code = run_test_ocr(&input, &out);
            std::process::exit(code);
        }
        Cli::TestTranslate { out, text } => {
            let code = run_test_translate(&out, &text);
            std::process::exit(code);
        }
        Cli::TestScan { input, out } => {
            let code = run_test_scan(&input, &out);
            std::process::exit(code);
        }
        Cli::Gui { capture, settings } => run_gui(capture, settings),
    }
}
