//! The player, the shelves and everything that moves. Coordinates here are DPI-independent.
use crate::{api::{self, Go, Job, Wants}, engine::Engine, gfx::{mix, Canvas, Image}, mix as lineup, store::{self, Kind, Row, Settings}, text::{Font, Text}, Ev};
use serde_json::json;
use std::{collections::HashMap, f32::consts::{PI, TAU}, sync::{atomic::Ordering::Relaxed, mpsc::Sender, Arc}};

#[path = "pop.rs"]
mod pop;
#[path = "page.rs"]
mod page;
#[path = "now.rs"]
mod now;
pub use pop::{Act, Pop};

const WHITE: u32 = 0xffffff;
const INK: u32 = 0x17131c;
const PEACH: u32 = 0xffb48c;
const PAD: f32 = 40.0;
const HEAD: f32 = 68.0;
const TILE: f32 = 54.0;
const THUMB: f32 = 17.0;
const HERO: f32 = 66.0;
const ROW: f32 = 48.0;
const CARD: f32 = 170.0;
const BAR: f32 = 64.0;
const TITLE_CELL: u32 = u32::MAX;

pub struct Pen<'a> { pub c: &'a mut Canvas, pub t: &'a mut Text, pub s: f32 }
impl Pen<'_> {
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, f: Font, v: &str, x: f32, y: f32, max: f32, c: u32, a: f32) -> f32 { let s = self.s; self.t.draw(self.c, f, v, x * s, y * s, max * s, c, a) / s }
    fn mid(&mut self, f: Font, v: &str, cx: f32, y: f32, max: f32, c: u32, a: f32) -> f32 { let w = self.width(f, v).min(max); self.text(f, v, cx - w / 2.0, y, max, c, a); w }
    fn width(&mut self, f: Font, v: &str) -> f32 { self.t.width(f, v) / self.s }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32, a: f32) { let s = self.s; self.c.rect(x * s, y * s, w * s, h * s, c, a) }
    #[allow(clippy::too_many_arguments)]
    fn round(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32, a: f32) { let s = self.s; self.c.round(x * s, y * s, w * s, h * s, r * s, c, a) }
    fn sheet(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, paint: impl Fn(f32, f32, f32) -> (u32, f32)) { let s = self.s; self.c.sheet([x * s, y * s, w * s, h * s], r * s, |x, y, d| paint(x / s, y / s, d / s)) }
    /// A small pane: brighter towards the top, with a rim that catches the light.
    fn glass(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, base: u32, a: f32) {
        self.sheet(x, y, w, h, r, |_, _, _| (base, 0.82 * a));
        self.sheet(x, y, w, h, r, |_, v, d| { let k = v / h; (WHITE, a * (0.10 * (1.0 - k) + 0.02 + (1.0 - d / 1.1).clamp(0.0, 1.0) * (0.34 - 0.26 * k))) });
    }
    fn circle(&mut self, x: f32, y: f32, r: f32, c: u32, a: f32) { let s = self.s; self.c.circle(x * s, y * s, r * s, c, a) }
    fn disc(&mut self, x: f32, y: f32, r: f32, im: &Image, a: f32) { let s = self.s; self.c.disc(x * s, y * s, r * s, im, a) }
    #[allow(clippy::too_many_arguments)]
    fn arc(&mut self, x: f32, y: f32, r: f32, th: f32, from: f32, to: f32, c: u32, a: f32) { let s = self.s; self.c.arc(x * s, y * s, r * s, th * s, from, to, c, a) }
    fn line(&mut self, a: (f32, f32), b: (f32, f32), t: f32, c: u32, al: f32) { let s = self.s; self.c.line((a.0 * s, a.1 * s), (b.0 * s, b.1 * s), t * s, c, al) }
    fn path(&mut self, p: &[(f32, f32)], c: u32, a: f32) { let s = self.s; let q: Vec<_> = p.iter().map(|p| (p.0 * s, p.1 * s)).collect(); self.c.path(&q, c, a) }
    /// True when nothing in this rectangle is being repainted right now.
    fn skip(&self, x: f32, y: f32, w: f32, h: f32) -> bool { let s = self.s; self.c.misses(x * s, y * s, w * s, h * s) }
    fn clip(&mut self, x: f32, y: f32, w: f32, h: f32) { let s = self.s; self.c.clip(x * s, y * s, w * s, h * s) }
}

