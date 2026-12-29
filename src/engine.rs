//! Drives Soloist, Spotify's official headless player, over its local WebSocket.
use crate::{post, store::{self, Kind, Row}, Ev};
use serde_json::{json, Value};
use std::{io::{Read, Write}, net::{TcpListener, TcpStream}, os::windows::{io::AsRawHandle, process::CommandExt}, path::PathBuf,
    process::{Command, Stdio}, sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc, Condvar, Mutex}, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::CloseHandle, System::{JobObjects::*, Threading::*}};

pub const DEVICE: &str = "Hum";
const URL: &str = "https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip";
const NO_WINDOW: u32 = 0x0800_0000;
static LOGGED_IN: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Shared { want: bool, job: usize, sock: Option<TcpStream>, pid_kill: Option<std::process::Child> }
#[derive(Clone)]
pub struct Engine(Arc<(Mutex<Shared>, Condvar)>);

fn dir() -> PathBuf { store::root().join("engine") }
fn exe() -> PathBuf { dir().join("soloist.exe") }

impl Engine {
    pub fn new() -> Self {
        let e = Engine(Arc::new((Mutex::new(Shared::default()), Condvar::new())));
        let t = e.clone();
        std::thread::Builder::new().stack_size(256 << 10).spawn(move || t.run()).unwrap();
        e
    }
    pub fn start(&self) {
        #[cfg(feature = "dev")]
        if std::env::var_os("HUM_DEMO").is_some() || std::env::var_os("HUM_MUTE").is_some() { return }
        let mut s = self.0 .0.lock().unwrap(); if !s.want { s.want = true; self.0 .1.notify_all() } }
    pub fn stop(&self) {
        let mut s = self.0 .0.lock().unwrap();
        s.want = false;
        s.sock = None;
        if s.pid_kill.is_some() { crate::bass::release() }
        crate::bass::PID.store(0, Relaxed);
        if let Some(c) = s.pid_kill.as_mut() { let _ = c.kill(); }
    }

    /// Soloist keeps its start-up memory resident for good. Windows can have the untouched part back;
    /// anything still needed returns on first use without a trip to disk.
    pub fn tidy(&self) {
        let job = self.0 .0.lock().unwrap().job;
        if job == 0 { return }
        unsafe {
            let mut list = [0usize; 34]; // two u32 counts, then process ids
            if QueryInformationJobObject(job as _, JobObjectBasicProcessIdList, list.as_mut_ptr() as _, std::mem::size_of_val(&list) as u32, std::ptr::null_mut()) == 0 { return }
            for &pid in &list[1..1 + (list[0] >> 32).min(33)] {
                let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
                if !h.is_null() { SetProcessWorkingSetSize(h, usize::MAX, usize::MAX); CloseHandle(h); }
            }
        }
    }

    pub fn send(&self, mut v: Value) -> bool {
        v["type"] = "command".into();
        let mut s = self.0 .0.lock().unwrap();
        match s.sock.as_mut() { Some(k) => write_frame(k, 1, v.to_string().as_bytes()).is_ok(), None => false }
    }
    pub fn cmd(&self, c: &str) -> bool { self.send(json!({ "command": c })) }

    /// The key goes straight into Soloist's own prompt; Hum never stores it.
    pub fn save_key(key: &str) -> Result<(), String> {
        if !exe().exists() { install()? }
        let mut c = Command::new(exe()).arg("setup-api-key").arg("-D").arg(dir().join("data"))
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(NO_WINDOW).spawn().map_err(|e| e.to_string())?;
        if let Some(mut i) = c.stdin.take() { let _ = i.write_all(format!("{}\n", key.trim()).as_bytes()); }
        match c.wait() { Ok(s) if s.success() => Ok(()), _ => Err("Soloist didn't accept that key. Copy it again and retry.".into()) }
    }

    fn run(&self) {
        let job = unsafe {
            let j = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let mut i: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(j, JobObjectExtendedLimitInformation, &i as *const _ as _, std::mem::size_of_val(&i) as u32);
            j
        };
        self.0 .0.lock().unwrap().job = job as usize;
        crate::bass::JOB.store(job as usize, Relaxed);
        let mut wait = 1;
        loop {
            { let mut s = self.0 .0.lock().unwrap(); while !s.want { s = self.0 .1.wait(s).unwrap(); } }
            let began = Instant::now();
            let r = self.session(job);
            {
                let mut s = self.0 .0.lock().unwrap();
                s.sock = None;
                crate::bass::PID.store(0, Relaxed);
                let code = s.pid_kill.take().and_then(|mut c| { let _ = c.kill(); c.wait().ok() }).and_then(|c| c.code());
                drop(s);
                post(Ev::Engine(false));
                if code == Some(10) || !exe().exists() {
                    // Spotify expires each build after 90 days, so fetch the current one from the same place.
                    post(Ev::Note("Updating the audio engine…".into()));
                    match install() { Ok(()) => { post(Ev::Note(String::new())); continue } Err(e) => post(Ev::Note(e)) }
                }
            }
            if let Err(e) = r { if self.0 .0.lock().unwrap().want { post(Ev::Note(e)) } }
            let s = self.0 .0.lock().unwrap();
            // Stopped on purpose is not a failure, so there's nothing to wait out next time.
            wait = if !s.want || began.elapsed() > Duration::from_secs(60) { 1 } else { (wait * 2).min(60) };
            if s.want { let _ = self.0 .1.wait_timeout(s, Duration::from_secs(wait)); }
        }
    }

