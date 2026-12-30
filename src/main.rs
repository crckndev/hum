#![windows_subsystem = "windows"]
//! Hum: a tiny native player. This file is the window, the message loop and launch.
mod api; mod bass; mod engine; mod gfx; mod media; mod mix; mod net; mod store; mod text; mod ui; mod words;

use std::{ptr::{null, null_mut}, sync::{atomic::{AtomicIsize, Ordering::*}, mpsc::{channel, Receiver, Sender}, Mutex, OnceLock}, time::Instant};
use windows_sys::Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::*}, System::{DataExchange::*, LibraryLoader::*, Memory::*, Threading::*},
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::ShellExecuteW, WindowsAndMessaging::*}};

pub enum Ev {
    Engine(bool), Paired(bool), Signed(bool), Keyed,
    Library(&'static str, Vec<store::Row>), Home(Vec<Vec<store::Row>>), Found { page: u64, kind: u8, offset: usize, best: Option<store::Row>, found: Vec<Vec<store::Row>>, total: usize },
    /// A page's own row in full / whether it's in the library / its sections / every song in it / what a pasted link is.
    Hero(u64, store::Row), Saved(String, bool), Secs(u64, Vec<(String, u8, Vec<store::Row>)>), Whole(u64, Vec<store::Row>), Look(store::Row),
    /// Something in the library changed / the sign-in is from before Hum could do this / where music can play.
    Changed(String), Scope,
    /// A button outside the window: play, pause, next, previous / a place in the song.
    Key(u8), Seek(f64), Devices(Vec<(String, String, bool)>), Rows { page: u64, offset: usize, seen: usize, rows: Vec<store::Row>, total: usize }, PageNote(u64, String),
    /// What will play, worked out by the worker: this song and these after it / Spotify's own order / more of it / no luck.
    /// With the first two: which songs Spotify was given, and how many of the new ones aren't from the list itself.
    Mixed(u64, store::Row, Vec<store::Row>, Vec<String>), Led(u64), More(u64, Vec<store::Row>, usize), Stuck(u64, String),
    /// The list that's on in a new order, if it can be read / once more from the start, to repeat it.
    Line(u64, Option<Vec<store::Row>>), Round(u64, Vec<store::Row>),
    /// The words to a song: when each line is sung, or all at 0 if nobody has written that down.
    Words(String, Vec<(u32, String)>),
    Track(store::Row), Status(String), Position((f64, f64, f64)), Volume(f32), Options(bool, String), Context(String), Queue(Vec<store::Row>), Quality(String),
    /// A newer version of Hum is out.
    Newer(String),
    Liked(String, bool), Note(String), Cover(String, i32, gfx::Image),
}

static HWND_: AtomicIsize = AtomicIsize::new(0);
static TX: OnceLock<Mutex<Sender<Ev>>> = OnceLock::new();
const WAKE: u32 = WM_APP;
const SHOW: u32 = WM_APP + 1;
const BACK: u32 = WM_APP + 2;
const FOCUS: u32 = WM_APP + 3;
const TICK: usize = 1;
const IDLE: usize = 2;
const TIDY: usize = 3;
const TIDY_ENGINE: usize = 4;
const CHECK: usize = 5;
const SAVE: usize = 6;

pub fn post(e: Ev) {
    if let Some(t) = TX.get() { let _ = t.lock().unwrap().send(e); }
    unsafe { PostMessageW(HWND_.load(Relaxed) as _, WAKE, 0, 0); }
}
pub fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
pub fn browse(url: &str) { unsafe { ShellExecuteW(null_mut(), w("open").as_ptr(), w(url).as_ptr(), null(), null(), SW_SHOWNORMAL); } }

struct Win { h: HWND, c: gfx::Canvas, t: text::Text, a: ui::App, rx: Receiver<Ev>, last: Instant, moving: bool, spinning: bool, dpi: f32, dirty: bool, tracking: bool, down: bool, parked: bool, live: bool, media: Option<media::Media>, wide: [i32; 4], title: String }
static mut WIN: *mut Win = null_mut();
fn win() -> Option<&'static mut Win> { unsafe { WIN.as_mut() } }

impl Win {
    fn present(&mut self, r: [i32; 4]) {
        unsafe { let d = GetDC(self.h); BitBlt(d, r[0], r[1], r[2] - r[0], r[3] - r[1], self.c.dc, r[0], r[1], SRCCOPY); ReleaseDC(self.h, d); }
    }
    fn all(&self) -> [i32; 4] { [0, 0, self.c.w, self.c.h] }
    /// One tick of motion. Repaints everything only when more is moving than the clock and the little bars.
    fn frame(&mut self) {
        let dt = if self.moving || self.spinning { self.last.elapsed().as_secs_f32().min(if self.moving { 0.05 } else { 0.12 }) } else { 0.004 };
        self.last = Instant::now();
        let (full, spin) = self.a.step(dt);
        #[cfg(feature = "dev")]
        dev::count(full || self.moving || self.dirty);
        if full || self.moving || self.dirty {
            self.a.partial = false;
            self.a.draw(&mut self.c, &mut self.t);
            self.present(self.all());
        } else if spin {
            self.a.partial = true;
            for r in self.a.spots() { self.c.damage(Some(r)); self.a.draw(&mut self.c, &mut self.t); self.present(r) }
            self.c.damage(None);
            self.a.partial = false;
        }
        if full || self.moving || self.dirty { unsafe { SetTimer(self.h, TIDY, 3000, None); } }
        (self.moving, self.spinning, self.dirty) = (full, spin, false);
        #[cfg(feature = "dev")]
        dev::script(self);
        unsafe { match self.a.note_left() { Some(ms) => { SetTimer(self.h, TICK, ms, None); } None => { KillTimer(self.h, TICK); } } }
    }
    /// Down to a small window over all others in the corner, or back to where it was.
    fn mini(&mut self) {
        unsafe {
            if self.a.mini {
                if IsZoomed(self.h) != 0 { ShowWindow(self.h, SW_RESTORE); }
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(self.h, &mut r);
                self.wide = [r.left, r.top, r.right - r.left, r.bottom - r.top];
                let mut i: MONITORINFO = std::mem::zeroed();
                i.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                GetMonitorInfoW(MonitorFromWindow(self.h, MONITOR_DEFAULTTONEAREST), &mut i);
                let (w, h) = ((420.0 * self.a.s) as i32, (92.0 * self.a.s) as i32);
                SetWindowPos(self.h, HWND_TOPMOST, i.rcWork.right - w - 20, i.rcWork.bottom - h - 20, w, h, SWP_NOACTIVATE);
            } else { let [x, y, w, h] = self.wide; SetWindowPos(self.h, HWND_NOTOPMOST, x, y, w, h, SWP_NOACTIVATE); }
        }
    }
    fn alarm(&self) { unsafe { match self.a.alarm() { Some(ms) => { SetTimer(self.h, CHECK, ms, None); } None => { KillTimer(self.h, CHECK); } } } }
    fn hidden(&self) -> bool { unsafe { IsIconic(self.h) != 0 } }
    fn drain(&mut self) {
        while let Ok(e) = self.rx.try_recv() { self.a.on(e); self.dirty = true }
        if std::mem::take(&mut self.a.settle_engine) {
            unsafe {
                SetTimer(self.h, TIDY_ENGINE, 8000, None);
                // Paused for a few minutes means the engine can go entirely. Play brings it back at the same spot.
                if self.a.playing() { KillTimer(self.h, IDLE); } else { SetTimer(self.h, IDLE, 3 * 60 * 1000, None); }
                // Behind other windows nothing else keeps track of how far the song is.
                if self.a.playing() { SetTimer(self.h, SAVE, 20_000, None); } else { KillTimer(self.h, SAVE); }
            }
        }
        // Windows' media controls join in with the first song, not while the window is still opening.
        if self.a.playing() && self.media.is_none() { self.media = media::Media::new(self.h as isize) }
        if let (Some(m), Some(r)) = (&mut self.media, &self.a.now.row) { if !r.title.is_empty() { m.show(r, self.a.playing(), self.a.position()) } }
        // The taskbar and Alt+Tab say what's on.
        let t = match &self.a.now.row { Some(r) if self.a.playing() && !r.title.is_empty() => format!("{} - {}", r.title, r.sub), _ => "Hum".into() };
        if t != self.title { unsafe { SetWindowTextW(self.h, w(&t).as_ptr()); } self.title = t }
        self.alarm();
    }
    fn rescale(&mut self) { let s = self.dpi * self.a.zoom; self.t = text::Text::new(s); self.a.rescale(s, self.c.w, self.c.h); self.dirty = true }
    fn after(&mut self) {
        self.dirty = true;
        if std::mem::take(&mut self.a.minimize) { unsafe { ShowWindow(self.h, SW_MINIMIZE); } }
        if std::mem::take(&mut self.a.maximize) { unsafe { ShowWindow(self.h, if IsZoomed(self.h) != 0 { SW_RESTORE } else { SW_MAXIMIZE }); } }
        if std::mem::take(&mut self.a.rezoom) { self.rescale() }
        if std::mem::take(&mut self.a.resize_mini) { self.mini() }
        if let Some(s) = self.a.copy.take() { copy(self.h, &s) }
        self.alarm();
        if self.a.quit { unsafe { DestroyWindow(self.h); } }
    }
}

fn copy(h: HWND, s: &str) {
    unsafe {
        if OpenClipboard(h) == 0 { return }
        EmptyClipboard();
        let d = w(s);
        let g = GlobalAlloc(GMEM_MOVEABLE, d.len() * 2);
        std::ptr::copy_nonoverlapping(d.as_ptr(), GlobalLock(g) as *mut u16, d.len());
        GlobalUnlock(g);
        SetClipboardData(13, g as _);
        CloseClipboard();
    }
}
fn clipboard(h: HWND) -> String {
    unsafe {
        if OpenClipboard(h) == 0 { return String::new() }
        let g = GetClipboardData(13);
        let mut s = String::new();
        if !g.is_null() {
            let p = GlobalLock(g as _) as *const u16;
            if !p.is_null() { let n = (0..GlobalSize(g as _) / 2).take_while(|&i| *p.add(i) != 0).count(); s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n)); GlobalUnlock(g as _); }
        }
        CloseClipboard();
        s
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(v) = win() else { return if m == WM_NCCALCSIZE { 0 } else { DefWindowProcW(h, m, wp, lp) } };
    let (x, y) = ((lp & 0xffff) as i16 as f32, (lp >> 16 & 0xffff) as i16 as f32);
    let (cw, ch) = (v.c.w as f32, v.c.h as f32);
    #[cfg(feature = "dev")]
    if dev::still() && (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&m) { return 0 }
    match m {
        WAKE => { v.drain(); v.after() }
        #[cfg(feature = "dev")]
        dev::ASK => return dev::answer(v, lp),
        // A window that was activated while minimized is in front but deaf: every key then counts as a
        // menu shortcut and beeps. So the keyboard is always claimed explicitly.
        FOCUS => { SetForegroundWindow(h); if GetForegroundWindow() == h { SetFocus(h); } }
        WM_ACTIVATE => { if wp & 0xffff != 0 && IsIconic(h) == 0 { SetFocus(h); } }
        WM_SYSCHAR if wp != 32 => {}
        BACK => { v.drain(); v.a.refresh(); v.dirty = true }
        SHOW => { if IsIconic(h) != 0 { reopen(h) } else { SetForegroundWindow(h); } }
        WM_SYSCOMMAND if wp as u32 & 0xfff0 == SC_RESTORE && IsIconic(h) != 0 => reopen(h),
        WM_NCCALCSIZE => {
            if wp != 0 && IsZoomed(h) != 0 {
                let d = GetDpiForWindow(h);
                let p = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d);
                let (bx, by) = (GetSystemMetricsForDpi(SM_CXFRAME, d) + p, GetSystemMetricsForDpi(SM_CYFRAME, d) + p);
                let r = &mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                r.left += bx; r.right -= bx; r.top += by; r.bottom -= by;
            }
        }
        WM_NCACTIVATE => return DefWindowProcW(h, m, wp, -1),
        WM_NCHITTEST => {
            let mut p = POINT { x: x as i32, y: y as i32 };
            ScreenToClient(h, &mut p);
            let (px, py, e) = (p.x as f32, p.y as f32, 6.0 * v.a.s);
            if IsZoomed(h) == 0 {
                let (l, r, t, b) = (px < e, px >= cw - e, py < e, py >= ch - e * 0.5);
                let c = if t { if l { HTTOPLEFT } else if r { HTTOPRIGHT } else { HTTOP } } else if b { if l { HTBOTTOMLEFT } else if r { HTBOTTOMRIGHT } else { HTBOTTOM } } else if l { HTLEFT } else if r { HTRIGHT } else { 0 };
                if c != 0 { return c as LRESULT }
            }
            return if v.a.caption(px, py) { HTCAPTION } else { HTCLIENT } as LRESULT;
        }
        WM_GETMINMAXINFO => { let i = &mut *(lp as *mut MINMAXINFO); let (x, y) = if v.a.mini { (320.0, 80.0) } else { (880.0, 560.0) }; i.ptMinTrackSize = POINT { x: (x * v.a.s) as i32, y: (y * v.a.s) as i32 } }
        WM_SIZE => {
            if wp as u32 == SIZE_MINIMIZED {
                v.moving = false;
                v.spinning = false;
                v.parked = true;
                KillTimer(h, TICK);
                v.a.persist();
                SetTimer(h, TIDY, 1500, None);
            } else {
                let (nw, nh) = ((lp & 0xffff) as i32, (lp >> 16 & 0xffff) as i32);
                if (nw, nh) != (v.c.w, v.c.h) && nw > 0 && nh > 0 { v.c = gfx::Canvas::new(nw, nh); v.a.resize(nw, nh) }
                if !v.live { return 0 }
                v.dirty = true;
                if v.parked { v.present(v.all()) } else { v.frame() }
                // Everything that isn't pixels waits until the window is visible.
                if std::mem::take(&mut v.parked) { PostMessageW(h, BACK, 0, 0); }
            }
        }
        WM_PAINT => { v.present(v.all()); ValidateRect(h, null()); }
        WM_ERASEBKGND => return 1,
        WM_DPICHANGED => {
            v.dpi = (wp & 0xffff) as f32 / 96.0;
            v.rescale();
            let r = &*(lp as *const RECT);
            SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        WM_TIMER if wp == TICK => v.dirty = true,
        WM_TIMER if wp == TIDY => { KillTimer(h, TIDY); trim() }
        WM_TIMER if wp == TIDY_ENGINE => { KillTimer(h, TIDY_ENGINE); v.a.engine.tidy() }
        WM_TIMER if wp == CHECK => { KillTimer(h, CHECK); v.a.check(); v.after() }
        WM_TIMER if wp == SAVE => { if v.a.playing() { v.a.persist() } else { KillTimer(h, SAVE); } }
        // Sleep cuts the engine's connection for good, so it is put away before and comes back fresh when you press play.
        WM_POWERBROADCAST => { if wp as u32 == PBT_APMSUSPEND { v.a.sleep(); v.after() } return 1 }
        WM_TIMER if wp == IDLE => { KillTimer(h, IDLE); if !v.a.playing() && v.a.step == ui::Step::Done { v.a.persist(); v.a.put_away(); trim() } }
        WM_MOUSEMOVE => {
            if !v.tracking { v.tracking = true; let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }; TrackMouseEvent(&mut t); }
            if v.a.moved(x, y) { v.dirty = true }
        }
        WM_MOUSELEAVE => { v.tracking = false; v.a.left(); v.dirty = true }
        WM_LBUTTONDOWN => { SetFocus(h); v.down = true; SetCapture(h); v.a.down(x, y); v.dirty = true }
        WM_RBUTTONUP => { v.a.context(x, y); v.after() }
        WM_LBUTTONUP => { if v.down { v.down = false; ReleaseCapture(); v.a.up(x, y); v.after() } }
        WM_XBUTTONUP => { v.a.key(27, false); v.after(); return 1 }
        WM_MOUSEWHEEL => { let mut p = POINT { x: x as i32, y: y as i32 }; ScreenToClient(h, &mut p); v.a.wheel((wp >> 16) as i16 as f32 / 120.0, p.y as f32); v.dirty = true }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            if ctrl && wp == b'V' as usize { let s = clipboard(h); v.a.paste(&s); v.dirty = true }
            else if v.a.key(wp as u32, ctrl) { v.after() }
        }
        WM_CHAR => { if let Some(c) = char::from_u32(wp as u32) { v.a.typed(c); v.after() } }
        WM_APPCOMMAND => {
            let k = match (lp >> 16) as u32 & 0xfff { 14 | 46 | 47 => ui::Hit::Toggle, 13 => ui::Hit::Stop, 11 => ui::Hit::Next, 12 => ui::Hit::Prev, _ => return DefWindowProcW(h, m, wp, lp) };
            v.a.media(k); v.after(); return 1;
        }
        WM_SETCURSOR if (lp & 0xffff) as u32 == HTCLIENT => { SetCursor(LoadCursorW(null_mut(), IDC_ARROW)); return 1 }
        WM_CLOSE => { DestroyWindow(h); }
        // Shutting down was called off.
        WM_ENDSESSION if wp == 0 => {}
        WM_ENDSESSION | WM_DESTROY => {
            let mut p: WINDOWPLACEMENT = std::mem::zeroed();
            p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            GetWindowPlacement(h, &mut p);
            let mut r = p.rcNormalPosition;
            if v.a.mini { let [x, y, w, h] = v.wide; r = RECT { left: x, top: y, right: x + w, bottom: y + h } }
            let full = !v.a.mini && (p.showCmd == SW_SHOWMAXIMIZED as u32 || (p.showCmd == SW_SHOWMINIMIZED as u32 && p.flags & WPF_RESTORETOMAXIMIZED != 0));
            v.a.settings.set("max", full as u8);
            for (k, n) in [("x", r.left), ("y", r.top), ("w", r.right - r.left), ("h", r.bottom - r.top)] { v.a.settings.set(k, n) }
            v.a.persist();
            v.a.engine.stop();
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    0
}

