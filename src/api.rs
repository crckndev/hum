//! Spotify Web API: sign-in (PKCE, no secret), library, search and starting playback.
use crate::{engine::DEVICE, gfx::Image, mix::{self, rnd, WINDOW}, net::{enc, Http, Reply}, post, store::{self, Kind, Row}, ui::clock, Ev};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, io::{Read, Write}, net::TcpListener, sync::{atomic::{AtomicU64, Ordering::Relaxed}, mpsc::{Receiver, RecvTimeoutError}, Mutex}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use windows_sys::Win32::Security::Cryptography::*;

pub const REDIRECT: &str = "http://127.0.0.1:8898/callback";
const SCOPES: &str = "user-library-read user-library-modify playlist-read-private playlist-read-collaborative user-read-playback-state user-read-recently-played user-top-read user-modify-playback-state playlist-modify-public playlist-modify-private user-follow-read user-follow-modify user-read-playback-position";
const V1: &str = "https://api.spotify.com/v1";

#[derive(Clone)]
pub enum Job {
    SignIn(String),
    Library,
    Home,
    Open { page: u64, row: Row, offset: usize },
    Search { page: u64, q: String, kind: u8, offset: usize },
    /// Every song of a list, to search and sort it.
    Whole { page: u64, row: Row },
    Look(u64, String),
    /// A new playlist, with songs in it if there are any.
    Make { name: String, songs: Vec<Row> },
    Into { list: Row, song: Row },
    Out { list: Row, uri: String },
    /// Moves one song of a playlist so that it comes before another.
    Move { list: Row, from: usize, before: usize },
    Rename { list: Row, name: String },
    Save { row: Row, on: bool },
    Devices,
    Transfer(String, String),
    News,
    /// Fills the pool of songs that shuffle draws from, unless it was done lately.
    Pool,
    Start(u64, Go),
    More { gen: u64, from: Option<Row>, seeds: Vec<Row>, after: Vec<Row>, last: Option<Row>, shuffle: bool, similar: bool },
    /// The rest of the list that's on, shuffled or in its own order / all of it once more, to repeat it.
    Line { gen: u64, from: Row, first: Row, shuffle: bool },
    Round { gen: u64, from: Row, ahead: Vec<Row>, shuffle: bool },
    Like { uri: String, on: bool },
    Liked(String),
    Key(String),
}

/// Everything needed to put music on. Either `next` says what follows, or it is worked out from `from`. Songs
/// queued by hand (`front`) come before either. `keep` goes on with an order that is already there. `waits` says that
/// the first song after this one is in Spotify's own queue already, and would play twice if it was handed over again.
#[derive(Clone, Default)]
pub struct Go { pub first: Option<Row>, pub front: Vec<Row>, pub next: Vec<Row>, pub from: Option<Row>, pub known: Vec<Row>, pub total: usize, pub at: u64, pub shuffle: bool, pub keep: bool, pub waits: bool }

/// The newest request for music. An older one still waiting for the engine gives up.
pub static GEN: AtomicU64 = AtomicU64::new(0);

/// One sign-in shared by both workers: Spotify swaps the refresh token on use, so two of them refreshing at
/// once would sign you out.
struct Token { access: String, until: f64 }
static TOKEN: Mutex<Token> = Mutex::new(Token { access: String::new(), until: 0.0 });
/// Until when Spotify wants no more requests. Asking anyway only makes the wait longer.
static WAIT: Mutex<f64> = Mutex::new(0.0);
/// The pages that are open. What was asked for one you have left again is not worth the wait.
pub static SHOWN: Mutex<Vec<u64>> = Mutex::new(vec![]);
#[cfg(feature = "dev")]
pub static LIMITED: AtomicU64 = AtomicU64::new(0);
/// The newest sign-in. An older one still waiting for the browser gives up, so its port is free again.
static SIGNING: AtomicU64 = AtomicU64::new(0);
/// What couldn't be done because the sign-in was too old, to be done right after the new one.
static REDO: Mutex<Option<Job>> = Mutex::new(None);
pub fn redo() -> Option<Job> { REDO.lock().unwrap().take() }

pub fn now() -> f64 {
    #[cfg(feature = "dev")]
    if crate::dev::frozen() { return 1e12 }
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0) }

struct Api { http: Http,
    /// Work nobody is staring at waits out Spotify's speed limit. Anything else says so after a few seconds.
    patient: bool, device: String, owed: u8, tries: u32, todo: Vec<Want>, pool: Vec<Row> }
