//! The big view of the song that's on: what comes next, or its words, moving along as they are sung.
use super::*;

pub(super) struct Words { uri: String, pub lines: Vec<(u32, String)>, ready: bool,
    /// The line being sung, how far it has lit up, and the one before it fading.
    cur: Option<usize>, was: Option<usize>, lit: f32, y: Spring,
    /// Until when they stay where you scrolled them to.
    free: f64,
    /// Lines broken to fit, each with the one it belongs to and its place from the top.
    rows: Vec<(usize, String, f32)>, tall: f32, wide: f32 }
impl Words {
    fn of(uri: &str) -> Words { Words { uri: uri.into(), lines: vec![], ready: false, cur: None, was: None, lit: 1.0, y: Spring::at(0.0), free: 0.0, rows: vec![], tall: 0.0, wide: 0.0 } }
    pub fn timed(&self) -> bool { self.lines.last().is_some_and(|l| l.0 > 0) }
    fn top(&self, i: usize) -> f32 { self.rows.iter().find(|r| r.0 == i).map_or(0.0, |r| r.2) }
}
const PITCH: f32 = 25.0;
const GAP: f32 = 11.0;

impl App {
    pub(super) fn turn_words(&mut self, on: bool) {
        self.words_on = on;
        self.settings.set("words", on as u8);
        self.settings.save();
    }
    /// From the keyboard: opens them wherever you are, and closes them again.
    pub(super) fn call_words(&mut self) { if self.now.row.is_none() { return } let on = !(self.open_big && self.words_on); self.open_big = true; self.turn_words(on) }
    pub(super) fn words_came(&mut self, uri: String, lines: Vec<(u32, String)>) { if let Some(w) = self.words.as_mut().filter(|w| w.uri == uri) { (w.lines, w.ready, w.wide) = (lines, true, 0.0) } }

    #[cfg(feature = "dev")]
    pub(super) fn sings(&self) -> &str { self.words.as_ref().and_then(|w| w.lines.get(w.cur?)).map_or("", |l| &l.1) }
    /// Between the names above and the bar below.
    fn words_box(&self) -> (f32, f32) { let [_, gy, gr] = self.stage(); (gy - gr + 112.0, self.bar().y - 34.0) }
    pub(super) fn words_wheel(&mut self, d: f32) -> bool {
        if !self.open_big || !self.words_on { return false }
        let (a, b) = self.words_box();
        let Some(w) = &mut self.words else { return true };
        w.y.to = (w.y.to - d * 90.0).clamp(0.0, (w.tall - (b - a) + 40.0).max(0.0));
        w.free = api::now() + 4000.0;
        true
    }
    /// Keeps the words with the music. True while something moves.
    pub(super) fn words_step(&mut self, dt: f32) -> bool {
        if !self.open_big || !self.words_on { return false }
        let Some(r) = self.now.row.as_ref().filter(|r| !r.title.is_empty()) else { return false };
        if self.words.as_ref().is_none_or(|w| w.uri != r.uri) { self.words = Some(Words::of(&r.uri)); if r.kind == Kind::Track { crate::words::fetch(r) } else { self.words.as_mut().unwrap().ready = true } }
        let (at, calm, (top, bottom)) = (self.position() as u32 + 120, self.calm, self.words_box());
        let w = self.words.as_mut().unwrap();
        if w.timed() && !w.rows.is_empty() {
            let cur = w.lines.iter().rposition(|l| l.0 <= at);
            if cur != w.cur { (w.was, w.cur, w.lit) = (w.cur, cur, 0.0) }
            if api::now() > w.free { w.y.to = cur.map_or(0.0, |i| w.top(i) - (bottom - top) * 0.36).clamp(0.0, (w.tall - (bottom - top) + 40.0).max(0.0)) }
        }
        let mut on = ease(&mut w.lit, 1.0, 11.0, dt, 0.01);
        if calm { w.y = Spring::at(w.y.to) } else { on |= w.y.step(dt, 120.0, 21.0, 0.3) }
        on
    }

