//! Everything on disk lives beside the exe, in `data/`. Plain line formats keep launch parsing free.
use std::{collections::BTreeMap, fs, path::PathBuf, ptr::{null, null_mut}, sync::{Mutex, OnceLock}};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Liked, Playlist, Album, Artist, Track, Show, Episode, Book, Queue,
    /// Lists Hum puts together itself: songs that belong with an artist, songs by artists new to you, your most played.
    Mix,
    /// Everything played, day by day.
    History }

#[derive(Clone, Debug)]
pub struct Row { pub kind: Kind, pub title: String, pub sub: String, pub right: String, pub uri: String, pub img: String, pub ms: u32,
    /// Where the names lead: one address per artist in `sub`, split by a space, and the album.
    pub by: String, pub album: String }

impl Row {
    pub fn new(kind: Kind, t: &str) -> Row { Row { kind, title: t.into(), sub: String::new(), right: String::new(), uri: String::new(), img: String::new(), ms: 0, by: String::new(), album: String::new() } }
    /// The row a saved context stands for: the list the music came from.
    pub fn of(uri: &str) -> Option<Row> {
        let kind = match uri.split(':').nth(1) { _ if uri == "liked" => Kind::Liked, _ if uri.starts_with("mix:") => Kind::Mix, Some("playlist") => Kind::Playlist, Some("album") => Kind::Album, Some("artist") => Kind::Artist, Some("show") => Kind::Show, Some("episode") => Kind::Episode, Some("audiobook") => Kind::Book, Some("track") => Kind::Track, _ => return None };
        Some(Row { uri: uri.into(), ..Row::new(kind, "") })
    }
    /// Songs in a fixed set that can be read, so it can be shuffled, repeated and gone on with.
    pub fn listed(&self) -> bool { matches!(self.kind, Kind::Liked | Kind::Playlist | Kind::Album | Kind::Mix) }
    pub fn id(&self) -> &str { self.uri.rsplit(':').next().unwrap_or("") }
}

pub fn root() -> &'static PathBuf {
    static R: OnceLock<PathBuf> = OnceLock::new();
    #[cfg(feature = "dev")]
    if let Some(p) = std::env::var_os("HUM_ROOT") { return R.get_or_init(|| p.into()) }
    R.get_or_init(|| std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default())
}
pub fn path(name: &str) -> PathBuf {
    // Tests may look things up with the real sign-in while keeping everything else to themselves.
    #[cfg(feature = "dev")]
    if let ("session", Some(p)) = (name, std::env::var_os("HUM_SESSION")) { return p.into() }
    root().join("data").join(name) }

pub fn save(name: &str, data: &[u8]) { write(name, data, false) }
/// `sure` waits until it is really on the disk. Otherwise a PC that loses power in the next few seconds can leave
/// a file of nothing but zeros behind, which is fine for what can be found out again, but not for a sign-in.
fn write(name: &str, data: &[u8], sure: bool) {
    use std::io::Write;
    let p = path(name);
    if let Some(d) = p.parent() { let _ = fs::create_dir_all(d); }
    let t = p.with_extension("tmp");
    if fs::File::create(&t).and_then(|mut f| { f.write_all(data)?; if sure { f.sync_all() } else { Ok(()) } }).is_ok() { let _ = fs::rename(&t, &p); }
}

/// Seconds since a file was written, or forever if it isn't there.
pub fn age(name: &str) -> u64 { fs::metadata(path(name)).and_then(|m| m.modified()).ok().map_or(u64::MAX, |t| t.elapsed().map_or(0, |d| d.as_secs())) }
/// Pictures pile up over the months. Past `most` bytes, the ones untouched for longest go until half is left.
pub fn prune(name: &str, most: u64) {
    let mut v: Vec<(std::time::SystemTime, u64, PathBuf)> = fs::read_dir(path(name)).into_iter().flatten().flatten().filter_map(|e| { let m = e.metadata().ok()?; Some((m.modified().ok()?, m.len(), e.path())) }).collect();
    let mut sum: u64 = v.iter().map(|f| f.1).sum();
    if sum <= most { return }
    v.sort();
    for (_, n, p) in v { if sum <= most / 2 { break } if fs::remove_file(p).is_ok() { sum -= n } }
}