/// One request towards the pool.
enum Want { Songs(String), Top(&'static str, usize, usize), Artists }
/// What an error says when the sign-in lacks a permission that was added later.
const SCOPE: &str = "scope";
const LIBRARY: u8 = 1;
const HOME: u8 = 2;

/// `behind` takes what nobody is waiting for, so a search never queues up after a library being loaded.
pub fn run(rx: Receiver<Job>, behind: Option<std::sync::mpsc::Sender<Job>>, quiet: bool) {
    let mut a = Api::new();
    a.patient = behind.is_none() && quiet;
    loop {
        let mut j = match rx.recv_timeout(Duration::from_secs(if a.todo.is_empty() { 20 } else { 0 })) {
            Ok(j) => j,
            // The pool fills one request at a time, so anything you ask for goes first.
            Err(RecvTimeoutError::Timeout) if !a.todo.is_empty() => { a.fill(); continue }
            // Whatever couldn't be fetched while offline is tried again quietly.
            Err(RecvTimeoutError::Timeout) if a.owed > 0 && a.tries < 90 => { a.tries += 1; a.again(); continue }
            Err(RecvTimeoutError::Timeout) => { a.http.close(); match rx.recv() { Ok(j) => j, Err(_) => return } }
            Err(_) => return,
        };
        if let (Some(b), Job::Home | Job::Library | Job::News | Job::Pool) = (&behind, &j) { let _ = b.send(j); continue }
        // Only the newest keystroke matters.
        if matches!(j, Job::Search { .. }) {
            std::thread::sleep(Duration::from_millis(140));
            while let Ok(n) = rx.try_recv() {
                match (n, &behind) { (n @ Job::Search { .. }, _) => j = n, (n @ (Job::Home | Job::Library | Job::News | Job::Pool), Some(b)) => { let _ = b.send(n); } (n, _) => a.work(n) }
            }
        }
        a.work(j);
    }
}

impl Api {
    fn new() -> Self { Api { http: Http::new(), patient: false, device: String::new(), owed: 0, tries: 0, todo: vec![], pool: vec![] } }
    fn again(&mut self) {
        if self.owed & LIBRARY > 0 && self.library().is_ok() { self.owed &= !LIBRARY }
        if self.owed & HOME > 0 && self.home().is_ok() { self.owed &= !HOME }
    }
    fn work(&mut self, j: Job) {
        if let Job::Open { page, .. } | Job::Whole { page, .. } = &j { if !SHOWN.lock().unwrap().contains(page) { return } }
        let owed = match &j { Job::Library => LIBRARY, Job::Home => HOME, _ => 0 };
        let page = match &j { Job::Open { page, .. } | Job::Search { page, .. } | Job::Whole { page, .. } | Job::Look(page, _) => *page, _ => 0 };
        let again = matches!(j, Job::Make { .. } | Job::Into { .. } | Job::Out { .. } | Job::Move { .. } | Job::Rename { .. } | Job::Save { .. }).then(|| j.clone());
        let r = match j {
            // Waits for the browser on its own, so nothing else has to.
            Job::SignIn(id) => { let n = SIGNING.fetch_add(1, Relaxed) + 1; let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || match Api::new().sign_in(&id, n) { Ok(()) => post(Ev::Signed(true)), Err(e) => if SIGNING.load(Relaxed) == n { post(Ev::Note(e)) } }); Ok(()) }
            Job::Key(k) => crate::engine::Engine::save_key(&k).map(|_| post(Ev::Keyed)),
            Job::Library => self.library(),
            Job::Open { page, row, offset } => self.open(page, &row, offset),
            Job::Search { page, q, kind, offset } => self.search(page, &q, kind, offset),
            Job::Whole { page, row } => self.whole(&row).map(|r| post(Ev::Whole(page, r))),
            Job::Look(_, uri) => self.look(&uri).map(|r| post(Ev::Look(r))),
            Job::Make { name, songs } => self.call("POST", "/me/playlists", Some(json!({ "name": name, "public": false }))).and_then(|v| {
                let id = v["id"].as_str().unwrap_or("").to_string();
                for part in songs.chunks(WINDOW) { self.call("POST", &format!("/playlists/{id}/items"), Some(json!({ "uris": part.iter().map(|s| s.uri.as_str()).collect::<Vec<_>>() })))?; }
                post(Ev::Changed(match &songs[..] { [] => format!("{name} is ready"), [s] => format!("{} is in {name}", s.title), s => format!("{name} is saved with {} songs", s.len()) }));
                Ok(())
            }),
            Job::Move { list, from, before } => self.call("PUT", &format!("/playlists/{}/items", list.id()), Some(json!({ "range_start": from, "insert_before": before, "range_length": 1 }))).map(|_| ()),
            Job::Into { list, song } => self.call("POST", &format!("/playlists/{}/items", list.id()), Some(json!({ "uris": [song.uri] }))).map(|_| post(Ev::Changed(format!("{} added to {}", song.title, list.title)))),
            Job::Out { list, uri } => if list.kind == Kind::Liked { self.call("DELETE", &format!("/me/library?uris={}", enc(&uri)), None).map(|_| ()) } else { self.call("DELETE", &format!("/playlists/{}/items", list.id()), Some(json!({ "items": [{ "uri": uri }] }))).map(|_| ()) },
            Job::Rename { list, name } => self.call("PUT", &format!("/playlists/{}", list.id()), Some(json!({ "name": name }))).map(|_| post(Ev::Changed(format!("Now called {name}")))),
            Job::Save { row, on } => self.call(if on { "PUT" } else { "DELETE" }, &format!("/me/library?uris={}", enc(&row.uri)), None).map(|_| { post(Ev::Saved(row.uri.clone(), on)); post(Ev::Changed(match (row.kind, on) { (Kind::Artist, true) => format!("Following {}", row.title), (Kind::Artist, _) => format!("No longer following {}", row.title), (Kind::Track, true) => format!("{} is in your Liked Songs", row.title), (_, true) => format!("{} is in your library", row.title), _ => format!("{} removed", row.title) })) }),
            Job::Devices => self.call("GET", "/me/player/devices", None).map(|v| post(Ev::Devices(v["devices"].as_array().into_iter().flatten().filter(|d| d["is_restricted"] != true).filter_map(|d| Some((d["id"].as_str()?.into(), d["name"].as_str()?.into(), d["is_active"] == true))).collect()))),
            Job::Transfer(id, name) => self.call("PUT", "/me/player", Some(json!({ "device_ids": [id], "play": true }))).map(|_| post(Ev::Note(format!("Playing on {name}. Press play here to bring it back.")))),
            Job::News => { if store::age("news") > 20 * 3600 { self.news() } Ok(()) }
            Job::Home => self.home(),
            Job::Pool => { if store::age("pool") > 3 * 3600 && self.todo.is_empty() { self.todo = vec![Want::Artists, Want::Top("short_term", 200, 2), Want::Top("medium_term", 400, 2), Want::Top("long_term", 1500, 4), Want::Songs("/me/tracks?limit=50".into())] } Ok(()) }
            Job::Start(gen, go) => { if let Err(e) = self.start(gen, go) { post(Ev::Stuck(gen, e)) } Ok(()) }
            Job::More { gen, from, seeds, after, last, shuffle, similar } => { let (rows, extra) = self.more(from, seeds, after, last, shuffle, similar); post(Ev::More(gen, rows, extra)); Ok(()) }
            Job::Line { gen, from, first, shuffle } => { let r = self.gather(&from, &Go { first: Some(first.clone()), shuffle, ..Default::default() }).ok().filter(|r| !r.is_empty()); post(Ev::Line(gen, r.map(|r| if shuffle { mix::order(r, std::slice::from_ref(&first)) } else { r }))); Ok(()) }
            Job::Round { gen, from, ahead, shuffle } => { let r = self.gather(&from, &Go { shuffle, ..Default::default() }).unwrap_or_default(); post(Ev::Round(gen, if shuffle { mix::round(r, &ahead) } else { r })); Ok(()) }
            Job::Like { uri, on } => self.call(if on { "PUT" } else { "DELETE" }, &format!("/me/library?uris={}", enc(&uri)), None).map(|_| post(Ev::Liked(uri, on))),
            Job::Liked(uri) => self.call("GET", &format!("/me/library/contains?uris={}", enc(&uri)), None).map(|v| post(Ev::Liked(uri, v[0] == true))),
        };
        if owed > 0 { if r.is_err() { self.owed |= owed; self.tries = 0 } else { self.owed &= !owed } }
        if matches!(&r, Err(e) if e == SCOPE) { if page > 0 { post(Ev::PageNote(page, String::new())) } *REDO.lock().unwrap() = again; return post(Ev::Scope) }
        if let Err(e) = r { if page > 0 { post(Ev::PageNote(page, e)) } else { post(Ev::Note(e)) } }
    }

    fn token(&mut self, t: &mut Token, form: String) -> Result<(), String> {
        let r = self.http.send("POST", "https://accounts.spotify.com/api/token", "Content-Type: application/x-www-form-urlencoded", form.as_bytes())?;
        let v: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        if r.status != 200 {
            if v["error"] == "invalid_grant" { let _ = std::fs::remove_file(store::path("session")); post(Ev::Signed(false)); }
            return Err(match v["error"].as_str() { Some("invalid_client") => "Spotify doesn't recognise that Client ID.".into(), Some("invalid_grant") => "Your sign-in ran out. Sign in again.".into(), _ => format!("Spotify sign-in failed ({}).", r.status) });
        }
        t.access = v["access_token"].as_str().unwrap_or("").into();
        t.until = now() + (v["expires_in"].as_f64().unwrap_or(3600.0) - 90.0) * 1000.0;
        if let Some(t) = v["refresh_token"].as_str() { store::seal("session", t) }
        Ok(())
    }

    fn sign_in(&mut self, id: &str, n: u64) -> Result<(), String> {
        let (verifier, state) = (random(48), random(12));
        // One given up on a moment ago may still be letting go of the port.
        let sock = (0..20).find_map(|i| { if i > 0 { std::thread::sleep(Duration::from_millis(60)) } TcpListener::bind("127.0.0.1:8898").ok() }).ok_or("Port 8898 is busy. Close whatever is using it and retry.")?;
        sock.set_nonblocking(true).map_err(|e| e.to_string())?;
        crate::browse(&format!("https://accounts.spotify.com/authorize?client_id={}&response_type=code&redirect_uri={}&code_challenge_method=S256&code_challenge={}&state={state}&scope={}",
            enc(id), enc(REDIRECT), b64(&sha256(verifier.as_bytes())), enc(SCOPES)));
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(300) {
            if SIGNING.load(Relaxed) != n { return Err(String::new()) }
            let Ok((mut s, _)) = sock.accept() else { std::thread::sleep(Duration::from_millis(80)); continue };
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
            let mut b = [0u8; 8192];
            let n = s.read(&mut b).unwrap_or(0);
            let req = String::from_utf8_lossy(&b[..n]).into_owned();
            let target = req.split(' ').nth(1).unwrap_or("");
            let arg = |k: &str| target.split_once('?').and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix(k)?.strip_prefix('='))).unwrap_or("").to_string();
            if !target.starts_with("/callback") || arg("state") != state {
                let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            }
            let ok = !arg("code").is_empty();
            let msg = if ok { "You're in. Go back to Hum." } else { "Hum wasn't given access. You can close this tab." };
            let html = format!("<!doctype html><meta charset=utf-8><title>Hum</title><body style=\"margin:0;height:100vh;display:grid;place-items:center;background:#4e345c;color:#fff;font:600 28px 'Segoe UI Variable Display','Segoe UI',sans-serif\">{msg}");
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len());
            if !ok { return Err("Spotify sign-in was cancelled.".into()) }
            return self.token(&mut TOKEN.lock().unwrap(), format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={verifier}", arg("code"), enc(REDIRECT), enc(id)));
        }
        Err("Sign-in timed out. Try again.".into())
    }

    fn call(&mut self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        let r = self.raw(method, path, body)?;
        match r.status {
            200..=299 => Ok(serde_json::from_slice(&r.body).unwrap_or_default()),
            429 => Err(match r.retry { 0..=90 => format!("Spotify asked for a breather. Try again in {} seconds.", r.retry.max(1)), s => format!("Spotify's limit is reached. Try again in {} minutes.", s / 60) }),
            403 if String::from_utf8_lossy(&r.body).contains("scope") => Err(SCOPE.into()),
            403 => Err("Spotify doesn't allow that for this account.".into()),
            404 => Err("Spotify can't find that.".into()),
            s => Err(format!("Spotify had a problem ({s}). Try again.")),
        }
    }

    fn raw(&mut self, method: &str, path: &str, body: Option<Value>) -> Result<Reply, String> {
        let most = if self.patient { 25e3 } else { 3.5e3 };
        for attempt in 0.. {
            let left = *WAIT.lock().unwrap() - now();
            if left > most || (left > 0.0 && attempt > 7) { return Ok(Reply { status: 429, body: vec![], retry: (left / 1000.0) as u32 + 1 }) }
            // Not all at the same moment afterwards.
            if left > 0.0 { std::thread::sleep(Duration::from_millis(left as u64 + rnd(250) as u64)) }
            let access = {
                let mut t = TOKEN.lock().unwrap();
                if now() > t.until {
                    let refresh = store::unseal("session").ok_or("Sign in to Spotify first.")?;
                    let id = store::Settings::load().get("client").to_string();
                    self.token(&mut t, format!("grant_type=refresh_token&refresh_token={}&client_id={}", enc(&refresh), enc(&id)))?;
                }
                t.access.clone()
            };
            let b = body.as_ref().map(|b| b.to_string()).unwrap_or_default();
            let r = self.http.send(method, &format!("{V1}{path}"), &format!("Authorization: Bearer {}\r\nContent-Type: application/json", access), b.as_bytes())?;
            match r.status {
                401 if attempt == 0 => { let mut t = TOKEN.lock().unwrap(); if t.access == access { t.until = 0.0 } }
                429 => { #[cfg(feature = "dev")] LIMITED.fetch_add(1 << 32 | r.retry as u64, Relaxed); let mut w = WAIT.lock().unwrap(); *w = w.max(now() + r.retry.max(1) as f64 * 1000.0) }
                500..=599 if attempt < 2 => std::thread::sleep(Duration::from_millis(400)),
                _ => return Ok(r),
            }
        }
        unreachable!()
    }

    /// Recent plays, top songs and top artists. Any one of them failing still leaves the others.
    fn home(&mut self) -> Result<(), String> {
        let mut out: Vec<Vec<Row>> = Vec::new();
        let mut bad = Vec::new();
        for path in ["/me/player/recently-played?limit=40", "/me/top/tracks?limit=50&time_range=short_term", "/me/top/artists?limit=50&time_range=medium_term"] {
            let v = self.call("GET", path, None).unwrap_or_else(|e| { bad.push(e); Value::Null });
            let mut seen = HashSet::new();
            out.push(v["items"].as_array().into_iter().flatten().filter_map(|i| {
                if i["track"].is_object() { track(&i["track"], "") } else { track(i, "").or_else(|| entity(i)) }
            }).filter(|r| seen.insert(r.uri.clone())).take(if out.is_empty() { 12 } else { 50 }).collect());
        }
        if bad.len() == 3 { return Err(bad.remove(0)) }
        for (n, r) in ["recent", "top", "artists"].iter().zip(&out) { if !r.is_empty() { store::save_rows(n, r) } }
        post(Ev::Home(out));
        Ok(())
    }

    fn library(&mut self) -> Result<(), String> {
        if ME.lock().unwrap().is_empty() { if let Ok(v) = self.call("GET", "/me", None) { *ME.lock().unwrap() = v["id"].as_str().unwrap_or("").into() } }
        for (name, path) in [("playlists", "/me/playlists"), ("albums", "/me/albums"), ("shows", "/me/shows"), ("books", "/me/audiobooks")] {
            let (mut at, mut rows) = (0, Vec::new());
            loop {
                let v = self.call("GET", &format!("{path}?limit=50&offset={at}"), None)?;
                rows.extend(v["items"].as_array().into_iter().flatten().filter_map(|i| entity(["album", "show", "audiobook"].iter().map(|k| &i[*k]).find(|x| x.is_object()).unwrap_or(i))));
                at += 50;
                if v["next"].is_null() || at >= 1000 { break }
            }
            store::save_rows(name, &rows);
            post(Ev::Library(name, rows));
        }
        // Artists you follow, if the sign-in lets Hum see them.
        if let Ok(v) = self.call("GET", "/me/following?type=artist&limit=50", None) { let rows: Vec<Row> = v["artists"]["items"].as_array().into_iter().flatten().filter_map(entity).collect(); store::save_rows("following", &rows); post(Ev::Library("following", rows)) }
        store::prune("covers", 80 << 20);
        store::prune("lists", 12 << 20);
        Ok(())
    }

    fn open(&mut self, page: u64, row: &Row, offset: usize) -> Result<(), String> {
        let id = row.id();
        let mut row = row.clone();
        if offset == 0 { if let Some(r) = self.hero(page, &row) { if row.img.is_empty() { row.img = r.img } if row.title.is_empty() { row.title = r.title } } }
        let row = &row;
        if row.kind == Kind::Artist { return self.artist(page, row) }
        if row.kind == Kind::Mix { let rows = self.mix(row, &[], 50); if rows.is_empty() { return Err("Couldn't put this together right now. Try again in a minute.".into()) } let n = rows.len(); post(Ev::Rows { page, offset: 0, seen: n, rows, total: n }); return Ok(()) }
        let path = match row.kind {
            Kind::Show => format!("/shows/{id}/episodes?limit=50&offset={offset}"),
            Kind::Book => format!("/audiobooks/{id}/chapters?limit=50&offset={offset}"),
            Kind::Liked => format!("/me/tracks?limit=50&offset={offset}"),
            Kind::Playlist => format!("/playlists/{id}/items?limit=100&offset={offset}&fields=total,items(item(name,uri,duration_ms,artists(name,uri),album(uri,images)))"),
            Kind::Album => format!("/albums/{id}/tracks?limit=50&offset={offset}"),
            _ => format!("/artists/{id}/albums?limit=10&offset={offset}&include_groups=album,single"),
        };
        let r = self.raw("GET", &path, None)?;
        if row.kind == Kind::Playlist && matches!(r.status, 403 | 404) { return Err("Spotify only shares song lists for playlists you made. Press play to hear this one.".into()) }
        if r.status != 200 { return Err(format!("Spotify had a problem ({}). Try again.", r.status)) }
        let v: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        if v["items"].is_null() { return Err("Spotify only shares song lists for playlists you made. Press play to hear this one.".into()) }
        let list = v["items"].as_array().map_or(&[][..], |a| a);
        let rows: Vec<Row> = list.iter().filter_map(|i| match row.kind {
            Kind::Liked => track(&i["track"], ""),
            Kind::Playlist => track(&i["item"], ""),
            Kind::Album => track(i, &row.img).map(|mut t| { t.album = row.uri.clone(); t }),
            Kind::Show | Kind::Book => episode(i, row),
            _ => entity(i),
        }).collect();
        post(Ev::Rows { page, offset, seen: offset + list.len(), rows, total: v["total"].as_u64().unwrap_or(0) as usize });
        Ok(())
    }

    /// `kind` 0 looks for everything, the others for one kind of thing and page after page of it.
    fn search(&mut self, page: u64, q: &str, kind: u8, offset: usize) -> Result<(), String> {
        const T: [&str; 6] = ["track", "artist", "album", "playlist", "show", "episode"];
        let types = if kind == 0 { T[..5].join(",") } else { T[kind as usize - 1].into() };
        let v = self.call("GET", &format!("/search?q={}&type={types}&limit=10&offset={offset}{}", enc(q), if kind == 0 { "&best_match=true" } else { "" }), None)?;
        let one = |i: &Value| track(i, "").filter(|_| i["type"] != "episode").or_else(|| if i["type"] == "episode" { episode(i, &Row::new(Kind::Show, "")) } else { entity(i) });
        let found: Vec<Vec<Row>> = T.iter().map(|k| v[format!("{k}s")]["items"].as_array().into_iter().flatten().filter_map(one).collect()).collect();
        let total = if kind == 0 { 0 } else { v[format!("{}s", T[kind as usize - 1])]["total"].as_u64().unwrap_or(0) as usize };
        let mut found = found;
        // The same recording on three records is one answer, not three.
        let mut songs: Vec<Row> = vec![];
        for r in found[0].drain(..) { if !songs.iter().any(|s| mix::same(s, &r)) { songs.push(r) } }
        found[0] = songs;
        // Half a name of a band means the band, not a mix that happens to be called after it.
        let mut best = v["best_match"]["items"][0].is_object().then(|| one(&v["best_match"]["items"][0])).flatten();
        let typed = q.trim().to_lowercase();
        if best.as_ref().is_none_or(|b| b.kind == Kind::Playlist && b.title.to_lowercase() != typed) { if let Some(a) = found[1].iter().take(3).find(|a| a.title.to_lowercase().starts_with(&typed)) { best = Some(a.clone()) } }
        post(Ev::Found { page, kind, offset, best, found, total });
        Ok(())
    }

    /// Fills in what a name alone doesn't say: the picture, who made it, and whether you have it.
    fn hero(&mut self, page: u64, row: &Row) -> Option<Row> {
        let id = row.id();
        let mut full = None;
        let path = match row.kind { Kind::Artist => format!("/artists/{id}"), Kind::Album => format!("/albums/{id}"), Kind::Playlist => format!("/playlists/{id}"), Kind::Show => format!("/shows/{id}"), Kind::Book => format!("/audiobooks/{id}"), _ => return None };
        if row.img.is_empty() || row.title.is_empty() || (row.kind == Kind::Album && row.by.is_empty()) { if let Ok(v) = self.call("GET", &path, None) { if let Some(r) = entity(&v) { full = Some(r.clone()); post(Ev::Hero(page, r)) } } }
        if let Ok(v) = self.call("GET", &format!("/me/library/contains?uris={}", enc(&row.uri)), None) { post(Ev::Saved(row.uri.clone(), v[0] == true)) }
        full
    }

    /// Songs, records and company of an artist, gathered at once.
    fn artist(&mut self, page: u64, row: &Row) -> Result<(), String> {
        let id = row.id().to_string();
        let mut name = row.title.clone();
        if name.is_empty() { name = self.call("GET", &format!("/artists/{id}"), None)?["name"].as_str().unwrap_or("").into() }
        let find = |at: usize| format!("/search?q={}&type=track&limit=10&offset={at}", enc(&format!("artist:\"{name}\"")));
        let list = |g: &str, at: usize| format!("/artists/{id}/albums?limit=10&offset={at}&include_groups={g}");
        let v = many(vec![find(0), find(10), list("album", 0), list("album", 10), list("single", 0), list("single", 10), list("single", 20), list("appears_on", 0), list("compilation", 0)]);
        if v.iter().all(|x| x.is_null()) { return Err("Can't reach Spotify. Check your connection.".into()) }
        let rows = |i: std::ops::Range<usize>| -> Vec<Row> { let mut seen = HashSet::new(); v[i].iter().flat_map(|x| x["items"].as_array().into_iter().flatten()).filter_map(|e| entity(e).map(|mut r| { r.sub = r.right.clone(); r })).filter(|r| seen.insert(r.title.to_lowercase())).collect() };
        let mut songs: Vec<Row> = vec![];
        for t in v[..2].iter().flat_map(|x| x["tracks"]["items"].as_array().into_iter().flatten()).filter_map(|t| track(t, "")).filter(|t| t.by.contains(&id)) { if !songs.iter().any(|s| mix::same(s, &t)) { songs.push(t) } }
        songs.truncate(10);
        let mut secs = vec![("Popular".to_string(), 0u8, songs), ("Albums".into(), 2, rows(2..4)), ("Singles and EPs".into(), 2, rows(4..7)), ("Appears on".into(), 1, rows(7..8)), ("Compilations".into(), 1, rows(8..9))];
        secs.retain(|s| !s.2.is_empty());
        post(Ev::Secs(page, secs.clone()));
        // Who keeps them company takes a moment longer, so it comes after.
        let seed = Row { by: row.uri.clone(), sub: name.clone(), title: secs.first().filter(|s| s.1 == 0).map_or(String::new(), |s| s.2[0].title.clone()), uri: "seed".into(), ..Row::new(Kind::Track, "") };
        self.radio(std::slice::from_ref(&seed), &[], 1);
        let mut near: Vec<(String, f32)> = vec![];
        for r in store::load_rows(&format!("near/{id}")).unwrap_or_default() { let w: f32 = r.right.parse().unwrap_or(0.0); if let Some(a) = r.by.split(' ').next().and_then(|b| b.rsplit(':').next()).filter(|a| *a != id && !a.is_empty()) { match near.iter_mut().find(|n| n.0 == a) { Some(n) => n.1 += w, None => near.push((a.into(), w)) } } }
        near.sort_by(|a, b| b.1.total_cmp(&a.1));
        near.truncate(12);
        if !near.is_empty() { if let Ok(v) = self.call("GET", &format!("/artists?ids={}", near.iter().map(|n| n.0.as_str()).collect::<Vec<_>>().join(",")), None) { let r: Vec<Row> = v["artists"].as_array().into_iter().flatten().filter_map(entity).collect(); if !r.is_empty() { secs.push(("Fans also like".into(), 1, r)); post(Ev::Secs(page, secs)) } } }
        Ok(())
    }

    fn whole(&mut self, row: &Row) -> Result<Vec<Row>, String> {
        let (per, path): (usize, Box<dyn Fn(usize) -> String>) = match row.kind {
            Kind::Liked => (50, Box::new(|at| format!("/me/tracks?limit=50&offset={at}"))),
            Kind::Playlist => { let id = row.id().to_string(); (100, Box::new(move |at| format!("/playlists/{id}/items?limit=100&offset={at}&fields=total,items(item(name,uri,duration_ms,artists(name,uri),album(uri,images)))"))) }
            _ => { let id = row.id().to_string(); (50, Box::new(move |at| format!("/albums/{id}/tracks?limit=50&offset={at}"))) }
        };
        let read = |v: &Value| -> Vec<Row> { v["items"].as_array().into_iter().flatten().filter_map(|i| track(if i["track"].is_object() { &i["track"] } else if i["item"].is_object() { &i["item"] } else { i }, &row.img)).collect() };
        let v = self.call("GET", &path(0), None)?;
        let total = (v["total"].as_u64().unwrap_or(0) as usize).min(5000);
        let mut all = read(&v);
        for v in many((1..total.div_ceil(per)).map(|p| path(p * per)).collect()) { all.extend(read(&v)) }
        Ok(all)
    }

    fn look(&mut self, uri: &str) -> Result<Row, String> {
        let r = Row::of(uri).ok_or("That link doesn't lead to music.")?;
        let what = match r.kind { Kind::Track => "tracks", Kind::Album => "albums", Kind::Artist => "artists", Kind::Playlist => "playlists", Kind::Show => "shows", Kind::Episode => "episodes", Kind::Book => "audiobooks", _ => return Err("That link doesn't lead to music.".into()) };
        let v = self.call("GET", &format!("/{what}/{}", r.id()), None)?;
        match r.kind { Kind::Track => track(&v, ""), Kind::Episode => episode(&v, &entity(&v["show"]).unwrap_or(Row::new(Kind::Show, ""))), _ => entity(&v) }.ok_or("Spotify can't find that.".into())
    }

    /// Records of the last weeks by the artists you follow and play most.
    fn news(&mut self) {
        let mut who: Vec<Row> = ["following", "artists"].iter().flat_map(|n| store::load_rows(n).unwrap_or_default()).collect();
        let mut seen = HashSet::new();
        who.retain(|r| seen.insert(r.uri.clone()));
        who.truncate(14);
        let today = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400) as i64;
        let day = |s: &str| -> Option<i64> { let mut p = s.split('-').map(|x| x.parse::<i64>().ok()); let (y, m, d) = (p.next()??, p.next()??, p.next()??); let (y, m) = if m <= 2 { (y - 1, m + 12) } else { (y, m) }; Some(365 * y + y / 4 - y / 100 + y / 400 + (153 * (m - 3) + 2) / 5 + d - 719469) };
        let mut new: Vec<(i64, Row)> = vec![];
        for v in many(who.iter().flat_map(|a| ["album", "single"].map(|g| format!("/artists/{}/albums?limit=3&include_groups={g}", a.id()))).collect()) {
            for e in v["items"].as_array().into_iter().flatten() { if let (Some(d), Some(r)) = (e["release_date"].as_str().and_then(day), entity(e)) { if today - d <= 60 && !new.iter().any(|n| n.1.uri == r.uri || n.1.title == r.title) { new.push((d, r)) } } }
        }
        new.sort_by_key(|n| -n.0);
        let rows: Vec<Row> = new.into_iter().take(20).map(|n| n.1).collect();
        store::save_rows("news", &rows);
        post(Ev::Library("news", rows));
    }

    /// Songs out of any reply that holds some, leaving out what can't be played here, and how many there are in all.
    fn songs(&mut self, path: &str) -> Result<(Vec<Row>, usize), String> {
        let r = self.raw("GET", path, None)?;
        if r.status != 200 { return Err(format!("Spotify had a problem ({}). Try again.", r.status)) }
        let v: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        let v = if v["tracks"].is_object() { &v["tracks"] } else { &v };
        let list = v["items"].as_array().ok_or("Spotify doesn't share that list.")?;
        let rows = list.iter().map(|i| if i["track"].is_object() { &i["track"] } else if i["item"].is_object() { &i["item"] } else { i }).filter(|t| t["is_playable"] != false && t["is_local"] != true)
            .filter_map(|t| track(t, "")).filter(|r| r.uri.starts_with("spotify:track:") && r.ms > 30_000).collect();
        Ok((rows, v["total"].as_u64().unwrap_or(0) as usize))
    }

    /// Moves the pool one request further: liked songs, years of favourites, and more by the artists you play.
    fn fill(&mut self) {
        let Some(w) = self.todo.pop() else { return };
        let got = match w {
            Want::Songs(path) => self.songs(&path).map(|(r, n)| { if path == "/me/tracks?limit=50" && n > 50 { for _ in 0..2 { self.todo.push(Want::Songs(format!("/me/tracks?limit=50&offset={}", 50 * (1 + rnd(n.div_ceil(50) - 1))))) } } r }),
            Want::Top(range, reach, pages) => {
                let path = |at: usize| format!("/me/top/tracks?limit=50&time_range={range}&offset={at}");
                self.songs(&path(0)).map(|(r, n)| { let n = n.min(reach).div_ceil(50); if n > 1 { for _ in 1..pages { self.todo.push(Want::Songs(path(50 * (1 + rnd(n - 1))))) } } r })
            }
            Want::Artists => self.call("GET", "/me/top/artists?limit=50&time_range=medium_term", None).map(|v| {
                let names: Vec<&str> = v["items"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect();
                for _ in 0..4.min(names.len()) { self.todo.push(Want::Songs(format!("/search?q={}&type=track&limit=10&offset={}", enc(&format!("artist:\"{}\"", names[rnd(names.len())])), 10 * rnd(3)))) }
                vec![]
            }),
        };
        match got { Ok(r) => self.pool.extend(r), Err(_) => self.todo.clear() }
        if self.todo.is_empty() {
            let all = std::mem::take(&mut self.pool);
            if all.len() >= 20 { let mut r = mix::order(all, &[]); r.truncate(450); store::save_rows("pool", &r) }
        }
    }
    /// Songs that belong with these. People who make playlists have already sorted music by what goes together,
    /// so this reads the ones a song's artist is in and counts who else keeps turning up there.
    fn radio(&mut self, seeds: &[Row], after: &[Row], n: usize) -> Vec<Row> {
        let mut near: HashMap<String, (Row, f32)> = HashMap::new();
        for (i, s) in seeds.iter().take(3).enumerate() {
            let rows = self.company(s);
            // How close each one is was written where a song's length usually stands.
            let w = 1.0 / (i + 1) as f32;
            for mut r in rows { let v = w * r.right.parse().unwrap_or(0.1f32); r.right = clock(r.ms); near.entry(r.uri.clone()).and_modify(|e| e.1 += v).or_insert((r, v)); }
        }
        // What you already love among them goes up a little.
        let taste = store::load_rows("pool").unwrap_or_default();
        let (songs, who): (HashSet<&str>, HashSet<String>) = (taste.iter().map(|r| r.uri.as_str()).collect(), taste.iter().map(mix::lead).collect());
        for (r, w) in near.values_mut() { if songs.contains(r.uri.as_str()) { *w *= 1.6 } else if who.contains(&mix::lead(r)) { *w *= 1.25 } }
        let seed = seeds.first().map(mix::lead).unwrap_or_default();
        let mut o = mix::station(near.into_values().collect(), after, &seed, n);
        // Hardly known or offline: then your own favourites.
        if o.len() < 5 { let mut so_far = after.to_vec(); so_far.extend(o.iter().cloned()); o.extend(mix::order(taste, &so_far).into_iter().filter(|r| !mix::banned(r)).take(n)) }
        o
    }
    /// The songs of one of Hum's own lists. The artist's name is kept where a song has its album.
    fn mix(&mut self, src: &Row, after: &[Row], n: usize) -> Vec<Row> {
        match src.id() {
            "top" => mix::order(store::load_rows("top").unwrap_or_default(), after),
            "new" => {
                // The company of a few artists you play, without anybody you already know.
                let mut who = store::load_rows("artists").unwrap_or_default();
                let mut known: HashSet<String> = who.iter().map(|a| a.title.to_lowercase()).collect();
                for f in ["pool", "top", "recent", "lists/liked"] { known.extend(store::load_rows(f).unwrap_or_default().iter().map(mix::lead)) }
                let mut near: HashMap<String, (Row, f32)> = HashMap::new();
                // Mostly artists whose company is known already, for finding that out takes twenty requests each.
                let mut asked = 0;
                let mut used = 0;
                while used < 5 && !who.is_empty() {
                    let a = who.swap_remove(rnd(who.len()));
                    if store::age(&format!("near/{}", a.id())) > 7 * 86400 { if asked >= 2 { continue } asked += 1 }
                    used += 1;
                    for r in self.company(&Row { by: a.uri.clone(), sub: a.title.clone(), ..Row::new(Kind::Track, "") }) { if !known.contains(&mix::lead(&r)) { let w: f32 = r.right.parse().unwrap_or(0.1); near.entry(r.uri.clone()).and_modify(|e| e.1 += w).or_insert((r, w)); } }
                }
                mix::station(near.into_values().map(|(mut r, w)| { r.right = clock(r.ms); (r, w) }).collect(), after, "", n)
            }
            id => {
                let sub = if src.album.is_empty() { self.call("GET", &format!("/artists/{id}"), None).ok().and_then(|v| v["name"].as_str().map(String::from)).unwrap_or_default() } else { src.album.clone() };
                let seed = [Row { sub, by: format!("spotify:artist:{id}"), uri: "seed".into(), ..Row::new(Kind::Track, "") }];
                // Without its company this would only be your usual songs under another name.
                if self.company(&seed[0]).len() < 20 { return vec![] }
                self.radio(&seed, after, n)
            }
        }
    }
    /// Everybody's songs that go with this one, each with how close it is, from disk if that was worked out this week.
    fn company(&mut self, s: &Row) -> Vec<Row> {
        let Some(id) = s.by.split(' ').next().and_then(|b| b.rsplit(':').next()).filter(|b| !b.is_empty()).map(String::from).or_else(|| (!s.sub.is_empty()).then(|| mix::lead(s).chars().filter(|c| c.is_alphanumeric()).collect())) else { return vec![] };
        let file = format!("near/{id}");
        let mut rows = if store::age(&file) < 7 * 86400 { store::load_rows(&file).unwrap_or_default() } else { vec![] };
        if rows.len() < 40 { let got = self.neighbours(s); if got.len() >= 40 { store::save_rows(&file, &got); store::prune("near", 12 << 20); } if got.len() > rows.len() { rows = got } }
        // A week old is still better than nothing, when offline for instance.
        if rows.len() < 40 { if let Some(old) = store::load_rows(&file) { if old.len() > rows.len() { rows = old } } }
        rows
    }
    fn neighbours(&mut self, s: &Row) -> Vec<Row> {
        let who = s.sub.split(", ").next().unwrap_or("").to_string();
        if who.is_empty() { return vec![] }
        let ask: Vec<String> = [format!("{who} {}", s.title), who.clone(), format!("{who} mix"), format!("{who} vibes")].iter().skip(s.title.is_empty() as usize).take(3).map(|q| format!("/search?q={}&type=playlist&limit=10", enc(q))).collect();
        let mut lists: Vec<String> = vec![];
        for v in many(ask) {
            for p in v["playlists"]["items"].as_array().into_iter().flatten() {
                let size = p["items"]["total"].as_u64().or(p["tracks"]["total"].as_u64()).unwrap_or(50);
                if let (Some(id), 12..=1500, false) = (p["id"].as_str(), size, p["owner"]["id"] == "spotify") { if !lists.iter().any(|l| l == id) { lists.push(id.into()) } }
            }
        }
        lists.truncate(18);
        let got = many(lists.iter().map(|id| format!("/playlists/{id}/items?limit=100&fields=items(item(name,uri,type,duration_ms,is_playable,is_local,artists(name,uri),album(uri,images)))")).collect());
        let (mut songs, mut artists): (HashMap<String, (Row, f32)>, HashMap<String, (f32, u32)>) = Default::default();
        let mut read = 0;
        for v in got {
            let rows: Vec<Row> = v["items"].as_array().into_iter().flatten().map(|i| &i["item"]).filter(|t| t["is_playable"] != false && t["is_local"] != true).filter_map(|t| track(t, "")).filter(|r| r.uri.starts_with("spotify:track:")).collect();
            let here: HashSet<String> = rows.iter().map(mix::lead).collect();
            if !here.contains(&who.to_lowercase()) { continue }
            // A playlist of a few artists says more about what belongs together than one with everybody in it.
            let w = 1.0 / (8.0 + here.len() as f32).ln();
            read += 1;
            for a in here { let e = artists.entry(a).or_default(); e.0 += w; e.1 += 1 }
            let mut seen = HashSet::new();
            for r in rows { if seen.insert(r.uri.clone()) { songs.entry(r.uri.clone()).and_modify(|e| e.1 += w).or_insert((r, w)); } }
        }
        // A song counts for itself and for its artist, so company that fits comes before one-off guests.
        let mut v: Vec<(f32, Row)> = songs.into_values().map(|(r, w)| { let a = artists.get(&mix::lead(&r)).copied().unwrap_or_default(); (w + a.0, a.1, r) }).collect::<Vec<_>>().into_iter()
            // Somebody in a single one of many playlists is there by chance.
            .filter(|x| read < 6 || x.1 > 1 || x.2.sub.to_lowercase().contains(&who.to_lowercase())).map(|x| (x.0, x.2)).collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0));
        // At most a handful by anyone, so there is room for everybody who belongs.
        let mut by: HashMap<String, u8> = HashMap::new();
        let top = v.first().map_or(1.0, |x| x.0);
        // The artist asked about is always on top, so closeness is measured against the best of the others.
        let next = v.iter().find(|x| mix::lead(&x.1) != who.to_lowercase()).map_or(top, |x| x.0);
        v.into_iter().map(|(w, mut r)| { r.right = format!("{:.3}", (w / next).min(1.0).powi(2)); r }).filter(|r| { let c = by.entry(mix::lead(r)).or_insert(0); *c += 1; *c <= if mix::lead(r) == who.to_lowercase() { 25 } else { 8 } }).take(320).collect()
    }

    /// The songs of a list. A long one is sampled all over when shuffling, or read on from `first` when not.
    fn gather(&mut self, src: &Row, go: &Go) -> Result<Vec<Row>, String> {
        if src.kind == Kind::Mix {
            let mut r = if go.known.is_empty() { self.mix(src, &[], 60) } else { go.known.clone() };
            if let (false, Some(f)) = (go.shuffle, &go.first) { if let Some(i) = r.iter().position(|x| x.uri == f.uri) { r.drain(..=i); } }
            return Ok(r)
        }
        if go.total > 0 && go.known.len() >= go.total && go.shuffle { return Ok(go.known.clone()) }
        let per = if src.kind == Kind::Playlist { 100 } else { 50 };
        let path = |at: usize| match src.kind {
            Kind::Liked => format!("/me/tracks?limit=50&offset={at}"),
            Kind::Playlist => format!("/playlists/{}/items?limit=100&offset={at}&fields=total,items(item(name,uri,duration_ms,is_playable,is_local,artists(name,uri),album(uri,images)))", src.id()),
            _ => format!("/albums/{}/tracks?limit=50&offset={at}", src.id()),
        };
        let (mut rows, total);
        if go.shuffle {
            (rows, total) = self.songs(&path(0))?;
            let mut pages: Vec<usize> = (1..total.div_ceil(per)).collect();
            while pages.len() > 7 { pages.swap_remove(rnd(pages.len())); }
            for p in pages { match self.songs(&path(p * per)) { Ok((r, _)) => rows.extend(r), Err(_) => break } }
        } else {
            // In its own order it goes on after `first`, wherever in the list that is.
            let mut at = go.first.as_ref().and_then(|f| go.known.iter().position(|r| r.uri == f.uri)).unwrap_or(0) / per;
            let mut there = go.first.is_none();
            rows = vec![];
            for turn in 0..80 {
                let (mut r, n) = match self.songs(&path(at * per)) { Ok(x) => x, Err(e) if turn == 0 => return Err(e), Err(_) => break };
                if !there { match go.first.as_ref().and_then(|f| r.iter().position(|x| x.uri == f.uri)) { Some(i) => { there = true; r.drain(..=i); } None => r.clear() } }
                rows.extend(r);
                at += 1;
                if at * per >= n || rows.len() >= 150 { break }
            }
            // It has left the list in the meantime: then from the top, unless only what comes after it was wanted.
            if !there { return if go.keep { Ok(vec![]) } else { self.gather(src, &Go::default()) } }
        }
        if src.kind == Kind::Album { for r in &mut rows { if r.img.is_empty() { r.img = src.img.clone() } } }
        Ok(rows)
    }

    /// Works out what to play, says so, and plays it.
    fn start(&mut self, gen: u64, go: Go) -> Result<(), String> {
        let mut list = go.next.clone();
        let mut first = go.first.clone();
        // An artist has no fixed list, so only starting one afresh goes through Spotify.
        if let Some(src) = go.from.as_ref().filter(|s| s.kind != Kind::Artist || first.is_none()) {
            let whole = matches!(src.kind, Kind::Playlist | Kind::Album);
            // An album or playlist in its own order is Spotify's to play, and so is one it won't list.
            let got = if src.kind == Kind::Artist || (whole && !go.shuffle) { None } else { match self.gather(src, &go) { Ok(r) if !r.is_empty() || !whole => Some(r), Err(e) if !whole => return Err(e), _ => None } };
            let Some(rows) = got else {
                if GEN.load(Relaxed) != gen { return Ok(()) }
                post(Ev::Led(gen));
                let mut body = json!({ "context_uri": src.uri });
                if let Some(f) = &first { body["offset"] = json!({ "uri": f.uri }) }
                self.play(gen, body, go.at)?;
                // Songs queued by hand go into Spotify's own queue.
                for r in go.front.iter().skip(go.waits as usize) { if GEN.load(Relaxed) == gen { let _ = self.raw("POST", &format!("/me/player/queue?uri={}&device_id={}", enc(&r.uri), enc(&self.device)), None); } }
                return Ok(());
            };
            list = if go.shuffle { mix::order(rows, first.as_slice()) } else { rows };
        }
        if first.is_none() { if list.is_empty() { return Err("There's nothing to play in there.".into()) } first = Some(list.remove(0)) }
        let first = first.unwrap();
        if !go.front.is_empty() { list.retain(|r| !go.front.iter().any(|f| f.uri == r.uri)); let mut all = go.front.clone(); all.append(&mut list); list = all }
        // Spotify takes a hundred at once. Hum keeps the whole order and hands on the rest as it goes.
        let given: Vec<String> = std::iter::once(&first).chain(list.iter().skip(go.waits as usize)).take(WINDOW).map(|r| r.uri.clone()).collect();
        let body = json!({ "uris": given });
        if GEN.load(Relaxed) != gen { return Ok(()) }
        post(Ev::Mixed(gen, first.clone(), list, given));
        self.play(gen, body, go.at)
    }
    /// The next stretch, asked for while the last few songs of this one play.
    ///
    /// Also says how many at the end of it are not from the list, but songs that go with it.
    fn more(&mut self, from: Option<Row>, seeds: Vec<Row>, mut so_far: Vec<Row>, last: Option<Row>, shuffle: bool, similar: bool) -> (Vec<Row>, usize) {
        let had = so_far.len();
        match from {
            Some(src) if src.kind == Kind::Mix && src.id() != "top" => { let o = self.mix(&src, &so_far, 40); so_far.extend(o) }
            Some(src) if !shuffle && src.listed() => if last.is_some() { so_far.extend(self.gather(&src, &Go { first: last, keep: true, ..Default::default() }).unwrap_or_default()) },
            Some(src) if matches!(src.kind, Kind::Liked | Kind::Playlist) => {
                // Only what this list still has to offer; a short one is over by now.
                let fresh = self.gather(&src, &Go { shuffle: true, ..Default::default() }).map(mix::unheard).unwrap_or_default();
                if fresh.len() >= 10 { let mut o = mix::order(fresh, &so_far); o.truncate(WINDOW); so_far.extend(o) }
            }
            _ => {}
        }
        let mut extra = 0;
        if similar && so_far.len() < had + 10 { let o = self.radio(&seeds, &so_far, 40); extra = o.len(); so_far.extend(o) }
        (so_far.split_off(had), extra)
    }

    fn play(&mut self, gen: u64, mut body: Value, at: u64) -> Result<(), String> {
        if at > 0 { body["position_ms"] = at.into() }
        for _ in 0..40 {
            if GEN.load(Relaxed) != gen { return Ok(()) }
            if self.device.is_empty() {
                let v = self.call("GET", "/me/player/devices", None)?;
                self.device = v["devices"].as_array().into_iter().flatten().find(|d| d["name"] == DEVICE).and_then(|d| d["id"].as_str()).unwrap_or("").into();
            }
            if !self.device.is_empty() {
                let r = self.raw("PUT", &format!("/me/player/play?device_id={}", enc(&self.device)), Some(body.clone()))?;
                match r.status { 200..=299 => return Ok(()), 404 => self.device.clear(), 403 => return Err("Spotify wouldn't play that. Hum needs Spotify Premium.".into()), s => return Err(format!("Spotify wouldn't play that ({s}).")) }
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        Err("The audio engine isn't connected yet. Try again in a moment.".into())
    }
}

/// Every size Spotify offers, as "64=url 300=url 640=url", so each spot loads the smallest that fits.
fn image(v: &Value) -> String {
    let mut a: Vec<(u64, &str)> = v.as_array().into_iter().flatten().filter_map(|i| Some((i["width"].as_u64().unwrap_or(640), i["url"].as_str()?))).collect();
    a.sort();
    a.iter().map(|(w, u)| format!("{w}={u}")).collect::<Vec<_>>().join(" ")
}
pub fn pick(img: &str, px: i32) -> Option<&str> {
    let mut best = None;
    for p in img.split(' ') { let (w, u) = p.split_once('=')?; best = Some(u); if w.parse::<i32>().unwrap_or(640) * 10 >= px * 9 { break } }
    best
}
/// Asks several things at once over connections of their own.
fn many(paths: Vec<String>) -> Vec<Value> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = Mutex::new(vec![Value::Null; paths.len()]);
    std::thread::scope(|s| {
        for _ in 0..paths.len().min(5) {
            let _ = std::thread::Builder::new().stack_size(512 << 10).spawn_scoped(s, || {
                let mut a = Api::new();
                a.patient = true;
                loop { let i = next.fetch_add(1, Relaxed); let Some(p) = paths.get(i) else { break }; if let Ok(v) = a.call("GET", p, None) { out.lock().unwrap()[i] = v } }
            });
        }
    });
    out.into_inner().unwrap()
}
fn links(v: &Value) -> String { v.as_array().into_iter().flatten().filter(|a| a["name"].is_string()).filter_map(|a| a["uri"].as_str()).collect::<Vec<_>>().join(" ") }
fn names(v: &Value) -> String { v.as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", ") }