    pub(super) fn now_view(&mut self, p: &mut Pen, ac: u32, k: f32) {
        let Some(r) = self.now.row.clone() else { return };
        let [gx, gy, gr] = self.stage();
        let w = self.size.0;
        if k > 0.3 { self.zone(0.0, HEAD, w, self.size.1 - HEAD, Hit::Expand) }
        let (x, slide) = (gx + gr + 56.0, |i: f32| (1.0 - out(((k - 0.25 - i * 0.05) / 0.5).clamp(0.0, 1.0))) * 26.0);
        let show = |i: f32| ((k - 0.3 - i * 0.05) / 0.45).clamp(0.0, 1.0);
        let room = (w - PAD - x).min(if self.words_on { 460.0 } else { 380.0 });
        let t = out(self.drop.v.clamp(0.0, 1.0));
        let n = if self.words_on { 0 } else { self.queue.len().min(5) };
        let mut y = if self.words_on { gy - gr } else { gy - (n as f32 * 44.0 + 118.0) / 2.0 };
        self.place(p, Font::Hero, &r, x + slide(0.0), y + 32.0, room, 1.0, show(0.0) * t);
        self.names(p, Font::Body, &r, x + slide(1.0), y + 58.0, room, 0.6, show(1.0) * t);
        y += 98.0;
        let mut hx = x + slide(2.0);
        for (name, h, on) in [("Next", Hit::Words(false), !self.words_on), ("Lyrics", Hit::Words(true), self.words_on)] {
            let tw = p.width(Font::Tag, name);
            let a = if on { 0.9 } else { self.lit(h, 0.4) };
            p.text(Font::Tag, name, hx, y, tw + 1.0, WHITE, a * show(2.0));
            if on { p.round(hx, y + 5.0, tw, 1.5, 0.75, ac, show(2.0)) }
            if k > 0.8 { self.zone(hx - 8.0, y - 17.0, tw + 16.0, 28.0, h) }
            hx += tw + 20.0;
        }
        if self.words_on { return self.words_view(p, x, room, show(3.0)) }
        y += 12.0;
        if n == 0 { p.text(Font::Body, "Nothing lined up yet", x + slide(3.0), y + 24.0, room, WHITE, 0.5 * show(3.0)); }
        for (i, q) in self.queue[..n].to_vec().iter().enumerate() {
            let (a, h) = (show(3.0 + i as f32), Hit::Queue(i));
            let (x, cy) = (x + slide(3.0 + i as f32), y + 22.0);
            if k > 0.8 { self.zone(x - 10.0, y, room + 20.0, 44.0, h) }
            if self.hover == Some(h) { p.round(x - 10.0, y, room + 20.0, 44.0, 10.0, WHITE, 0.07) }
            self.thumb(p, q, x + 15.0, cy, 15.0, a, ac);
            p.text(Font::Body, &q.title, x + 42.0, cy - 2.0, room - 90.0, WHITE, 0.92 * a);
            p.text(Font::Small, &q.sub, x + 42.0, cy + 14.0, room - 90.0, WHITE, 0.48 * a);
            let tw = p.width(Font::Small, &q.right);
            p.text(Font::Small, &q.right, x + room - tw, cy + 4.0, tw + 1.0, WHITE, 0.4 * a);
            y += 44.0;
        }
    }

    fn words_view(&mut self, p: &mut Pen, x: f32, room: f32, a: f32) {
        let (top, bottom) = self.words_box();
        let Some(mut w) = self.words.take() else { return };
        if w.lines.is_empty() {
            let (m, more) = if w.ready { ("No lyrics for this one yet", "Anyone can add them at lrclib.net") } else { ("Looking for the lyrics", "") };
            p.text(Font::Title, m, x, top + 26.0, room, WHITE, 0.7 * a);
            p.text(Font::Body, more, x, top + 50.0, room, WHITE, 0.45 * a);
            self.words = Some(w);
            return
        }
        if w.wide != room {
            w.wide = room;
            w.rows.clear();
            let mut y = 0.0;
            for (i, l) in w.lines.iter().enumerate() {
                if l.1.is_empty() && !w.timed() { y += PITCH * 0.6; continue }
                for part in wrap_in(p, Font::Title, if l.1.is_empty() { "\u{266a}" } else { &l.1 }, room - 8.0) { w.rows.push((i, part, y)); y += PITCH }
                y += if w.timed() { GAP } else { 0.0 };
            }
            w.tall = y;
        }
        let timed = w.timed();
        p.clip(x - 12.0, top, room + 24.0, bottom - top);
        for (i, s, y) in &w.rows {
            let ly = top + 24.0 + y - w.y.v;
            if ly < top - 4.0 || ly > bottom + PITCH { continue }
            // They come out of the dark at the top and go back into it at the bottom.
            let edge = ((ly - top - 4.0) / 26.0).min((bottom - ly + 14.0) / 46.0).clamp(0.0, 1.0);
            let lit = if !timed { 0.8 } else if w.cur == Some(*i) { w.lit } else if w.was == Some(*i) { 1.0 - w.lit } else { 0.0 };
            let h = Hit::Sing(*i);
            let hot = timed && self.hover == Some(h);
            p.text(Font::Title, s, x, ly, room, WHITE, (0.34 + 0.66 * lit).max(if hot { 0.7 } else { 0.0 }) * edge * a);
            if timed && edge > 0.4 { self.zone(x - 8.0, ly - 18.0, room + 16.0, PITCH, h) }
        }
        p.c.unclip();
        self.words = Some(w);
    }
}
