//! Test hooks, compiled only with `--features dev`: made-up music, launch timing and frame dumps.
use super::*;
use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;

fn var(k: &str) -> Option<String> { std::env::var(k).ok() }
pub fn demo(a: &mut ui::App) { if let Some(d) = var("HUM_DEMO") { a.demo(&d) } }
fn since() -> f64 {
    unsafe {
        let mut f = [std::mem::zeroed::<FILETIME>(); 5];
        let p = f.as_mut_ptr();
        GetProcessTimes(GetCurrentProcess(), p, p.add(1), p.add(2), p.add(3));
        GetSystemTimePreciseAsFileTime(p.add(4));
        let g = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        (g(f[4]) - g(f[0])) as f64 / 1e4
    }
}
static MARKS: Mutex<Vec<(&str, f64)>> = Mutex::new(Vec::new());
pub fn mark(s: &'static str) { let t = since(); MARKS.lock().unwrap().push((s, t)) }
pub fn launched(v: &mut Win) {
    let drawn = since();
    unsafe { DwmFlush(); }
    let seen = since();
    if let Some(p) = var("HUM_TIME") {
        let mut m = MARKS.lock().unwrap().clone(); m.sort_by(|a, b| a.1.total_cmp(&b.1));
        let marks: String = m.iter().map(|(n, t)| format!("{n} {t:.1}  ")).collect();
        let mut back = Vec::new();
        for _ in 0..16 { unsafe { ShowWindow(v.h, SW_MINIMIZE); if var("HUM_TRIM").is_some() { trim() } std::thread::sleep(std::time::Duration::from_millis(60)); let t = Instant::now(); SendMessageW(v.h, WM_SYSCOMMAND, SC_RESTORE as _, 0); let a = t.elapsed().as_secs_f64() * 1e3; DwmFlush(); back.push((a, t.elapsed().as_secs_f64() * 1e3)); } }
        back.sort_by(|a, b| a.1.total_cmp(&b.1));
        let t = Instant::now();
        for _ in 0..200 { v.a.draw(&mut v.c, &mut v.t) }
        let full = t.elapsed().as_secs_f64() * 5.0;
        for _ in 0..200 { v.a.step(0.016); }
        for _ in 0..200 { v.a.step(0.016); v.a.draw(&mut v.c, &mut v.t) }
        let t = Instant::now();
        v.a.partial = true;
        for _ in 0..200 { for r in v.a.spots() { v.c.damage(Some(r)); v.a.draw(&mut v.c, &mut v.t) } }
        v.c.damage(None);
        v.a.partial = false;
        let _ = std::fs::write(p, format!("drawn {drawn:.1} ms, composed {seen:.1} ms, full redraw {full:.3} ms, spin-only redraw {:.3} ms\n  {marks}\n  reopen: drawn {:.2} ms, composed median {:.2} ms, worst {:.2} ms\n", t.elapsed().as_secs_f64() * 5.0, back[8].0, back[8].1, back[15].1));
    }
    if let Some(p) = var("HUM_SHOT") {
        for _ in 0..200 { v.a.step(0.016); }
        v.a.draw(&mut v.c, &mut v.t);
        v.c.save(&p);
        std::process::exit(0);
    }
}


use store::{Kind, Row};
/// Invented covers: flat geometric art, different for every name.
pub fn cover(img: &str, px: i32) -> gfx::Image {
    // Kept on disk after the first run, so timing sees what a real launch sees: ready-made pixels.
    let name = format!("covers/demo{:x}-{px}", img.bytes().fold(5381u64, |h, b| h.wrapping_mul(33) ^ b as u64));
    if let Ok(b) = std::fs::read(store::path(&name)) { return gfx::Image { w: px, h: px, px: b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect() } }
    let im = paint(img, px);
    store::save(&name, &im.px.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>());
    im
}
fn paint(img: &str, px: i32) -> gfx::Image {
    let mut h = img.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    h ^= h >> 15;
    const P: [[u32; 4]; 8] = [[0xd9674e, 0xf2b84b, 0x1f4e5a, 0xf6e7d2], [0x2b3a67, 0xe84855, 0xf9dc5c, 0xfffdf7], [0x3d5a4c, 0xe9c46a, 0xf4a261, 0x264653], [0x7b2d58, 0xf7a072, 0xffe5b4, 0x2a1a35], [0x0f4c5c, 0xfb8b24, 0xe36414, 0x9a031e], [0xe8d5c4, 0x3a4f7a, 0xc8553d, 0x1c1c28], [0x5f4bb6, 0x86a5d9, 0xf7c1bb, 0x26123f], [0x18332f, 0x5cc8b0, 0xffd275, 0xe76f51]];
    let p = P[h as usize % 8];
    let (k, r) = ((h >> 3) % 4, 0.16 + (h >> 7 & 7) as f32 * 0.02);
    let n = px as f32;
    let px_ = (0..px * px).map(|i| {
        let mut c = [0u32; 3];
        for s in 0..4 {
            let (x, y) = (((i % px) as f32 + 0.25 + 0.5 * (s & 1) as f32) / n - 0.5, ((i / px) as f32 + 0.25 + 0.5 * (s >> 1) as f32) / n - 0.5);
            let q = match k {
                0 => if (x - 0.1).hypot(y + 0.08) < r + 0.06 { 1 } else if y > 0.14 + 0.05 * (x * 12.0).sin() { 2 } else { 0 },
                1 => if (x + y).abs() < 0.09 { 1 } else if (x - y).abs() < 0.09 { 2 } else if x.hypot(y) < 0.42 { 0 } else { 3 },
                2 => { let d = ((x + 0.18).hypot(y + 0.18) * 9.0) as usize; [0, 1, 0, 2, 0, 3, 0][d.min(6)] }
                _ => if y > x * 0.6 + 0.12 { 2 } else if (x + 0.14).hypot(y + 0.12) < r { 3 } else if y > -x * 0.8 + 0.2 { 1 } else { 0 },
            };
            for j in 0..3 { c[j] += p[q] >> (16 - j * 8) & 255 }
        }
        (c[0] / 4) << 16 | (c[1] / 4) << 8 | c[2] / 4
    }).collect();
    gfx::Image { w: px, h: px, px: px_ }
}
pub fn library() -> Vec<(&'static str, Vec<Row>)> {
    let tr = |t: &str, a: &str, ms: u32| Row { kind: Kind::Track, title: t.into(), sub: a.into(), right: ui::clock(ms), uri: format!("demo:track:{t}"), img: format!("demo:{t}"), ms, by: a.split(", ").map(|n| format!("demo:artist:{n}")).collect::<Vec<_>>().join(" "), album: format!("demo:album:{t}") };
    let of = |k: Kind, t: &str, a: &str, r: &str| Row { sub: a.into(), right: r.into(), uri: format!("demo:x:{t}"), img: format!("demo:{t}"), ..Row::new(k, t) };
    let top = vec![tr("Paper Lanterns", "Odd Harbour", 214000), tr("Slow Tram Home", "Mina Okafor", 187000), tr("Glasshouse Weather", "The Quiet Fields", 243000), tr("夜の図書館", "青い窓", 201000), tr("Second Kettle", "Bram & Lune", 158000), tr("A Very Long Song Title That Keeps Going Well Past Its Column", "An Ensemble With An Equally Unreasonable Name", 402000),
        tr("Copper Rain", "Odd Harbour", 199000), tr("Left at the Lighthouse", "Ines Varga", 226000), tr("Tuesday, Mostly", "Bram & Lune", 172000), tr("Night Ferry", "Mina Okafor", 255000), tr("Small Hours Radio", "The Quiet Fields", 233000), tr("Marigold", "Ines Varga", 181000)];
    let mut recent = top.clone();
    recent.rotate_left(6);
    vec![("top", top), ("recent", recent),
        ("artists", ["Odd Harbour", "Mina Okafor", "The Quiet Fields", "Ines Varga", "Bram & Lune", "Pale Motel"].iter().map(|n| of(Kind::Artist, n, "", "")).collect()),
        ("playlists", [("Morning, slowly", "42 songs"), ("Desk", "118 songs"), ("Long drives", "64 songs"), ("Rain on the window", "37 songs"), ("Loud", "85 songs"), ("Kitchen", "51 songs"), ("Winter coats", "29 songs"), ("Sunday paper", "73 songs"), ("Dance alone", "96 songs"), ("Trains", "18 songs"), ("Old friends", "60 songs"), ("Quiet please", "44 songs")].iter().map(|(n, c)| of(Kind::Playlist, n, "You", c)).collect()),
        ("albums", [("Harbour Lights", "Odd Harbour"), ("Two Rooms", "Bram & Lune"), ("Field Notes", "The Quiet Fields"), ("Vacancy", "Pale Motel"), ("Soft Machinery", "Ines Varga"), ("Ferry Songs", "Mina Okafor")].iter().map(|(n, a)| of(Kind::Album, n, a, "2026")).collect())]
}

/// Test runs get their own window class, so several can run side by side and never disturb the real app.
pub fn class() -> String { format!("HumTest{}", std::process::id()) }

/// Renders one screen straight to a file. No window is ever created.
pub fn offscreen(s: f32, w: i32, h: i32, set: &store::Settings, jobs: &(Sender<api::Job>, Sender<api::Job>)) -> bool {
    let (Some(p), None) = (var("HUM_SHOT"), var("HUM_TIME")) else { return false };
    let mut t = text::Text::new(s);
    let mut c = gfx::Canvas::new(w, h);
    let mut a = ui::App::new(s, (w, h), set.clone(), jobs.clone(), engine::Engine::new());
    demo(&mut a);
    let n = var("HUM_STEPS").and_then(|v| v.parse().ok()).unwrap_or(200);
    for _ in 0..n { a.step(0.016); a.draw(&mut c, &mut t) }
    a.draw(&mut c, &mut t);
    c.save(&p);
    true
}

static FRAMES: [std::sync::atomic::AtomicU32; 2] = [std::sync::atomic::AtomicU32::new(0), std::sync::atomic::AtomicU32::new(0)];
static WRITE: AtomicIsize = AtomicIsize::new(0);
/// Frame counts for the last second go to HUM_COUNT.
pub fn count(full: bool) {
    FRAMES[full as usize].fetch_add(1, Relaxed);
    let now = since() as isize;
    if now - WRITE.load(Relaxed) > 1000 { WRITE.store(now, Relaxed); if let Some(p) = var("HUM_COUNT") { let _ = std::fs::write(p, format!("last second: {} full, {} spin-only", FRAMES[1].swap(0, Relaxed), FRAMES[0].swap(0, Relaxed))); } }
}

/// HUM_STILL ignores the mouse, so a passing cursor can't skew a measurement.
pub fn still() -> bool { static S: OnceLock<bool> = OnceLock::new(); *S.get_or_init(|| var("HUM_STILL").is_some()) }

/// HUM_WAKE=file: against a stand-in engine, presses keys on a timetable, saves a picture, then quits.
pub fn script(v: &mut Win) {
    static AT: AtomicIsize = AtomicIsize::new(0);
    let Some(p) = var("HUM_WAKE") else { return };
    let (t, n) = (since(), AT.load(Relaxed));
    if t < 2500.0 + n as f64 * 350.0 { return }
    AT.store(n + 1, Relaxed);
    if var("MOCK_IDLE").is_some() { v.c.save(&p); v.a.quit = true; v.after(); return }
    match n { 0 => v.a.typed(' '), 1 => v.a.typed(' '), 2 => { v.a.key(39, true); } 3 => { v.a.key(38, true); } 4 => { v.a.key(39, false); } 5 => v.c.save(&p), _ => v.a.quit = true }
    v.after();
}

/// HUM_FREEZE stops the clock, so two builds can be compared pixel by pixel.
pub fn frozen() -> bool { static S: OnceLock<bool> = OnceLock::new(); *S.get_or_init(|| var("HUM_FREEZE").is_some()) }

/// HUM_FAKE=port: every request goes to a stand-in for Spotify on this PC, in the clear.
pub fn fake(method: &str, host: &str, path: &str, body: &[u8]) -> Option<Result<net::Reply, String>> {
    use std::io::{Read, Write};
    let port: u16 = var("HUM_FAKE")?.parse().ok()?;
    let go = || -> std::io::Result<net::Reply> {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port))?;
        write!(s, "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
        s.write_all(body)?;
        let mut b = Vec::new();
        s.read_to_end(&mut b)?;
        if b.is_empty() { return Err(std::io::ErrorKind::UnexpectedEof.into()) }
        let at = b.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(0) + 4;
        let status = String::from_utf8_lossy(&b[..at]).split(' ').nth(1).and_then(|n| n.parse().ok()).unwrap_or(500);
        Ok(net::Reply { status, body: b[at.min(b.len())..].to_vec(), retry: 0 })
    };
    Some(go().map_err(|_| "Can't reach Spotify. Check your connection.".into()))
}