fn track(t: &Value, img: &str) -> Option<Row> {
    let ms = t["duration_ms"].as_u64()? as u32;
    let art = image(&t["album"]["images"]);
    Some(Row { kind: Kind::Track, title: t["name"].as_str()?.into(), sub: names(&t["artists"]), right: clock(ms), uri: t["uri"].as_str()?.into(), img: if art.is_empty() { img.into() } else { art }, ms, by: links(&t["artists"]), album: t["album"]["uri"].as_str().unwrap_or("").into() })
}
/// Your own Spotify id, to tell your playlists from others'.
static ME: Mutex<String> = Mutex::new(String::new());
fn episode(e: &Value, show: &Row) -> Option<Row> {
    let ms = e["duration_ms"].as_u64()? as u32;
    let art = image(&e["images"]);
    let day = e["release_date"].as_str().unwrap_or("");
    let sub = if show.title.is_empty() { day.to_string() } else { show.title.clone() };
    Some(Row { sub, right: clock(ms), uri: e["uri"].as_str()?.replace("spotify:chapter:", "spotify:episode:"), img: if art.is_empty() { show.img.clone() } else { art }, ms, by: show.uri.clone(), album: show.uri.clone(), ..Row::new(Kind::Episode, e["name"].as_str()?) })
}
fn entity(e: &Value) -> Option<Row> {
    let mut uri = e["uri"].as_str()?.to_string();
    if e["type"] == "audiobook" { uri = format!("spotify:audiobook:{}", uri.rsplit(':').next()?) }
    let me = ME.lock().unwrap().clone();
    let by = if uri.contains(":playlist:") { if (!me.is_empty() && e["owner"]["id"] == me.as_str()) || e["collaborative"] == true { "mine".into() } else { String::new() } } else { links(&e["artists"]) };
    let (kind, sub, right) = match uri.split(':').nth(1)? {
        "playlist" => {
            let n = e["items"]["total"].as_u64().or(e["tracks"]["total"].as_u64());
            (Kind::Playlist, e["owner"]["display_name"].as_str().unwrap_or("").to_string(), n.map_or(String::new(), |n| format!("{n} songs")))
        }
        "album" => (Kind::Album, names(&e["artists"]), e["release_date"].as_str().unwrap_or("").chars().take(4).collect()),
        "artist" => (Kind::Artist, String::new(), String::new()),
        "show" => (Kind::Show, e["publisher"].as_str().unwrap_or("Podcast").to_string(), String::new()),
        "audiobook" => (Kind::Book, { let a = names(&e["authors"]); if a.is_empty() { "Audiobook".into() } else { a } }, String::new()),
        _ => return None,
    };
    Some(Row { kind, title: e["name"].as_str()?.into(), sub, right, uri, img: image(&e["images"]), ms: 0, by, album: String::new() })
}