const KINDS: [Kind; 11] = [Kind::Liked, Kind::Playlist, Kind::Album, Kind::Artist, Kind::Track, Kind::Show, Kind::Episode, Kind::Book, Kind::Queue, Kind::Mix, Kind::History];
pub fn save_rows(name: &str, rows: &[Row]) { save(name, lines(rows).as_bytes()) }
fn lines(rows: &[Row]) -> String {
    let mut s = String::with_capacity(rows.len() * 160);
    for r in rows {
        let k = KINDS.iter().position(|k| *k == r.kind).unwrap();
        s += &format!("{k}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}\n", clean(&r.title), clean(&r.sub), r.right, r.uri, r.img, r.ms, r.by, clean(&r.album));
    }
    s
}
/// Adds rows to the end of a file without writing the rest of it again.
pub fn append_rows(name: &str, rows: &[Row]) {
    use std::io::Write;
    let _ = fs::OpenOptions::new().create(true).append(true).open(path(name)).and_then(|mut f| f.write_all(lines(rows).as_bytes()));
}
fn clean(s: &str) -> String { s.replace(['\n', '\r', '\x1f'], " ") }
pub fn load_rows(name: &str) -> Option<Vec<Row>> {
    let s = fs::read_to_string(path(name)).ok()?;
    let mut v = Vec::new();
    for l in s.lines() {
        let mut p = l.split('\x1f');
        let mut n = || p.next().unwrap_or("").to_string();
        // A damaged line costs only itself.
        let Some(&kind) = n().trim_matches('\0').parse::<usize>().ok().and_then(|k| KINDS.get(k)) else { continue };
        v.push(Row { kind, title: n(), sub: n(), right: n(), uri: n(), img: n(), ms: n().parse().unwrap_or(0), by: n(), album: n() });
    }
    Some(v)
}

const SAFE: &str = "settings.safe";
#[derive(Default, Clone)]
pub struct Settings(BTreeMap<String, String>);
impl Settings {
    pub fn load() -> Self {
        let read = |f: &str| Settings(fs::read_to_string(path(f)).unwrap_or_default().lines().filter_map(|l| l.split_once('=')).map(|(a, b)| (a.into(), b.into())).collect());
        let s = read("settings");
        // Lost in a crash: then the copy, which at worst has you a few songs back.
        if s.get("client").is_empty() { let safe = read(SAFE); if !safe.get("client").is_empty() { return safe } }
        s
    }
    pub fn get(&self, k: &str) -> &str { self.0.get(k).map_or("", |s| s) }
    pub fn num(&self, k: &str, d: i32) -> i32 { self.get(k).parse().unwrap_or(d) }
    pub fn set(&mut self, k: &str, v: impl ToString) { self.0.insert(k.into(), clean(&v.to_string())); }
    /// Written every few seconds with the place in the song. Whenever something changes that you chose yourself, a
    /// second copy goes safely to disk.
    pub fn save(&self) {
        static KEPT: Mutex<String> = Mutex::new(String::new());
        let all: String = self.0.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        save("settings", all.as_bytes());
        let chosen: String = self.0.iter().filter(|(k, _)| !["at", "x", "y", "w", "h", "max", "context", "mine", "extra", "own", "volume"].contains(&k.as_str())).map(|(k, v)| format!("{k}={v}\n")).collect();
        let mut kept = KEPT.lock().unwrap();
        if *kept != chosen && !self.get("client").is_empty() { write(SAFE, all.as_bytes(), true); *kept = chosen }
    }
}

/// Encrypts with the Windows account key, so the sign-in is useless if the file is copied elsewhere.
pub fn seal(name: &str, plain: &str) {
    unsafe {
        let i = CRYPT_INTEGER_BLOB { cbData: plain.len() as u32, pbData: plain.as_ptr() as _ };
        let mut o = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        if CryptProtectData(&i, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut o) != 0 {
            write(name, std::slice::from_raw_parts(o.pbData, o.cbData as usize), true);
            LocalFree(o.pbData as _);
        }
    }
}
pub fn unseal(name: &str) -> Option<String> {
    #[cfg(feature = "dev")]
    if std::env::var_os("HUM_FAKE").is_some() { return Some("fake".into()) }
    let d = fs::read(path(name)).ok()?;
    unsafe {
        let i = CRYPT_INTEGER_BLOB { cbData: d.len() as u32, pbData: d.as_ptr() as _ };
        let mut o = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        if CryptUnprotectData(&i, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut o) == 0 { return None }
        let s = String::from_utf8_lossy(std::slice::from_raw_parts(o.pbData, o.cbData as usize)).into_owned();
        LocalFree(o.pbData as _);
        Some(s)
    }
}