/// HUM_CTL=port: takes one command a line and answers with the state after it. The window stays unseen.
pub const ASK: u32 = WM_APP + 9;
pub fn unseen() -> bool { var("HUM_CTL").is_some() }
pub fn listen(h: HWND) {
    let Some(port) = var("HUM_CTL").and_then(|p| p.parse::<u16>().ok()) else { return };
    let h = h as isize;
    std::panic::set_hook(Box::new(|i| { let _ = std::fs::write(store::root().join("panic.txt"), format!("{i}\n{}", std::backtrace::Backtrace::force_capture())); }));
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        for s in std::net::TcpListener::bind(("127.0.0.1", port)).unwrap().incoming().flatten() {
            let mut w = s.try_clone().unwrap();
            for l in std::io::BufReader::new(s).lines().map_while(Result::ok) {
                let ask = Box::into_raw(Box::new(l));
                let r = unsafe { *Box::from_raw(SendMessageW(h as _, ASK, 0, ask as isize) as *mut String) };
                if write!(w, "{r}\n").is_err() { break }
            }
        }
    });
}
pub fn answer(v: &mut Win, lp: LPARAM) -> LRESULT {
    let c = unsafe { *Box::from_raw(lp as *mut String) };
    v.drain();
    match c.split_once(' ') {
        Some(("shot", p)) => { v.a.step(0.016); v.a.draw(&mut v.c, &mut v.t); v.c.save(p) }
        // Repaints only the moving parts over a finished picture and counts the pixels that differ from a whole new one.
        Some(("seam", f)) => {
            for _ in 0..200 { v.a.step(0.016); }
            v.a.partial = false; v.a.draw(&mut v.c, &mut v.t);
            v.a.step(0.016);
            v.a.partial = true;
            for r in v.a.spots() { v.c.damage(Some(r)); v.a.draw(&mut v.c, &mut v.t) }
            v.c.damage(None); v.a.partial = false;
            v.c.save(&format!("{f}-part.bmp"));
            v.a.draw(&mut v.c, &mut v.t);
            v.c.save(&format!("{f}-whole.bmp"));
            let t = Instant::now();
            for _ in 0..100 { v.a.draw(&mut v.c, &mut v.t) }
            let whole = t.elapsed().as_secs_f64() * 10.0;
            let t = Instant::now();
            v.a.partial = true;
            for _ in 0..100 { for r in v.a.spots() { v.c.damage(Some(r)); v.a.draw(&mut v.c, &mut v.t) } }
            v.c.damage(None); v.a.partial = false;
            return Box::into_raw(Box::new(format!("whole={whole:.3}\nmoving={:.3}\n", t.elapsed().as_secs_f64() * 10.0))) as LRESULT;
        }
        _ if c == "quit" => { v.a.quit = true; unsafe { PostMessageW(v.h, WAKE, 0, 0); } }
        _ if c == "state" => {}
        _ => v.a.act(&c),
    }
    v.after();
    Box::into_raw(Box::new(v.a.dump())) as LRESULT
}