/// A last-in, first-out queue: whatever you just scrolled to loads before what you scrolled past.
#[derive(Clone, Default)]
pub struct Wants(std::sync::Arc<(std::sync::Mutex<Queue>, std::sync::Condvar)>);
#[derive(Default)]
struct Queue { jobs: Vec<(String, i32)>, open: bool, live: usize, idle: usize }
impl Wants {
    pub fn add(&self, img: String, px: i32) {
        let mut q = self.0 .0.lock().unwrap();
        q.jobs.push((img, px));
        if q.jobs.len() > 90 { q.jobs.remove(0); }
        self.staff(&mut q);
        self.0 .1.notify_one();
    }
    /// Held closed during launch, so nothing competes with the first frame.
    pub fn open(&self) { let mut q = self.0 .0.lock().unwrap(); q.open = true; self.staff(&mut q) }
    fn staff(&self, q: &mut Queue) {
        while q.open && q.idle == 0 && q.live < 4 && q.jobs.len() > q.live {
            q.live += 1;
            let w = self.clone();
            let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || w.run());
        }
    }
    /// Works until there has been nothing to fetch for a while, then ends and takes its connection along.
    fn run(&self) {
        let mut http = Http::new();
        loop {
            let (img, px) = {
                let mut q = self.0 .0.lock().unwrap();
                loop {
                    if let Some(j) = q.jobs.pop() { break j }
                    q.idle += 1;
                    let (g, t) = self.0 .1.wait_timeout(q, Duration::from_secs(6)).unwrap();
                    q = g;
                    q.idle -= 1;
                    if t.timed_out() && q.jobs.is_empty() { q.live -= 1; return }
                }
            };
            if let Some(im) = cached(&img, px).or_else(|| {
                let r = http.send("GET", pick(&img, px)?, "", &[]).ok().filter(|r| r.status == 200)?;
                let im = decode(&r.body, px)?;
                store::save(&file(&img, px), &im.px.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>());
                Some(im)
            }) { post(Ev::Cover(img, px, im)) }
        }
    }
}