#[derive(Clone, Copy, Default)]
struct Spring { v: f32, vel: f32, to: f32 }
impl Spring {
    fn at(v: f32) -> Self { Spring { v, vel: 0.0, to: v } }
    /// Returns true while visibly moving.
    fn step(&mut self, dt: f32, k: f32, d: f32, eps: f32) -> bool {
        let n = (dt / 0.004).ceil().clamp(1.0, 12.0);
        let h = (dt / n).min(0.008);
        for _ in 0..n as usize { self.vel += ((self.to - self.v) * k - self.vel * d) * h; self.v += self.vel * h; }
        if (self.to - self.v).abs() < eps && self.vel.abs() < eps * 20.0 { self.v = self.to; self.vel = 0.0; false } else { true }
    }
}
fn ease(v: &mut f32, to: f32, rate: f32, dt: f32, eps: f32) -> bool { *v += (to - *v) * (1.0 - (-rate * dt).exp()); if (to - *v).abs() < eps { *v = to; false } else { true } }
fn out(t: f32) -> f32 { 1.0 - (1.0 - t).powi(3) }
fn back(t: f32) -> f32 { let u = t - 1.0; 1.0 + 2.4 * u * u * u + 1.4 * u * u }
pub fn clock(ms: u32) -> String { let s = ms / 1000; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab { Home, Playlists, Albums, Artists, Podcasts, Liked }
const TABS: [(Tab, &str); 6] = [(Tab::Home, "Home"), (Tab::Playlists, "Playlists"), (Tab::Artists, "Artists"), (Tab::Albums, "Albums"), (Tab::Podcasts, "Podcasts"), (Tab::Liked, "Liked")];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit { Cell(usize), Badge(usize), Toggle, Stop, Prev, Next, Like, Shuffle, Repeat, Seek, Volume, Tab(usize), Search, Expand, Queue(usize), Quiet, Back, Min, Max, Close, PlayAll, ShuffleAll, Copy, Web, Submit, Field,
    /// A name that leads somewhere / the bass button and its slider / the queue / a song off a list / part of a pop-up, and beside it.
    Link(usize), Bass, Depth, Line, Drop(usize), Pop(usize), Aside, More, Radio, Follow, Clear, New, Find, Sort, Chip(usize), Phone, Moon,
    /// All of what a shelf shows some of / save as a playlist / put together anew / the words or what's next, and one line of them.
    All, Keep, Again, Words(bool), Sing(usize) }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step { Client, Key, Pair, Done }
#[derive(Clone, Copy, PartialEq, Debug)]
enum Style { Shelf, Grid, Rows, Lines }

#[derive(Clone)]
struct Sec { title: String, style: Style, rows: Vec<Row> }
#[derive(Clone, Copy)]
struct Cell { x: f32, y: f32, w: f32, h: f32, sec: u16, i: u32 }
struct Page { id: u64, tab: Option<Tab>, hero: Option<Row>, query: Option<String>, secs: Vec<Sec>, total: usize, seen: usize, loading: bool, note: String, scroll: f32, goal: f32, sel: Option<usize>, age: f32, dir: f32, cells: Vec<Cell>, tall: f32, laid: (u32, usize),
    /// The kind of thing searched for, and for a list: every song in it, what is looked for and how it's sorted.
    chip: u8, all: Vec<Row>, find: Option<String>, sort: u8, saved: bool }

#[derive(Default)]
pub struct Now { pub row: Option<Row>, pub loaded: bool, pub playing: bool, pos: (f64, f64, f64), liked: bool, shuffle: bool, repeat: String, volume: f32, context: String }

struct Cover { px: i32, im: Arc<Image>, born: f64, used: u64 }
pub struct Covers { map: HashMap<String, Vec<Cover>>, asked: HashMap<(String, i32), f64>, bytes: usize, tick: u64, pub wants: Wants, sync: bool, fresh: f64 }
impl Covers {
    fn get(&mut self, img: &str, px: i32) -> Option<(Arc<Image>, f32)> {
        if img.is_empty() { return None }
        self.tick += 1;
        let (tick, now) = (self.tick, api::now());
        #[cfg(feature = "dev")]
        if img.starts_with("demo") && !self.map.get(img).is_some_and(|v| v.iter().any(|c| c.px == px)) { self.put(img.into(), px, crate::dev::cover(img, px), 0.0) }
        if let Some(v) = self.map.get_mut(img) {
            if let Some(c) = v.iter_mut().find(|c| c.px == px) { c.used = tick; return Some((c.im.clone(), ((now - c.born) / 260.0).clamp(0.0, 1.0) as f32)) }
        }
        if self.sync { if let Some(im) = api::cached(img, px) { self.put(img.into(), px, im, 0.0); return self.get(img, px) } }
        let k = (img.to_string(), px);
        if self.asked.get(&k).is_none_or(|t| now - t > 6000.0) { self.asked.insert(k, now); self.wants.add(img.into(), px); }
        // Until the right size arrives, stand in with whichever size we already have.
        self.map.get(img)?.iter().max_by_key(|c| c.px).map(|c| (c.im.clone(), 1.0))
    }
    fn put(&mut self, img: String, px: i32, im: Image, born: f64) {
        self.asked.remove(&(img.clone(), px));
        self.bytes += im.px.len() * 4;
        self.fresh = born;
        self.map.entry(img).or_default().push(Cover { px, im: Arc::new(im), born, used: self.tick });
        while self.bytes > 10 << 20 {
            let Some((k, i)) = self.map.iter().flat_map(|(k, v)| v.iter().enumerate().map(move |(i, c)| (c.used, k, i))).min().map(|m| (m.1.clone(), m.2)) else { break };
            let v = self.map.get_mut(&k).unwrap();
            self.bytes -= v.remove(i).im.px.len() * 4;
            if v.is_empty() { self.map.remove(&k); }
        }
    }
}

pub struct App {
    pub s: f32,
    pub zoom: f32,
    pub settings: Settings,
    /// Two workers, so pressing play never waits for a list to load.
    pub jobs: Sender<Job>,
    pub ctl: Sender<Job>,
    pub engine: Engine,
    pub step: Step,
    pub quit: bool,
    pub minimize: bool,
    pub maximize: bool,
    pub rezoom: bool,
    pub copy: Option<String>,
    pub calm: bool,
    pub partial: bool,
    pub now: Now,
    pub covers: Covers,
    size: (f32, f32),
    pages: Vec<Page>,
    ids: u64,
    data: HashMap<&'static str, Vec<Row>>,
    queue: Vec<Row>,
    note: String,
    note_until: f64,
    toast: f32,
    busy: bool,
    field: String,
    zones: Vec<([f32; 4], Hit)>,
    hover: Option<Hit>,
    drag: Option<(Hit, f32)>,
    mood_old: Option<Vec<[f32; 3]>>,
    /// Whether the current colours have been on screen. Only then is there something to fade from.
    mood_seen: bool,
    bg_t: f32,
    mood: Vec<[f32; 3]>,
    mood_of: String,
    accent: [f32; 3],
    accent_to: u32,
    isle: u32,
    big: Spring,
    open_big: bool,
    /// How lively the little bars beside a playing song are: up with the music, down to a rest when it stops.
    spin: f32,
    drop: Spring,
    drop_dir: f32,
    old: Option<String>,
    morph: f32,
    press: Spring,
    ring: f32,
    heart: f32,
    burst: f32,
    pill: (Spring, Spring),
    glow: (Spring, Spring, Spring),
    glow_a: f32,
    hot: HashMap<usize, f32>,
    flight: Option<([f32; 3], Spring)>,
    time: f32,
    beat: bool,
    /// A song waiting to continue where the last session stopped.
    resume: bool,
    /// Whether `queue` is Hum's own running order. If not, Spotify is leading and only reports it.
    own: bool,
    /// How much of `queue` Spotify has been given, and how many songs before this one it still knows.
    sent: usize,
    head: usize,
    /// What played before this song, latest last.
    past: Vec<Row>,
    /// What the music should go on being like once the chosen songs are over.
    seeds: Vec<Row>,
    /// Next was pressed before anything was there to go to.
    hurry: bool,
    /// The songs Spotify was given last, in order. At the end of them it starts over by itself.
    given: Vec<String>,
    /// How many songs at the end of the queue don't come from the list, but go with it.
    extra: usize,
    /// A selection that is on in the order it was shown in, for repeating it.
    told: Vec<Row>,
    /// Music that was asked for replaces what is lined up, instead of going on with it.
    anew: bool,
    /// Whether Spotify says it has nothing left after this song was asked for.
    probing: bool,
    /// Everything lined up has played. Until something new starts, what the engine says is about songs nobody picked.
    done: bool,
    /// Shuffle was turned on or off while nothing was playing: what follows is worked out when it goes on.
    rework: bool,
    /// When to ask for more songs again after none came.
    again: f64,
    /// Goes on with songs that fit once a list is over.
    pub similar: bool,
    /// More songs have been asked for / the one song handed over by itself, so the music joins on without a gap.
    asked: bool,
    bridge: Option<String>,
    /// A full list of what's ahead has been requested from Spotify.
    counting: bool,
    /// Where playback was told to pick up, until when that counts: position in the song, deadline.
    aim: Option<(f64, f64)>,
    /// The engine is on the song shown here. Until then its reports are about something older.
    synced: bool,
    /// Options still have to be handed to an engine that starts with everything off.
    fresh: bool,
    /// When playing should have been confirmed by.
    due: Option<f64>,
    /// You pressed pause, so stopping is not the end of a list.
    held: bool,
    /// Music has been asked for and the worker hasn't said yet what it will be.
    pending: bool,
    /// Whatever song comes is the right one: a list was started that only Spotify can see into.
    any: bool,
    /// Paused before the sound had even started: whatever comes is to be stopped at once.
    cancel: bool,
    /// A bridge that isn't wanted any more but still waits in Spotify's queue, and whether it's being skipped.
    stray: Vec<(String, bool)>,
    said: String,
    /// Music was cut off by the engine going away, and goes on once it is back.
    revive: bool,
    revived: f64,
    pub up: bool,
    /// Where the names on screen lead, and what is open on top of everything.
    links: Vec<Row>,
    pub pop: Option<Pop>,
    pop_t: f32,
    pop_scroll: f32,
    /// How many songs at the front of the queue were put there by hand.
    mine: usize,
    /// The booster: how much, which kind, and how much the last time it was on.
    bass: (u32, u32, u32),
    bass_t: f32,
    pulse: f32,
    /// A song being carried to another place in its list: which one, where the pointer took it, where it is now.
    lift: Option<(usize, f32, f32)>,
    pressed: (f32, f32),
    at_y: f32,
    pub sleep_at: Option<f64>,
    sleep_song: bool,
    /// The words of the song, and whether the big view shows them.
    words: Option<now::Words>,
    words_on: bool,
    /// The button the pointer rests on and since when, for saying what it does.
    tip_of: Option<(Hit, f64)>,
    tip_t: f32,
    /// The last song written into the history, how far episodes were heard, and how good the sound is.
    noted: String,
    places: HashMap<String, u32>,
    quality: String,
    /// A version newer than this one, if there is one.
    newer: String,
    /// Only the bar, in a small window over everything else.
    pub mini: bool,
    pub resize_mini: bool,
    fetched: (f64, f64),
    written: (u64, usize),
    mouse: f32,
    /// Set when the engine has just been busy and will soon have memory to give back.
    pub settle_engine: bool,
    saved: f32,
    beat_at: i64,
}

/// What the window looks like before any cover has coloured it.
fn dusk() -> Vec<[f32; 3]> { api::pools(0x0f0d13, [0x3a2230, 0x1d1826, 0x181a26, 0]) }

struct Bar { x: f32, y: f32, w: f32, mid: f32, end: f32 }

impl App {
    pub fn new(s: f32, size: (i32, i32), settings: Settings, (jobs, ctl): (Sender<Job>, Sender<Job>), engine: Engine) -> Self {
        let zoom = settings.num("zoom", 100) as f32 / 100.0;
        let s = s * zoom;
        let step = if settings.get("client").is_empty() || !store::path("session").exists() { Step::Client }
            else if settings.get("keyed") != "1" { Step::Key } else if settings.get("paired") != "1" { Step::Pair } else { Step::Done };
        let row = store::load_rows("last").and_then(|v| v.into_iter().next());
        let now = Now { row, volume: settings.num("volume", 60) as f32 / 100.0, context: settings.get("context").into(), repeat: "off".into(), shuffle: settings.get("shuffle") != "0", ..Default::default() };
        let data = ["recent", "top", "artists", "playlists", "albums", "shows", "books", "following", "news", "searched"].into_iter().filter_map(|n| Some((n, store::load_rows(n)?))).collect();
        let covers = Covers { map: HashMap::new(), asked: HashMap::new(), bytes: 0, tick: 0, wants: Wants::default(), sync: true, fresh: 0.0 };
        let rest = Spring::at;
        let own = settings.get("own") != "0";
        let bass = (settings.num("bass", 0) as u32, settings.num("bass_kind", 1) as u32, settings.num("bass_last", 60) as u32);
        crate::bass::speaker(settings.get("speaker"));
        crate::bass::set(bass.0, bass.1);
        let mut a = App { s, zoom, settings, jobs, ctl, engine, step, quit: false, minimize: false, maximize: false, rezoom: false, copy: None, calm: false, partial: false, now, covers, size: (size.0 as f32 / s, size.1 as f32 / s),
            pages: vec![], ids: 0, data, queue: vec![], note: String::new(), note_until: 0.0, toast: 0.0, busy: false, field: String::new(), zones: vec![], hover: None, drag: None, mood_old: None, mood_seen: false, bg_t: 1.0,
            mood: dusk(), mood_of: String::new(), accent: split(PEACH), accent_to: PEACH, isle: 0x231f29, big: rest(0.0), open_big: false, spin: 0.0, drop: rest(1.0), drop_dir: 1.0, old: None, morph: 0.0, press: rest(1.0), ring: 0.0, heart: 0.0, burst: 1.0,
            pill: (rest(0.0), rest(0.0)), glow: (rest(0.0), rest(0.0), rest(0.0)), glow_a: 0.0, hot: HashMap::new(), flight: None, time: 0.0, beat: true, beat_at: 0, resume: false, settle_engine: false, saved: 0.0,
            own, sent: 0, head: 0, past: vec![], given: vec![], extra: 0, told: vec![], anew: false, probing: false, done: false, rework: false, again: 0.0, similar: true, seeds: vec![], hurry: false, asked: false, bridge: None, counting: false, aim: None, synced: false, fresh: true, links: vec![], pop: None, pop_t: 0.0, pop_scroll: 0.0, mine: 0, bass, bass_t: 0.0, pulse: 0.0, lift: None, pressed: (0.0, 0.0), at_y: 0.0, sleep_at: None, sleep_song: false, words: None, words_on: false, tip_of: None, tip_t: 0.0, noted: String::new(), places: HashMap::new(), quality: String::new(), newer: String::new(), mini: false, resize_mini: false, due: None, held: true, pending: false, any: false, cancel: false, stray: vec![], said: String::new(), revive: false, revived: 0.0, up: false, fetched: (0.0, 0.0), written: (0, 0), mouse: 0.0 };
        if let Some(r) = &a.now.row {
            let at = a.settings.num("at", 0).clamp(0, r.ms as i32) as f64;
            a.now.pos = (at, 0.0, 0.0);
            a.resume = true;
            a.queue = store::load_rows("queue").unwrap_or_default();
            (a.mine, a.extra) = (a.settings.num("mine", 0).max(0) as usize, a.settings.num("extra", 0).max(0) as usize);
            a.told = store::load_rows("told").unwrap_or_default();
            // An older version could end up with Spotify looping the last few songs of a list. That is not worth going on with.
            if a.settings.get("v") != "3" { let mut seen = std::collections::HashSet::new(); if !a.own || !a.queue.iter().all(|q| seen.insert(q.uri.clone())) { a.queue.clear(); a.own = true } }
            if a.now.context.starts_with("spotify:webapi") { a.now.context.clear() }
            if a.now.context.is_empty() { a.seeds = a.now.row.iter().cloned().collect() }
            a.mine = a.mine.min(a.queue.len());
            a.extra = a.extra.min(a.queue.len() - a.mine);
        }
        a.similar = a.settings.get("similar") != "0";
        a.words_on = a.settings.get("words") == "1";
        a.places = std::fs::read_to_string(store::path("places")).unwrap_or_default().lines().filter_map(|l| l.split_once(' ')).filter_map(|(k, v)| Some((k.into(), v.parse().ok()?))).collect();
        a.open_tab(Tab::Home);
        a.page().age = 9.0;
        a
    }

    pub fn launched(&mut self) { self.covers.sync = false; self.covers.wants.open() }
    /// Network and engine work, started only once the first frame is on screen.
    pub fn wake(&mut self) {
        match self.step {
            Step::Done => { self.engine.start(); self.refresh();
                // Left by an update that had to restart Hum mid-song: carry straight on.
                if std::fs::remove_file(store::path("carry-on")).is_ok() { self.toggle() }
            }
            Step::Pair => self.engine.start(),
            _ => {}
        }
    }
    /// Hum stays open for days, so what it shows is brought up to date when you come back to it.
    pub fn refresh(&mut self) {
        if self.step != Step::Done { return }
        let t = api::now();
        if t - self.fetched.0 > 10.0 * 60e3 { self.fetched.0 = t; let _ = self.jobs.send(Job::Home); }
        if t - self.fetched.1 > 60.0 * 60e3 { self.fetched.1 = t; let _ = self.jobs.send(Job::Library); let _ = self.jobs.send(Job::News); }
        let _ = self.jobs.send(Job::Pool);
        let day = (t / 86400e3) as i32;
        if self.settings.get("updates") != "0" && self.settings.num("asked_on", 0) != day { self.settings.set("asked_on", day); crate::words::newer() }
    }
    pub fn resize(&mut self, w: i32, h: i32) { self.size = (w as f32 / self.s, h as f32 / self.s); self.mood_old = None; self.mood_seen = false; }
    pub fn rescale(&mut self, s: f32, w: i32, h: i32) { self.s = s; self.resize(w, h) }

    pub fn position(&self) -> f64 {
        let (p, at, speed) = self.now.pos;
        let len = self.now.row.as_ref().map_or(0.0, |r| r.ms as f64);
        (if self.now.playing { p + (api::now() - at) * speed } else { p }).clamp(0.0, len.max(1.0))
    }
    pub fn note_left(&self) -> Option<u32> { (!self.note.is_empty()).then(|| (self.note_until - api::now()).max(1.0) as u32 + 1) }
    pub fn playing(&self) -> bool { self.now.playing }

    fn page(&mut self) -> &mut Page { self.pages.last_mut().unwrap() }
    fn say(&mut self, s: impl Into<String>) { self.note = s.into(); self.note_until = api::now() + 5000.0; }
    fn px(&self, r: f32) -> i32 { (r * 2.0 * self.s).round() as i32 }

    fn bar(&self) -> Bar {
        if self.mini { return Bar { x: 0.0, y: self.size.1 - BAR, w: self.size.0, mid: self.size.0 / 2.0, end: self.size.0 - 28.0 } }
        let w = (self.size.0 - PAD * 2.0).min(860.0);
        let x = (self.size.0 - w) / 2.0;
        Bar { x, y: self.size.1 - 20.0 - BAR, w, mid: x + w / 2.0, end: x + w - 28.0 }
    }
    /// Where the expanded cover sits: centre and radius.
    fn stage(&self) -> [f32; 3] {
        let (w, h) = self.size;
        let r = ((h - HEAD - BAR - 110.0) / 2.0).clamp(90.0, 158.0);
        [w / 2.0 - r - 36.0, HEAD + (h - HEAD - BAR - 40.0) / 2.0, r]
    }
    fn cover_at(&self) -> [f32; 3] {
        let (b, g, k) = (self.bar(), self.stage(), self.big.v);
        let f = [b.x + 34.0, b.y + BAR / 2.0, 22.0];
        [f[0] + (g[0] - f[0]) * k, f[1] + (g[1] - f[1]) * k, f[2] + (g[2] - f[2]) * k]
    }

    // ---- pages --------------------------------------------------------------------------

    fn blank(&mut self) -> Page { self.ids += 1; Page { id: self.ids, tab: None, hero: None, query: None, secs: vec![], total: 0, seen: 0, loading: false, note: String::new(), scroll: 0.0, goal: 0.0, sel: None, age: 0.0, dir: 1.0, cells: vec![], tall: 0.0, laid: (0, 0), chip: 0, all: vec![], find: None, sort: 0, saved: false } }
    fn settle(&mut self) { *api::SHOWN.lock().unwrap() = self.pages.iter().map(|p| p.id).collect(); self.hot.clear(); self.glow_a = 0.0; self.hover = None; }

    fn tab_secs(&self, t: Tab) -> Vec<Sec> {
        let d = |n: &str| self.data.get(n).cloned().unwrap_or_default();
        let sec = |t: &str, style, rows| Sec { title: t.into(), style, rows };
        let mut v = match t {
            Tab::Home => vec![sec("Recent", Style::Shelf, d("recent")), sec("Made for you", Style::Shelf, self.mixes()), sec("On repeat", Style::Rows, d("top").into_iter().take(6).collect()), sec("New from your artists", Style::Shelf, d("news")), sec("Playlists", Style::Shelf, d("playlists")), sec("Artists", Style::Shelf, d("artists")), sec("Albums", Style::Shelf, d("albums"))],
            Tab::Playlists => { let mut new = Row::new(Kind::Playlist, "New playlist"); new.uri = "new".into(); let mut v = d("playlists"); v.insert(0, new); vec![sec("", Style::Grid, v)] }
            Tab::Artists => vec![sec("Following", Style::Grid, d("following")), sec("You play the most", Style::Grid, d("artists"))],
            Tab::Podcasts => vec![sec("Podcasts", Style::Grid, d("shows")), sec("Audiobooks", Style::Grid, d("books"))],
            Tab::Albums => vec![sec("", Style::Grid, d("albums"))],
            Tab::Liked => vec![],
        };
        v.retain(|s| !s.rows.is_empty());
        v
    }
    fn open_tab(&mut self, t: Tab) {
        if t == Tab::Liked {
            self.pages.clear();
            let mut r = Row::new(Kind::Liked, "Liked Songs");
            r.uri = "liked".into();
            self.open(r, None);
            self.page().tab = Some(Tab::Liked);
            return;
        }
        let mut p = self.blank();
        p.tab = Some(t);
        p.secs = self.tab_secs(t);
        p.loading = p.secs.is_empty() && self.fetched.1 == 0.0;
        if t == Tab::Podcasts { p.note = "No podcasts saved yet. Search for one and save it.".into() }
        self.pages = vec![p];
        self.flight = None;
        self.settle();
    }
    fn refresh_tabs(&mut self) {
        for i in 0..self.pages.len() {
            if let Some(t) = self.pages[i].tab.filter(|t| *t != Tab::Liked) {
                let s = self.tab_secs(t);
                let p = &mut self.pages[i];
                if p.secs.is_empty() && !s.is_empty() { p.age = 0.0 }
                p.secs = s;
                p.laid.1 = usize::MAX;
            }
        }
    }
    fn open(&mut self, r: Row, from: Option<[f32; 3]>) {
        let rows = store::load_rows(&format!("lists/{}", r.id())).unwrap_or_default();
        let mut p = self.blank();
        p.loading = true;
        p.total = rows.len();
        let style = if r.kind == Kind::Artist { Style::Grid } else { Style::Rows };
        p.secs = vec![Sec { title: String::new(), style, rows }];
        p.hero = Some(r.clone());
        let id = p.id;
        self.pages.push(p);
        self.flight = from.map(|f| (f, Spring { v: 0.0, vel: 0.0, to: 1.0 }));
        self.settle();
        // A mix stays the same for the day, unless you ask for another.
        if r.kind == Kind::Mix { let p = self.page(); let n = p.secs[0].rows.len(); if n > 0 && store::age(&format!("lists/{}", r.id())) < 20 * 3600 { (p.loading, p.seen, p.total) = (false, n, n); return } }
        let _ = self.jobs.send(Job::Open { page: id, row: r, offset: 0 });
    }
    fn pop(&mut self) { if self.pages.len() > 1 { self.pages.pop(); let p = self.page(); p.age = 0.0; p.dir = -1.0; self.flight = None; self.settle() } }

    fn lay(&mut self) {
        let w = self.size.0 - PAD * 2.0;
        let p = self.pages.last_mut().unwrap();
        let n: usize = p.secs.iter().map(|s| s.rows.len()).sum();
        if p.laid == (w.to_bits(), n) { return }
        p.laid = (w.to_bits(), n);
        p.cells.clear();
        let mut y = if p.hero.is_some() { 168.0 + if p.find.is_some() { 48.0 } else { 0.0 } } else if p.query.is_some() { 46.0 } else { 0.0 };
        for (k, s) in p.secs.iter().enumerate() {
            let k = k as u16;
            if !s.title.is_empty() { p.cells.push(Cell { x: 0.0, y, w, h: 38.0, sec: k, i: TITLE_CELL }); y += 38.0 }
            match s.style {
                Style::Rows | Style::Lines => {
                    let two = !s.title.is_empty() && w > 700.0 && s.style == Style::Rows;
                    let cw = if two { (w - 24.0) / 2.0 } else { w };
                    for i in 0..s.rows.len() {
                        let (c, r) = if two { (i % 2, i / 2) } else { (0, i) };
                        p.cells.push(Cell { x: c as f32 * (cw + 24.0), y: y + r as f32 * ROW, w: cw, h: ROW, sec: k, i: i as u32 });
                    }
                    y += (if two { s.rows.len().div_ceil(2) } else { s.rows.len() }) as f32 * ROW;
                }
                _ => {
                    let (cols, tw) = columns(w);
                    let show = if s.style == Style::Shelf { s.rows.len().min(cols as usize) } else { s.rows.len() };
                    for i in 0..show { p.cells.push(Cell { x: (i % cols as usize) as f32 * tw - (tw - TILE * 2.0) / 2.0, y: y + (i / cols as usize) as f32 * CARD, w: tw, h: CARD - 4.0, sec: k, i: i as u32 }) }
                    y += show.div_ceil(cols as usize) as f32 * CARD;
                }
            }
            y += 18.0;
        }
        p.tall = y + BAR + 30.0;
    }

    // ---- events -------------------------------------------------------------------------

    pub fn on(&mut self, e: Ev) {
        match e {
            Ev::Engine(up) => {
                self.up = up;
                if up { self.fresh = true; return }
                // Gone in the middle of a song without being asked to: carry on from here once it's back.
                if self.now.playing && self.synced && api::now() - self.revived > 30e3 { self.revive = true }
                if self.synced { self.now.pos = (self.position(), api::now(), 0.0); self.now.playing = false }
                self.gone();
            }
            Ev::Paired(yes) => {
                if yes && std::mem::take(&mut self.revive) { self.revived = api::now(); let at = self.position(); self.carry_on(at) }
                if yes && self.settings.get("paired") != "1" { self.settings.set("paired", 1); self.settings.save(); }
                if yes && self.step == Step::Pair { self.step = Step::Done; self.page().age = 0.0; self.wake() }
                if !yes && self.step == Step::Done { self.step = Step::Pair; self.page().age = 0.0 }
            }
            Ev::Signed(yes) => {
                self.busy = false;
                self.note.clear();
                self.field.clear();
                self.step = if !yes { Step::Client } else if self.settings.get("keyed") != "1" { Step::Key } else if self.settings.get("paired") != "1" { Step::Pair } else { Step::Done };
                if !yes { self.field = self.settings.get("client").into() }
                self.page().age = 0.0;
                if yes { self.wake(); if let Some(j) = api::redo() { let _ = self.ctl.send(j); } }
            }
            Ev::Keyed => { self.busy = false; self.field.clear(); self.note.clear(); self.settings.set("keyed", 1); self.settings.save(); self.step = Step::Pair; self.page().age = 0.0; self.engine.start(); }
            Ev::Library(n, rows) => { self.data.insert(n, rows); self.refresh_tabs(); self.pages[0].loading = false }
            Ev::Home(v) => { for (n, r) in ["recent", "top", "artists"].into_iter().zip(v) { if !r.is_empty() { self.data.insert(n, r); } } self.refresh_tabs() }
            Ev::Rows { page, offset, seen, rows, total } => {
                let mut keep = None;
                if let Some(p) = self.pages.iter_mut().find(|p| p.id == page) {
                    let s = &mut p.secs[0];
                    if s.rows.is_empty() { p.age = 0.0 }
                    if offset == 0 { s.rows = rows; p.laid.1 = usize::MAX } else { s.rows.extend(rows) }
                    p.total = total; p.seen = seen; p.loading = false; p.note.clear();
                    if s.rows.len() <= 600 { keep = Some((format!("lists/{}", p.hero.as_ref().map_or("", |h| h.id())), s.rows.clone())) }
                }
                if let Some((n, r)) = keep { store::save_rows(&n, &r) }
            }
            Ev::Found { page, kind, offset, best, found, total } => self.found(page, kind, offset, best, found, total),
            Ev::Hero(page, r) => if let Some(h) = self.pages.iter_mut().find(|p| p.id == page).and_then(|p| p.hero.as_mut()) { if h.by != "mine" { h.by = r.by } h.title = r.title; if !r.sub.is_empty() { h.sub = r.sub } if h.img.is_empty() { h.img = r.img } },
            Ev::Saved(uri, on) => for p in &mut self.pages { if p.hero.as_ref().is_some_and(|h| h.uri == uri) { p.saved = on } },
            Ev::Secs(page, v) => if let Some(p) = self.pages.iter_mut().find(|p| p.id == page) {
                if p.secs.iter().all(|s| s.rows.is_empty()) { p.age = 0.0 }
                p.secs = v.into_iter().map(|(title, k, rows)| Sec { title, style: [Style::Rows, Style::Shelf, Style::Grid][k as usize], rows }).collect();
                p.loading = false; p.laid.1 = usize::MAX;
                self.hot.clear();
            },
            Ev::Whole(page, all) => if let Some(i) = self.pages.iter().position(|p| p.id == page) { (self.pages[i].loading, self.pages[i].all) = (false, all); self.arrange_at(i) },
            Ev::Look(r) => {
                if self.pages.last().is_some_and(|p| p.query.is_some()) { self.remember(&r); self.page().loading = false }
                if matches!(r.kind, Kind::Track | Kind::Episode) { self.play_one(r) } else { self.open(r, None) }
            }
            Ev::Words(uri, v) => self.words_came(uri, v),
            Ev::Quality(q) => self.quality = q,
            Ev::Newer(v) => {
                // Said once for each version. After that it waits behind the three dots.
                if self.settings.get("told_of") != v { self.settings.set("told_of", &v); self.settings.save(); self.say(format!("Hum {v} is out. Get it from the three dots at the top.")) }
                self.newer = v
            }
            Ev::Changed(s) => { self.say(s); let _ = self.jobs.send(Job::Library); }
            Ev::Scope => { self.settings.set("scopes", 1); self.say("Hum needs to sign in to Spotify once more for this. Your browser is opening."); let _ = self.jobs.send(Job::SignIn(self.settings.get("client").into())); }
            Ev::Devices(v) => self.devices(v),
            Ev::Key(k) => match k { 1 => if !self.now.playing { self.toggle() }, 2 => if self.now.playing { self.toggle() }, 3 => self.next(), _ => self.prev() },
            Ev::Seek(ms) => self.seek(ms),
            Ev::PageNote(id, s) => if let Some(p) = self.pages.iter_mut().find(|p| p.id == id) { p.loading = false; p.seen = p.total; if p.secs.iter().all(|s| s.rows.is_empty()) { p.note = s } else { self.say(s) } },
            Ev::Track(r) => { self.settle_engine = true; self.follow(r) }
            Ev::Status(s) => { self.settle_engine = true; self.status(&s) }
            Ev::Position(p) => if !self.resume && self.now.loaded && self.synced && !self.done {
                // Asked to go on in the middle of a song, the player sometimes starts it over. Then it's moved there.
                if let Some((at, until)) = self.aim.filter(|_| p.2 > 0.0) {
                    if api::now() < until && at > 8000.0 && p.0 < at - 5000.0 && !self.near_end() { self.aim = None; self.engine.send(json!({ "command": "seek", "position_ms": at as u64 })); self.now.pos = (at, api::now(), 1.0); return }
                }
                if !matches!(self.drag, Some((Hit::Seek, _))) { self.now.pos = p }
            },
            Ev::Mixed(gen, first, rows, given) => if gen == api::GEN.load(Relaxed) {
                self.engine.send(json!({ "command": "set_shuffle", "enabled": false }));
                (self.own, self.sent, self.head, self.pending, self.any) = (true, given.len() - 1, 0, false, false);
                (self.queue, self.given) = (rows, given);
                if std::mem::take(&mut self.anew) { self.extra = 0 }
                // Repeating a list is Hum's doing, for Spotify only knows part of it.
                if self.now.repeat != "off" { self.repeat() }
                if self.now.row.as_ref().is_none_or(|n| n.uri != first.uri) { self.drop_dir = 1.0; self.settle_past(); self.set_now(first); (self.now.pos, self.now.playing) = ((0.0, api::now(), 0.0), true) }
                self.ahead();
            },
            Ev::Led(gen) => if gen == api::GEN.load(Relaxed) { (self.own, self.fresh, self.sent, self.head, self.pending, self.anew, self.mine, self.extra) = (false, true, 0, 0, false, false, 0, 0); self.queue.clear(); self.given.clear() },
            Ev::More(gen, rows, extra) => if gen == api::GEN.load(Relaxed) && self.own {
                let n = rows.len() - extra;
                let mut new: Vec<(bool, Row)> = rows.into_iter().enumerate().map(|(i, r)| (i >= n, r)).collect();
                new.retain(|(_, r)| !self.queue.iter().chain(&self.now.row).any(|q| lineup::same(q, r)) && !lineup::banned(r));
                // Nothing came, as without a connection: asked again in a while.
                self.asked = new.is_empty();
                self.again = api::now() + 25e3;
                self.extra += new.iter().filter(|x| x.0).count();
                self.queue.extend(new.into_iter().map(|x| x.1));
                self.joined()
            },
            Ev::Round(gen, rows) => if gen == api::GEN.load(Relaxed) && self.own && self.now.repeat == "context" {
                self.again = api::now() + 25e3;
                // A list of one song is that song, over and over.
                if rows.len() == 1 && self.queue.is_empty() { self.engine.send(json!({ "command": "set_repeat_track", "enabled": true })); return }
                self.asked = rows.is_empty();
                self.queue.extend(rows);
                self.joined()
            },
            Ev::Line(gen, rows) => if gen == api::GEN.load(Relaxed) && self.now.row.is_some() {
                let Some(rows) = rows else { if !self.own { self.engine.send(json!({ "command": "set_shuffle", "enabled": self.now.shuffle })); } return };
                let mine = if self.own { self.mine.min(self.queue.len()) } else { 0 };
                (self.mine, self.extra, self.asked) = (mine, 0, false);
                self.queue.truncate(mine);
                let front: Vec<String> = self.queue.iter().map(|r| r.uri.clone()).collect();
                self.queue.extend(rows.into_iter().filter(|r| !front.contains(&r.uri)));
                self.reordered();
                self.ahead();
            },
            Ev::Stuck(gen, e) => if gen == api::GEN.load(Relaxed) { self.now.pos = (self.position(), api::now(), 0.0); (self.now.playing, self.resume, self.aim, self.due, self.pending, self.any) = (false, true, None, None, false, false); self.say(e) },
            Ev::Volume(v) => if !matches!(self.drag, Some((Hit::Volume, _))) { self.now.volume = v },
            // Until your choices have been handed over, these are only the engine's starting values.
            Ev::Options(s, r) => if !self.fresh && self.synced {
                if !self.own { (self.now.shuffle, self.now.repeat) = (s, r); return }
                match r.as_str() {
                    // Asked for on a phone. Spotify would only repeat what it was given, so Hum takes it over.
                    "context" => { self.now.repeat = r; self.repeat(); self.turned() }
                    "track" => self.now.repeat = r,
                    _ => if self.now.repeat == "track" { self.now.repeat = r },
                }
            },
            Ev::Context(c) => if !self.own { self.now.context = c },
            Ev::Queue(_) if self.own || !self.synced => {}
            Ev::Queue(q) => {
                // Unasked, only the next ten are named. The rest is needed to go on after a break.
                let all = std::mem::take(&mut self.counting);
                if !all && q.len() >= 10 { self.counting = self.engine.send(json!({ "command": "get_queue", "limit": lineup::WINDOW - 1 })) }
                // On repeat it names the list again and again. Once is enough.
                let mut seen: std::collections::HashSet<String> = self.now.row.iter().map(|r| r.uri.clone()).collect();
                self.queue = q.into_iter().take_while(|r| seen.insert(r.uri.clone())).filter(|r| !self.stray.iter().any(|s| s.0 == r.uri)).collect();
                self.ahead();
                if std::mem::take(&mut self.probing) && self.queue.is_empty() { self.lead_on() }
            }
            Ev::Liked(u, on) => if self.now.row.as_ref().is_some_and(|r| r.uri == u) { self.now.liked = on },
            Ev::Note(s) => { self.busy = false; if s.is_empty() { self.note.clear() } else { self.say(s) } }
            Ev::Cover(img, px, im) => { let t = api::now(); self.covers.put(img, px, im, t) }
        }
    }

    /// The next cover is fetched ahead, so a skip never shows an empty record.
    fn ahead(&mut self) { if let Some(n) = self.queue.first() { let px = self.px(self.stage()[2]); let img = n.img.clone(); self.covers.get(&img, px); } }
    fn settle_past(&mut self) { if let Some(r) = self.now.row.clone() { if self.past.last().is_none_or(|p| p.uri != r.uri) { self.past.push(r) } if self.past.len() > 30 { self.past.remove(0); } } }

    /// The engine reports a song. Finds out where in the running order that is.
    fn follow(&mut self, r: Row) {
        if r.uri.is_empty() { return }
        let now = api::now();
        let waited = self.aim.map_or(1e9, |a| now - (a.1 - 20e3));
        if self.any && !self.pending && (waited > 3e3 || self.now.row.as_ref().is_none_or(|n| !lineup::same(n, &r))) {
            (self.any, self.synced, self.aim) = (false, true, None);
            self.settle_past();
            self.set_now(r);
            let s = self.said.clone();
            return self.status(&s);
        }
        if !self.any && self.now.row.as_ref().is_some_and(|n| lineup::same(n, &r)) {
            // Spotify may hand out another copy of the same recording under a new address.
            let mut r = r;
            r.uri = self.now.row.as_ref().unwrap().uri.clone();
            let late = !std::mem::replace(&mut self.synced, true);
            self.set_now(r);
            // What the engine said before it was on this song counts from here.
            if late { let s = self.said.clone(); self.status(&s) }
            return;
        }
        if let Some((s, skipped)) = self.stray.iter_mut().find(|s| s.0 == r.uri) {
            // Named several times while it starts, but skipped only once.
            if self.queue.first().is_none_or(|q| q.uri != *s) { if !std::mem::replace(skipped, true) { self.engine.cmd("skip_next"); } return }
        }
        // Still on its way to what was asked for: this is about the song before.
        if !self.synced && self.aim.is_some_and(|a| now < a.1) { return }
        if self.done { return }
        // An engine that isn't playing anything only remembers what it last did.
        if !self.now.loaded && self.now.row.is_some() { return }
        // After the last song it was given Spotify goes back to the first and stops. That is no song anybody picked.
        let over = self.near_end() && self.now.repeat != "track";
        if self.own && over && self.sent == 0 && self.given.first() == Some(&r.uri) && self.queue.first().is_none_or(|q| !lineup::same(q, &r)) { return self.over() }
        if !self.own && over && self.queue.is_empty() && self.now.repeat == "off" && self.similar { (self.hurry, self.done) = (true, true); return self.lead_on() }
        if self.own {
            if let Some(i) = self.queue.iter().position(|q| lineup::same(q, &r)) {
                self.stray.retain(|s| !s.1 && s.0 != r.uri);
                self.mine = self.mine.saturating_sub(i + 1);
                let bridged = self.bridge.as_ref() == Some(&self.queue[i].uri);
                self.settle_past();
                let mut gone: Vec<Row> = self.queue.drain(..=i).collect();
                let mut r = r;
                let known = gone.pop().unwrap();
                (r.uri, r.kind) = (known.uri, known.kind);
                if r.title.is_empty() { (r.title, r.sub) = (known.title, known.sub) }
                if r.img.is_empty() { r.img = known.img }
                if r.by.is_empty() { r.by = known.by }
                if r.album.is_empty() { r.album = known.album }
                if r.ms == 0 { r.ms = known.ms }
                self.past.extend(gone);
                (self.sent, self.head, self.synced, self.aim) = (self.sent.saturating_sub(i + !bridged as usize), self.head + i + 1, true, None);
                self.extra = self.extra.min(self.queue.len());
                // One handed over by itself has nothing before it that Spotify could go back to.
                if bridged { (self.bridge, self.head) = (None, 0) }
                let talk = r.kind == Kind::Episode;
                self.set_now(r);
                if talk { self.where_left() }
                self.ahead();
                return self.turned();
            }
            // Back to a song from before, one or several at once.
            if let Some(k) = self.past.iter().rposition(|p| lineup::same(p, &r)) {
                let mut back = self.past.split_off(k);
                let n = back.len();
                let p = back.remove(0);
                back.extend(self.now.row.clone());
                self.queue.splice(0..0, back);
                if self.mine > 0 { self.mine += n }
                (self.sent, self.head) = (self.sent + n, self.head.saturating_sub(n));
                return self.set_now(p);
            }
            // Something from its own list out of turn is still no choice of yours.
            if self.sent == 0 && self.given.contains(&r.uri) { return self.over() }
        }
        // Someone picked this elsewhere, on a phone for instance. Then Spotify leads.
        self.settle_past();
        (self.own, self.sent, self.head, self.bridge, self.asked, self.synced, self.mine, self.extra) = (false, 0, 0, None, false, true, 0, 0);
        self.queue.clear();
        self.given.clear();
        self.told.clear();
        self.now.context.clear();
        self.counting = self.engine.send(json!({ "command": "get_queue", "limit": lineup::WINDOW - 1 }));
        self.set_now(r)
    }
    fn near_end(&self) -> bool { self.now.row.as_ref().is_some_and(|r| r.ms > 0 && self.position() > r.ms as f64 - 2500.0) }

    /// Spotify has played all it was given. The next song is Hum's to put on, as soon as there is one.
    fn over(&mut self) {
        if !self.queue.is_empty() { return self.next() }
        self.engine.cmd("pause");
        self.done = true;
        if self.similar || self.now.repeat == "context" { self.hurry = true; self.turned() }
    }
    /// A list that Spotify played by itself is over, or about to be: from here on songs follow that go with it.
    fn lead_on(&mut self) {
        (self.own, self.sent, self.head, self.asked, self.mine, self.extra) = (true, 0, 0, false, 0, 0);
        self.now.context.clear();
        self.given.clear();
        self.seeds.clear();
        self.turned();
    }
    /// New songs are lined up: the next one goes on at once if it was already wanted.
    fn joined(&mut self) {
        self.ahead();
        self.line_changed();
        if self.queue.is_empty() { return }
        if std::mem::take(&mut self.hurry) { return self.next() }
        self.turned();
    }

    /// The list the music comes from, with what is known about it.
    fn source(&self) -> Option<Row> { let c = &self.now.context; self.mix_row(c).or_else(|| self.pages.iter().filter_map(|p| p.hero.as_ref()).chain(self.data.values().flatten()).find(|r| r.uri == *c && r.listed()).cloned()).or_else(|| Row::of(c)) }

    /// After a song change: keeps enough songs ahead that the music never runs out.
    fn turned(&mut self) {
        if !self.own || self.pending { return }
        if self.queue.len() <= 3 && !self.asked {
            self.asked = true;
            let gen = api::GEN.load(Relaxed);
            if self.now.repeat == "context" {
                let ahead: Vec<Row> = self.now.row.iter().chain(&self.queue).cloned().collect();
                if let Some(from) = self.source().filter(|s| s.listed()) { let _ = self.ctl.send(Job::Round { gen, from, ahead, shuffle: self.now.shuffle }); }
                else if !self.told.is_empty() { let r = self.told.clone(); self.on(Ev::Round(gen, if self.now.shuffle { lineup::round(r, &ahead) } else { r })); return }
                return self.bridge_over()
            }
            // One song picked by itself stays the measure. After a list it's a few of the songs that were in it.
            let mut seeds = self.seeds.clone();
            if seeds.is_empty() { let n = self.past.len().min(12); for _ in 0..n.min(3) { seeds.push(self.past[self.past.len() - 1 - lineup::rnd(n)].clone()) } }
            seeds.extend(self.now.row.clone());
            let after: Vec<Row> = self.past.iter().chain(&self.now.row).chain(&self.queue).cloned().collect();
            // Where the list had got to, for one that plays in its own order. Songs put in by hand don't count.
            let last = after.last().cloned();
            let from = self.source();
            if self.similar || from.as_ref().is_some_and(|f| f.listed()) { let _ = self.ctl.send(Job::More { gen, from, seeds, after, last, shuffle: self.now.shuffle, similar: self.similar }); }
        }
        self.bridge_over()
    }
    fn bridge_over(&mut self) {
        // Spotify is on the last song it was given. One more by itself joins on without a gap.
        if self.sent == 0 && self.bridge.is_none() && self.synced && self.now.loaded {
            if let Some(n) = self.queue.first() { if self.engine.send(json!({ "command": "add_to_queue", "uri": n.uri })) { self.bridge = Some(n.uri.clone()) } }
        }
    }

    fn status(&mut self, s: &str) {
        let (was, here) = (self.now.playing, self.position());
        self.said = s.into();
        self.now.loaded = s != "idle";
        match s {
            "playing" => {
                if std::mem::take(&mut self.cancel) { self.engine.cmd("pause"); return }
                self.done = false;
                if !self.synced && self.aim.is_some() { return }
                (self.resume, self.now.playing, self.due, self.held) = (false, true, None, false);
                if std::mem::take(&mut self.fresh) {
                    if self.now.repeat != "off" { self.repeat() }
                    if !self.own { self.engine.send(json!({ "command": "set_shuffle", "enabled": self.now.shuffle })); }
                }
                self.turned();
            }
            "buffering" => if self.due.is_some() { self.due = Some(api::now() + 6e3) },
            // The song before is making way for the one just asked for.
            _ if !self.synced && self.aim.is_some_and(|a| api::now() < a.1) => {}
            _ => {
                let ended = was && !self.held && self.near_end();
                if was { self.now.pos = (here, api::now(), 0.0) }
                self.now.playing = false;
                if ended && self.now.repeat != "track" {
                    if self.own && self.sent == 0 { self.over() }
                    else if !self.own && self.queue.is_empty() && self.now.repeat == "off" && self.similar { (self.hurry, self.done) = (true, true); self.lead_on() }
                }
            }
        }
    }

    /// The PC is going to sleep: pauses, remembers the spot and puts the engine away.
    pub fn sleep(&mut self) {
        if self.now.playing { self.toggle() }
        self.persist();
        self.put_away();
    }
    /// Without the engine Spotify has forgotten what it was given.
    fn gone(&mut self) { (self.now.loaded, self.synced, self.head, self.probing, self.bridge, self.done) = (false, false, 0, false, None, false); self.stray.clear(); self.given.clear() }
    pub fn put_away(&mut self) { self.engine.stop(); self.gone() }
    /// Something to do at a set time, for the window to wake up for.
    pub fn alarm(&self) -> Option<u32> { self.due.into_iter().chain(self.sleep_at).chain(self.tip_of.filter(|_| self.tip_t == 0.0).map(|t| t.1 + 480.0)).min_by(f64::total_cmp).map(|d| (d - api::now()).max(1.0) as u32 + 1) }
    /// Play was pressed and nothing came of it, as after the PC slept: starts over with a new engine.
    pub fn check(&mut self) {
        self.asleep();
        if self.due.is_none_or(|d| api::now() < d) { return }
        self.due = None;
        let at = self.position();
        self.put_away();
        self.carry_on(at);
    }

    fn set_now(&mut self, r: Row) {
        if r.uri.is_empty() { return }
        let mut r = r;
        // The engine often names a song only in a later message, so borrow what the lists already know.
        if r.title.is_empty() || r.img.is_empty() {
            let known = self.pages.iter().flat_map(|p| &p.secs).flat_map(|s| &s.rows).chain(self.data.values().flatten()).chain(&self.queue).find(|k| k.uri == r.uri && !k.title.is_empty()).cloned();
            if let Some(k) = known { if r.title.is_empty() { (r.title, r.sub) = (k.title, k.sub) } if r.img.is_empty() { r.img = k.img } if r.ms == 0 { r.ms = k.ms } if r.by.is_empty() { r.by = k.by } if r.album.is_empty() { r.album = k.album } }
        }
        if let Some(n) = self.now.row.as_mut().filter(|n| n.uri == r.uri) {
            let before = (n.title.clone(), n.img.clone());
            if !r.title.is_empty() { n.title = r.title }
            if !r.sub.is_empty() { n.sub = r.sub }
            if !r.img.is_empty() && n.img.is_empty() { n.img = r.img }
            if r.ms > 0 { n.ms = r.ms }
            // Where its names lead often comes only with a later message.
            if n.by.is_empty() || (!r.by.is_empty() && n.sub.split(", ").count() != n.by.split(' ').count()) { n.by = r.by }
            if n.album.is_empty() { n.album = r.album }
            if before != (n.title.clone(), n.img.clone()) { store::save_rows("last", std::slice::from_ref(n)) }
            return;
        }
        self.resume = false;
        store::save_rows("last", std::slice::from_ref(&r));
        self.settings.set("at", 0);
        self.settings.save();
        lineup::heard(&r);
        if !r.title.is_empty() {
            let v = self.data.entry("recent").or_default();
            v.retain(|x| !lineup::same(x, &r));
            v.insert(0, r.clone());
            v.truncate(12);
            if self.pages.last().is_some_and(|p| p.tab == Some(Tab::Home)) { self.hot.clear(); self.refresh_tabs() }
        }
        self.old = self.now.row.take().map(|o| o.img);
        self.now.liked = false;
        self.now.pos = (0.0, api::now(), 0.0);
        self.line_changed();
        if std::mem::take(&mut self.sleep_song) { self.sleep_at = Some(0.0) }
        let _ = self.ctl.send(Job::Liked(r.uri.clone()));
        self.now.row = Some(r);
        self.drop = Spring { v: 0.0, vel: 0.0, to: 1.0 };
    }

    pub fn persist(&mut self) {
        let at = self.position() as i64;
        self.settings.set("at", at);
        // Only written again when it has changed.
        let mark = (api::GEN.load(Relaxed), self.queue.len());
        if self.written != mark { self.written = mark; store::save_rows("queue", &self.queue); if !self.told.is_empty() || store::path("told").exists() { store::save_rows("told", &self.told) } }
        self.watch_end();
        self.keep_place();
        self.note_played();
        for (k, v) in [("mine", self.mine), ("extra", self.extra)] { self.settings.set(k, v) }
        self.settings.set("own", self.own as u8);
        self.settings.set("v", 3);
        self.settings.set("shuffle", self.now.shuffle as u8);
        self.settings.set("volume", (self.now.volume * 100.0) as i32);
        self.settings.set("zoom", (self.zoom * 100.0).round() as i32);
        let c = self.now.context.clone();
        self.settings.set("context", c);
        self.settings.save();
    }

    /// Every few seconds: whether the end of what's lined up is near and something has to be done about it.
    fn watch_end(&mut self) {
        if !self.now.playing || !self.synced { return }
        let left = self.now.row.as_ref().map_or(0.0, |r| r.ms as f64) - self.position();
        // The last song of a list Spotify plays by itself. It is asked once more, for a list it is still loading looks just as empty.
        if !self.own && self.queue.is_empty() && self.now.repeat == "off" && self.similar && left < 50e3 && !self.probing { self.probing = self.engine.send(json!({ "command": "get_queue", "limit": 1 })) }
        if self.own && self.asked && self.queue.len() <= 3 && api::now() > self.again { self.again = api::now() + 25e3; self.asked = false; self.turned() }
    }

    // ---- actions ------------------------------------------------------------------------

    fn cell_row(&self, i: usize) -> Option<&Row> { let p = self.pages.last()?; let c = p.cells.get(i)?; if c.i == TITLE_CELL { return None } p.secs.get(c.sec as usize)?.rows.get(c.i as usize) }

    fn activate(&mut self, i: usize) {
        let Some(r) = self.cell_row(i).cloned() else { return };
        if r.uri == "new" { return self.even_more(Hit::New) }
        self.remember(&r);
        if self.in_line() { return match self.line_at(i) { Some(q) => self.hit(Hit::Queue(q)), None => self.toggle() } }
        if matches!(r.kind, Kind::Track | Kind::Episode) { return self.play_from(i, r) }
        let p = self.pages.last().unwrap();
        let c = p.cells[i];
        self.open(r, Some([PAD + c.x + c.w / 2.0, HEAD + c.y - p.scroll + TILE + 6.0, TILE]));
    }
    fn play_from(&mut self, i: usize, r: Row) {
        let p = self.pages.last().unwrap();
        let c = p.cells[i];
        let rows = &p.secs[c.sec as usize].rows;
        // Songs of a list are followed by the rest of it. One picked anywhere else is followed by your own mix.
        let from = p.hero.clone().filter(|h| h.listed());
        // Sorted or searched, a list plays the way it is shown. Podcasts always go on with the next episode.
        let told = p.hero.as_ref().is_some_and(|h| matches!(h.kind, Kind::Show | Kind::Book)) || (from.is_some() && !self.now.shuffle && (p.sort > 0 || p.find.is_some()));
        let from = from.filter(|_| !told);
        // An artist's songs go on in order without shuffle. Home, search and history are no lists: the rest of Recent, for
        // one, is just what you have already heard, backwards.
        let artist = from.is_none() && !self.now.shuffle && p.hero.as_ref().is_some_and(|h| h.kind == Kind::Artist);
        let told = told || artist;
        let next: Vec<Row> = if told { rows[c.i as usize + 1..].iter().filter(|r| !artist || !self.past.iter().any(|p| lineup::same(p, r))).cloned().collect() } else { vec![] };
        let all = if told { rows.clone() } else { vec![] };
        let (known, total) = if from.is_some() { (rows.clone(), p.total) } else { (vec![], 0) };
        self.now.context = from.as_ref().map_or(String::new(), |f| f.uri.clone());
        self.told = all;
        if self.told.is_empty() && from.is_none() { self.no_list() }
        self.settle_past();
        self.seeds = if from.is_none() { vec![r.clone()] } else { vec![] };
        self.drop_dir = 1.0;
        let at = self.place_of(&r);
        self.set_now(r.clone());
        self.begin(Go { first: Some(r), front: self.by_hand(), next, from, known, total, at, ..Default::default() });
    }
    /// One song by itself, and then what goes with it.
    fn play_one(&mut self, r: Row) {
        self.settle_past();
        self.now.context.clear();
        self.told.clear();
        self.no_list();
        self.seeds = vec![r.clone()];
        let at = self.place_of(&r);
        self.set_now(r.clone());
        self.begin(Go { first: Some(r), front: self.by_hand(), at, ..Default::default() })
    }
    /// The songs put into the queue by hand. They stay next, whatever is played.
    fn by_hand(&self) -> Vec<Row> { if self.own { self.queue[..self.mine.min(self.queue.len())].to_vec() } else { vec![] } }
    /// Without a list there is none to repeat, and going round in the few songs that happen to be lined up is never what was meant.
    fn no_list(&mut self) { if self.now.repeat == "context" { self.now.repeat = "off".into(); self.repeat() } }
    /// Asks for music. What's shown changes at once, the sound follows as soon as the engine has it.
    fn begin(&mut self, mut go: Go) {
        go.shuffle = self.now.shuffle;
        self.anew = !go.keep;
        if self.anew { self.mine = go.front.len() }
        (self.probing, self.done) = (false, false);
        let (now, at) = (api::now(), go.at as f64);
        let gen = api::GEN.fetch_add(1, Relaxed) + 1;
        // The song waiting in Spotify's own queue is either next anyway, or in the way.
        let next = go.front.first().or(go.next.first());
        go.waits = self.now.loaded && self.bridge.is_some() && self.bridge.as_ref() == next.map(|n| &n.uri);
        if !go.waits { if let Some(b) = self.bridge.take() { self.stray.push((b, false)) } }
        self.hurry = false;
        (self.cancel, self.pending, self.any) = (false, true, go.first.is_none());
        (self.sent, self.head, self.asked, self.revive, self.resume, self.synced, self.held, self.due) = (0, 0, false, false, false, false, false, None);
        self.aim = Some((at, now + 20e3));
        if go.first.is_some() { self.now.playing = true; self.now.pos = (at, now, 0.0) }
        // The engine reads its volume from the settings as it starts.
        self.persist();
        self.engine.start();
        let _ = self.ctl.send(Job::Start(gen, go));
    }
    fn play_all(&mut self, r: Row) {
        if r.kind == Kind::Show || r.kind == Kind::Book {
            let first = self.pages.last().filter(|p| p.hero.as_ref().is_some_and(|h| h.uri == r.uri)).and_then(|p| p.cells.iter().position(|c| c.i == 0 && c.h == ROW));
            return match first { Some(i) => { if let Some(e) = self.cell_row(i).cloned() { self.play_from(i, e) } } None => self.open(r, None) };
        }
        let (mut known, mut total) = (vec![], 0);
        if let Some(p) = self.pages.last().filter(|p| p.hero.as_ref().is_some_and(|h| h.uri == r.uri)) { known = p.secs[0].rows.clone(); total = p.total }
        self.now.context = r.uri.clone();
        self.told.clear();
        self.seeds.clear();
        self.begin(Go { from: Some(r), front: self.by_hand(), known, total, ..Default::default() });
    }
    /// Goes on with the song shown, at `at`, and with what was going to follow it.
    fn carry_on(&mut self, at: f64) {
        let Some(r) = self.now.row.clone() else { return };
        // An album in its own order is Spotify's to continue, and so is one it repeats. Anything else goes on exactly as it was lined up.
        let next = if self.own || (self.now.shuffle && self.now.repeat != "context") { self.queue.clone() } else { vec![] };
        // After changing the order only songs put there by hand are left, and the rest of the list is still to be worked out.
        let bare = std::mem::take(&mut self.rework) || (!self.own && next.is_empty());
        let from = if bare { self.source() } else { None };
        let (front, next) = if bare { (next, vec![]) } else { (vec![], next) };
        self.begin(Go { first: Some(r), front, next, from, at: at as u64, keep: true, ..Default::default() });
    }
    fn toggle(&mut self) {
        if self.now.row.is_none() { return }
        let at = self.position();
        if self.now.playing {
            (self.held, self.due) = (true, None);
            // Pausing before the sound is there calls it off.
            if !self.synced { api::GEN.fetch_add(1, Relaxed); (self.resume, self.cancel, self.pending, self.any) = (true, true, false, false) }
            self.engine.cmd("pause");
            (self.now.pos, self.now.playing) = ((at, api::now(), 0.0), false);
        } else if self.own && !self.resume && self.queue.is_empty() && self.near_end() {
            // All of it has been played: once more from the start.
            match self.source().filter(|s| s.listed()) { Some(l) => self.play_all(l), None => self.carry_on(0.0) }
        } else if self.resume || !self.now.loaded || !self.synced || !self.engine.cmd("play") {
            self.carry_on(at)
        } else {
            (self.now.pos, self.now.playing) = ((at, api::now(), 1.0), true);
            (self.aim, self.due) = (Some((at, api::now() + 8e3)), Some(api::now() + 4e3));
        }
    }
    fn next(&mut self) {
        self.drop_dir = 1.0;
        // Skipped within half a minute counts as not in the mood for that.
        if self.now.playing && self.position() < 30e3 { if let Some(r) = &self.now.row { lineup::skipped(r) } }
        if self.own && self.queue.is_empty() && self.asked && self.now.repeat != "context" { self.hurry = true; return }
        if self.queue.is_empty() || (self.now.loaded && self.synced && (!self.own || self.sent > 0 || self.bridge.is_some())) { self.engine.cmd("skip_next"); return }
        let r = self.queue.remove(0);
        self.mine = self.mine.saturating_sub(1);
        self.jump(r);
    }
    fn prev(&mut self) {
        self.drop_dir = -1.0;
        // A few seconds in, going back means from the top, as on any player.
        if self.position() > 3000.0 || (self.past.is_empty() && self.own) { return self.seek(0.0) }
        if self.now.loaded && self.synced && (!self.own || self.head > 0) { self.engine.cmd("skip_prev"); return }
        let Some(p) = self.past.pop() else { return self.seek(0.0) };
        if let Some(n) = self.now.row.clone() { self.queue.insert(0, n); if self.mine > 0 { self.mine += 1 } }
        self.set_now(p.clone());
        let next = self.queue.clone();
        self.begin(Go { first: Some(p), next, keep: true, ..Default::default() });
    }
    /// Plays `r` now, with the rest of the running order behind it.
    fn jump(&mut self, r: Row) {
        self.settle_past();
        self.set_now(r.clone());
        let next = self.queue.clone();
        self.extra = self.extra.min(next.len());
        self.begin(Go { first: Some(r), next, keep: true, ..Default::default() });
    }
    fn seek(&mut self, ms: f64) {
        let ms = ms.clamp(0.0, self.now.row.as_ref().map_or(0.0, |r| r.ms as f64));
        if !self.resume && self.synced { self.engine.send(json!({ "command": "seek", "position_ms": ms as u64 })); }
        self.aim = self.aim.map(|a| (ms, a.1)).filter(|_| !self.synced);
        self.now.pos = (ms, api::now(), if self.synced && self.now.playing { 1.0 } else { 0.0 });
    }
    fn volume(&mut self, v: f32) { self.now.volume = v.clamp(0.0, 1.0); self.engine.send(json!({ "command": "set_volume", "volume": (self.now.volume * 100.0).round() as u32 })); }
    /// Shuffle is on unless you turn it off, and stays the way you leave it.
    fn set_shuffle(&mut self, on: bool) {
        self.now.shuffle = on;
        self.settings.set("shuffle", on as u8);
        self.settings.save();
    }
    /// The button: also puts what is still ahead into the new order.
    fn turn_shuffle(&mut self) {
        let on = !self.now.shuffle;
        self.set_shuffle(on);
        self.say(if on { "Shuffle is on" } else { "Shuffle is off" });
        let Some(first) = self.now.row.clone() else { return };
        let mine = self.mine.min(self.queue.len());
        self.forget_asked();
        match self.source().filter(|s| s.listed() && s.kind != Kind::Mix) {
            // The song goes on playing while the rest is put in its new order.
            Some(from) if self.now.loaded && self.synced => { let _ = self.ctl.send(Job::Line { gen: api::GEN.load(Relaxed), from, first, shuffle: on }); }
            // Without a player running, the new order is worked out when you press play.
            Some(_) => { if self.own { self.queue.truncate(mine) } else { self.queue.clear(); self.mine = 0 } self.extra = 0; self.line_changed(); self.rework = true; if self.now.playing { let at = self.position(); self.carry_on(at) } }
            None if !self.own => { self.engine.send(json!({ "command": "set_shuffle", "enabled": on })); }
            None => {
                let rest = self.queue.split_off(mine);
                let rest = if on { lineup::order(rest, std::slice::from_ref(&first)) } else { match self.told.iter().position(|t| t.uri == first.uri) { Some(i) => self.told[i + 1..].to_vec(), None => rest } };
                self.queue.extend(rest);
                self.extra = self.extra.min(self.queue.len() - mine);
                if self.now.loaded && self.synced { self.reordered() } else { self.line_changed() }
            }
        }
    }
    /// Tells Spotify what to repeat. One song it repeats itself. A list only if it plays that by itself: of Hum's
    /// order it knows but a part, and would go round in that forever.
    fn repeat(&self) {
        let flag = |c: &str, on: bool| { self.engine.send(json!({ "command": c, "enabled": on })); };
        let (one, all) = (self.now.repeat == "track", self.now.repeat == "context" && !self.own);
        if one { flag("set_repeat_context", false); flag("set_repeat_track", true) } else { flag("set_repeat_track", false); flag("set_repeat_context", all) }
    }
    fn cycle_repeat(&mut self) {
        let from = self.source();
        let list = !self.told.is_empty() || !self.own || from.as_ref().is_some_and(|s| s.listed());
        self.now.repeat = match self.now.repeat.as_str() { "off" if list => "context", "off" | "context" => "track", _ => "off" }.into();
        self.repeat();
        let name = from.map(|f| if f.kind == Kind::Liked { "Liked Songs".into() } else { f.title }).filter(|n| !n.is_empty()).unwrap_or("this list".into());
        self.say(match self.now.repeat.as_str() { "context" => format!("Repeating {name}"), "track" => "Repeating this song".into(), _ => "Repeat is off".into() });
        if self.now.repeat == "context" {
            self.asked = false;
            // Songs that only came because the list was ending are no longer wanted.
            self.forget_asked();
            if self.own && self.extra > 0 { let n = self.queue.len() - self.extra.min(self.queue.len()); self.queue.truncate(n); self.extra = 0; return self.reordered() }
        }
        self.turned();
    }

    fn submit(&mut self) {
        let v = self.field.trim().to_string();
        if self.busy || v.is_empty() { return }
        match self.step {
            Step::Client if v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit()) => { self.busy = true; self.settings.set("client", &v); self.settings.save(); let _ = self.jobs.send(Job::SignIn(v)); }
            Step::Client => self.say("A Client ID is 32 letters and numbers. Copy it again."),
            Step::Key => { self.busy = true; let _ = self.jobs.send(Job::Key(v)); }
            _ => {}
        }
    }

    fn hit(&mut self, h: Hit) {
        match h {
            Hit::Cell(i) => self.activate(i),
            Hit::Badge(i) => if let Some(r) = self.cell_row(i).cloned() { if r.uri == "new" { self.even_more(Hit::New) } else if matches!(r.kind, Kind::Track | Kind::Episode) { self.activate(i) } else { self.remember(&r); self.play_all(r) } },
            Hit::Toggle => self.toggle(),
            Hit::Stop => if self.now.playing { self.toggle() },
            Hit::Prev => self.prev(),
            Hit::Next => self.next(),
            Hit::Like => if let Some(r) = self.now.row.clone() { self.now.liked = !self.now.liked; if self.now.liked { self.burst = 0.0 } let _ = self.ctl.send(Job::Like { uri: r.uri.clone(), on: self.now.liked }); self.say(if self.now.liked { "Added to Liked Songs" } else { "Removed from Liked Songs" }); },
            Hit::Shuffle => self.turn_shuffle(),
            Hit::Repeat => self.cycle_repeat(),
            Hit::Tab(i) => { self.open_big = false; self.open_tab(TABS[i].0) }
            Hit::Expand if self.mini => self.turn_mini(),
            Hit::Expand => if self.now.row.is_some() { self.open_big = !self.open_big },
            // It waits at Spotify already, so going there is enough.
            Hit::Queue(0) if self.bridge.is_some() && self.now.loaded && self.synced => self.next(),
            Hit::Queue(i) => if i < self.queue.len() {
                self.drop_dir = 1.0;
                let r = self.queue.remove(i);
                let mine = self.mine.min(self.queue.len());
                // What you queued yourself stays next. An album in order goes on from there. A shuffled list keeps what you jumped over for later.
                if i < mine { self.mine = mine - 1 } else {
                    let over: Vec<Row> = self.queue.drain(mine..i).collect();
                    if self.now.shuffle { let at = self.queue.len().min(mine + 5); self.queue.splice(at..at, over); }
                }
                self.jump(r)
            },
            Hit::Quiet => { let v = if self.now.volume > 0.0 { self.settings.set("loud", (self.now.volume * 100.0) as i32); 0.0 } else { self.settings.num("loud", 60) as f32 / 100.0 }; self.volume(v) }
            Hit::Search => { self.open_big = false; if self.page().query.is_none() { let mut p = self.blank(); p.query = Some(String::new()); p.age = 9.0; self.pages.push(p); self.settle(); self.query(String::new()) } }
            Hit::Back => if self.open_big { self.open_big = false } else { self.pop() },
            Hit::Min | Hit::Close => self.minimize = true,
            Hit::Max => self.maximize = true,
            Hit::PlayAll | Hit::ShuffleAll => if let Some(r) = self.page().hero.clone() { if h == Hit::ShuffleAll { self.set_shuffle(true) } self.play_all(r) },
            Hit::Copy => { self.copy = Some(api::REDIRECT.into()); self.say("Address copied") }
            Hit::Web => crate::browse(if self.step == Step::Client { "https://developer.spotify.com/dashboard/create" } else { "https://developer.spotify.com/dashboard/soloist" }),
            Hit::Submit => self.submit(),
            Hit::Seek | Hit::Volume | Hit::Field | Hit::Depth => {}
            _ => self.more_hits(h),
        }
    }

    // ---- input --------------------------------------------------------------------------

    fn at(&self, x: f32, y: f32) -> Option<Hit> {
        self.zones.iter().rev().find(|(r, _)| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]).map(|z| z.1)
    }
    pub fn moved(&mut self, x: f32, y: f32) -> bool {
        let (x, y) = (x / self.s, y / self.s);
        let h = self.at(x, y);
        // The time shown over the slider follows the pointer.
        let changed = h != self.hover || (h == Some(Hit::Seek) && x != self.mouse);
        (self.hover, self.mouse) = (h, x);
        self.at_y = y;
        let tip = h.filter(|h| self.hint(*h).is_some() && self.drag.is_none() && self.pop.is_none());
        if tip != self.tip_of.map(|t| t.0) { self.tip_of = tip.map(|t| (t, api::now())); self.tip_t = 0.0 }
        if let Some((d, _)) = self.drag {
            if let Hit::Cell(i) = d { if self.lift.is_some() || ((y - self.pressed.1).abs() > 6.0 && self.can_lift(i)) { let off = self.lift.map_or(self.pressed.1, |l| l.1); self.lift = Some((i, off, y)) } }
            self.dragged(d, x);
            return true
        }
        changed
    }
    pub fn left(&mut self) { self.hover = None; self.tip_of = None; self.tip_t = 0.0 }
    fn dragged(&mut self, k: Hit, x: f32) {
        let b = self.bar();
        match k {
            Hit::Seek => self.drag = Some((k, ((x - b.x) / b.w).clamp(0.0, 1.0))),
            Hit::Depth => self.depth(x),
            Hit::Volume => { let v = (x - (b.end - 64.0)) / 64.0; if (v - self.now.volume).abs() > 0.004 { self.volume(v) } }
            _ => {}
        }
    }
    pub fn down(&mut self, x: f32, y: f32) {
        let (x, y) = (x / self.s, y / self.s);
        self.pressed = (x, y);
        // Once pressed, there is no need to say what it does.
        (self.tip_of, self.tip_t) = (None, 0.0);
        if let Some(k) = self.at(x, y) { self.drag = Some((k, -1.0)); self.dragged(k, x); if k == Hit::Toggle { self.press.to = 0.88 } }
    }
    pub fn up(&mut self, x: f32, y: f32) {
        self.press.to = 1.0;
        let Some((d, f)) = self.drag.take() else { return };
        if let Some((from, _, _)) = self.lift.take() { return self.put_down(from) }
        if d == Hit::Depth { return self.keep_bass() }
        if d == Hit::Seek { let len = self.now.row.as_ref().map_or(0.0, |r| r.ms as f64); self.seek(len * f as f64) }
        else if d != Hit::Volume && self.at(x / self.s, y / self.s) == Some(d) { self.hit(d) }
    }
    pub fn wheel(&mut self, d: f32, y: f32) {
        if self.step != Step::Done { return }
        if self.pop_wheel(d) { return }
        if y / self.s > self.bar().y { let v = self.now.volume + d * 0.04; self.volume(v); return }
        if self.words_wheel(d) { return }
        let (view, calm) = (self.size.1 - HEAD, self.calm);
        let p = self.page();
        p.goal = (p.goal - d * 130.0).clamp(0.0, (p.tall - view).max(0.0));
        if calm { p.scroll = p.goal }
    }
    fn walk(&mut self, dx: f32, dy: f32) {
        let view = self.size.1 - HEAD;
        let p = self.page();
        let mid = |c: &Cell| (c.x + c.w / 2.0, c.y + c.h / 2.0);
        let from = match p.sel.and_then(|i| p.cells.get(i)) { Some(c) => mid(c), None => (0.0, p.scroll - 1.0) };
        let best = p.cells.iter().enumerate().filter(|(i, c)| c.i != TITLE_CELL && Some(*i) != p.sel).filter_map(|(i, c)| {
            let m = mid(c);
            let (along, off) = if dy != 0.0 { ((m.1 - from.1) * dy, (m.0 - from.0).abs()) } else { ((m.0 - from.0) * dx, (m.1 - from.1).abs() * 40.0) };
            (along > 1.0).then_some((along * if dy != 0.0 { 4.0 } else { 1.0 } + off, i))
        }).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, i)) = best {
            p.sel = Some(i);
            let c = p.cells[i];
            if c.y < p.goal + 60.0 { p.goal = (c.y - 60.0).max(0.0) } else if c.y + c.h > p.goal + view - 100.0 { p.goal = (c.y + c.h - view + 100.0).max(0.0) }
            self.hover = None;
        }
    }
    pub fn key(&mut self, vk: u32, ctrl: bool) -> bool {
        if ctrl && vk == b'Q' as u32 { self.quit = true; return true }
        if ctrl && matches!(vk, 0xBB | 0xBD | 0x30) { self.zoom = if vk == 0x30 { 1.0 } else { (self.zoom + if vk == 0xBB { 0.1 } else { -0.1 }).clamp(0.7, 1.8) }; self.rezoom = true; return true }
        if self.step != Step::Done {
            match vk { 8 => { if ctrl { self.field.clear() } else { self.field.pop(); } } 13 => self.submit(), _ => return false }
            return true;
        }
        if self.pop_key(vk, ctrl) { return true }
        let sel = self.page().sel.is_some();
        match vk {
            _ if ctrl && vk == b'B' as u32 => self.turn_bass(),
            _ if ctrl && vk == b'S' as u32 => self.hit(Hit::Shuffle),
            _ if ctrl && vk == b'R' as u32 => self.hit(Hit::Repeat),
            _ if ctrl && vk == b'U' as u32 => self.hit(Hit::Line),
            _ if ctrl && vk == b'Y' as u32 => self.call_words(),
            _ if ctrl && vk == b'H' as u32 => self.even_more(Hit::All),
            27 if self.open_big => self.open_big = false,
            27 if self.finding() => self.even_more(Hit::Find),
            8 if self.finding() => self.find_typed(None),
            _ if ctrl && vk == b'F' as u32 && self.pages.last().and_then(|p| p.hero.as_ref()).is_some_and(|h| matches!(h.kind, Kind::Liked | Kind::Playlist | Kind::Album)) => self.even_more(Hit::Find),
            _ if ctrl && vk == b'M' as u32 => self.turn_mini(),
            _ if ctrl && vk == b'N' as u32 => self.even_more(Hit::New),
            27 => if self.pages.len() > 1 { self.pop() } else { self.page().sel = None },
            8 => match self.page().query.clone() { Some(mut q) => { if q.is_empty() { self.pop() } else { if ctrl { q.clear() } else { q.pop(); } self.query(q) } } None => self.pop() },
            13 => if let Some(i) = self.page().sel { self.activate(i) },
            38 if ctrl => { let v = self.now.volume + 0.05; self.volume(v) }
            40 if ctrl => { let v = self.now.volume - 0.05; self.volume(v) }
            37 if ctrl => self.hit(Hit::Prev),
            39 if ctrl => self.hit(Hit::Next),
            37 if sel => self.walk(-1.0, 0.0),
            39 if sel => self.walk(1.0, 0.0),
            37 => { let p = self.position() - 5000.0; self.seek(p) }
            39 => { let p = self.position() + 5000.0; self.seek(p) }
            38 => self.walk(0.0, -1.0),
            40 => self.walk(0.0, 1.0),
            _ if ctrl && vk == b'L' as u32 => self.hit(Hit::Like),
            _ if ctrl && (0x31..=0x36).contains(&vk) => self.open_tab(TABS[vk as usize - 0x31].0),
            _ => return false,
        }
        true
    }
    pub fn typed(&mut self, c: char) {
        if c.is_control() { return }
        if self.step != Step::Done { if self.field.len() < 4096 && !c.is_whitespace() { self.field.push(c) } return }
        if self.pop_typed(c) { return }
        if self.finding() { return self.find_typed(Some(c)) }
        match self.page().query.clone() {
            Some(mut q) => { q.push(c); self.query(q) }
            None if c == ' ' => self.toggle(),
            None => { self.hit(Hit::Search); self.query(c.to_string()) }
        }
    }
    pub fn paste(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| !c.is_control()).take(4096).collect();
        if self.step != Step::Done { for c in s.chars() { self.typed(c) } }
        else if !s.trim().is_empty() { self.hit(Hit::Search); let q = format!("{}{}", self.page().query.clone().unwrap_or_default(), s.trim()); self.query(q) }
    }
    pub fn media(&mut self, h: Hit) { self.hit(h) }

    // ---- motion -------------------------------------------------------------------------

    /// Advances everything. The first flag asks for a whole new frame, the second only for the few parts that move.
    pub fn step(&mut self, dt: f32) -> (bool, bool) {
        if !self.note.is_empty() && api::now() >= self.note_until { self.note.clear(); }
        let calm = self.calm;
        let dt = if calm { 1.0 } else { dt };
        self.time += dt;
        // Saved every few seconds too, so even a crash or power cut keeps your place.
        if self.now.playing && self.time - self.saved > 5.0 { self.saved = self.time; self.persist() }
        let mut on = false;
        let beat = (self.position() / 200.0) as i64;
        self.beat = beat != self.beat_at;
        self.beat_at = beat;
        if let Some(r) = &self.now.row {
            let img = r.img.clone();
            if self.mood_of != img {
                let px = self.px(self.stage()[2]);
                if let Some((im, _)) = self.covers.get(&img, px) {
                    let (g, a) = api::mood(&im);
                    let was = std::mem::replace(&mut self.mood, g);
                    self.mood_old = std::mem::take(&mut self.mood_seen).then_some(was);
                    self.accent_to = a; self.isle = mix(mix(0x1a191d, a, 0.09), WHITE, 0.02); self.mood_of = img;
                    self.bg_t = 0.0;
                }
            }
        }
        let goal = split(self.accent_to);
        for i in 0..3 { on |= ease(&mut self.accent[i], goal[i], 5.0, dt, 0.5) }
        if self.bg_t < 1.0 { self.bg_t = (self.bg_t + dt / 0.7).min(1.0); on = true; if self.bg_t >= 1.0 { self.mood_old = None } }
        let turning = (self.now.playing || self.step != Step::Done) && !calm;
        ease(&mut self.spin, turning as u8 as f32, if turning { 3.2 } else { 1.7 }, dt, 0.004);
        on |= self.drop.step(dt, 150.0, 20.0, 0.002);
        if self.drop.v >= 0.999 && self.drop.vel.abs() < 0.05 { self.old = None }
        self.big.to = (self.open_big && self.now.row.is_some() && self.step == Step::Done) as u8 as f32;
        on |= self.big.step(dt, 190.0, 25.0, 0.0015);
        on |= ease(&mut self.morph, self.now.playing as u8 as f32, 20.0, dt, 0.004);
        on |= self.press.step(dt, 700.0, 24.0, 0.002);
        let seek = self.hover == Some(Hit::Seek) || matches!(self.drag, Some((Hit::Seek, _)));
        on |= ease(&mut self.ring, seek as u8 as f32, 16.0, dt, 0.004);
        on |= ease(&mut self.heart, self.now.liked as u8 as f32, 16.0, dt, 0.004);
        on |= ease(&mut self.pop_t, self.pop.is_some() as u8 as f32, 22.0, dt, 0.004);
        on |= ease(&mut self.bass_t, (self.bass.0 > 0) as u8 as f32, 12.0, dt, 0.004);
        let tip = self.tip_of.is_some_and(|t| api::now() - t.1 >= 475.0);
        on |= ease(&mut self.tip_t, tip as u8 as f32, 20.0, dt, 0.004);
        on |= self.words_step(dt);
        // Carried to the edge, a song takes the list along.
        if self.lift.is_some() { let (y, low) = (self.at_y, self.bar().y - 40.0); let p = self.pages.last_mut().unwrap(); let go = if y < HEAD + 40.0 { -1.0 } else if y > low { 1.0 } else { 0.0 }; if go != 0.0 { p.goal = (p.goal + go * dt * 620.0).clamp(0.0, (p.tall - (self.size.1 - HEAD)).max(0.0)); on = true } }
        let hit = if self.bass.0 > 0 { crate::bass::beat() } else { 0.0 };
        self.pulse += (hit - self.pulse) * (dt * if hit > self.pulse { 40.0 } else { 9.0 }).min(1.0);
        if self.burst < 1.0 { self.burst = (self.burst + dt / 0.65).min(1.0); on = true }
        on |= ease(&mut self.toast, !self.note.is_empty() as u8 as f32, 14.0, dt, 0.004);
        on |= self.pill.0.step(dt, 320.0, 30.0, 0.1) | self.pill.1.step(dt, 320.0, 30.0, 0.1);
        if let Some((_, f)) = &mut self.flight { if f.step(dt, 170.0, 24.0, 0.002) { on = true } else { self.flight = None } }
        if api::now() - self.covers.fresh < 300.0 { on = true }
        let target = match self.hover { Some(Hit::Cell(i) | Hit::Badge(i)) => Some(i), _ => self.pages.last().unwrap().sel };
        let p = self.pages.last_mut().unwrap();
        on |= ease(&mut p.scroll, p.goal, 15.0, dt, 0.2);
        if p.age < 1.1 { p.age += dt; on = true }
        let cell = target.and_then(|i| p.cells.get(i)).filter(|c| c.h == ROW && c.i != TITLE_CELL).copied();
        if let Some(c) = cell {
            if self.glow_a < 0.02 { self.glow = (Spring::at(c.x), Spring::at(c.y), Spring::at(c.w)) }
            (self.glow.0.to, self.glow.1.to, self.glow.2.to) = (c.x, c.y, c.w);
            on |= self.glow.0.step(dt, 900.0, 56.0, 0.2) | self.glow.1.step(dt, 900.0, 56.0, 0.2) | self.glow.2.step(dt, 900.0, 56.0, 0.2);
        }
        on |= ease(&mut self.glow_a, cell.is_some() as u8 as f32, 18.0, dt, 0.01);
        if let Some(i) = target { self.hot.entry(i).or_insert(0.0); }
        self.hot.retain(|i, v| { let to = (target == Some(*i)) as u8 as f32; on |= ease(v, to, 14.0, dt, 0.01); *v > 0.0 || to > 0.0 });
        let waiting = p.loading && p.secs.iter().all(|s| s.rows.is_empty()) && p.query.as_ref().is_none_or(|q| !q.is_empty());
        (on, !calm && (self.spin > 0.0 || waiting))
    }

    /// How long the moving parts can wait for their next frame, in milliseconds. 0 is as smooth as can be: for the
    /// little bars, the beat of the booster and a page still loading. The clock and the slider need far less.
    pub fn pace(&self) -> u64 {
        let p = self.pages.last().unwrap();
        let bars = self.big.v <= 0.5 && !self.mini && p.cells.iter().enumerate().any(|(i, c)| { let y = HEAD + c.y - p.scroll; c.h == ROW && y < self.size.1 && y + c.h > HEAD && self.cell_row(i).is_some_and(|r| self.live(r)) });
        if bars || (self.bass.0 > 0 && !self.mini) || self.step != Step::Done || (p.loading && p.secs.iter().all(|s| s.rows.is_empty())) { 0 } else if self.open_big && self.words_on { 50 } else { 100 }
    }
    /// The few rectangles that keep moving while everything else is still, in pixels.
    pub fn spots(&self) -> Vec<[i32; 4]> {
        let s = self.s;
        if self.mini && !self.beat { return vec![] }
        if self.mini { return vec![[0, 0, (self.size.0 * s).ceil() as i32, (self.size.1 * s).ceil() as i32]] }
        let px = |x: f32, y: f32, w: f32, h: f32| [(x * s).floor() as i32, (y * s).floor() as i32, ((x + w) * s).ceil() as i32, ((y + h) * s).ceil() as i32];
        let mut v = vec![];
        if self.step != Step::Done { return v }
        if self.spin > 0.0 {
            let b = self.bar();
            // The clock and progress line change a few times a second, not sixty.
            // The booster's button and its panel move with the music.
            if self.bass.0 > 0 { v.push(px(b.end - 223.0, b.y + 14.0, 32.0, 36.0)); if let Some(r) = self.pop_box().filter(|_| matches!(self.pop, Some(Pop::Bass))) { v.push(px(r[0], r[1], r[2], r[3])) } }
            if self.beat { v.push(px(b.x - 2.0, b.y - 2.0, b.w + 4.0, BAR + 12.0)) }
        }
        if self.big.v > 0.5 { return v }
        let p = self.pages.last().unwrap();
        if p.loading && p.secs.iter().all(|s| s.rows.is_empty()) { v.push(px(0.0, HEAD, self.size.0, self.bar().y - HEAD)); return v }
        for (i, c) in p.cells.iter().enumerate() {
            let y = HEAD + c.y - p.scroll;
            if y > self.size.1 || y + c.h < HEAD || c.i == TITLE_CELL { continue }
            // Only the bars at its right end move.
            if self.spin > 0.0 && c.h == ROW && self.cell_row(i).is_some_and(|r| self.live(r)) {
                let y0 = y.max(HEAD);
                v.push(px(PAD + c.x + c.w - 130.0, y0, 130.0, (y + ROW - y0).max(0.0)))
            }
        }
        v
    }
    fn live(&self, r: &Row) -> bool { !r.uri.is_empty() && (self.now.context == r.uri && r.kind != Kind::Track || self.now.row.as_ref().is_some_and(|n| n.uri == r.uri)) }

    // ---- drawing ------------------------------------------------------------------------

    fn zone(&mut self, x: f32, y: f32, w: f32, h: f32, k: Hit) { if !self.partial { self.zones.push(([x, y, w, h], k)) } }
    fn lit(&self, k: Hit, rest: f32) -> f32 { if self.hover == Some(k) { 1.0 } else { rest } }


    pub fn draw(&mut self, c: &mut Canvas, t: &mut Text) {
        let mut p = Pen { c, t, s: self.s };
        let p = &mut p;
        if !self.partial { self.zones.clear(); self.links.clear() }
        self.mood_seen = true;
        // The strips behind the tabs and the bar are laid down fresh over the content, so not here as well.
        let cover = if self.step == Step::Done { (((HEAD - 8.0) * self.s).floor(), ((self.size.1 - 88.0) * self.s).ceil()) } else { (0.0, 1e9) };
        p.c.backdrop(&self.mood, self.mood_old.as_deref(), out(self.bg_t), cover.0, cover.1);
        let ac = (self.accent[0] as u32) << 16 | (self.accent[1] as u32) << 8 | self.accent[2] as u32;
        let (w, h) = self.size;
        if self.mini && self.step == Step::Done { return self.small(p, ac) }
        if self.step == Step::Done {
            let k = self.big.v.clamp(0.0, 1.0);
            if k < 0.98 && !p.skip(0.0, HEAD, w, self.bar().y - HEAD) { self.shelf(p, ac) }
            let bg = std::mem::take(&mut self.mood);
            let s = self.s;
            // Content melts into the backdrop above the bar and under the tabs.
            p.c.veil(&bg, 0.0, (HEAD - 8.0) * s, 1.0, 1.0);
            p.c.veil(&bg, (HEAD - 8.0) * s, (HEAD + 8.0) * s, 1.0, 0.0);
            p.c.veil(&bg, (h - 160.0) * s, (h - 88.0) * s, 0.0, 1.0);
            p.c.veil(&bg, (h - 88.0) * s, h * s, 1.0, 1.0);
            if k > 0.0 { p.c.veil(&bg, 0.0, h * s, out(k), out(k)); if !self.partial && k > 0.3 { self.zones.clear(); self.links.clear() } self.now_view(p, ac, k) }
            self.mood = bg;
            if !p.skip(0.0, 0.0, w, HEAD) { self.tabs(p, ac) }
            self.player(p, ac);
        } else { self.setup(p, ac) }
        for (i, k) in [Hit::Close, Hit::Max, Hit::Min].into_iter().enumerate() {
            let (cx, cy, a) = (w - 26.0 - i as f32 * 30.0, 34.0, self.lit(k, 0.45));
            self.zone(cx - 15.0, cy - 15.0, 30.0, 30.0, k);
            match k {
                Hit::Close => { p.line((cx - 4.5, cy - 4.5), (cx + 4.5, cy + 4.5), 1.2, WHITE, a); p.line((cx - 4.5, cy + 4.5), (cx + 4.5, cy - 4.5), 1.2, WHITE, a) }
                Hit::Max => for (a1, b) in [((-4.0, -4.0), (4.0, -4.0)), ((4.0, -4.0), (4.0, 4.0)), ((4.0, 4.0), (-4.0, 4.0)), ((-4.0, 4.0), (-4.0, -4.0))] { p.line((cx + a1.0, cy + a1.1), (cx + b.0, cy + b.1), 1.1, WHITE, a) },
                _ => p.line((cx - 4.5, cy), (cx + 4.5, cy), 1.2, WHITE, a),
            }
        }
        self.popup(p, ac);
        self.tip(p);
        if self.toast > 0.0 && !self.note.is_empty() {
            let n = self.note.clone();
            let tw = p.width(Font::Tag, &n).min(w - 160.0);
            let y = h - if self.step == Step::Done { 132.0 } else { 56.0 } + 16.0 * (1.0 - out(self.toast));
            p.round(w / 2.0 - tw / 2.0 - 16.0, y, tw + 32.0, 34.0, 10.0, 0xf5f2ee, self.toast);
            p.text(Font::Tag, &n, w / 2.0 - tw / 2.0, y + 21.5, tw + 1.0, INK, self.toast);
        }
    }

    /// The floating bar: what's playing, the controls, and a bottom edge that is the progress line.
    fn player(&mut self, p: &mut Pen, ac: u32) {
        let b = self.bar();
        let (y, cy) = (b.y, b.y + BAR / 2.0);
        self.pane(p, ac);
        self.zone(b.x, y, b.w, BAR, Hit::Expand);
        let Some(r) = self.now.row.clone() else {
            p.circle(b.x + 34.0, cy, 22.0, WHITE, 0.07);
            p.text(Font::Strong, "Nothing playing", b.x + 70.0, cy - 3.0, 240.0, WHITE, 0.9);
            p.text(Font::Small, "Pick something, or type to search", b.x + 70.0, cy + 14.0, 240.0, WHITE, 0.5);
            return;
        };
        let whole = !self.partial || !p.skip(b.mid - 70.0, y + 1.0, b.end - b.mid + 70.0, BAR - 2.0);
        if whole { self.bar_parts(p, ac, &r) }
        self.bar_cover(p, &r);
        self.bead(p, ac);
    }

    /// How far through the song the slider stands, 0 to 1: under your finger while dragging, else where the music is.
    fn through(&self) -> f32 { match self.drag { Some((Hit::Seek, f)) if f >= 0.0 => f, _ => self.now.row.as_ref().map_or(0.0, |r| (self.position() / (r.ms as f64).max(1.0)) as f32) }.clamp(0.0, 1.0) }

    /// The bar is one pane of glass, and the time that has passed is colour poured into it, edge to edge.
    fn pane(&mut self, p: &mut Pen, ac: u32) {
        let b = self.bar();
        let (y, w, r) = (b.y, b.w, 20.0);
        let g = self.ring;
        let base = mix(self.isle, ac, 0.05);
        p.sheet(b.x, y, w, BAR, r, |_, _, _| (base, 0.72));
        if self.now.row.is_some() {
            let end = w * self.through();
            let (bright, th) = (mix(ac, WHITE, 0.35), 4.0 + 3.5 * g);
            p.sheet(b.x, y, w, BAR, r, |u, v, _| {
                let on = (end - u + 0.5).clamp(0.0, 1.0);
                let low = (v - (BAR - th) + 0.5).clamp(0.0, 1.0);
                let k = (u / end.max(1.0)).min(1.0);
                if low > 0.0 { if on > 0.0 { (mix(ac, bright, 0.25 + 0.75 * k * k), low * (0.45 * (1.0 - on) + on)) } else { (WHITE, low * (0.13 + 0.06 * g)) } }
                else {
                    // Above it the glass takes on the colour: a wash behind the front, and a glow around it.
                    let wash = ((end - u + 60.0) / 120.0).clamp(0.0, 1.0);
                    let near = (1.0 - (u - end).hypot((BAR - v) * 1.7) / 120.0).clamp(0.0, 1.0);
                    let up = v / BAR;
                    (ac, wash * wash * (3.0 - 2.0 * wash) * (0.03 + 0.09 * up * up) + near * near * (0.26 + 0.1 * g))
                }
            });
        }
        p.sheet(b.x, y, w, BAR, r, |_, v, d| { let k = v / BAR; (WHITE, 0.075 * (1.0 - k).powi(2) + 0.012 + (1.0 - d / 1.1).clamp(0.0, 1.0) * (0.30 - 0.22 * k)) });
    }

    fn bar_parts(&mut self, p: &mut Pen, ac: u32, r: &Row) {
        let b = self.bar();
        let (y, cy) = (b.y, b.y + BAR / 2.0);
        // Title block rolls upwards on a new song. In the big view the cover has left, so it moves over.
        let k = self.big.v.clamp(0.0, 1.0);
        let tx = b.x + 70.0 - 46.0 * out(k);
        let room = b.mid - 92.0 - tx;
        let t = self.drop.v.clamp(0.0, 1.0);
        p.clip(b.x, y + 4.0, b.w, BAR - 8.0);
        let dy = (1.0 - out(t)) * 22.0 * self.drop_dir;
        self.place(p, Font::Strong, r, tx, cy - 3.0 + dy, room, 1.0, t);
        self.names(p, Font::Small, r, tx, cy + 14.0 + dy * 1.4, room, 0.55, t);
        p.c.unclip();
        for (h, dx, z) in [(Hit::Prev, -46.0, 18.0), (Hit::Toggle, 0.0, 22.0), (Hit::Next, 46.0, 18.0)] {
            let (x, a) = (b.mid + dx, self.lit(h, 0.8));
            self.zone(x - z, cy - z, z * 2.0, z * 2.0, h);
            match h {
                Hit::Toggle => { let z = 18.0 * self.press.v * if self.hover == Some(h) { 1.06 } else { 1.0 }; p.circle(x, cy, z, 0xfaf8f5, 1.0); play_icon(p, x, cy, z * 0.72, self.morph, INK, 1.0) }
                Hit::Prev => skip_icon(p, x, cy, -12.0, a),
                _ => skip_icon(p, x, cy, 12.0, a),
            }
        }
        let f = self.through();
        let e = b.end;
        let time = format!("{} / {}", clock((f as f64 * r.ms as f64) as u32), clock(r.ms));
        let tw = p.width(Font::Small, &time);
        // In a narrow window the time makes room for the buttons. It still shows over the slider.
        if e - 258.0 - tw > b.mid + 74.0 { p.text(Font::Small, &time, e - 258.0 - tw, cy + 4.5, tw + 1.0, WHITE, 0.5); }
        for (h, dx) in [(Hit::Line, 238.0), (Hit::Bass, 207.0), (Hit::Shuffle, 176.0), (Hit::Repeat, 145.0), (Hit::Like, 113.0), (Hit::Quiet, 81.0)] {
            let x = e - dx;
            self.zone(x - 15.0, cy - 16.0, 30.0, 32.0, h);
            let a = self.lit(h, 0.5);
            match h {
                Hit::Shuffle => { let on = self.now.shuffle; shuffle_icon(p, x, cy, if on { ac } else { WHITE }, if on { 1.0 } else { a }) }
                Hit::Repeat => { let on = self.now.repeat != "off"; repeat_icon(p, x, cy, if on { ac } else { WHITE }, if on { 1.0 } else { a }); if self.now.repeat == "track" { p.circle(x + 8.0, cy - 6.0, 2.4, ac, 1.0) } }
                Hit::Like => heart_icon(p, x, cy, 8.0, self.heart, ac, a),
                Hit::Line => { let on = self.in_line(); pop::list_icon(p, x, cy, if on { ac } else { WHITE }, if on { 1.0 } else { a }) }
                Hit::Bass => { let on = self.bass.0 > 0; pop::bass_icon(p, x, cy, self.bass_t * self.pulse, if on { ac } else { WHITE }, if on { 1.0 } else { a }) }
                _ => speaker_icon(p, x + 3.0, cy, self.now.volume, a),
            }
        }
        if self.burst < 1.0 { let (b, x) = (self.burst, e - 113.0); for i in 0..8 { let (s, c) = (i as f32 / 8.0 * TAU + 0.4).sin_cos(); let q = out(b) * 17.0; p.circle(x + c * q, cy + s * q, 1.9 * (1.0 - b), ac, 1.0 - b * b) } }
        let hot = self.hover == Some(Hit::Volume) || matches!(self.drag, Some((Hit::Volume, _)));
        self.zone(e - 68.0, cy - 14.0, 74.0, 28.0, Hit::Volume);
        let (vol, th) = (64.0 * self.now.volume, if hot { 7.0 } else { 5.0 });
        p.sheet(e - 64.0, cy - th / 2.0, 64.0, th, th / 2.0, |u, v, d| if u < vol { (mix(WHITE, ac, if hot { 0.75 } else { 0.25 + 0.2 * v / th }), if hot { 1.0 } else { 0.8 }) } else { (WHITE, 0.11 + (1.0 - d).clamp(0.0, 1.0) * 0.12) });
        if hot { p.circle(e - 64.0 + vol, cy, 6.0, WHITE, 1.0); p.circle(e - 64.0 + vol, cy, 2.4, ac, 1.0) }
        // Progress
        self.zone(b.x, y + BAR - 13.0, b.w, 20.0, Hit::Seek);
    }

    /// What appears while the pointer is on the slider: a glass bead at the front, and the time you'd land on.
    fn bead(&mut self, p: &mut Pen, ac: u32) {
        let (b, g) = (self.bar(), self.ring);
        let Some(len) = self.now.row.as_ref().map(|r| r.ms).filter(|_| g > 0.01) else { return };
        let (x, y) = (b.x + b.w * self.through(), b.y + BAR - 3.75);
        let x = x.clamp(b.x + 9.0, b.x + b.w - 9.0);
        p.circle(x, y + 1.0, 9.0 * g, 0, 0.22 * g);
        p.circle(x, y, 7.5 * g, WHITE, 1.0);
        p.circle(x, y, 3.2 * g, ac, 1.0);
        let at = if matches!(self.drag, Some((Hit::Seek, _))) { self.through() } else { ((self.mouse - b.x) / b.w).clamp(0.0, 1.0) };
        let t = clock((at as f64 * len as f64) as u32);
        let w = p.width(Font::Tag, &t) + 20.0;
        let cx = (b.x + b.w * at).clamp(b.x + w / 2.0, b.x + b.w - w / 2.0);
        let top = b.y - 32.0 + 5.0 * (1.0 - g);
        p.glass(cx - w / 2.0, top, w, 26.0, 9.0, mix(self.isle, 0, 0.25), g);
        p.text(Font::Tag, &t, cx - w / 2.0 + 10.0, top + 17.5, w, WHITE, g);
    }

    /// The cover, wherever it currently is between the bar and the big view.
    fn bar_cover(&mut self, p: &mut Pen, r: &Row) {
        let [x, y, rad] = self.cover_at();
        if p.skip(x - rad - 16.0, y - rad - 16.0, rad * 2.0 + 32.0, rad * 2.0 + 44.0) { return }
        let (k, t) = (self.big.v.clamp(0.0, 1.0), self.drop.v.clamp(0.0, 1.0));
        let want = if self.big.v > 0.02 { self.px(self.stage()[2]) } else { self.px(22.0) };
        if k > 0.0 { let s = p.s; p.c.halo(x * s, y * s, rad * s, 26.0 * k * s, 10.0 * k * s, 0.5 * k) }
        let art = self.covers.get(&r.img, want);
        if t < 1.0 || art.as_ref().is_none_or(|a| a.1 < 1.0) { p.circle(x, y, rad, mix(self.isle, WHITE, 0.08), 1.0) }
        if let (Some(o), true) = (self.old.clone(), t < 1.0) { if let Some((im, _)) = self.covers.get(&o, want) { p.disc(x, y, rad, &im, 1.0) } }
        if let Some((im, a)) = art { p.disc(x, y, rad * (0.55 + 0.45 * back(t)).min(1.0), &im, a * (t * 1.8).min(1.0)) }
        self.zone(x - rad, y - rad, rad * 2.0, rad * 2.0, Hit::Expand);
        if self.hover == Some(Hit::Expand) && k < 0.02 { p.circle(x, y, rad, 0, 0.35); for d in [-1.0f32, 1.0] { p.line((x + d * 5.5, y - d * 5.5), (x + d * 1.5, y - d * 1.5), 1.5, WHITE, 0.95); p.line((x + d * 5.5, y - d * 5.5), (x + d * 1.5, y - d * 5.5), 1.5, WHITE, 0.95); p.line((x + d * 5.5, y - d * 5.5), (x + d * 5.5, y - d * 1.5), 1.5, WHITE, 0.95) } }
    }

    #[allow(clippy::too_many_arguments)]
    fn thumb(&mut self, p: &mut Pen, r: &Row, x: f32, y: f32, rad: f32, a: f32, ac: u32) {
        if r.uri == "new" { p.circle(x, y, rad, WHITE, 0.07 * a); p.line((x - rad * 0.3, y), (x + rad * 0.3, y), 2.0, WHITE, 0.8 * a); p.line((x, y - rad * 0.3), (x, y + rad * 0.3), 2.0, WHITE, 0.8 * a); return }
        if r.kind == Kind::Queue { p.circle(x, y, rad, WHITE, 0.07 * a); pop::list_icon(p, x, y, ac, a); return }
        if r.kind == Kind::History { p.circle(x, y, rad, WHITE, 0.07 * a); p.arc(x, y, 9.0, 1.6, 0.0, 1.0, ac, a); p.line((x, y - 5.0), (x, y), 1.6, ac, a); p.line((x, y), (x + 3.6, y + 2.2), 1.6, ac, a); return }
        if r.uri == "mix:new" { p.circle(x, y, rad, ac, a); wave(p, x, y, rad * 0.5, INK, a); return }
        if r.uri == "mix:top" { p.circle(x, y, rad, mix(self.isle, ac, 0.34), a); let z = rad / 54.0; for (i, h) in [0.42, 0.8, 0.6, 1.0, 0.5].into_iter().enumerate() { let h = 40.0 * h * z; p.round(x + (i as f32 * 10.0 - 22.5) * z, y - h / 2.0, 5.0 * z, h, 2.5 * z, WHITE, 0.92 * a) } return }
        if r.kind == Kind::Liked { p.circle(x, y, rad, ac, a); heart_icon(p, x, y + rad * 0.04, rad * 0.36, 1.0, INK, a); return }
        let nominal = if rad < 30.0 { THUMB } else if rad < TILE + 6.0 { TILE } else { HERO };
        let got = self.covers.get(&r.img, self.px(nominal));
        if got.as_ref().is_none_or(|g| g.1 < 1.0) { p.circle(x, y, rad, WHITE, 0.06 * a) }
        if let Some((im, k)) = got { p.disc(x, y, rad, &im, a * k) }
    }

    fn tabs(&mut self, p: &mut Pen, ac: u32) {
        let (w, y) = (self.size.0, 34.0);
        let cur = self.pages[0].tab.filter(|_| self.pages.last().unwrap().query.is_none()).and_then(|t| TABS.iter().position(|x| x.0 == t));
        let deep = self.pages.len() > 1 || self.open_big;
        let mut x = PAD;
        if deep {
            let a = self.lit(Hit::Back, 0.7);
            self.zone(x - 12.0, y - 16.0, 32.0, 32.0, Hit::Back);
            p.line((x + 6.0, y - 5.5), (x + 0.5, y), 1.6, WHITE, a);
            p.line((x + 0.5, y), (x + 6.0, y + 5.5), 1.6, WHITE, a);
            x += 26.0;
        }
        let mut spots = vec![];
        for (_, n) in TABS { let tw = p.width(Font::Strong, n); spots.push((x, tw)); x += tw + 26.0 }
        if let Some(i) = cur {
            (self.pill.0.to, self.pill.1.to) = spots[i];
            if self.pill.1.v == 0.0 { self.pill = (Spring::at(spots[i].0), Spring::at(spots[i].1)) }
            p.round(self.pill.0.v, y + 12.0, self.pill.1.v, 2.0, 1.0, ac, 1.0);
        }
        for (i, (_, n)) in TABS.iter().enumerate() {
            self.zone(spots[i].0 - 12.0, y - 17.0, spots[i].1 + 24.0, 34.0, Hit::Tab(i));
            let a = if cur == Some(i) { 1.0 } else { self.lit(Hit::Tab(i), 0.5) };
            p.text(Font::Strong, n, spots[i].0, y + 5.0, 200.0, WHITE, a);
        }
        // Search sits in the middle of the free space and only looks like a field once you use it.
        let right = w - 26.0 - 3.0 * 30.0 - 34.0;
        let sw = (right - x).min(240.0);
        if sw < 60.0 { return }
        let sx = right - sw;
        let q = self.pages.last().unwrap().query.clone();
        self.zone(sx, y - 16.0, sw, 32.0, Hit::Search);
        p.round(sx, y - 16.0, sw, 32.0, 10.0, WHITE, if q.is_some() { 0.12 } else if self.hover == Some(Hit::Search) { 0.09 } else { 0.05 });
        p.arc(sx + 17.0, y - 1.0, 4.6, 1.4, 0.0, 1.0, WHITE, 0.6);
        p.line((sx + 20.4, y + 2.4), (sx + 23.4, y + 5.4), 1.5, WHITE, 0.6);
        match q.filter(|q| !q.is_empty()) {
            Some(q) => { let tw = p.width(Font::Body, &q); let room = sw - 48.0; let off = (tw - room).max(0.0); p.clip(sx + 30.0, y - 14.0, room + 8.0, 28.0); p.text(Font::Body, &q, sx + 32.0 - off, y + 5.0, 9e3, WHITE, 1.0); p.rect(sx + 33.5 + tw - off, y - 8.0, 1.3, 16.0, ac, 1.0); p.c.unclip() }
            None => { p.text(Font::Body, "Type to search", sx + 32.0, y + 5.0, sw - 40.0, WHITE, 0.42); }
        }
        // Where to play, the timer and the rest live behind three dots.
        let (mx, a) = (w - 26.0 - 90.0, self.lit(Hit::Moon, 0.5));
        self.zone(mx - 14.0, y - 14.0, 28.0, 28.0, Hit::Moon);
        for d in [-5.0, 0.0, 5.0] { p.circle(mx + d, y, 1.7, WHITE, a) }
    }

    fn shelf(&mut self, p: &mut Pen, ac: u32) {
        self.lay();
        let (w, h) = self.size;
        let mut g = self.pages.pop().unwrap();
        let wide = w - PAD * 2.0;
        g.goal = g.goal.min((g.tall - (h - HEAD)).max(0.0));
        let rise = |n: usize| { let t = ((g.age - n as f32 * 0.016) / 0.36).clamp(0.0, 1.0); (t, (1.0 - out(t)) * 20.0) };
        p.clip(0.0, HEAD - 10.0, w, h - HEAD + 10.0);
        if let Some(r) = g.hero.clone().filter(|_| !p.skip(0.0, HEAD - g.scroll, w, 160.0)) { self.hero(p, &g, &r, ac, wide) }
        if g.query.is_some() { self.chips(p, ac, HEAD - g.scroll, g.chip, 1.0) }
        if self.glow_a > 0.0 { p.round(PAD + self.glow.0.v - 8.0, HEAD + self.glow.1.v - g.scroll, self.glow.2.v + 16.0, ROW, 10.0, WHITE, 0.06 * self.glow_a) }
        let start = g.cells.partition_point(|c| c.y + CARD < g.scroll);
        let mut n = 0;
        for i in start..g.cells.len() {
            let c = g.cells[i];
            let y = HEAD + c.y - g.scroll;
            if y > h { break }
            if y + c.h < HEAD - 10.0 { continue }
            let (t, d) = rise(n);
            n += 1;
            if self.partial && p.skip(PAD + c.x - 10.0, y - 4.0, c.w + 20.0, c.h + 8.0) { continue }
            let (x, y) = (PAD + c.x + if g.dir < 0.0 { -d } else { 0.0 }, y + if g.dir > 0.0 { d } else { 0.0 });
            let sec = &g.secs[c.sec as usize];
            if c.i == TITLE_CELL {
                p.text(Font::Title, &sec.title, x, y + 20.0, wide, WHITE, 0.95 * t);
                if sec.title == "Recent" { let tw = p.width(Font::Tag, "See all"); let a = self.lit(Hit::All, 0.45); p.text(Font::Tag, "See all", x + wide - tw, y + 20.0, tw + 1.0, WHITE, a * t); if y > HEAD - 12.0 { self.zone(x + wide - tw - 10.0, y + 2.0, tw + 20.0, 28.0, Hit::All) } }
                continue
            }
            let r = &sec.rows[c.i as usize];
            // A song being carried leaves its place and floats under the pointer.
            let up = self.lift.filter(|l| l.0 == i);
            let y = up.map_or(y, |l| y + l.2 - l.1);
            if up.is_some() { p.round(x - 8.0, y, c.w + 16.0, ROW, 10.0, mix(self.isle, WHITE, 0.16), 0.95) }
            let hot = self.hot.get(&i).copied().unwrap_or(0.0);
            let live = self.live(r);
            let (top, bottom) = (y.max(HEAD - 6.0), (y + c.h).min(h));
            if c.h != ROW {
                let (cx, cy) = (x + c.w / 2.0, y + TILE + 6.0);
                if bottom > top { self.zone(x, top, c.w, bottom - top, Hit::Cell(i)) }
                let rad = TILE * (0.85 + 0.15 * back(t)) + 3.0 * hot;
                self.thumb(p, r, cx, cy, rad, t, ac);
                if live { p.arc(cx, cy, rad + 4.0, 1.6, 0.0, 1.0, ac, t) }
                if hot > 0.02 {
                    p.circle(cx, cy, rad, 0, 0.32 * hot);
                    if !live { p.arc(cx, cy, rad + 4.0, 1.4, 0.0, hot, WHITE, 0.7 * t) }
                    let z = 17.0 * back(hot) * if self.hover == Some(Hit::Badge(i)) { 1.12 } else { 1.0 };
                    if cy - 20.0 > HEAD { self.zone(cx - 20.0, cy - 20.0, 40.0, 40.0, Hit::Badge(i)) }
                    p.circle(cx, cy, z, 0xfaf8f5, hot);
                    play_icon(p, cx, cy, z * 0.72, 0.0, INK, hot);
                }
                let sub = if r.kind == Kind::Playlist && !r.right.is_empty() { &r.right } else { &r.sub };
                p.mid(Font::Body, &r.title, cx, y + TILE * 2.0 + 30.0, c.w - 16.0, if live { ac } else { WHITE }, 0.94 * t);
                p.mid(Font::Small, sub, cx, y + TILE * 2.0 + 47.0, c.w - 16.0, WHITE, 0.46 * t);
            } else {
                if bottom > top { self.zone(x - 8.0, top, c.w + 16.0, bottom - top, Hit::Cell(i)) }
                let (cx, cy) = (x + THUMB, y + ROW / 2.0);
                self.thumb(p, r, cx, cy, THUMB, t, ac);
                if hot > 0.02 && !live { p.circle(cx, cy, THUMB, 0, 0.5 * hot); play_icon(p, cx + 0.5, cy, 11.0, 0.0, WHITE, hot) }
                let right = self.right_of(r);
                let rw = p.width(Font::Small, &right);
                let edge = x + c.w;
                let line = sec.style == Style::Lines && g.hero.as_ref().is_some_and(|h| h.kind == Kind::Queue);
                let away = line && hot > 0.02 && !(c.sec == 0 && self.now.row.is_some());
                if away {
                    let k = Hit::Drop(i);
                    let a = if self.hover == Some(k) { 1.0 } else { 0.55 } * hot;
                    p.line((edge - 9.0, cy - 4.5), (edge, cy + 4.5), 1.4, WHITE, a);
                    p.line((edge - 9.0, cy + 4.5), (edge, cy - 4.5), 1.4, WHITE, a);
                    self.zone(edge - 20.0, top, 32.0, bottom - top, k);
                }
                p.text(Font::Small, &right, edge - rw - if line { 24.0 * hot } else { 0.0 }, cy + 4.0, rw + 1.0, WHITE, 0.42 * t);
                if live { bars(p, edge - rw.max(26.0) - 26.0, cy, self.time, self.spin, ac, t) }
                let tx = x + THUMB * 2.0 + 14.0;
                let kind = match r.kind { Kind::Artist => "Artist", Kind::Playlist => "Playlist", Kind::Album => "Album", Kind::Show => "Podcast", Kind::Book => "Audiobook", Kind::Mix => "Mix", _ => "" };
                let (tc, room) = (if live { ac } else { WHITE }, edge - rw.max(26.0) - 38.0 - tx);
                if c.w > 700.0 {
                    // Wide lists put the artist in its own column, like a printed track list.
                    let mid = x + c.w * 0.56;
                    p.text(Font::Body, &r.title, tx, cy + 5.0, mid - tx - 20.0, tc, 0.95 * t);
                    self.names(p, Font::Body, r, mid, cy + 5.0, tx + room - mid, 0.5, t);
                } else {
                    p.text(Font::Body, &r.title, tx, cy - 2.0, room, tc, 0.95 * t);
                    // Among songs, anything else says what it is.
                    if kind.is_empty() { self.names(p, Font::Small, r, tx, cy + 14.0, room, 0.46, t) } else { let l = if r.sub.is_empty() || r.kind == Kind::Artist { kind.to_string() } else { format!("{kind}, {}", r.sub) }; p.text(Font::Small, &l, tx, cy + 14.0, room, WHITE, 0.46 * t); }
                }
            }
        }
        if self.lift.is_some() { if let Some(c) = self.landing(&g).and_then(|i| g.cells.get(i)) { let down = self.lift.is_some_and(|l| l.2 > l.1); p.round(PAD, HEAD + c.y - g.scroll + if down { ROW } else { 0.0 } - 1.0, c.w, 2.0, 1.0, ac, 1.0) } }
        if g.secs.iter().all(|s| s.rows.is_empty()) {
            let y = HEAD + if g.hero.is_some() { 168.0 } else if g.query.is_some() { 46.0 } else { 0.0 };
            let asking = g.query.as_deref() == Some("");
            if g.loading && !asking {
                let (cols, tw) = columns(wide);
                for i in 0..cols as usize * 3 {
                    let (cx, cy) = (PAD + TILE + (i % cols as usize) as f32 * tw, y + TILE + 6.0 + (i / cols as usize) as f32 * CARD);
                    let a = 0.035 + 0.04 * (self.time * 3.4 - i as f32 * 0.35).sin().max(0.0);
                    p.circle(cx, cy, TILE, WHITE, a);
                    p.round(cx - 34.0, cy + TILE + 16.0, 68.0, 8.0, 4.0, WHITE, a);
                }
            } else {
                let m = if !g.note.is_empty() { &g.note } else if asking { "Songs, artists, albums and playlists. Just type." } else if g.query.is_some() { "No matches. Try another spelling." } else { "Nothing here yet." }.to_string();
                for (i, l) in wrap(p, &m, wide.min(440.0)).iter().enumerate() { p.text(Font::Body, l, PAD, y + 24.0 + i as f32 * 21.0, wide, WHITE, 0.6); }
            }
        }
        p.c.unclip();
        let view = h - HEAD;
        if g.tall > view && (g.goal - g.scroll).abs() > 0.3 {
            let k = ((view - 110.0) * view / g.tall).max(30.0);
            p.round(w - 7.0, HEAD + 6.0 + (view - 110.0 - k) * g.scroll / (g.tall - view), 3.0, k, 1.5, WHITE, 0.3 * ((g.goal - g.scroll).abs() / 30.0).min(1.0));
        }
        let near = !g.loading && g.seen < g.total && g.scroll + h * 2.5 > g.tall;
        if let (true, true, Some(q)) = (near, g.chip > 0, g.query.clone()) { g.loading = true; let _ = self.jobs.send(Job::Search { page: g.id, q, kind: g.chip, offset: g.seen }); }
        let more = g.hero.clone().filter(|h| near && g.all.is_empty() && !matches!(h.kind, Kind::Artist | Kind::Queue | Kind::Mix | Kind::History));
        if let Some(row) = more { g.loading = true; let _ = self.jobs.send(Job::Open { page: g.id, row, offset: g.seen }); }
        self.pages.push(g);
        if let Some((f, t)) = self.flight {
            let Some(r) = self.page().hero.clone() else { return };
            let k = t.v;
            let (x, y, rad) = (f[0] + (PAD + HERO - f[0]) * k, f[1] + (HEAD + HERO + 4.0 - f[1]) * k, f[2] + (HERO - f[2]) * k);
            self.thumb(p, &r, x, y, rad, 1.0, ac);
        }
    }

    fn hero(&mut self, p: &mut Pen, g: &Page, r: &Row, ac: u32, wide: f32) {
        let y = HEAD - g.scroll;
        let t = out((g.age / 0.4).clamp(0.0, 1.0));
        if self.flight.is_none() { self.thumb(p, r, PAD + HERO, y + HERO + 4.0, HERO, 1.0, ac) }
        let x = PAD + HERO * 2.0 + 28.0 + 18.0 * (1.0 - t);
        let room = wide - (x - PAD);
        p.text(Font::Hero, &r.title, x - 1.0, y + 44.0, room, WHITE, t);
        let kind = match r.kind { Kind::Album => "Album", Kind::Artist => "Artist", Kind::Playlist => "Playlist", Kind::Show => "Podcast", Kind::Book => "Audiobook", _ => "" };
        let by = if r.kind == Kind::Album && !r.by.is_empty() { let w = p.width(Font::Body, &r.sub).min(room * 0.6); self.names(p, Font::Body, r, x, y + 68.0, room * 0.6, 0.75, t); w + 12.0 } else { 0.0 };
        let mut sub = [kind, if by > 0.0 { "" } else { &r.sub }].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(", ");
        if r.kind == Kind::Queue { sub = format!("{} songs ahead", self.queue.len()) }
        if g.total > 0 && r.kind != Kind::Artist { if !sub.is_empty() { sub += ", " } sub += &format!("{} {}", g.total, match r.kind { Kind::Show => "episodes", Kind::Book => "chapters", _ => "songs" }) }
        p.text(Font::Body, &sub, x + by, y + 68.0, room - by, WHITE, 0.55 * t);
        let mut bx = x;
        let save = if g.saved { "Saved" } else { "Save" };
        let list = |v: &mut Vec<(Hit, &str)>| { v.push((Hit::Find, "Find")); v.push((Hit::Sort, "Sort")) };
        let mut b: Vec<(Hit, &str)> = vec![(Hit::PlayAll, "Play"), (Hit::ShuffleAll, "Shuffle")];
        match r.kind {
            Kind::Queue => b = vec![(Hit::Keep, "Save as playlist"), (Hit::Clear, "Clear")],
            Kind::History => b = vec![(Hit::Clear, "Clear")],
            Kind::Mix => { if r.uri != "mix:top" { b.push((Hit::Again, "Another one")) } b.push((Hit::Keep, "Save as playlist")) }
            Kind::Artist => { b[1] = (Hit::Radio, "Radio"); b.push((Hit::Follow, if g.saved { "Following" } else { "Follow" })) }
            Kind::Show | Kind::Book => b[1] = (Hit::Follow, save),
            Kind::Album => { b.push((Hit::Radio, "Radio")); b.push((Hit::Follow, save)) }
            Kind::Playlist => { b.push((Hit::Radio, "Radio")); if !self.editable(r) { b.push((Hit::Follow, save)) } list(&mut b) }
            _ => list(&mut b),
        }
        if !matches!(r.kind, Kind::Queue | Kind::Liked | Kind::History | Kind::Mix) { b.push((Hit::More, "")) }
        for (k, n) in b {
            let on = k == Hit::PlayAll;
            let icon = matches!(k, Hit::PlayAll | Hit::ShuffleAll);
            let (bw, by, hov) = (if n.is_empty() { 38.0 } else { p.width(Font::Strong, n) + if icon { 48.0 } else { 30.0 } }, y + 88.0, self.hover == Some(k));
            let lit = (k == Hit::Follow && g.saved) || (k == Hit::Find && g.find.is_some()) || (k == Hit::Sort && g.sort > 0);
            p.round(bx, by, bw, 34.0, 10.0, if on { 0xfaf8f5 } else if lit { ac } else { WHITE }, if on { if hov { 1.0 } else { 0.92 } } else if lit { if hov { 0.34 } else { 0.24 } } else if hov { 0.14 } else { 0.08 } * t);
            if on { play_icon(p, bx + 20.0, by + 17.0, 11.0, 0.0, INK, t) } else if k == Hit::ShuffleAll { shuffle_icon(p, bx + 20.0, by + 17.0, WHITE, 0.85 * t) }
            if n.is_empty() { for d in [-5.0, 0.0, 5.0] { p.circle(bx + 19.0 + d, by + 17.0, 1.6, WHITE, 0.85 * t) } }
            p.text(Font::Strong, n, bx + if icon { 34.0 } else { 15.0 }, by + 22.0, bw, if on { INK } else { WHITE }, t);
            if by + 34.0 > HEAD { self.zone(bx, by.max(HEAD), bw, 34.0, k) }
            bx += bw + 8.0;
        }
        if let Some(f) = &g.find {
            let fy = y + 160.0;
            p.round(PAD, fy, 300.0, 36.0, 10.0, WHITE, 0.09);
            p.arc(PAD + 18.0, fy + 17.0, 4.6, 1.4, 0.0, 1.0, WHITE, 0.6);
            p.line((PAD + 21.4, fy + 20.4), (PAD + 24.4, fy + 23.4), 1.5, WHITE, 0.6);
            let tw = if f.is_empty() { p.text(Font::Body, "Find in this list", PAD + 34.0, fy + 23.0, 200.0, WHITE, 0.42); 0.0 } else { p.text(Font::Body, f, PAD + 32.0, fy + 23.0, 250.0, WHITE, 1.0) };
            p.rect(PAD + 32.5 + tw.min(250.0), fy + 10.0, 1.3, 16.0, ac, 1.0);
        }
    }

    fn setup(&mut self, p: &mut Pen, ac: u32) {
        let (w, h) = self.size;
        let t = out((self.pages.last().unwrap().age / 0.45).clamp(0.0, 1.0));
        let wide = 420.0;
        let x = ((w - wide) / 2.0).round() + 24.0 * (1.0 - t);
        let mut y = (h / 2.0 - 196.0).max(70.0);
        let (n, title, body, web, hint, go) = match self.step {
            Step::Client => (0, "Connect your library", "You need Spotify Premium. Create an app on Spotify's developer site. Any name works. Add the address below as its Redirect URI, tick Web API, save, then copy the Client ID.", "Open developer site", "Paste the Client ID", "Sign in"),
            Step::Key => (1, "Turn on the sound", "Music plays through Soloist, Spotify's own audio engine. Create a key for it and paste it here. The key goes straight to Soloist and Hum doesn't keep a copy.", "Open Soloist keys", "Paste the Soloist key", "Save key"),
            _ => (2, "Pick Hum in Spotify", "Open Spotify on this PC or your phone, start any song, tap the devices icon and choose Hum. You only do this once, and this screen moves on by itself.", "", "", ""),
        };
        p.circle(x + 20.0, y + 20.0, 20.0, ac, t);
        wave(p, x + 20.0, y + 20.0, 11.0, INK, t);
        for i in 0..3 { p.round(x + wide - 60.0 + i as f32 * 22.0, y + 18.5, 16.0, 3.0, 1.5, if i <= n { ac } else { WHITE }, if i <= n { t } else { 0.16 * t }) }
        y += 84.0;
        p.text(Font::Hero, title, x - 1.0, y, wide, WHITE, t);
        y += 30.0;
        for l in wrap(p, body, wide) { p.text(Font::Body, &l, x, y, wide, WHITE, 0.62 * t); y += 21.0 }
        if self.step == Step::Pair { return }
        y += 10.0;
        if self.step == Step::Client {
            self.zone(x, y, wide, 40.0, Hit::Copy);
            p.round(x, y, wide, 40.0, 10.0, WHITE, if self.hover == Some(Hit::Copy) { 0.09 } else { 0.05 } * t);
            p.text(Font::Body, api::REDIRECT, x + 14.0, y + 25.0, wide, WHITE, 0.9 * t);
            let cw = p.width(Font::Tag, "Copy");
            p.text(Font::Tag, "Copy", x + wide - cw - 14.0, y + 24.5, cw + 1.0, ac, t);
            y += 48.0;
        }
        self.zone(x, y, wide, 40.0, Hit::Web);
        p.round(x, y, wide, 40.0, 10.0, WHITE, if self.hover == Some(Hit::Web) { 0.16 } else { 0.1 } * t);
        p.mid(Font::Strong, web, x + wide / 2.0, y + 25.0, wide, WHITE, 0.95 * t);
        y += 64.0;
        let gw = p.width(Font::Strong, go) + 36.0;
        let fw = wide - gw - 8.0;
        self.zone(x, y, fw, 40.0, Hit::Field);
        p.round(x, y, fw, 40.0, 10.0, WHITE, 0.05 * t);
        let shown = if self.step == Step::Key { "•".repeat(self.field.chars().count().min(28)) } else { self.field.clone() };
        let tw = if shown.is_empty() { p.text(Font::Body, hint, x + 17.0, y + 25.0, fw - 30.0, WHITE, 0.4 * t); 0.0 } else { p.text(Font::Body, &shown, x + 14.0, y + 25.0, fw - 28.0, WHITE, t) };
        p.rect(x + 14.0 + tw, y + 12.0, 1.3, 16.0, ac, t);
        let ready = !self.field.is_empty() && !self.busy;
        let bx = x + fw + 8.0;
        self.zone(bx, y, gw, 40.0, Hit::Submit);
        p.round(bx, y, gw, 40.0, 10.0, if ready { 0xfaf8f5 } else { WHITE }, if ready { if self.hover == Some(Hit::Submit) { 1.0 } else { 0.92 } } else { 0.05 } * t);
        p.text(Font::Strong, go, bx + 18.0, y + 25.0, gw, if ready { INK } else { WHITE }, if ready { t } else { 0.35 * t });
        if self.busy { p.text(Font::Small, if self.step == Step::Client { "Finish signing in from your browser." } else { "Saving" }, x, y + 62.0, wide, WHITE, 0.6 * t); }
    }

    pub fn caption(&self, x: f32, y: f32) -> bool { let (x, y) = (x / self.s, y / self.s); if self.mini { return self.at(x, y).is_none() } y < HEAD - 6.0 && self.at(x, y).is_none() }

    /// Everything a test wants to know, one `name=value` a line.
    #[cfg(feature = "dev")]
    pub fn dump(&self) -> String {
        let n = &self.now;
        let ids = |v: &[Row]| v.iter().map(|r| r.id().to_string()).collect::<Vec<_>>().join(",");
        let page = self.pages.last().map(|p| p.secs.iter().map(|s| format!("{}:{}", s.title.replace(' ', "_"), s.rows.iter().take(12).map(|r| r.id()).collect::<Vec<_>>().join("+"))).collect::<Vec<_>>().join(" ")).unwrap_or_default();
        format!("newer={}\nlimited={:?}\nsings={}\nextra={}\nby={}\npage={page}\nmine={}\nsong={}\nplaying={}\nloaded={}\nsynced={}\nown={}\nsent={}\nhead={}\npos={:.0}\nshuffle={}\nrepeat={}\ncontext={}\nnote={}\nup={}\nstep={:?}\nqueue={}\npast={}\n",
            self.newer, { let l = api::LIMITED.load(Relaxed); (l >> 32, l as u32) }, self.sings(), self.extra, n.row.as_ref().map_or("", |r| &r.by), self.mine, n.row.as_ref().map_or("", |r| r.id()), n.playing, n.loaded, self.synced, self.own, self.sent, self.head, self.position(), n.shuffle, n.repeat, n.context, self.note, self.up, self.step, ids(&self.queue), ids(&self.past))
    }
    /// One step of a test.
    #[cfg(feature = "dev")]
    pub fn act(&mut self, c: &str) {
        let (c, v) = c.split_once(' ').unwrap_or((c, ""));
        let n = v.parse::<usize>().unwrap_or(0);
        match c {
            "toggle" => self.hit(Hit::Toggle), "next" => self.hit(Hit::Next), "prev" => self.hit(Hit::Prev), "shuffle" => self.hit(Hit::Shuffle), "repeat" => self.hit(Hit::Repeat),
            "queue" => self.hit(Hit::Queue(n)), "seek" => self.seek(n as f64), "tab" => self.hit(Hit::Tab(n)), "playall" => self.hit(Hit::PlayAll), "shuffleall" => self.hit(Hit::ShuffleAll),
            "cell" => { self.lay(); let i = self.page().cells.iter().enumerate().filter(|(_, c)| c.i != TITLE_CELL).nth(n).map(|c| c.0); if let Some(i) = i { self.activate(i) } }
            "row" => { self.lay(); let i = self.page().cells.iter().enumerate().filter(|(_, c)| c.i != TITLE_CELL && c.h == ROW).nth(n).map(|c| c.0); if let Some(i) = i { self.activate(i) } }
            "open" => if let Some(r) = self.mix_row(v).or_else(|| Row::of(v)) { self.open(r, None) },
            "badge" => if let Some(r) = Row::of(v) { self.play_all(r) },
            "playnext" | "addqueue" => { let mut r = Row::new(Kind::Track, &format!("Song {v}")); r.uri = format!("spotify:track:{v}"); r.sub = "By hand".into(); r.ms = 60000; self.does(if c == "playnext" { Act::Next } else { Act::Queue }, Some(r), None, (0.0, 0.0)) }
            "playone" => { let mut r = Row::new(Kind::Track, &format!("Song {v}")); r.uri = format!("spotify:track:{v}"); r.sub = "By hand".into(); r.ms = 60000; self.play_one(r) }
            "mineopen" => { let mut r = Row::of(v).unwrap(); r.by = "mine".into(); self.open(r, None) }
            "line" => self.hit(Hit::Line), "drop" => { self.lay(); let i = self.page().cells.iter().enumerate().filter(|(_, c)| c.i != TITLE_CELL).nth(n + 1).map(|c| c.0); if let Some(i) = i { self.hit(Hit::Drop(i)) } }
            "carry" => { self.lay(); let (a, b) = v.split_once(' ').map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap())).unwrap(); let skip = self.in_line() as usize; let at = |s: &Self, n: usize| s.pages.last().unwrap().cells.iter().enumerate().filter(|(_, c)| c.i != TITLE_CELL).nth(n + skip).map(|(i, c)| (i, HEAD + c.y + c.h / 2.0)).unwrap(); let ((i, y0), (_, y1)) = (at(self, a), at(self, b)); self.lift = Some((i, y0, y1)); self.at_y = y1; self.lift = None; self.put_down(i) }
            "clear" => self.hit(Hit::Clear), "radio" => { let r = self.now.row.clone(); self.does(Act::Radio, r, None, (0.0, 0.0)) }
            "ban" => { let r = self.now.row.clone().unwrap(); self.does(Act::Never(r.by.clone(), r.sub.clone()), Some(r), None, (0.0, 0.0)) }
            "search" => { self.hit(Hit::Search); self.query(v.replace('_', " ")) } "chip" => self.even_more(Hit::Chip(n)), "find" => { self.even_more(Hit::Find); for c in v.chars() { self.find_typed(Some(c)) } } "sort" => self.act_more(Act::Sort(n as u8), None),
            "new" => self.named(Act::New, v.into(), None), "into" => { let (l, s) = v.split_once(' ').unwrap(); let (l, s) = (Row::of(l).unwrap(), Row::of(s).unwrap()); self.act_more(Act::Into(l), Some(s)) }
            "sleepin" => { self.act_more(Act::Sleep(n as u32), None); if n > 1 { self.sleep_at = Some(api::now() + 400.0) } }
            "words" => self.call_words(), "history" => self.even_more(Hit::All), "similar" => self.act_more(Act::Similar, None), "keep" => self.named(Act::Keep, v.into(), None), "allow" => self.act_more(Act::Allow(v.into()), None), "again" => self.even_more(Hit::Again),
            "goto" => { if let Some(r) = Row::of(v) { self.go_to(r) } }
            "sleep" => self.sleep(), "idle" => { self.persist(); self.put_away() } "check" => self.check(), "save" => self.persist(),
            _ => {}
        }
    }

    #[cfg(feature = "dev")]
    pub fn demo(&mut self, what: &str) {
        let d = crate::dev::library();
        for (n, r) in d { self.data.insert(n, r); }
        self.step = Step::Done;
        let songs = self.data["top"].clone();
        self.queue = songs[1..].to_vec();
        if what != "empty" {
            self.now.row = Some(songs[0].clone());
            self.now.volume = 0.6;
            self.now.playing = what != "paused";
            self.now.pos = (71000.0, api::now(), 1.0);
            self.now.context = self.data["playlists"][1].uri.clone();
        }
        self.open_tab(match what { "grid" => Tab::Playlists, _ => Tab::Home });
        match what {
            "list" => { let r = self.data["playlists"][1].clone(); self.open(r, None); let p = self.page(); p.secs[0].rows = songs; p.total = 118; p.seen = 118; p.loading = false; self.now.liked = true }
            "search" => { self.hit(Hit::Search); let id = self.page().id; self.page().query = Some("harbour".into()); let found = vec![songs[..6].to_vec(), self.data["artists"].clone(), self.data["albums"].clone(), self.data["playlists"].clone(), vec![], vec![]]; self.on(Ev::Found { page: id, kind: 0, offset: 0, best: Some(self.data["artists"][0].clone()), found, total: 0 }) }
            "now" => { self.open_big = true; self.big = Spring::at(1.0) }
            "bass" => { self.pop = Some(Pop::Bass); self.pop_t = 1.0; self.bass = (70, 2, 70); self.bass_t = 1.0; self.pulse = 0.6 }
            "menu" => { let r = songs[2].clone(); let items = self.menu_for(&r, Some(3)); self.pop_t = 1.0; self.pop = Some(Pop::Menu { at: (300.0, 240.0), of: Some(r), spot: Some(3), title: String::new(), items }); self.hover = Some(Hit::Pop(2)) }
            "name" => { self.even_more(Hit::New); self.pop_t = 1.0; if let Some(Pop::Name { text, .. }) = &mut self.pop { *text = "Late drives".into() } }
            "line" => { self.mine = 2; self.hit(Hit::Line); self.hover = Some(Hit::Cell(6)) }
            "artist" => { let mut r = self.data["artists"][0].clone(); r.kind = Kind::Artist; self.open(r, None); let d = |n: &str| self.data[n].clone(); let v = vec![("Popular".to_string(), 0, songs[..10].to_vec()), ("Albums".into(), 2, d("albums")), ("Fans also like".into(), 1, d("artists"))]; let id = self.page().id; self.on(Ev::Secs(id, v)) }
            "find" => { let mut r = self.data["playlists"][1].clone(); r.by = "mine".into(); self.open(r, None); let p = self.page(); p.all = songs.clone(); p.loading = false; p.find = Some("har".into()); self.arrange() }
            "mini" => self.mini = true,
            "lyrics" => { self.open_big = true; self.big = Spring::at(1.0); self.words_on = true; let l = ["Paper lanterns on the water", "Counting every one", "", "I left the porch light burning", "for whoever comes along the long way home tonight", "Paper lanterns on the water", "Drifting to the sun", "Hold the line a little longer", "Hold it till we\u{2019}re done", "", "Paper lanterns, paper lanterns"]; self.step(0.016); let u = self.now.row.as_ref().unwrap().uri.clone(); self.words_came(u, l.iter().enumerate().map(|(i, l)| (58_000 + i as u32 * 4_000, l.to_string())).collect()) }
            "tip" => { self.tip_of = Some((Hit::Shuffle, 0.0)); self.tip_t = 1.0 }
            "mix" => { let r = self.mixes()[3].clone(); self.open(r, None); let p = self.page(); p.secs[0].rows = songs; p.total = 12; p.seen = 12; p.loading = false }
            "settings" => { self.mouse = self.size.0 - 300.0; self.at_y = 40.0; self.even_more(Hit::Moon); self.pop_t = 1.0 }
            "slider" => { self.hover = Some(Hit::Seek); self.ring = 1.0; self.mouse = self.bar().x + self.bar().w * 0.62 }
            "loading" => { self.data.clear(); self.open_tab(Tab::Home) }
            "setup1" => self.step = Step::Client,
            "setup2" => { self.step = Step::Key; self.field = "x".repeat(24) }
            "setup3" => self.step = Step::Pair,
            _ => {}
        }
    }
}

