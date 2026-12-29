//! The bass booster. Spotify's player has no equaliser, so while the booster is on its own sound is turned
//! down to a thousandth, picked up again in full precision, worked on here and played instead. Off, nothing
//! of this runs and the player is heard directly.
use crate::store;
use std::{collections::VecDeque, f32::consts::TAU, sync::{atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed}, mpsc}, time::{Duration, Instant}};
use windows::Win32::{Media::Audio::*, System::{Com::{StructuredStorage::*, *}, JobObjects::*, Threading::*, Variant::*}};
use windows_core::{implement, w, Interface, Ref, Result, HRESULT};

pub const STYLES: [&str; 3] = ["Warm", "Deep", "Insane"];
static LEVEL: AtomicU32 = AtomicU32::new(0);
static STYLE: AtomicU32 = AtomicU32::new(1);
/// The player's process and the job all its processes belong to.
pub static PID: AtomicU32 = AtomicU32::new(0);
pub static JOB: AtomicUsize = AtomicUsize::new(0);
static RUNS: AtomicBool = AtomicBool::new(false);
static BEAT: AtomicU32 = AtomicU32::new(0);
/// How far the player is turned down while the booster speaks for it.
const HUSH: f32 = 0.001;
const MARK: &str = "hushed";

/// `level` from 0, which is off, to 100.
pub fn set(level: u32, style: u32) {
    LEVEL.store(level.min(100), Relaxed);
    STYLE.store(style.min(2), Relaxed);
    wake();
}
/// Windows remembers how loud a program was, so if Hum was cut off with the player turned down, that has to be put right.
pub fn wake() {
    if (LEVEL.load(Relaxed) > 0 || store::path(MARK).exists()) && !RUNS.swap(true, Relaxed) {
        let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(|| { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); while watch() {} } RUNS.store(false, Relaxed); });
    }
}
/// How hard the bass is hitting right now, 0 to 1, for the picture.
pub fn beat() -> f32 { f32::from_bits(BEAT.load(Relaxed)) }
/// Gives the player its own voice back, before it is closed.
pub fn release() { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); if store::path(MARK).exists() { if let Ok(d) = output() { if loudness(&d, 1.0) { let _ = std::fs::remove_file(store::path(MARK)); } } } } }

/// Speakers picked by hand, or none to follow Windows.
static SPEAKER: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
pub fn speaker(id: &str) { *SPEAKER.lock().unwrap() = id.into() }
unsafe fn output() -> Result<IMMDevice> {
    let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let id = SPEAKER.lock().unwrap().clone();
    if !id.is_empty() { if let Ok(d) = e.GetDevice(&windows_core::HSTRING::from(id)) { if d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE) { return Ok(d) } } }
    e.GetDefaultAudioEndpoint(eRender, eConsole)
}
/// Everything that can play, by address and name.
pub fn speakers() -> Vec<(String, String)> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let go = || -> Result<Vec<(String, String)>> {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let l = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let key = windows::Win32::Foundation::PROPERTYKEY { fmtid: windows_core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
            Ok((0..l.GetCount()?).filter_map(|i| { let d = l.Item(i).ok()?; let n = d.OpenPropertyStore(STGM_READ).ok()?.GetValue(&key).ok()?.to_string(); Some((name(&d), n)) }).collect())
        };
        go().unwrap_or_default()
    }
}
unsafe fn name(d: &IMMDevice) -> String { d.GetId().ok().map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default() }
unsafe fn family() -> Vec<u32> {
    let mut v = vec![PID.load(Relaxed)];
    let mut l = [0usize; 34];
    if QueryInformationJobObject(Some(windows::Win32::Foundation::HANDLE(JOB.load(Relaxed) as _)), JobObjectBasicProcessIdList, l.as_mut_ptr() as _, std::mem::size_of_val(&l) as u32, None).is_ok() { v.extend(l[1..1 + (l[0] >> 32).min(33)].iter().map(|p| *p as u32)) }
    v
}
unsafe fn voices(d: &IMMDevice) -> Vec<ISimpleAudioVolume> {
    let go = || -> Result<Vec<ISimpleAudioVolume>> {
        let (m, own): (IAudioSessionManager2, _) = (d.Activate(CLSCTX_ALL, None)?, family());
        let l = m.GetSessionEnumerator()?;
        Ok((0..l.GetCount()?).filter_map(|i| { let s: IAudioSessionControl2 = l.GetSession(i).ok()?.cast().ok()?; let p = s.GetProcessId().ok()?; (p != 0 && own.contains(&p)).then(|| s.cast().ok())? }).collect())
    };
    if PID.load(Relaxed) == 0 { return vec![] }
    go().unwrap_or_default()
}
unsafe fn loudness(d: &IMMDevice, to: f32) -> bool { let v = voices(d); for s in &v { let _ = s.SetMasterVolume(to, std::ptr::null()); } !v.is_empty() }