fn file(img: &str, px: i32) -> String {
    let id: String = pick(img, px).and_then(|u| u.rsplit('/').next()).unwrap_or("x").chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    format!("covers/{id}-{px}")
}
/// Pictures are stored as ready-to-draw pixels, so showing one again is a single file read with no decoding.
pub fn cached(img: &str, px: i32) -> Option<Image> {
    let b = std::fs::read(store::path(&file(img, px))).ok()?;
    (b.len() == (px * px * 4) as usize).then(|| Image { w: px, h: px, px: b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect() })
}

fn decode(d: &[u8], size: i32) -> Option<Image> {
    let mut j = zune_jpeg::JpegDecoder::new(zune_core::bytestream::ZCursor::new(d));
    let px = j.decode().ok()?;
    let (w, h) = j.dimensions()?;
    let ch = px.len() / (w * h);
    // Centre square, then area average when shrinking or bilinear when growing.
    let side = w.min(h);
    let (ox, oy) = ((w - side) / 2, (h - side) / 2);
    let at = |x: usize, y: usize| { let i = ((y + oy) * w + x + ox) * ch; if ch >= 3 { [px[i] as f32, px[i + 1] as f32, px[i + 2] as f32] } else { [px[i] as f32; 3] } };
    let n = size as usize;
    let k = side as f32 / n as f32;
    let reach = k.max(1.0);
    let span: Vec<Vec<(usize, f32)>> = (0..n).map(|x| {
        let f = (x as f32 + 0.5) * k - 0.5;
        let mut v: Vec<(usize, f32)> = ((f - reach).ceil().max(0.0) as usize..=((f + reach).floor().max(0.0) as usize).min(side - 1)).map(|u| (u, (1.0 - (u as f32 - f).abs() / reach).max(0.0))).collect();
        let sum: f32 = v.iter().map(|p| p.1).sum();
        for p in &mut v { p.1 /= sum.max(1e-4) }
        v
    }).collect();
    let mut mid = vec![[0f32; 3]; n * side];
    for y in 0..side { for (x, s) in span.iter().enumerate() { let m = &mut mid[y * n + x]; for &(u, g) in s { let p = at(u, y); for i in 0..3 { m[i] += p[i] * g } } } }
    let mut out = vec![0u32; n * n];
    for (y, s) in span.iter().enumerate() { for x in 0..n {
        let mut c = [0.5f32; 3];
        for &(v, g) in s { for i in 0..3 { c[i] += mid[v * n + x][i] * g } }
        out[y * n + x] = (c[0].min(255.0) as u32) << 16 | (c[1].min(255.0) as u32) << 8 | c[2].min(255.0) as u32;
    } }
    Some(Image { w: size, h: size, px: out })
}

