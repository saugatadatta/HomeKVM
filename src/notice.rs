//! A small notice in the bottom-right corner of the screen, for what Windows doesn't let
//! HomeKVM do: type or click in apps that run as administrator. It runs on its own thread
//! with its own message loop, like the tray menu, so it shows while the main window is
//! hidden, and it never takes the keyboard focus from the window in front.
//!
//!   [icon] HomeKVM · Controlled from DESKTOP-HOME                   ✕
//!   ● Can't type into this window
//!   "Administrator: Command Prompt" runs as administrator, and ...
//!   [ OK ]  Don't show this again
//!
//! It hides itself after a while; "Don't show this again" turns these notices off.
#![cfg_attr(not(feature = "input"), allow(dead_code))]

use crate::{icon_art, menu_icons};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    EndPaint, GetDC, GetMonitorInfoW, MonitorFromPoint, ReleaseDC, SelectObject, SetBkMode, SetTextColor,
    StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DT_CALCRECT, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, HDC, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, KillTimer,
    LoadCursorW, PeekMessageW, PostThreadMessageW, RegisterClassW, SetCursor, SetTimer, SetWindowPos, ShowWindow,
    TranslateMessage, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MA_NOACTIVATE, MSG, PM_NOREMOVE, SWP_NOACTIVATE,
    SW_SHOWNOACTIVATE, WM_APP, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_PAINT, WM_SETCURSOR, WM_TIMER, WM_USER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

/// What to say: the small line at the top (who it's from), the title and the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub from: String,
    pub title: String,
    pub text: String,
}

impl Notice {
    /// On the PC being controlled: keys or clicks went to `window`, which runs as
    /// administrator (`admin`) or otherwise has more rights than HomeKVM.
    pub fn typing(window: &str, admin: bool, controller: &str) -> Notice {
        Notice {
            from: format!("Controlled from {controller}"),
            title: "Can't type into this window".into(),
            text: format!(
                "\u{201c}{}\u{201d} {}, and Windows doesn't let HomeKVM type or click in it. Use this PC's own keyboard and mouse for it.",
                short_title(window),
                if admin { "runs as administrator" } else { "runs with more rights than HomeKVM" }
            ),
        }
    }

    /// On the controlling PC: `window`, running as administrator (`admin`) or otherwise
    /// with more rights than HomeKVM, has the keyboard, so control can't move to `target`.
    pub fn moving(window: &str, admin: bool, target: &str) -> Notice {
        Notice {
            from: String::new(),
            title: format!("Can't move to {target} yet"),
            text: format!(
                "\u{201c}{}\u{201d} has the keyboard here, and Windows doesn't let HomeKVM take it from {}. Click another window on this PC, then move the mouse over again.",
                short_title(window),
                if admin { "an administrator window" } else { "a window with more rights than HomeKVM" }
            ),
        }
    }
}

/// A window title for the notice: never empty, and short enough for two lines or so.
fn short_title(window: &str) -> String {
    let window = window.trim();
    if window.is_empty() {
        return "This window".into();
    }
    const MAX: usize = 60;
    if window.chars().count() <= MAX {
        window.to_string()
    } else {
        format!("{}\u{2026}", window.chars().take(MAX - 1).collect::<String>().trim_end())
    }
}

/// Notices are on unless the user chose "Don't show this again" (saved in the settings).
static ENABLED: AtomicBool = AtomicBool::new(true);
/// The user chose "Don't show this again" since the window last looked.
static TURNED_OFF: AtomicBool = AtomicBool::new(false);
static THREAD: AtomicU32 = AtomicU32::new(0);
static NEXT: Mutex<Option<Notice>> = Mutex::new(None);
const WM_WAKE: u32 = WM_APP + 1;
const HIDE_TIMER: usize = 1;
/// The notice hides itself after this long.
const HIDE_AFTER_MS: u32 = 15_000;

pub fn set_enabled(on: bool) {
    ENABLED.store(on, SeqCst);
}

/// True once after the user chose "Don't show this again", so the window can save it.
pub fn take_turned_off() -> bool {
    TURNED_OFF.swap(false, SeqCst)
}

/// Show `notice`, in place of one already showing. Does nothing if notices are off.
pub fn show(notice: Notice) {
    if !ENABLED.load(SeqCst) {
        return;
    }
    *NEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(notice);
    let id = thread();
    if id != 0 {
        unsafe {
            PostThreadMessageW(id, WM_WAKE, 0, 0);
        }
    }
}

/// The notice thread, started the first time it's needed.
fn thread() -> u32 {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("notice".into()).spawn(move || run(tx)).is_ok() {
            if let Ok(id) = rx.recv() {
                THREAD.store(id, SeqCst);
            }
        }
    });
    THREAD.load(SeqCst)
}