    fn session(&self, job: *mut std::ffi::c_void) -> Result<(), String> {
        let fail = |_| "The audio engine didn't start.".to_string();
        let port = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
        let set = store::Settings::load();
        let child = Command::new(exe()).args(["-n", DEVICE, "-w", &format!("127.0.0.1:{port}"), "-z", "500", "-i", &set.num("volume", 60).to_string()])
            .args(["--integrator-name", "Hum"]).args(match set.get("loudness") { "" => vec![], l => vec!["--volume-normalization", l] }).args(match set.get("speaker") { "" => vec![], s => vec!["-d", s] })
            .arg("-D").arg(dir().join("data")).arg("-C").arg(dir().join("cache"))
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(NO_WINDOW).spawn().map_err(fail)?;
        unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as _); }
        crate::bass::PID.store(child.id(), Relaxed);
        crate::bass::wake();
        self.0 .0.lock().unwrap().pid_kill = Some(child);
        let t0 = Instant::now();
        let mut sock = loop {
            if let Ok(s) = TcpStream::connect(("127.0.0.1", port)) { break s }
            let mut s = self.0 .0.lock().unwrap();
            let dead = s.pid_kill.as_mut().is_none_or(|c| !matches!(c.try_wait(), Ok(None)));
            if dead || !s.want || t0.elapsed() > Duration::from_secs(15) { return Err("The audio engine stopped before it was ready.".into()) }
            drop(s);
            std::thread::sleep(Duration::from_millis(15));
        };
        let _ = sock.set_nodelay(true);
        write!(sock, "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: aHVtLWxvY2FsLXBsYXllcg==\r\nSec-WebSocket-Version: 13\r\n\r\n").map_err(|e| e.to_string())?;
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 { sock.read_exact(&mut b).map_err(|e| e.to_string())?; head.push(b[0]); }
        if !head.starts_with(b"HTTP/1.1 101") { return Err("The audio engine refused the connection.".into()) }
        self.0 .0.lock().unwrap().sock = sock.try_clone().ok();
        post(Ev::Engine(true));
        let mut msg = Vec::new();
        loop {
            let mut h = [0u8; 2];
            if sock.read_exact(&mut h).is_err() { return Ok(()) }
            let mut n = (h[1] & 127) as usize;
            if n == 126 { let mut x = [0; 2]; sock.read_exact(&mut x).map_err(|e| e.to_string())?; n = u16::from_be_bytes(x) as usize }
            else if n == 127 { let mut x = [0; 8]; sock.read_exact(&mut x).map_err(|e| e.to_string())?; n = u64::from_be_bytes(x) as usize }
            if n > 16 << 20 { return Err("The audio engine sent something unreadable.".into()) }
            let at = msg.len();
            msg.resize(at + n, 0);
            if sock.read_exact(&mut msg[at..]).is_err() { return Ok(()) }
            match h[0] & 15 {
                0..=2 if h[0] & 128 != 0 => { if let Ok(v) = serde_json::from_slice(&msg) { event(&v) } msg.clear(); msg.shrink_to(64 << 10) }
                0..=2 => {}
                9 => { let p = msg.split_off(at); let mut s = self.0 .0.lock().unwrap(); if let Some(k) = s.sock.as_mut() { let _ = write_frame(k, 10, &p); } }
                8 => return Ok(()),
                _ => msg.truncate(at),
            }
        }
    }
}

fn write_frame(s: &mut TcpStream, op: u8, d: &[u8]) -> std::io::Result<()> {
    let mut f = vec![0x80 | op];
    if d.len() < 126 { f.push(0x80 | d.len() as u8) } else { f.push(0x80 | 126); f.extend((d.len() as u16).to_be_bytes()) }
    f.extend([0; 4]); // loopback only, so a zero mask is fine
    f.extend(d);
    s.write_all(&f)
}

pub fn install() -> Result<(), String> {
    let r = crate::net::Http::new().send("GET", URL, "", &[])?;
    if r.status != 200 { return Err("Couldn't download the audio engine from Spotify.".into()) }
    let _ = std::fs::create_dir_all(dir());
    let zip = dir().join("soloist.zip");
    std::fs::write(&zip, r.body).map_err(|e| e.to_string())?;
    let ok = Command::new("C:\\Windows\\System32\\tar.exe").arg("-xf").arg(&zip).arg("-C").arg(dir()).creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success());
    let _ = std::fs::remove_file(zip);
    if ok && exe().exists() { Ok(()) } else { Err("Couldn't unpack the audio engine.".into()) }
}