pub const GRID: usize = 24;
/// Pools of colour over a dark base. Pools stay apart, so opposite hues never blend into brown.
pub fn pools(base: u32, c: [u32; 4]) -> Vec<[f32; 3]> {
    let f = |c: u32| [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32];
    let at = [(0.5f32, 1.12f32, 0.75f32), (0.0, -0.1, 0.7), (1.0, -0.15, 0.6), (0.5, 0.5, 0.01)];
    (0..GRID * 15).map(|i| {
        let (x, y) = ((i % GRID) as f32 / (GRID - 1) as f32, (i / GRID) as f32 / 14.0);
        let mut o = f(base);
        for ((bx, by, r), b) in at.into_iter().zip(c.map(f)) {
            let k = (1.0 - (x - bx).hypot(y - by) / r).max(0.0);
            let k = k * k * (3.0 - 2.0 * k) * 0.85;
            for q in 0..3 { o[q] += (b[q] - o[q]) * k }
        }
        o
    }).collect()
}
/// Mood of a cover: its strongest colours as pools for the window, and one bright accent.
pub fn mood(im: &Image) -> (Vec<[f32; 3]>, u32) {
    let mut bins = [[0.0f32; 4]; 24];
    let mut n = 0.0;
    for p in im.px.iter().step_by((im.px.len() / 6000).max(1) | 1) {
        let p = [(p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32];
        let (h, s, l) = hsl(p);
        let e = s * (1.0 - (2.0 * l - 1.0).abs()) + 0.001;
        let b = &mut bins[(h * 24.0) as usize % 24];
        for q in 0..3 { b[q] += p[q] * e }
        b[3] += e;
        n += 1.0;
    }
    let mut top: Vec<(f32, f32, f32)> = Vec::new();
    for _ in 0..3 {
        let far = |i: usize| top.iter().all(|t| { let d = (i as f32 / 24.0 - t.0).abs(); d.min(1.0 - d) > 0.1 });
        let Some(b) = (0..24).filter(|&i| bins[i][3] > 0.012 * n && far(i)).max_by(|&a, &b| bins[a][3].total_cmp(&bins[b][3])) else { break };
        let b = bins[b];
        let (h, s, _) = hsl([b[0] / b[3], b[1] / b[3], b[2] / b[3]]);
        top.push((h, s, b[3]));
    }
    if top.is_empty() { return (pools(0x0e0e11, [0x2c2b31, 0x1b1b20, 0x17171b, 0]), 0xe9e6e1) }
    let c = |i: usize, l: f32| { let t = top[i.min(top.len() - 1)]; rgb(t.0, (t.1 * 0.85).clamp(0.12, 0.6), l) };
    (pools(rgb(top[0].0, 0.14, 0.055), [c(0, 0.23), c(0, 0.115), c(0, 0.08), 0]), rgb(top[0].0, top[0].1.clamp(0.6, 0.9), 0.72))
}

fn hsl(p: [f32; 3]) -> (f32, f32, f32) {
    let [r, g, b] = p.map(|v| v / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((mx + mn) / 2.0, mx - mn);
    if d < 1e-4 { return (0.0, 0.0, l) }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-4);
    let h = if mx == r { ((g - b) / d).rem_euclid(6.0) } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h / 6.0, s, l)
}
fn rgb(h: f32, s: f32, l: f32) -> u32 {
    let f = |n: f32| { let k = (n + h * 12.0) % 12.0; ((l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0) as u32 };
    f(0.0) << 16 | f(8.0) << 8 | f(4.0)
}

fn b64(d: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() { s.push(T[(n >> (18 - 6 * i)) as usize & 63] as char) }
    }
    s
}
pub fn noise(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    unsafe { assert_eq!(BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), n as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG), 0) }
    b
}
fn random(n: usize) -> String { b64(&noise(n)) }
fn sha256(d: &[u8]) -> [u8; 32] {
    let mut o = [0u8; 32];
    unsafe { assert_eq!(BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, d.as_ptr(), d.len() as u32, o.as_mut_ptr(), 32), 0) }
    o
}