fn run(id_tx: std::sync::mpsc::Sender<u32>) {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, std::ptr::null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
        let _ = id_tx.send(GetCurrentThreadId());
        let module = GetModuleHandleW(std::ptr::null());
        let class = wide("HomeKVM.Notice");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: module,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_WAKE && msg.hwnd.is_null() {
                let next = NEXT.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(notice) = next {
                    open(&class, notice);
                }
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// ---- Look and layout ----------------------------------------------------------------

/// HomeKVM's own colors (ui.rs), so the notice looks like the window.
#[derive(Clone, Copy)]
struct Colors {
    card: [u8; 3],
    line: [u8; 3],
    tx: [u8; 3],
    tx2: [u8; 3],
    tx3: [u8; 3],
    ac: [u8; 3],
    wa: [u8; 3],
}

const DARK: Colors = Colors {
    card: [22, 26, 33],
    line: [38, 44, 55],
    tx: [232, 236, 242],
    tx2: [154, 164, 180],
    tx3: [107, 117, 134],
    ac: [79, 140, 255],
    wa: [210, 153, 34],
};

const LIGHT: Colors = Colors {
    card: [255, 255, 255],
    line: [207, 214, 224],
    tx: [21, 26, 34],
    tx2: [91, 101, 118],
    tx3: [138, 147, 163],
    ac: [47, 111, 232],
    wa: [154, 103, 0],
};

/// Sizes at 100% display scaling.
const WIDTH: i32 = 340;
const PAD_X: i32 = 14;
const PAD_Y: i32 = 12;
const ICON: i32 = 18;
const BUTTON_H: i32 = 24;

/// Where everything goes, in pixels at the window's scaling.
#[derive(Default, Clone, Copy)]
struct Layout {
    width: i32,
    height: i32,
    icon: RECT,
    from: RECT,
    close: RECT,
    dot: RECT,
    title: RECT,
    text: RECT,
    ok: RECT,
    link: RECT,
}

struct Fonts {
    small: HFONT,
    title: HFONT,
}

struct Shown {
    hwnd: HWND,
    notice: Notice,
    colors: Colors,
    layout: Layout,
    fonts: Fonts,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn colorref(c: [u8; 3]) -> u32 {
    c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT { left, top, right, bottom }
}

fn inside(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

unsafe fn font(px: i32, weight: i32) -> HFONT {
    let face = wide(if weight >= 600 { "Segoe UI Semibold" } else { "Segoe UI" });
    CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, 1 as _, 0 as _, 0 as _, 5 as _, 0 as _, face.as_ptr())
}

/// The size `text` needs in `font`, wrapped at `width` (or on one line).
unsafe fn measure(hdc: HDC, font: HFONT, text: &str, width: i32, wrap: bool) -> (i32, i32) {
    let old = SelectObject(hdc, font as _);
    let w: Vec<u16> = text.encode_utf16().collect();
    let mut r = rect(0, 0, width, 0);
    let flags = DT_CALCRECT | DT_NOPREFIX | DT_LEFT | if wrap { DT_WORDBREAK } else { DT_SINGLELINE };
    DrawTextW(hdc, w.as_ptr(), w.len() as i32, &mut r, flags);
    SelectObject(hdc, old);
    (r.right - r.left, r.bottom - r.top)
}

unsafe fn layout(hdc: HDC, notice: &Notice, fonts: &Fonts, dpi: i32) -> Layout {
    let s = |v: i32| v * dpi / 96;
    let width = s(WIDTH);
    let (pad_x, pad_y) = (s(PAD_X), s(PAD_Y));
    let inner = width - 2 * pad_x;
    let mut l = Layout { width, ..Default::default() };

    // Top line: the icon, who it's from, and the close cross.
    let icon = s(ICON);
    l.icon = rect(pad_x, pad_y, pad_x + icon, pad_y + icon);
    let close = s(16);
    l.close = rect(width - pad_x - close, pad_y + (icon - close) / 2, width - pad_x, pad_y + (icon + close) / 2);
    l.from = rect(l.icon.right + s(8), pad_y, l.close.left - s(8), pad_y + icon);

    // The title with its dot.
    let top = l.icon.bottom + s(6);
    let (_, title_h) = measure(hdc, fonts.title, &notice.title, inner - s(14), false);
    let dot = s(8);
    l.dot = rect(pad_x, top + (title_h - dot) / 2, pad_x + dot, top + (title_h + dot) / 2);
    l.title = rect(pad_x + s(14), top, width - pad_x, top + title_h);

    // The text, wrapped.
    let top = l.title.bottom + s(3);
    let (_, text_h) = measure(hdc, fonts.small, &notice.text, inner, true);
    l.text = rect(pad_x, top, width - pad_x, top + text_h);

    // OK and "Don't show this again".
    let top = l.text.bottom + s(10);
    let (ok_w, _) = measure(hdc, fonts.small, "OK", inner, false);
    l.ok = rect(pad_x, top, pad_x + ok_w + s(28), top + s(BUTTON_H));
    let (link_w, _) = measure(hdc, fonts.small, DONT_SHOW, inner, false);
    l.link = rect(l.ok.right + s(10), top, l.ok.right + s(10) + link_w, top + s(BUTTON_H));
    l.height = l.ok.bottom + pad_y;
    l
}

const DONT_SHOW: &str = "Don't show this again";

// ---- The window --------------------------------------------------------------------

unsafe fn open(class: &[u16], notice: Notice) {
    close();
    // In the bottom-right corner of the screen the mouse is on, above the taskbar.
    let mut cursor = POINT { x: 0, y: 0 };
    GetCursorPos(&mut cursor);
    let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        class.as_ptr(),
        class.as_ptr(),
        WS_POPUP,
        work.right - WIDTH,
        work.bottom - 160,
        WIDTH,
        160,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        GetModuleHandleW(std::ptr::null()),
        std::ptr::null(),
    );
    if hwnd.is_null() {
        return;
    }
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let colors = if menu_icons::dark_mode() { DARK } else { LIGHT };
    let fonts = Fonts { small: font(12 * dpi / 96, 400), title: font(13 * dpi / 96, 600) };
    let hdc = GetDC(hwnd);
    let layout = layout(hdc, &notice, &fonts, dpi);
    ReleaseDC(hwnd, hdc);

    // Rounded corners and a border in HomeKVM's line color (Windows 11; Windows 10 keeps
    // square corners).
    let round: i32 = 2; // DWMWCP_ROUND
    DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as _, (&round as *const i32).cast(), 4);
    let border = colorref(colors.line);
    DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as _, (&border as *const u32).cast(), 4);

    let margin = 12 * dpi / 96;
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        work.right - layout.width - margin,
        work.bottom - layout.height - margin,
        layout.width,
        layout.height,
        SWP_NOACTIVATE,
    );
    SHOWN.with(|s| *s.borrow_mut() = Some(Shown { hwnd, notice, colors, layout, fonts }));
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    SetTimer(hwnd, HIDE_TIMER, HIDE_AFTER_MS, None);
}