/// Pixels first, focus second.
unsafe fn reopen(h: HWND) {
    let mut p: WINDOWPLACEMENT = std::mem::zeroed();
    p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    GetWindowPlacement(h, &mut p);
    ShowWindow(h, if p.flags & WPF_RESTORETOMAXIMIZED != 0 { SW_SHOWMAXIMIZED } else { SW_SHOWNOACTIVATE });
    PostMessageW(h, FOCUS, 0, 0);
}
/// Hands memory back to Windows once things have been still for a moment: first the allocator's spare
/// blocks, then every page that isn't being touched.
fn trim() {
    unsafe {
        let info = [1u32, 0]; // HEAP_OPTIMIZE_RESOURCES_INFORMATION { Version, Flags }
        HeapSetInformation(null_mut(), 3, info.as_ptr() as _, 8);
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(feature = "dev")]
mod dev;

fn main() {
    unsafe {
        #[cfg(not(feature = "dev"))]
        let cls = w("HumPlayer");
        #[cfg(feature = "dev")]
        if let Some(p) = std::env::var_os("HUM_INSTALL") { let t = Instant::now(); let r = engine::install(); let _ = std::fs::write(p, format!("{r:?} in {:.1} s", t.elapsed().as_secs_f32())); return }
        #[cfg(feature = "dev")]
        if let Some(p) = std::env::var_os("HUM_DIAG") { let _ = std::fs::write(p, api::diagnose()); return }
        #[cfg(feature = "dev")]
        if std::env::var_os("HUM_TONE").is_some() { return dev::tone() }
        #[cfg(feature = "dev")]
        if let Some(p) = std::env::var_os("HUM_BASS") { let _ = std::fs::write(p, dev::bass()); return }
        #[cfg(feature = "dev")]
        let cls = w(&dev::class());
        #[cfg(feature = "dev")]
        dev::mark("main");
        let other = FindWindowW(cls.as_ptr(), null());
        if !other.is_null() {
            let mut pid = 0;
            GetWindowThreadProcessId(other, &mut pid);
            AllowSetForegroundWindow(pid);
            PostMessageW(other, SHOW, 0, 0);
            return;
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let set = store::Settings::load();
        let s = GetDpiForSystem() as f32 / 96.0;
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let (ww, wh) = (set.num("w", ((1160.0 * s) as i32).min(sw - 80)), set.num("h", ((740.0 * s) as i32).min(sh - 100)));
        let (mut wx, mut wy) = (set.num("x", (sw - ww) / 2), set.num("y", (sh - wh) / 2));
        // Left on a screen that is no longer there, it comes back to the middle of this one.
        let gone = [ww / 4, ww * 3 / 4].iter().all(|d| MonitorFromPoint(POINT { x: wx + d, y: wy + 20 }, MONITOR_DEFAULTTONULL).is_null());
        let (ww, wh) = if gone { (ww.min(sw - 40), wh.min(sh - 80)) } else { (ww, wh) };
        if gone { (wx, wy) = ((sw - ww) / 2, (sh - wh) / 2) }
        let full = set.get("max") == "1";
        let mut calm = 1;
        #[cfg(feature = "dev")]
        dev::mark("settings");
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut calm as *mut _ as _, 0);

        let (tx, rx) = channel();
        let _ = TX.set(Mutex::new(tx));
        let (jobs, jr) = channel();
        let (ctl, cr) = channel();
        #[cfg(feature = "dev")]
        if dev::offscreen(s, ww, wh, &set, &(jobs.clone(), ctl.clone())) { return }
        // The first frame is drawn here while the main thread is still waiting on CreateWindow.
        let first = std::thread::spawn(move || {
            let zoom = set.num("zoom", 100) as f32 / 100.0;
            let mut t = text::Text::new(s * zoom);
            #[cfg(feature = "dev")]
            dev::mark("[fonts]");
            let mut c = gfx::Canvas::new(ww, wh);
            let mut a = ui::App::new(s, (ww, wh), set, (jobs, ctl), engine::Engine::new());
            a.calm = calm == 0;
            #[cfg(feature = "dev")]
            dev::mark("[app]");
            #[cfg(feature = "dev")]
            dev::demo(&mut a);
            a.step(0.0);
            #[cfg(feature = "dev")]
            dev::mark("[colours]");
            a.draw(&mut c, &mut t);
            a.launched();
            #[cfg(feature = "dev")]
            dev::mark("[frame ready]");
            (t, c, a)
        });

        let hi = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = hi;
        wc.lpszClassName = cls.as_ptr();
        wc.hIcon = LoadIconW(hi, 1 as _);
        RegisterClassW(&wc);
        #[cfg(feature = "dev")]
        dev::mark("class");
        let h = CreateWindowExW(0, cls.as_ptr(), w("Hum").as_ptr(), WS_OVERLAPPEDWINDOW, wx, wy, ww, wh, null_mut(), null_mut(), hi, null());
        #[cfg(feature = "dev")]
        dev::mark("window");
        let off = 1i32;
        DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED as u32, &off as *const _ as _, 4);
        let none = 0xFFFF_FFFEu32;
        DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR as u32, &none as *const _ as _, 4);
        // Shown cloaked while the frame is still being drawn. Activating here would cost another 20 ms,
        // so focus is taken right after the first frame is on screen.
        let on = 1i32;
        DwmSetWindowAttribute(h, DWMWA_CLOAK as u32, &on as *const _ as _, 4);
        #[cfg(feature = "dev")]
        let seen = !dev::unseen();
        #[cfg(not(feature = "dev"))]
        let seen = true;
        if seen { ShowWindow(h, SW_SHOWNOACTIVATE); }
        #[cfg(feature = "dev")]
        dev::mark("shown");
        let (t, c, a) = first.join().unwrap();
        #[cfg(feature = "dev")]
        dev::mark("joined");
        let mut v = Win { h, c, t, a, rx, last: Instant::now(), moving: false, spinning: false, dpi: s, dirty: false, tracking: false, down: false, parked: false, live: false, media: None, wide: [0; 4], title: "Hum".into() };
        WIN = &mut v;
        HWND_.store(h as isize, Relaxed);
        // A second screen may have another scale than the main one.
        let d = GetDpiForWindow(h) as f32 / 96.0;
        if d > 0.0 && d != v.dpi { v.dpi = d; v.rescale() }
        if full && seen { v.live = true; ShowWindow(h, SW_SHOWMAXIMIZED); }
        if v.dirty { v.frame() }
        v.present(v.all());
        let off = 0i32;
        DwmSetWindowAttribute(h, DWMWA_CLOAK as u32, &off as *const _ as _, 4);
        v.live = true;
        #[cfg(feature = "dev")]
        dev::launched(&mut v);

        let (behind, br) = channel();
        for (r, b, quiet) in [(jr, Some(behind), false), (cr, None, false), (br, None, true)] { std::thread::Builder::new().stack_size(512 << 10).spawn(move || api::run(r, b, quiet)).unwrap(); }
        if seen { SetForegroundWindow(h); }
        #[cfg(feature = "dev")]
        dev::listen(h);
        #[cfg(feature = "dev")]
        let wake = std::env::var_os("HUM_WAKE").is_some() || dev::unseen();
        #[cfg(not(feature = "dev"))]
        let wake = true;
        if wake { v.a.wake() }
        // An update installed while Hum was running leaves the old file behind under this name.
        let _ = std::fs::remove_file(store::root().join("Hum.old.exe"));
        v.drain();
        v.frame();

        let mut m: MSG = std::mem::zeroed();
        let clock = CreateWaitableTimerExW(null(), null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS);
        let mut due = Instant::now();
        'run: loop {
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if m.message == WM_QUIT { break 'run }
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            if v.hidden() { v.dirty = false; WaitMessage(); continue }
            if v.dirty || v.moving {
                v.frame();
                if v.moving { DwmFlush(); }
                continue;
            }
            if !v.spinning { WaitMessage(); continue }
            // Sixty steps a second for what should look smooth, fewer when another app is in front or only the clock is running.
            let gap = std::time::Duration::from_micros(if GetForegroundWindow() == h { 16_666 } else { 33_333 }.max(v.a.pace() * 1000));
            let now = Instant::now();
            due = if due + gap < now { now + gap } else { due + gap };
            let wait = -(due.saturating_duration_since(now).as_nanos() as i64 / 100).max(1);
            SetWaitableTimer(clock, &wait, 0, None, null(), 0);
            loop {
                if MsgWaitForMultipleObjectsEx(1, &clock, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) == WAIT_OBJECT_0 { v.frame(); break }
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if m.message == WM_QUIT { break 'run }
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                if v.dirty || v.moving || v.hidden() { break }
            }
        }
        WIN = null_mut();
    }
}