/// A 50 Hz tone for twelve seconds, at 0.0004 of full scale: far too quiet to hear, plain to measure.
pub fn tone() {
    use windows::Win32::{Media::Audio::*, System::Com::*};
    let go = || -> windows::core::Result<()> { unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let c: IAudioClient = e.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
        let f = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: 48000, nAvgBytesPerSec: 384000, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 1_000_000, 0, &f, None)?;
        let (r, n): (IAudioRenderClient, u32) = (c.GetService()?, c.GetBufferSize()?);
        c.Start()?;
        let (mut t, t0) = (0f64, Instant::now());
        while t0.elapsed().as_secs() < 12 {
            let k = n - c.GetCurrentPadding()?;
            if k > 0 {
                let b = std::slice::from_raw_parts_mut(r.GetBuffer(k)? as *mut f32, k as usize * 2);
                for p in b.chunks_exact_mut(2) { let v = (t * std::f64::consts::TAU * 50.0 / 48000.0).sin() as f32 * 0.0004; p.fill(v); t += 1.0 }
                r.ReleaseBuffer(k, 0)?;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Ok(())
    } };
    let _ = go();
}
/// Puts a very quiet tone through the whole booster, from another program and back out, and measures what comes out.
pub fn bass() -> String {
    use windows::Win32::System::Com::*;
    use std::sync::atomic::Ordering::Relaxed;
    let mut out = String::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut c = std::process::Command::new(std::env::current_exe().unwrap()).env("HUM_TONE", "1").env_remove("HUM_BASS").spawn().unwrap();
        crate::bass::PID.store(c.id(), Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(500));
        let heard = |pid: u32, ms: u64| -> (f32, f32, usize) {
            let (a, t, _) = crate::bass::listen(pid, 48000).unwrap();
            a.Start().unwrap();
            let (t0, mut v) = (Instant::now(), Vec::<f32>::new());
            while t0.elapsed().as_millis() < ms as u128 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                while t.GetNextPacketSize().unwrap() > 0 { let (mut p, mut n, mut f) = (std::ptr::null_mut(), 0, 0); t.GetBuffer(&mut p, &mut n, &mut f, None, None).unwrap(); v.extend(std::slice::from_raw_parts(p as *const f32, n as usize * 2).iter().step_by(2)); t.ReleaseBuffer(n).unwrap(); }
            }
            let _: Result<(), ()> = a.Stop().map_err(|_| ());
            let v = &v[v.len() / 4..];
            // Jumps between neighbouring samples give away gaps and clicks: a clean 50 Hz tone has none.
            let peak = v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            let step = v.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max) / (peak * 0.0065).max(1e-9);
            (peak, step, v.len())
        };
        let me = std::process::id();
        let (dry, s, _) = heard(c.id(), 500);
        out += &format!("the tone by itself: {dry:.6}, roughest step {s:.1}\n");
        for (l, k) in [(100, 1), (100, 2), (40, 0)] {
            crate::bass::set(l, k);
            std::thread::sleep(std::time::Duration::from_millis(900));
            let ((wet, s, n), (left, _, _)) = (heard(me, 700), heard(c.id(), 150));
            out += &format!("level {l} {}: {wet:.6}, {:+.1} dB, roughest step {s:.1}, {n} samples; the player itself is at {:.4} of before\n", crate::bass::STYLES[k as usize], 20.0 * (wet / dry).log10(), left / dry);
        }
        crate::bass::set(0, 1);
        std::thread::sleep(std::time::Duration::from_millis(600));
        let ((back, s, _), (me_, _, _)) = (heard(c.id(), 400), heard(me, 200));
        out += &format!("off again: the player is at {:.3} of before, roughest step {s:.1}, Hum itself plays {me_:.6}; left turned down: {}\n", back / dry, store::path("hushed").exists());
        let _ = c.kill();
    }
    out
}