unsafe fn close() {
    let shown = SHOWN.with(|s| s.borrow_mut().take());
    if let Some(shown) = shown {
        KillTimer(shown.hwnd, HIDE_TIMER);
        DestroyWindow(shown.hwnd);
        DeleteObject(shown.fonts.small as _);
        DeleteObject(shown.fonts.title as _);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // Clicking it never takes the keyboard from the window in front.
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_TIMER if wparam == HIDE_TIMER => {
            close();
            0
        }
        WM_SETCURSOR if (lparam & 0xFFFF) as u32 == HTCLIENT => {
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            let mut r: RECT = std::mem::zeroed();
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut r);
            let (x, y) = (p.x - r.left, p.y - r.top);
            let hand = SHOWN.with(|s| {
                s.borrow().as_ref().is_some_and(|s| {
                    let l = &s.layout;
                    inside(&l.ok, x, y) || inside(&l.link, x, y) || inside(&l.close, x, y)
                })
            });
            SetCursor(LoadCursorW(std::ptr::null_mut(), if hand { IDC_HAND } else { IDC_ARROW }));
            1
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, ((lparam >> 16) & 0xFFFF) as i16 as i32);
            let hit = SHOWN.with(|s| {
                s.borrow().as_ref().map(|s| {
                    let l = &s.layout;
                    (inside(&l.ok, x, y) || inside(&l.close, x, y), inside(&l.link, x, y))
                })
            });
            match hit {
                Some((_, true)) => {
                    turn_off();
                    close();
                }
                Some((true, false)) => close(),
                _ => {}
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// "Don't show this again": off from now on, and saved in the settings (the window
/// saves it too when it next looks, so its own copy of the settings agrees).
fn turn_off() {
    ENABLED.store(false, SeqCst);
    TURNED_OFF.store(true, SeqCst);
    crate::config::turn_off_admin_notice();
    crate::win::request_repaint();
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    SHOWN.with(|s| {
        if let Some(s) = s.borrow().as_ref() {
            draw(hdc, s);
        }
    });
    EndPaint(hwnd, &ps);
}

/// Shapes go into a pixel buffer first (smooth edges), then the text on top.
unsafe fn draw(hdc: HDC, s: &Shown) {
    let (l, c) = (&s.layout, &s.colors);
    let dpi = (l.width * 96 / WIDTH).max(96);
    let px = |v: i32| v * dpi / 96;
    let mut canvas = Canvas::new(l.width as usize, l.height as usize, c.card);
    let n = (l.icon.right - l.icon.left) as usize;
    canvas.image(l.icon.left as usize, l.icon.top as usize, n, &icon_art::draw(n, None));
    canvas.circle(&l.dot, c.wa);
    canvas.rounded(&l.ok, px(6) as f32, c.ac);

    // Draw into a memory bitmap, then copy it to the window at once (no flicker).
    let mem = CreateCompatibleDC(hdc);
    let bitmap = CreateCompatibleBitmap(hdc, l.width, l.height);
    let old_bitmap = SelectObject(mem, bitmap as _);
    canvas.blit(mem);
    SetBkMode(mem, TRANSPARENT as _);
    let text = |font: HFONT, color: [u8; 3], s: &str, r: &RECT, flags: u32| {
        let old = SelectObject(mem, font as _);
        SetTextColor(mem, colorref(color));
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut r = *r;
        DrawTextW(mem, w.as_ptr(), w.len() as i32, &mut r, flags | DT_NOPREFIX);
        SelectObject(mem, old);
    };
    let one_line = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
    let from = if s.notice.from.is_empty() { "HomeKVM".to_string() } else { format!("HomeKVM \u{b7} {}", s.notice.from) };
    text(s.fonts.small, c.tx2, &from, &l.from, one_line);
    text(s.fonts.small, c.tx3, "\u{2715}", &l.close, one_line | 1 /* DT_CENTER */);
    text(s.fonts.title, c.tx, &s.notice.title, &l.title, one_line);
    text(s.fonts.small, c.tx2, &s.notice.text, &l.text, DT_WORDBREAK);
    text(s.fonts.small, [255, 255, 255], "OK", &l.ok, one_line | 1);
    text(s.fonts.small, c.ac, DONT_SHOW, &l.link, one_line);
    BitBlt(hdc, 0, 0, l.width, l.height, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old_bitmap);
    DeleteObject(bitmap as _);
    DeleteDC(mem);
}

/// A small RGB pixel buffer with smooth (antialiased) shapes.
struct Canvas {
    w: usize,
    h: usize,
    /// Blue, green, red, unused: what StretchDIBits takes.
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize, bg: [u8; 3]) -> Canvas {
        let mut px = vec![0u8; w * h * 4];
        for p in px.as_chunks_mut::<4>().0 {
            p[0] = bg[2];
            p[1] = bg[1];
            p[2] = bg[0];
        }
        Canvas { w, h, px }
    }

    fn blend(&mut self, x: usize, y: usize, rgb: [u8; 3], a: f32) {
        if x >= self.w || y >= self.h || a <= 0.0 {
            return;
        }
        let i = (y * self.w + x) * 4;
        for (k, c) in [rgb[2], rgb[1], rgb[0]].into_iter().enumerate() {
            self.px[i + k] = (c as f32 * a + self.px[i + k] as f32 * (1.0 - a)).round() as u8;
        }
    }

    /// Fill where the signed distance `d` (pixels, negative inside) is inside `r`.
    fn shape(&mut self, r: &RECT, rgb: [u8; 3], d: impl Fn(f32, f32) -> f32) {
        for y in r.top.max(0)..r.bottom.min(self.h as i32) {
            for x in r.left.max(0)..r.right.min(self.w as i32) {
                let a = (0.5 - d(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0);
                self.blend(x as usize, y as usize, rgb, a);
            }
        }
    }

    fn circle(&mut self, r: &RECT, rgb: [u8; 3]) {
        let (cx, cy) = ((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0);
        let radius = (r.right - r.left) as f32 / 2.0;
        self.shape(r, rgb, |x, y| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - radius);
    }

    fn rounded(&mut self, r: &RECT, radius: f32, rgb: [u8; 3]) {
        let (cx, cy) = ((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0);
        let (hw, hh) = ((r.right - r.left) as f32 / 2.0 - radius, (r.bottom - r.top) as f32 / 2.0 - radius);
        self.shape(r, rgb, |x, y| {
            let (dx, dy) = ((x - cx).abs() - hw, (y - cy).abs() - hh);
            (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - radius
        });
    }

    /// An RGBA image, `n` by `n`, with its top-left corner at (x0, y0).
    fn image(&mut self, x0: usize, y0: usize, n: usize, rgba: &[u8]) {
        for y in 0..n {
            for x in 0..n {
                let i = (y * n + x) * 4;
                self.blend(x0 + x, y0 + y, [rgba[i], rgba[i + 1], rgba[i + 2]], rgba[i + 3] as f32 / 255.0);
            }
        }
    }

    unsafe fn blit(&self, hdc: HDC) {
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: self.w as i32,
            biHeight: -(self.h as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB as _,
            ..std::mem::zeroed()
        };
        StretchDIBits(
            hdc,
            0,
            0,
            self.w as i32,
            self.h as i32,
            0,
            0,
            self.w as i32,
            self.h as i32,
            self.px.as_ptr().cast(),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_text() {
        let n = Notice::typing("Administrator: Command Prompt", true, "DESKTOP-HOME");
        assert_eq!(n.from, "Controlled from DESKTOP-HOME");
        assert!(n.text.starts_with("\u{201c}Administrator: Command Prompt\u{201d} runs as administrator,"));
        let k = Notice::typing("On-Screen Keyboard", false, "DESKTOP-HOME");
        assert!(k.text.starts_with("\u{201c}On-Screen Keyboard\u{201d} runs with more rights than HomeKVM,"));
        let m = Notice::moving("", true, "Office PC");
        assert_eq!(m.title, "Can't move to Office PC yet");
        assert!(m.text.starts_with("\u{201c}This window\u{201d} has the keyboard here"));
        let long = "x".repeat(200);
        assert_eq!(short_title(&long).chars().count(), 60);
    }

    /// Dev check of the notice's look, without showing a window: draws both notices with
    /// the real drawing code into PNG pictures, dark and light, at 150% scaling:
    ///
    ///     HOMEKVM_NOTICE_PICTURES=target/notice cargo test notice_pictures -- --ignored
    #[test]
    #[ignore]
    fn notice_pictures() {
        use windows_sys::Win32::Graphics::Gdi::{GetDIBits, BITMAPINFO, BITMAPINFOHEADER};
        let dir = std::path::PathBuf::from(std::env::var("HOMEKVM_NOTICE_PICTURES").unwrap_or("target/notice".into()));
        std::fs::create_dir_all(&dir).unwrap();
        let dpi = 144;
        let notices = [
            ("typing", Notice::typing("Administrator: Command Prompt", true, "DESKTOP-HOME")),
            ("keyboard", Notice::typing("On-Screen Keyboard", false, "DESKTOP-HOME")),
            ("moving", Notice::moving("Administrator: Windows PowerShell", true, "Office PC")),
        ];
        for (theme, colors) in [("dark", DARK), ("light", LIGHT)] {
            for (name, notice) in &notices {
                unsafe {
                    let screen = GetDC(std::ptr::null_mut());
                    let fonts = Fonts { small: font(12 * dpi / 96, 400), title: font(13 * dpi / 96, 600) };
                    let layout = layout(screen, notice, &fonts, dpi);
                    let target = CreateCompatibleDC(screen);
                    let bitmap = CreateCompatibleBitmap(screen, layout.width, layout.height);
                    let old = SelectObject(target, bitmap as _);
                    let shown = Shown { hwnd: std::ptr::null_mut(), notice: notice.clone(), colors, layout, fonts };
                    draw(target, &shown);
                    SelectObject(target, old);
                    let mut bmi: BITMAPINFO = std::mem::zeroed();
                    bmi.bmiHeader = BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: layout.width,
                        biHeight: -layout.height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB as _,
                        ..std::mem::zeroed()
                    };
                    let mut bgra = vec![0u8; (layout.width * layout.height * 4) as usize];
                    GetDIBits(target, bitmap, 0, layout.height as u32, bgra.as_mut_ptr().cast(), &mut bmi, DIB_RGB_COLORS);
                    DeleteObject(bitmap as _);
                    DeleteDC(target);
                    ReleaseDC(std::ptr::null_mut(), screen);
                    let mut rgba = bgra;
                    for p in rgba.as_chunks_mut::<4>().0 {
                        p.swap(0, 2);
                        p[3] = 255;
                    }
                    let path = dir.join(format!("notice-{name}-{theme}.png"));
                    let file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
                    let mut encoder = png::Encoder::new(file, layout.width as u32, layout.height as u32);
                    encoder.set_color(png::ColorType::Rgba);
                    encoder.set_depth(png::BitDepth::Eight);
                    encoder.write_header().unwrap().write_image_data(&rgba).unwrap();
                    println!("{}", path.display());
                }
            }
        }
    }
}