/// Waits for the player to make sound, then stands in for it. False once there is nothing left to do.
unsafe fn watch() -> bool {
    let on = LEVEL.load(Relaxed) > 0;
    let Ok(d) = output() else { std::thread::sleep(Duration::from_secs(2)); return on };
    if !on {
        if loudness(&d, 1.0) { let _ = std::fs::remove_file(store::path(MARK)); }
        if !store::path(MARK).exists() { return false }
    } else if !voices(&d).is_empty() {
        let _ = stand_in(&d);
        BEAT.store(0, Relaxed);
    }
    std::thread::sleep(Duration::from_millis(if PID.load(Relaxed) == 0 { 1000 } else { 120 }));
    true
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(mpsc::Sender<()>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl { fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> { let _ = self.0.send(()); Ok(()) } }

/// The sound of one process and all it started, whatever its volume, before anything else is mixed in.
pub unsafe fn listen(pid: u32, rate: u32) -> Result<(IAudioClient, IAudioCaptureClient, windows::Win32::Foundation::HANDLE)> {
    let mut p = AUDIOCLIENT_ACTIVATION_PARAMS { ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 { ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } } };
    let mut v: PROPVARIANT = std::mem::zeroed();
    { let r = &mut *v.Anonymous.Anonymous; r.vt = VT_BLOB; r.Anonymous.blob = BLOB { cbSize: std::mem::size_of_val(&p) as u32, pBlobData: &mut p as *mut _ as _ }; }
    let (tx, rx) = mpsc::channel();
    let h: IActivateAudioInterfaceCompletionHandler = Done(tx).into();
    let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&v), &h);
    // The settings live on this stack, not on the heap the variant would free.
    std::mem::forget(v);
    let op = op?;
    let _ = rx.recv_timeout(Duration::from_secs(5));
    let (mut hr, mut un) = (HRESULT(0), None);
    op.GetActivateResult(&mut hr, &mut un)?;
    hr.ok()?;
    let c: IAudioClient = un.ok_or(windows_core::Error::empty())?.cast()?;
    c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 200_000, 0, &format(rate), None)?;
    let e = CreateEventW(None, false, false, None)?;
    c.SetEventHandle(e)?;
    Ok((c.clone(), c.GetService()?, e))
}
fn format(rate: u32) -> WAVEFORMATEX { WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: rate, nAvgBytesPerSec: rate * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 } }