/// First cover flush left, last one flush right, whatever the width.
fn columns(w: f32) -> (f32, f32) { let n = ((w + 38.0) / 146.0).floor().max(2.0); (n, (w - TILE * 2.0) / (n - 1.0)) }
fn split(c: u32) -> [f32; 3] { [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32] }

fn wrap(p: &mut Pen, s: &str, w: f32) -> Vec<String> { wrap_in(p, Font::Body, s, w) }
fn wrap_in(p: &mut Pen, f: Font, s: &str, w: f32) -> Vec<String> {
    let mut v = vec![String::new()];
    for word in s.split(' ') {
        let l = v.last_mut().unwrap();
        let next = if l.is_empty() { word.to_string() } else { format!("{l} {word}") };
        if p.width(f, &next) > w && !l.is_empty() { v.push(word.into()) } else { *l = next }
    }
    v
}

fn wave(p: &mut Pen, cx: f32, cy: f32, r: f32, c: u32, a: f32) {
    let f = |i: i32| { let t = i as f32 / 24.0; (cx - r + 2.0 * r * t, cy + r * 0.62 * (t * PI).sin() * (t * TAU * 1.5).sin()) };
    for i in 0..24 { p.line(f(i), f(i + 1), 2.0, c, a) }
}
fn bars(p: &mut Pen, x: f32, cy: f32, t: f32, on: f32, c: u32, a: f32) {
    for i in 0..3 { let k = i as f32; let v = 0.5 + 0.5 * (t * (5.1 + k * 1.37) + k * 2.1).sin(); let h = 3.0 + 9.0 * v * on; p.round(x + k * 4.0, cy + 5.0 - h, 2.0, h, 1.0, c, a) }
}
fn play_icon(p: &mut Pen, x: f32, y: f32, z: f32, t: f32, c: u32, a: f32) {
    let l = |p: (f32, f32), q: (f32, f32)| (x + z * (p.0 + (q.0 - p.0) * t), y + z * (p.1 + (q.1 - p.1) * t));
    if t <= 0.0 { p.path(&[(x - 0.34 * z, y - 0.5 * z), (x + 0.54 * z, y), (x - 0.34 * z, y + 0.5 * z)], c, a); return }
    p.path(&[l((-0.34, -0.5), (-0.4, -0.5)), l((0.12, -0.239), (-0.12, -0.5)), l((0.12, 0.239), (-0.12, 0.5)), l((-0.34, 0.5), (-0.4, 0.5))], c, a);
    p.path(&[l((0.1, -0.25), (0.12, -0.5)), l((0.54, 0.0), (0.4, -0.5)), l((0.54, 0.0), (0.4, 0.5)), l((0.1, 0.25), (0.12, 0.5))], c, a);
}
fn skip_icon(p: &mut Pen, x: f32, y: f32, z: f32, a: f32) {
    let h = z.abs();
    p.path(&[(x - 0.5 * z, y - 0.5 * h), (x + 0.32 * z, y), (x - 0.5 * z, y + 0.5 * h)], WHITE, a);
    p.round(x + 0.44 * z - 0.7, y - 0.5 * h, 1.4, h, 0.7, WHITE, a);
}
fn shuffle_icon(p: &mut Pen, x: f32, y: f32, c: u32, a: f32) {
    let (w, h, t) = (6.5, 4.0, 1.3);
    for d in [-1.0f32, 1.0] {
        let q = [(x - w, y + d * h), (x - w * 0.5, y + d * h), (x + w * 0.4, y - d * h), (x + w * 0.7, y - d * h)];
        for k in q.windows(2) { p.line(k[0], k[1], t, c, a) }
        p.path(&[(x + w * 0.6, y - d * h - 2.6), (x + w * 1.15, y - d * h), (x + w * 0.6, y - d * h + 2.6)], c, a);
    }
}
fn repeat_icon(p: &mut Pen, x: f32, y: f32, c: u32, a: f32) {
    let (r, t) = (4.2, 1.3);
    p.arc(x - 2.6, y, r, t, 0.52, 0.98, c, a);
    p.arc(x + 2.6, y, r, t, 0.02, 0.48, c, a);
    p.line((x - 2.6, y - r), (x + 0.6, y - r), t, c, a);
    p.line((x + 2.6, y + r), (x - 0.6, y + r), t, c, a);
    p.path(&[(x + 0.2, y - r - 2.7), (x + 3.6, y - r), (x + 0.2, y - r + 2.7)], c, a);
    p.path(&[(x - 0.2, y + r - 2.7), (x - 3.6, y + r), (x - 0.2, y + r + 2.7)], c, a);
}
fn speaker_icon(p: &mut Pen, x: f32, y: f32, v: f32, a: f32) {
    p.path(&[(x - 7.0, y - 2.4), (x - 4.0, y - 2.4), (x - 0.5, y - 5.5), (x - 0.5, y + 5.5), (x - 4.0, y + 2.4), (x - 7.0, y + 2.4)], WHITE, a);
    if v > 0.02 { p.arc(x + 0.2, y, 3.8, 1.3, 0.13, 0.37, WHITE, a) } else { p.line((x + 2.0, y - 2.2), (x + 6.4, y + 2.2), 1.3, WHITE, a); p.line((x + 2.0, y + 2.2), (x + 6.4, y - 2.2), 1.3, WHITE, a) }
    if v > 0.5 { p.arc(x + 0.2, y, 6.6, 1.3, 0.13, 0.37, WHITE, a) }
}
fn heart_icon(p: &mut Pen, x: f32, y: f32, r: f32, t: f32, c: u32, a: f32) {
    let shape = |k: f32| -> Vec<(f32, f32)> { (0..44).map(|i| { let u = i as f32 / 44.0 * TAU; (x + k * r * u.sin().powi(3), y - k * r * (0.8125 * u.cos() - 0.3125 * (2.0 * u).cos() - 0.125 * (3.0 * u).cos() - 0.0625 * (4.0 * u).cos())) }).collect() };
    let full = shape(1.0 + 0.3 * (t * PI).sin());
    if t < 1.0 { for i in 0..full.len() { p.line(full[i], full[(i + 1) % full.len()], 1.3, WHITE, a * (1.0 - t)) } }
    if t > 0.0 { p.path(&full, c, t * a.max(0.95)) }
}