/// Prints the shape of a few replies, never their contents.
#[cfg(feature = "dev")]
pub fn diagnose() -> String {
    let mut a = Api::new();
    // HUM_RADIO="title|artist": what would follow that song.
    if let Ok(q) = std::env::var("HUM_RADIO") {
        let (t, by) = q.split_once('|').unwrap();
        let seed = Row { title: t.into(), sub: by.into(), uri: "spotify:track:seed".into(), ..Row::new(Kind::Track, t) };
        let t0 = Instant::now();
        let rows = a.radio(std::slice::from_ref(&seed), std::slice::from_ref(&seed), 40);
        let s1 = t0.elapsed().as_secs_f32();
        let t0 = Instant::now();
        a.radio(std::slice::from_ref(&seed), std::slice::from_ref(&seed), 40);
        return format!("{} songs, {s1:.1} s the first time, {:.2} s after\n{}", rows.len(), t0.elapsed().as_secs_f32(), rows.iter().map(|r| format!("{} - {}\n", r.sub, r.title)).collect::<String>());
    }
    // HUM_RAW=file with one path a line: whole replies, for working out a feature. Stays on this PC.
    if let Some(f) = std::env::var_os("HUM_RAW") {
        let mut out = vec![];
        for p in std::fs::read_to_string(f).unwrap_or_default().lines() { if let Ok(r) = a.raw("GET", p, None) { out.push(json!({ "path": p, "status": r.status, "body": serde_json::from_slice::<Value>(&r.body).unwrap_or_default() })); } }
        return Value::from(out).to_string();
    }
    let keys = |v: &Value| v.as_object().map(|o| o.iter().map(|(k, v)| format!("{k}:{}", match v { Value::Null => "null", Value::Bool(_) => "bool", Value::Number(_) => "num", Value::String(_) => "str", Value::Array(_) => "arr", Value::Object(_) => "obj" })).collect::<Vec<_>>().join(" ")).unwrap_or_else(|| "not an object".into());
    let mut out = String::new();
    let asked = std::env::var("HUM_ASK").unwrap_or("/me/playlists?limit=50&offset=0 /me/albums?limit=50&offset=0 /me/tracks?limit=1 /me/player/devices".into());
    for p in asked.split(' ') {
        match a.raw("GET", p, None) {
            Ok(r) => { let v: Value = serde_json::from_slice(&r.body).unwrap_or_default(); let i = ["tracks", "artists", "albums"].iter().map(|k| &v[*k]["items"]).find(|x| x.is_array()).unwrap_or(if v["tracks"].is_array() { &v["tracks"] } else { &v["items"] }); out += &format!("{p} -> {} retry {} bytes {} total {} items {} | top: {} | first: {}\n", r.status, r.retry, r.body.len(), v["total"], i.as_array().map_or(-1, |x| x.len() as i64), keys(&v), keys(&i[0])) }
            Err(e) => out += &format!("{p} -> {e}\n"),
        }
    }
    out
}