pub fn item(e: &Value) -> Row {
    let d = &e["decorations"];
    let name = |v: &Value| v["decorations"]["identity"]["name"].as_str().unwrap_or("").to_string();
    let cover = d["visual_identity"]["cover"].as_array();
    let img: String = ["small", "default", "large", "xlarge"].iter().zip([64, 300, 640, 1000]).filter_map(|(n, w)| Some(format!("{w}={}", cover?.iter().find(|i| i["size"] == *n)?["url"].as_str()?))).collect::<Vec<_>>().join(" ");
    let creators: Vec<&str> = d["creators"].as_array().into_iter().flatten().filter(|c| !name(&c["entity"]).is_empty()).filter_map(|c| c["entity"]["uri"].as_str()).collect();
    let album = d["parent"]["entity"]["uri"].as_str().unwrap_or("").to_string();
    let by: Vec<String> = d["creators"].as_array().map(|a| a.iter().map(|c| name(&c["entity"])).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    let by = if by.is_empty() { name(&d["parent"]["entity"]) } else { by.join(", ") };
    let ms = d["playback"]["duration_ms"].as_f64().unwrap_or(0.0) as u32;
    let kind = if e["uri"].as_str().is_some_and(|u| u.contains(":episode:")) { Kind::Episode } else { Kind::Track };
    Row { kind, title: name(e), sub: by, right: crate::ui::clock(ms), uri: e["uri"].as_str().unwrap_or("").into(),
        img, ms, by: creators.join(" "), album }
}

fn event(v: &Value) {
    let pos = |p: &Value| (p["position_ms"].as_f64().unwrap_or(0.0), p["timestamp_ms"].as_f64().unwrap_or(0.0), p["speed"].as_f64().unwrap_or(0.0));
    #[cfg(feature = "dev")]
    if let Some(p) = std::env::var_os("HUM_LOG") {
        use std::io::Write as _;
        let up = v["upcoming"].as_array();
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(p).and_then(|mut f| writeln!(f, "{:.0} {} status={} song={} named={} pos={}/{} shuffle={} repeat={} up={:?} first={} source={} err={}", crate::api::now() % 1e7, v["type"], v["status"], v["item"]["uri"],
            v["item"]["decorations"]["identity"]["name"].is_string(), v["position"]["position_ms"], v["position"]["speed"], v["options"]["shuffle"], v["options"]["repeat"], up.map(|u| u.len()), v["upcoming"][0]["item"]["uri"], v["upcoming"][0]["source"], v["message"]));
    }
    match v["type"].as_str().unwrap_or("") {
        "auth_state" => {
            let yes = v["logged_in"] == true;
            LOGGED_IN.store(yes, Relaxed);
            if yes { return post(Ev::Paired(true)) }
            // Restoring a saved session takes a moment, so only a lasting "no" means it needs pairing again.
            std::thread::spawn(|| { std::thread::sleep(Duration::from_secs(8)); if !LOGGED_IN.load(Relaxed) { post(Ev::Paired(false)) } });
        }
        "playback_state" => {
            post(Ev::Status(v["status"].as_str().unwrap_or("").into()));
            if v["item"].is_object() { post(Ev::Track(item(&v["item"]))) }
            if v["status"] != "idle" { post(Ev::Position(pos(&v["position"]))) }
            if let Some(n) = v["volume"].as_f64() { post(Ev::Volume(n as f32 / 100.0)) }
            if let Some(q) = v["audio_quality"]["tier"].as_str() { post(Ev::Quality(q.into())) }
            post(Ev::Options(v["options"]["shuffle"] == true, v["options"]["repeat"].as_str().unwrap_or("off").into()));
            if let Some(c) = v["context"]["uri"].as_str() { post(Ev::Context(c.into())) }
        }
        "position_sync" => post(Ev::Position(pos(&v["position"]))),
        "track_changed" => if v["item"].is_object() { post(Ev::Track(item(&v["item"]))) },
        "playback_changed" => post(Ev::Status(v["status"].as_str().unwrap_or("").into())),
        "volume_changed" => post(Ev::Volume(v["volume"].as_f64().unwrap_or(0.0) as f32 / 100.0)),
        "options_changed" => post(Ev::Options(v["options"]["shuffle"] == true, v["options"]["repeat"].as_str().unwrap_or("off").into())),
        "context_changed" => post(Ev::Context(v["context"]["uri"].as_str().unwrap_or("").into())),
        "queue_changed" => post(Ev::Queue(v["upcoming"].as_array().map(|a| a.iter().map(|q| item(&q["item"])).collect()).unwrap_or_default())),
        "error" => post(Ev::Note(v["message"].as_str().unwrap_or("").into())),
        _ => {}
    }
}