unsafe fn stand_in(d: &IMMDevice) -> Result<()> {
    let (pid, id) = (PID.load(Relaxed), name(d));
    let out: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
    let mix = out.GetMixFormat()?;
    let rate = (*mix).nSamplesPerSec;
    CoTaskMemFree(Some(mix as _));
    out.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 1_200_000, 0, &format(rate), None)?;
    let (room, play): (u32, IAudioRenderClient) = (out.GetBufferSize()?, out.GetService()?);
    let (ear, take, ready) = listen(pid, rate)?;
    let mut task = 0;
    let _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task);
    store::save(MARK, b"1");
    let mut own = voices(d);
    for v in &own { v.SetMasterVolume(HUSH, std::ptr::null())?; }
    std::thread::sleep(Duration::from_millis(25));
    ear.Start()?;
    let mut fx = Bass::new(rate as f32);
    let mut wait: VecDeque<f32> = VecDeque::with_capacity(rate as usize / 2);
    let want = rate as usize / 1000 * 30 * 2;
    let (mut going, mut gain, mut heard, mut looked, mut checked) = (false, 0.0f32, Instant::now(), Instant::now(), Instant::now());
    let mut now = HUSH;
    let r: Result<()> = (|| loop {
        let _ = WaitForSingleObject(ready, if going { 40 } else { 400 });
        let on = LEVEL.load(Relaxed) > 0;
        if PID.load(Relaxed) != pid { return Ok(()) }
        // Turned up from outside, the sound here would come out a thousandfold: so this is watched all the time.
        if checked.elapsed() > Duration::from_millis(18) {
            checked = Instant::now();
            for v in &own { let g = v.GetMasterVolume()?; if (g - now).abs() > 1e-5 { now = now.max(g); gain = 0.0; } }
            if (now - HUSH).abs() > 1e-5 { for v in &own { v.SetMasterVolume(HUSH, std::ptr::null())?; } now = HUSH; wait.clear(); std::thread::sleep(Duration::from_millis(30)); while take.GetNextPacketSize()? > 0 { let (mut p, mut n, mut f) = (std::ptr::null_mut(), 0, 0); take.GetBuffer(&mut p, &mut n, &mut f, None, None)?; take.ReleaseBuffer(n)?; } }
        }
        if looked.elapsed() > Duration::from_secs(1) {
            looked = Instant::now();
            if name(&output()?) != id { return Ok(()) }
            let v = voices(d);
            if v.len() != own.len() { for x in &v { x.SetMasterVolume(HUSH, std::ptr::null())?; } own = v; }
            if own.is_empty() { return Ok(()) }
        }
        while take.GetNextPacketSize()? > 0 {
            let (mut p, mut n, mut f) = (std::ptr::null_mut(), 0, 0);
            take.GetBuffer(&mut p, &mut n, &mut f, None, None)?;
            let quiet = f & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            if !quiet {
                let s = std::slice::from_raw_parts(p as *const f32, n as usize * 2);
                let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs())) / HUSH;
                if peak > 1e-5 { heard = Instant::now() }
                // Music never gets past full scale. If it seems to, the volume was moved this very moment.
                let safe = peak < 1.6;
                if !safe { gain = 0.0; checked -= Duration::from_secs(1) }
                fx.tune(LEVEL.load(Relaxed) as f32 / 100.0, STYLE.load(Relaxed) as usize);
                for q in s.chunks_exact(2) {
                    let (l, r) = if safe { fx.run(q[0] / HUSH, q[1] / HUSH) } else { (0.0, 0.0) };
                    gain += ((on && safe) as u8 as f32 - gain) * 0.002;
                    wait.push_back(l * gain);
                    wait.push_back(r * gain);
                }
            } else if going { for _ in 0..n * 2 { wait.push_back(0.0) } }
            take.ReleaseBuffer(n)?;
        }
        BEAT.store(fx.beat.min(1.0).to_bits(), Relaxed);
        if !on && gain < 0.01 { return Ok(()) }
        // Far behind, as after the PC was busy: drops what's too much instead of lagging for good.
        if wait.len() > want * 5 { let n = (wait.len() - want) & !1; wait.drain(..n); gain = 0.0 }
        if !going && wait.len() >= want { out.Start()?; going = true }
        if going {
            let n = (room - out.GetCurrentPadding()?).min(wait.len() as u32 / 2);
            if n > 0 {
                let b = std::slice::from_raw_parts_mut(play.GetBuffer(n)? as *mut f32, n as usize * 2);
                for (o, i) in b.iter_mut().zip(wait.drain(..n as usize * 2)) { *o = i }
                play.ReleaseBuffer(n, 0)?;
            }
            // Paused for a while: everything stops until there is sound again.
            if heard.elapsed() > Duration::from_secs(3) && out.GetCurrentPadding()? == 0 { out.Stop()?; going = false; wait.clear() }
        }
    })();
    let _ = out.Stop();
    let _ = ear.Stop();
    // Only given its voice back when the booster was turned off. Otherwise it goes on in a moment.
    if LEVEL.load(Relaxed) == 0 { for v in &own { let _ = v.SetMasterVolume(1.0, std::ptr::null()); } let _ = std::fs::remove_file(store::path(MARK)); }
    let _ = windows::Win32::Foundation::CloseHandle(ready);
    r
}

// ---- the sound itself ---------------------------------------------------------------------------

/// A second-order filter in the form that stays exact at low frequencies.
#[derive(Clone, Copy, Default)]
struct Two { b: [f32; 3], a: [f32; 2], z: [f32; 2] }
impl Two {
    fn shape(&mut self, kind: u8, f: f32, q: f32, db: f32, sr: f32) {
        let (s, c) = (TAU as f64 * f as f64 / sr as f64).sin_cos();
        let (al, g) = (s / (2.0 * q as f64), 10f64.powf(db as f64 / 40.0));
        let (b, a) = match kind {
            0 => ([(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al]),
            1 => ([(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al]),
            _ => ([1.0 + al * g, -2.0 * c, 1.0 - al * g], [1.0 + al / g, -2.0 * c, 1.0 - al / g]),
        };
        self.b = b.map(|v| (v / a[0]) as f32);
        self.a = [(a[1] / a[0]) as f32, (a[2] / a[0]) as f32];
    }
    #[inline(always)]
    fn go(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1] + 1e-20;
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Looks a few milliseconds ahead and has already turned down by the time a peak arrives, so nothing ever clips.
struct Limit { line: Vec<[f32; 2]>, at: usize, low: VecDeque<(usize, f32)>, n: usize, env: f32, avg: Vec<f32>, sum: f64, back: f32, top: f32 }
impl Limit {
    fn new(sr: f32, top: f32, back: f32) -> Self { let n = (sr * 0.005) as usize; Limit { line: vec![[0.0; 2]; n], at: 0, low: VecDeque::with_capacity(n + 2), n: 0, env: 1.0, avg: vec![1.0; n], sum: n as f64, back: 1.0 - (-1.0 / (back * sr)).exp(), top } }
    #[inline(always)]
    fn go(&mut self, x: [f32; 2]) -> [f32; 2] {
        let len = self.line.len();
        let need = (self.top / x[0].abs().max(x[1].abs()).max(1e-9)).min(1.0);
        while self.low.back().is_some_and(|b| b.1 >= need) { self.low.pop_back(); }
        self.low.push_back((self.n, need));
        while self.low.front().is_some_and(|f| f.0 + len < self.n) { self.low.pop_front(); }
        let held = self.low.front().map_or(1.0, |f| f.1);
        self.env = if held < self.env { held } else { self.env + (held - self.env) * self.back };
        self.sum += self.env as f64 - self.avg[self.at] as f64;
        self.avg[self.at] = self.env;
        let g = (self.sum / len as f64) as f32;
        let o = std::mem::replace(&mut self.line[self.at], x);
        self.at = (self.at + 1) % len;
        self.n += 1;
        if self.n % 65536 == 0 { self.sum = self.avg.iter().map(|v| *v as f64).sum() }
        [(o[0] * g).clamp(-self.top, self.top), (o[1] * g).clamp(-self.top, self.top)]
    }
}

/// What makes each style: where the bass ends, how much louder, the deep note it leans on and by how much,
/// how much punch, and how many overtones for speakers too small to play the lowest notes.
const KINDS: [[f32; 6]; 3] = [[150.0, 9.0, 85.0, 3.0, 0.25, 0.30], [105.0, 13.0, 42.0, 6.0, 0.35, 0.22], [125.0, 18.0, 52.0, 6.0, 0.7, 0.34]];

pub struct Bass { sr: f32, kind: usize, to: f32, amount: f32, split: [[Two; 4]; 2], lean: [Two; 2], over: [[Two; 2]; 2], late: Vec<[f32; 2]>, at: usize, fast: f32, slow: f32, low: Limit, all: Limit, gains: [f32; 3], pub beat: f32, tick: u32 }
impl Bass {
    pub fn new(sr: f32) -> Self {
        let low = Limit::new(sr, 0.92, 0.09);
        let n = low.line.len();
        let mut b = Bass { sr, kind: 9, to: 0.0, amount: 0.0, split: Default::default(), lean: Default::default(), over: Default::default(), late: vec![[0.0; 2]; n], at: 0, fast: 0.0, slow: 0.0, low, all: Limit::new(sr, 0.97, 0.12), gains: [1.0, 0.0, 0.0], beat: 0.0, tick: 0 };
        b.tune(0.0, 1);
        b
    }
    pub fn tune(&mut self, level: f32, kind: usize) {
        self.to = level;
        if kind == self.kind { return }
        self.kind = kind;
        let k = KINDS[kind];
        for c in 0..2 {
            for i in 0..2 { self.split[c][i].shape(0, k[0], 0.7071, 0.0, self.sr); self.split[c][i + 2].shape(1, k[0], 0.7071, 0.0, self.sr) }
            self.over[c][0].shape(1, k[0] * 0.8, 0.7071, 0.0, self.sr);
            self.over[c][1].shape(0, 420.0, 0.7071, 0.0, self.sr);
        }
        self.tick = 0;
    }
    #[inline(always)]
    pub fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        // Sixty-four samples at a time is often enough for a hand on a slider.
        if self.tick % 64 == 0 {
            self.amount += (self.to - self.amount) * 0.03;
            if (self.to - self.amount).abs() < 0.0005 { self.amount = self.to }
            let (k, a) = (KINDS[self.kind], self.amount);
            self.gains = [10f32.powf(k[1] * a / 20.0), k[4] * a, k[5] * a];
            for c in 0..2 { self.lean[c].shape(2, k[2], 0.9, k[3] * a, self.sr) }
        }
        self.tick = self.tick.wrapping_add(1);
        let [g, punch, tones] = self.gains;
        let (mut lo, mut hi) = ([l, r], [l, r]);
        for c in 0..2 { let [a, b, d, e] = &mut self.split[c]; lo[c] = b.go(a.go(lo[c])); hi[c] = e.go(d.go(hi[c])) }
        // The deepest notes have no direction. Shared by both speakers they hit harder.
        let mid = (lo[0] + lo[1]) * 0.5;
        let wide = 1.0 - 0.7 * self.amount;
        let peak = lo[0].abs().max(lo[1].abs());
        self.fast += (peak - self.fast) * if peak > self.fast { 0.02 } else { 0.0005 };
        self.slow += (peak - self.slow) * if peak > self.slow { 0.0008 } else { 0.00013 };
        // A kick rises faster than the average: that rise is where the extra goes.
        let hit = (self.fast / (self.slow + 1e-5) - 1.0).clamp(0.0, 1.0);
        let up = g * (1.0 + punch * hit);
        self.beat += (((self.fast * up) * 1.5).min(1.0) - self.beat) * 0.002;
        let norm = 1.0 / (self.slow * 1.6 + 1e-5);
        let mut out = [0.0; 2];
        let mut add = [0.0; 2];
        for c in 0..2 {
            let b = self.lean[c].go(mid + (lo[c] - mid) * wide);
            let t = (b * norm).clamp(-3.0, 3.0);
            let t = t / (1.0 + t.abs());
            let [rough, smooth] = &mut self.over[c];
            add[c] = smooth.go(rough.go(t + 0.5 * t * t)) * self.slow * tones * g * 1.8;
            out[c] = b * up;
        }
        let low = self.low.go(out);
        let hi = [hi[0] + add[0], hi[1] + add[1]];
        let hi = std::mem::replace(&mut self.late[self.at], hi);
        self.at = (self.at + 1) % self.late.len();
        let o = self.all.go([low[0] + hi[0], low[1] + hi[1]]);
        (o[0], o[1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// How much louder a steady tone comes out, in decibels.
    fn gain(f: f32, loud: f32, level: f32, kind: usize) -> f32 {
        let mut b = Bass::new(48000.0);
        b.tune(level, kind);
        let (mut s, mut c) = (0f64, 0f64);
        for i in 0..96000 {
            let p = TAU as f64 * f as f64 * i as f64 / 48000.0;
            let x = p.sin() as f32 * loud;
            let y = b.run(x, x).0 as f64;
            if i >= 48000 { s += y * p.sin(); c += y * p.cos() }
        }
        (20.0 * ((s * s + c * c).sqrt() / 24000.0 / loud as f64).log10()) as f32
    }

    #[test]
    fn off_changes_nothing_and_on_lifts_only_the_bass() {
        for f in [30.0, 60.0, 110.0, 250.0, 1000.0, 9000.0] { let g = gain(f, 0.1, 0.0, 1); assert!(g.abs() < 0.2, "{f} Hz moved by {g} dB while off") }
        for (k, least) in [(0, 9.0), (1, 14.0), (2, 19.0)] {
            let (deep, voice, air) = (gain(50.0, 0.01, 1.0, k), gain(1200.0, 0.01, 1.0, k), gain(9000.0, 0.01, 1.0, k));
            println!("{}: 35 Hz {:+.1}  50 Hz {deep:+.1}  80 Hz {:+.1}  120 Hz {:+.1}  300 Hz {:+.1}  1.2 kHz {voice:+.1}  9 kHz {air:+.1}", STYLES[k], gain(35.0, 0.01, 1.0, k), gain(80.0, 0.01, 1.0, k), gain(120.0, 0.01, 1.0, k), gain(300.0, 0.01, 1.0, k));
            assert!(deep > least, "{} gives only {deep} dB", STYLES[k]);
            assert!(voice.abs() < 0.6 && air.abs() < 0.3, "voices moved: {voice} {air}");
        }
    }

    #[test]
    fn it_never_clips_whatever_comes() {
        for kind in 0..3 {
            let mut b = Bass::new(44100.0);
            b.tune(1.0, kind);
            let (mut x, mut worst, mut seed) = (0.0f32, 0.0f32, 1u32);
            for i in 0..441_000 {
                seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
                let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
                // Kicks at full scale over noise, silence in between, and a sudden wall of sound.
                let t = (i % 22050) as f32 / 44100.0;
                x = match i / 110_250 { 0 => (TAU * (45.0 + 60.0 * (-t * 30.0).exp()) * t).sin() * (-t * 6.0).exp(), 1 => noise, 2 => if i % 9000 < 40 { 1.0 } else { 0.0 }, _ => x.signum() * -1.0 * (((i / 300) % 2) as f32 * 2.0 - 1.0) };
                let (l, r) = b.run(x, x * 0.9);
                assert!(l.is_finite() && r.is_finite());
                worst = worst.max(l.abs()).max(r.abs());
            }
            assert!(worst <= 0.9701, "{worst}");
        }
    }

    #[test]
    fn it_is_light() {
        let mut b = Bass::new(48000.0);
        b.tune(1.0, 2);
        let t = Instant::now();
        let mut s = 0.0;
        for i in 0..480_000 { s += b.run((i as f32 * 0.01).sin() * 0.3, 0.1).0 }
        println!("ten seconds of music take {:.1} ms ({s:.0})", t.elapsed().as_secs_f32() * 1e3);
    }
}
