//! Everything that opens on top: the menu on a right click, the bass panel, the lists to choose from. And
//! what they do to the queue.
use super::*;

#[derive(Clone, Debug)]
pub enum Act { Next, Queue, Open(Row), Radio, Like, Lists, Into(Row), Take, Copy, Never(String, String), Rename, Delete, Save(bool), New, Sleep(u32), Sort(u8), Device(String, String), Loud(&'static str), Speaker(String), Mini, Sheet(Vec<Item>), Nothing,
    /// Save what's on this page as a playlist / go on with songs that fit, or not / no longer keep something out / the log of what played / close Hum.
    Keep, Similar, Allow(String), History, Quit,
    /// Look for new versions, or not / go to the page with the newest.
    Updates, Get }
#[derive(Clone, Debug)]
pub struct Item { pub name: String, pub note: String, pub act: Act, pub on: bool }
impl Item {
    pub(super) fn new(name: impl Into<String>, act: Act) -> Item { Item { name: name.into(), note: String::new(), act, on: false } }
    pub(super) fn on(mut self, on: bool) -> Item { self.on = on; self }
    pub(super) fn note(mut self, n: &str) -> Item { self.note = n.into(); self }
}
/// `of` is what a menu is about, `spot` its place in the list it was opened in.
#[derive(Clone, Debug)]
pub enum Pop { Bass, Menu { at: (f32, f32), of: Option<Row>, spot: Option<usize>, title: String, items: Vec<Item> }, Name { title: String, text: String, act: Box<Act>, of: Option<Row> } }

const LINE: f32 = 34.0;
const MOST: usize = 11;

impl App {
    // ---- names that lead somewhere ------------------------------------------------------

    /// A song's title, leading to its album.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place(&mut self, p: &mut Pen, f: Font, r: &Row, x: f32, y: f32, max: f32, a: f32, t: f32) {
        if r.album.is_empty() { p.text(f, &r.title, x, y, max, WHITE, a * t); return }
        let mut to = Row::of(&r.album).unwrap_or(Row::new(Kind::Album, ""));
        to.img = r.img.clone();
        self.link(p, f, &r.title, x, y, max, a, t, to);
    }
    /// The artists of a row, each leading to their page.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn names(&mut self, p: &mut Pen, f: Font, r: &Row, x: f32, y: f32, max: f32, a: f32, t: f32) {
        let who: Vec<&str> = r.sub.split(", ").collect();
        let to: Vec<&str> = r.by.split(' ').filter(|b| !b.is_empty()).collect();
        if to.len() != who.len() { p.text(f, &r.sub, x, y, max, WHITE, a * t); return }
        let (mut at, gap) = (x, p.width(f, ", ").max(5.0));
        for (i, (n, u)) in who.iter().zip(&to).enumerate() {
            let left = x + max - at;
            if left < 14.0 { break }
            if i > 0 { p.text(f, ",", at - gap, y, 9.0, WHITE, a * t); }
            let mut row = Row::new(if u.contains(":show:") { Kind::Show } else { Kind::Artist }, n);
            row.uri = u.to_string();
            at += self.link(p, f, n, at, y, left, a, t, row) + gap;
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn link(&mut self, p: &mut Pen, f: Font, s: &str, x: f32, y: f32, max: f32, a: f32, t: f32, to: Row) -> f32 {
        let k = Hit::Link(self.links.len());
        let hot = self.hover == Some(k) && !self.partial;
        let w = p.text(f, s, x, y, max, WHITE, if hot { 1.0 } else { a } * t).min(max);
        if hot { p.rect(x, y + 2.5, w, 1.0, WHITE, 0.8 * t) }
        let tall = match f { Font::Hero => 34.0, _ => 17.0 };
        if t > 0.5 && y - tall > HEAD - 30.0 { self.zone(x - 1.0, y - tall + 4.0, w + 2.0, tall, k) }
        if !self.partial { self.links.push(to) }
        w
    }

    // ---- the running order, changed by hand ---------------------------------------------

    /// Makes Spotify follow an order that was just changed: from here on it is handed one song at a time.
    pub(super) fn reordered(&mut self) {
        let led = !std::mem::replace(&mut self.own, true);
        if led && self.now.repeat == "context" { self.repeat() }
        self.extra = self.extra.min(self.queue.len());
        if self.bridge.is_some() && self.bridge.as_deref() == self.queue.first().map(|q| q.uri.as_str()) { return self.line_changed() }
        if let Some(b) = self.bridge.take() { self.stray.push((b, false)) }
        self.sent = 0;
        self.turned();
        self.line_changed();
    }
    pub(super) fn in_line(&self) -> bool { !self.open_big && self.pages.last().and_then(|p| p.hero.as_ref()).is_some_and(|h| h.kind == Kind::Queue) }
    /// What's lined up is about to be replaced, so songs still being looked up for it are no longer wanted.
    pub(super) fn forget_asked(&mut self) { if !self.pending { api::GEN.fetch_add(1, Relaxed); } self.asked = false; }
    /// Keeps the queue's page the same as the queue.
    pub(super) fn line_changed(&mut self) {
        let secs = self.line_secs();
        if let Some(p) = self.pages.iter_mut().rev().find(|p| p.hero.as_ref().is_some_and(|h| h.kind == Kind::Queue)) { p.secs = secs; p.laid.1 = usize::MAX }
    }
    fn line_secs(&self) -> Vec<Sec> {
        let mine = self.mine.min(self.queue.len());
        let end = self.queue.len() - self.extra.min(self.queue.len() - mine);
        let from = self.source().and_then(|c| if c.kind == Kind::Liked { Some("Liked Songs".into()) } else { Some(c.title).filter(|t| !t.is_empty()) });
        let sec = |t: String, rows: Vec<Row>| Sec { title: t, style: Style::Lines, rows };
        let mut v = vec![sec("Playing".into(), self.now.row.iter().cloned().collect()), sec("Next in your queue".into(), self.queue[..mine].to_vec()), sec(from.map_or("Next up".into(), |f| format!("Next from {f}")), self.queue[mine..end].to_vec()), sec("Goes well with it".into(), self.queue[end..].to_vec())];
        v.retain(|s| !s.rows.is_empty());
        v
    }
    fn show_line(&mut self) {
        if self.in_line() { return self.pop() }
        self.open_big = false;
        let mut p = self.blank();
        let mut r = Row::new(Kind::Queue, "Queue");
        r.uri = "queue".into();
        p.hero = Some(r);
        p.secs = self.line_secs();
        self.pages.push(p);
        self.flight = None;
        self.settle();
    }
    /// Where in the queue a row of its page is. Nothing for the song that's playing.
    pub(super) fn line_at(&self, cell: usize) -> Option<usize> { self.line_in(self.pages.last()?, cell) }
    fn line_in(&self, p: &Page, cell: usize) -> Option<usize> {
        let c = p.cells.get(cell).filter(|c| c.i != TITLE_CELL)?;
        let before: usize = p.secs[..c.sec as usize].iter().map(|s| s.rows.len()).sum();
        (before + c.i as usize).checked_sub(self.now.row.is_some() as usize)
    }
    /// A playlist of yours in its own order, all of it readable: only then does a place on screen mean the same place at Spotify.
    fn movable(&self) -> bool { !self.open_big && self.pages.last().is_some_and(|p| p.hero.as_ref().is_some_and(|h| self.editable(h)) && p.sort == 0 && p.find.is_none() && p.secs.first().is_some_and(|s| s.rows.len() == p.seen)) }
    pub(super) fn can_lift(&self, cell: usize) -> bool { if self.in_line() { self.line_at(cell).is_some() } else { self.movable() } }
    /// The cell the carried song would land on.
    pub(super) fn landing(&self, p: &Page) -> Option<usize> {
        let (_, _, y) = self.lift?;
        let y = y - HEAD + p.scroll;
        p.cells.iter().enumerate().filter(|(i, c)| c.i != TITLE_CELL && (p.hero.as_ref().is_some_and(|h| h.kind != Kind::Queue) || self.line_in(p, *i).is_some())).min_by(|a, b| (a.1.y + a.1.h / 2.0 - y).abs().total_cmp(&(b.1.y + b.1.h / 2.0 - y).abs())).map(|c| c.0)
    }
    pub(super) fn put_down(&mut self, from: usize) {
        self.lift = Some((from, 0.0, self.at_y));
        let to = self.pages.last().and_then(|p| self.landing(p));
        self.lift = None;
        if !self.in_line() {
            if !self.movable() { return }
            let p = self.page();
            let (Some(a), Some(b)) = (p.cells.get(from).map(|c| c.i as usize), to.and_then(|t| p.cells.get(t)).map(|c| c.i as usize)) else { return };
            if a == b || a.max(b) >= p.secs[0].rows.len() { return }
            let r = p.secs[0].rows.remove(a);
            p.secs[0].rows.insert(b, r);
            p.all.clear();
            p.laid.1 = usize::MAX;
            let Some(list) = p.hero.clone() else { return };
            self.hot.clear();
            let _ = self.ctl.send(Job::Move { list, from: a, before: if b > a { b + 1 } else { b } });
            return
        }
        let (Some(a), Some(b)) = (self.line_at(from), to.and_then(|t| self.line_at(t))) else { return };
        if a == b || a >= self.queue.len() { return }
        let end = self.queue.len() - self.extra.min(self.queue.len());
        let r = self.queue.remove(a);
        self.queue.insert(b.min(self.queue.len()), r);
        // Carried in among the songs you queued yourself it becomes one of them, and the other way round.
        if a >= self.mine && b < self.mine { self.mine += 1 } else if a < self.mine && b >= self.mine { self.mine -= 1 }
        if a >= end && b < end { self.extra -= 1 } else if a < end && b >= end { self.extra += 1 }
        self.reordered();
    }
    fn enqueue(&mut self, r: Row, next: bool) {
        self.mine = self.mine.min(self.queue.len());
        self.say(if next { format!("{} plays next", r.title) } else { format!("{} added to the queue", r.title) });
        let at = if next { 0 } else { self.mine };
        self.queue.insert(at, r);
        self.mine += 1;
        if self.now.row.is_none() { let r = self.queue.remove(0); self.mine -= 1; return self.jump(r) }
        self.reordered();
    }

    // ---- what the new buttons do ---------------------------------------------------------

    pub(super) fn more_hits(&mut self, h: Hit) {
        match h {
            Hit::Link(i) => if let Some(r) = self.links.get(i).cloned() { self.go_to(r) },
            Hit::Bass => self.pop = if matches!(self.pop, Some(Pop::Bass)) { None } else { Some(Pop::Bass) },
            Hit::Line => self.show_line(),
            Hit::Drop(i) => if let Some(q) = self.line_at(i).filter(|q| *q < self.queue.len()) { if q >= self.queue.len() - self.extra.min(self.queue.len()) { self.extra -= 1 } self.queue.remove(q); if q < self.mine { self.mine -= 1 } self.hot.clear(); self.reordered() },
            Hit::Clear if !self.in_line() => { let _ = std::fs::remove_file(store::path("history")); self.page().secs.clear(); self.page().laid.1 = usize::MAX; self.say("History cleared") }
            Hit::Clear => { self.forget_asked(); self.queue.clear(); self.told.clear(); self.no_list(); (self.mine, self.extra) = (0, 0); self.seeds = self.now.row.iter().cloned().collect(); self.now.context.clear(); self.reordered(); self.say("Queue cleared. Songs that fit what's playing come next.") }
            Hit::Aside => self.pop = None,
            Hit::Pop(i) => self.chosen(i),
            Hit::Radio => if let Some(r) = self.pages.last().and_then(|p| p.hero.clone()) { self.radio_of(r) },
            _ => self.even_more(h),
        }
    }
    /// Opens the page a name stands for. Coming from the big view, that closes.
    pub(super) fn go_to(&mut self, r: Row) {
        self.pop = None;
        self.open_big = false;
        if self.pages.last().and_then(|p| p.hero.as_ref()).is_some_and(|h| h.uri == r.uri) { return }
        self.open(r, None);
    }
    /// One song or artist, and then on and on with what goes with it.
    fn radio_of(&mut self, r: Row) {
        let song = if r.kind == Kind::Track { Some(r.clone()) } else { self.pages.last().and_then(|p| p.secs.iter().flat_map(|s| &s.rows).find(|x| x.kind == Kind::Track)).cloned() };
        let Some(song) = song else { return };
        self.say(format!("Radio: songs that go with {}", r.title));
        self.settle_past();
        self.now.context.clear();
        self.told.clear();
        self.no_list();
        self.seeds = vec![song.clone()];
        // Already playing, it plays on and only what follows changes.
        if self.now.row.as_ref().is_some_and(|n| n.uri == song.uri) && self.now.playing && self.synced {
            self.forget_asked();
            if !self.own { self.mine = 0 }
            self.queue.truncate(self.mine);
            self.extra = 0;
            return self.reordered()
        }
        self.set_now(song.clone());
        self.begin(Go { first: Some(song), front: self.by_hand(), ..Default::default() });
    }

    // ---- bass ---------------------------------------------------------------------------

    fn bass_box(&self) -> [f32; 4] { let b = self.bar(); let w = 316.0; [(b.end - 207.0 - w / 2.0).min(b.x + b.w - w), b.y - 164.0, w, 152.0] }
    pub(super) fn depth(&mut self, x: f32) {
        let b = self.bass_box();
        let v = (((x - b[0] - 108.0) / (b[2] - 128.0)).clamp(0.0, 1.0) * 100.0).round() as u32;
        if v != self.bass.0 { self.bass.0 = v; crate::bass::set(v, self.bass.1) }
    }
    pub(super) fn keep_bass(&mut self) {
        if self.bass.0 > 0 { self.bass.2 = self.bass.0 }
        for (k, v) in [("bass", self.bass.0), ("bass_kind", self.bass.1), ("bass_last", self.bass.2)] { self.settings.set(k, v) }
        self.settings.save();
        crate::bass::set(self.bass.0, self.bass.1);
    }
    pub(super) fn turn_bass(&mut self) { self.bass.0 = if self.bass.0 > 0 { 0 } else { self.bass.2.max(10) }; self.keep_bass(); self.say(if self.bass.0 > 0 { format!("Bass boost {}%, {}", self.bass.0, crate::bass::STYLES[self.bass.1 as usize % 3]) } else { "Bass boost off".into() }) }

    fn bass_panel(&mut self, p: &mut Pen, ac: u32, t: f32) {
        let [x, y, w, h] = self.bass_box();
        let y = y + 8.0 * (1.0 - t);
        self.back(p, x, y, w, h, t);
        let on = self.bass_t;
        // A speaker that moves with what you hear.
        let (cx, cy, push) = (x + 54.0, y + 62.0, self.pulse * on);
        for i in 0..3 { let k = i as f32; p.circle(cx, cy, 32.0 + push * (7.0 + 6.0 * k), ac, (0.16 - 0.045 * k) * on * t * (0.35 + push)) }
        p.circle(cx, cy, 32.0, mix(0x141318, ac, 0.10 + 0.12 * on), t);
        p.arc(cx, cy, 30.5, 2.0, 0.0, 1.0, mix(WHITE, ac, on), (0.25 + 0.6 * on) * t);
        p.circle(cx, cy, 21.0 + 2.6 * push, mix(0x26242b, ac, 0.16 + 0.34 * on), t);
        p.circle(cx, cy, 9.0 + 2.2 * push, mix(0x3a3740, ac, 0.3 + 0.7 * on), t);
        p.text(Font::Strong, "Bass boost", x + 108.0, y + 34.0, 120.0, WHITE, t);
        let n = if self.bass.0 > 0 { format!("{}%", self.bass.0) } else { "Off".into() };
        let nw = p.width(Font::Strong, &n);
        p.text(Font::Strong, &n, x + w - 20.0 - nw, y + 34.0, nw + 1.0, if self.bass.0 > 0 { ac } else { WHITE }, if self.bass.0 > 0 { t } else { 0.5 * t });
        let (sx, sw, sy) = (x + 108.0, w - 128.0, y + 62.0);
        let f = self.bass.0 as f32 / 100.0;
        self.zone(sx - 10.0, sy - 14.0, sw + 20.0, 28.0, Hit::Depth);
        let hot = (self.hover == Some(Hit::Depth) || matches!(self.drag, Some((Hit::Depth, _)))) as u8 as f32;
        p.sheet(sx, sy - 5.0, sw, 10.0, 5.0, |u, v, d| { let on = (sw * f - u + 0.5).clamp(0.0, 1.0); if on > 0.0 { (mix(ac, WHITE, 0.4 * (1.0 - v / 10.0)), t * on) } else { (WHITE, t * (0.10 + (1.0 - d).clamp(0.0, 1.0) * 0.14)) } });
        p.circle(sx + sw * f, sy + 1.0, 9.0 + hot, 0, 0.25 * t);
        p.circle(sx + sw * f, sy, 8.0 + hot, WHITE, t);
        p.circle(sx + sw * f, sy, 3.4, ac, t);
        let cw = (w - 40.0 - 16.0) / 3.0;
        for (i, s) in crate::bass::STYLES.iter().enumerate() {
            let (bx, by, sel, hov) = (x + 20.0 + i as f32 * (cw + 8.0), y + 104.0, self.bass.1 as usize == i, self.hover == Some(Hit::Pop(i)));
            p.round(bx, by, cw, 32.0, 10.0, if sel { ac } else { WHITE }, if sel { 0.95 } else if hov { 0.14 } else { 0.07 } * t);
            p.mid(Font::Strong, s, bx + cw / 2.0, by + 21.0, cw, if sel { INK } else { WHITE }, if sel { 1.0 } else { 0.85 } * t);
            self.zone(bx, by, cw, 32.0, Hit::Pop(i));
        }
    }

    // ---- menus --------------------------------------------------------------------------

    /// The pane everything here lies on. Clicks beside it close it, clicks on it do nothing by themselves.
    fn back(&mut self, p: &mut Pen, x: f32, y: f32, w: f32, h: f32, t: f32) {
        let (sw, sh) = self.size;
        self.zone(0.0, 0.0, sw, sh, Hit::Aside);
        self.zone(x, y, w, h, Hit::Field);
        for i in 1..=5 { let k = i as f32 * 3.0; p.round(x - k, y - k + 5.0, w + k * 2.0, h + k * 2.0, 16.0 + k, 0, 0.055 * t) }
        let base = mix(self.isle, 0, 0.30);
        p.sheet(x, y, w, h, 16.0, |_, _, _| (base, 0.96 * t));
        p.sheet(x, y, w, h, 16.0, |_, v, d| { let k = v / h; (WHITE, t * (0.05 * (1.0 - k) + 0.012 + (1.0 - d / 1.1).clamp(0.0, 1.0) * (0.24 - 0.14 * k))) });
    }
    /// Where the open one lies, with room for what glows around it.
    pub(super) fn pop_box(&self) -> Option<[f32; 4]> { match self.pop.as_ref()? { Pop::Bass => { let b = self.bass_box(); Some([b[0] - 4.0, b[1] - 4.0, b[2] + 8.0, b[3] + 8.0]) } _ => None } }

    pub(super) fn popup(&mut self, p: &mut Pen, ac: u32) {
        let t = out(self.pop_t.clamp(0.0, 1.0));
        let Some(open) = self.pop.clone() else { return };
        match open {
            Pop::Bass => self.bass_panel(p, ac, t),
            Pop::Menu { at, title, items, .. } => {
                let shown = items.len().min(MOST);
                let head = if title.is_empty() { 0.0 } else { 34.0 };
                let mut w = p.width(Font::Strong, &title);
                for i in &items { w = w.max(p.width(Font::Body, &i.name) + if i.note.is_empty() { 0.0 } else { p.width(Font::Small, &i.note) + 18.0 }) }
                let w = w.clamp(150.0, 300.0) + 52.0;
                let h = head + shown as f32 * LINE + 14.0;
                let (sw, sh) = self.size;
                let (x, y) = (at.0.min(sw - w - 12.0).max(12.0), if at.1 + h > sh - 12.0 { (at.1 - h).max(12.0) } else { at.1 });
                let y = y - 6.0 * (1.0 - t);
                self.back(p, x, y, w, h, t);
                if head > 0.0 { p.text(Font::Strong, &title, x + 18.0, y + 27.0, w - 36.0, WHITE, 0.95 * t); }
                let most = (items.len() - shown) as f32;
                self.pop_scroll = self.pop_scroll.clamp(0.0, most);
                let first = self.pop_scroll as usize;
                for (n, i) in items.iter().enumerate().skip(first).take(shown) {
                    let iy = y + 7.0 + head + (n - first) as f32 * LINE;
                    let hot = self.hover == Some(Hit::Pop(n));
                    if hot { p.round(x + 6.0, iy, w - 12.0, LINE, 10.0, WHITE, 0.09 * t) }
                    let idle = matches!(i.act, Act::Nothing);
                    p.text(Font::Body, &i.name, x + 18.0, iy + 22.0, w - 48.0, if i.on { ac } else { WHITE }, if idle && i.note.is_empty() { 0.45 } else { 0.94 } * t);
                    if !i.note.is_empty() { let nw = p.width(Font::Small, &i.note); p.text(Font::Small, &i.note, x + w - 18.0 - nw, iy + 21.5, nw + 1.0, WHITE, 0.45 * t); }
                    else if matches!(i.act, Act::Lists | Act::Sheet(_)) { let ax = x + w - 22.0; p.line((ax - 2.5, iy + 12.5), (ax + 2.0, iy + 17.0), 1.4, WHITE, 0.5 * t); p.line((ax + 2.0, iy + 17.0), (ax - 2.5, iy + 21.5), 1.4, WHITE, 0.5 * t) }
                    if !idle { self.zone(x + 6.0, iy, w - 12.0, LINE, Hit::Pop(n)) }
                }
                if most > 0.0 { let (th, k) = (h - 20.0 - head, shown as f32 / items.len() as f32); p.round(x + w - 6.0, y + 10.0 + head + th * (1.0 - k) * self.pop_scroll / most, 2.5, th * k, 1.2, WHITE, 0.3 * t) }
            }
            Pop::Name { title, text, act, .. } => {
                let (sw, sh) = self.size;
                let (w, h) = (380.0, 172.0);
                let (x, y) = ((sw - w) / 2.0, (sh - h) / 2.0 - 30.0 + 10.0 * (1.0 - t));
                p.rect(0.0, 0.0, sw, sh, 0, 0.45 * t);
                self.back(p, x, y, w, h, t);
                p.text(Font::Title, &title, x + 24.0, y + 40.0, w - 48.0, WHITE, t);
                let ask = matches!(*act, Act::Delete);
                if !ask {
                    p.round(x + 24.0, y + 58.0, w - 48.0, 40.0, 10.0, WHITE, 0.08 * t);
                    let tw = if text.is_empty() { p.text(Font::Body, "Name", x + 41.0, y + 83.0, 200.0, WHITE, 0.4 * t); 0.0 } else { p.text(Font::Body, &text, x + 38.0, y + 83.0, w - 80.0, WHITE, t).min(w - 80.0) };
                    p.rect(x + 38.5 + tw, y + 70.0, 1.3, 16.0, ac, t);
                } else { p.text(Font::Body, "It leaves your library for good.", x + 24.0, y + 78.0, w - 48.0, WHITE, 0.65 * t); }
                let go = match *act { Act::Delete => "Delete", Act::Rename => "Rename", Act::Keep => "Save", _ => "Create" };
                for (i, (n, main)) in [(go, true), ("Cancel", false)].into_iter().enumerate() {
                    let bw = 96.0;
                    let bx = x + w - 24.0 - bw - i as f32 * (bw + 8.0);
                    let hov = self.hover == Some(Hit::Pop(i));
                    p.round(bx, y + 116.0, bw, 36.0, 10.0, if main { 0xfaf8f5 } else { WHITE }, if main { if hov { 1.0 } else { 0.92 } } else if hov { 0.16 } else { 0.08 } * t);
                    p.mid(Font::Strong, n, bx + bw / 2.0, y + 139.0, bw, if main { INK } else { WHITE }, t);
                    self.zone(bx, y + 116.0, bw, 36.0, Hit::Pop(i));
                }
            }
        }
    }

    /// A right click: what can be done with what's under the pointer.
    pub fn context(&mut self, x: f32, y: f32) {
        let (x, y) = (x / self.s, y / self.s);
        if self.step != Step::Done { return }
        let was = self.pop.take().is_some();
        let (row, spot) = match self.at(x, y) {
            Some(Hit::Cell(i) | Hit::Badge(i) | Hit::Drop(i)) => (self.cell_row(i).cloned(), Some(i)),
            Some(Hit::Queue(i)) => (self.queue.get(i).cloned(), None),
            Some(Hit::Link(i)) if y < self.bar().y => match self.pages.last().and_then(|p| p.cells.iter().position(|c| c.h == ROW && c.i != TITLE_CELL && y >= HEAD + c.y - p.scroll && y < HEAD + c.y - p.scroll + ROW && x >= PAD + c.x && x < PAD + c.x + c.w)) { Some(c) if !self.open_big => (self.cell_row(c).cloned(), Some(c)), _ => (self.links.get(i).cloned(), None) },
            Some(_) if y >= self.bar().y || self.open_big => (self.now.row.clone(), None),
            _ => (None, None),
        };
        let Some(r) = row else { return };
        let items = self.menu_for(&r, spot);
        self.pop_scroll = 0.0;
        if was { self.pop_t = 0.3 }
        self.pop = Some(Pop::Menu { at: (x + 2.0, y + 2.0), of: Some(r), spot, title: String::new(), items });
    }
    pub(super) fn menu_for(&self, r: &Row, spot: Option<usize>) -> Vec<Item> {
        let mut v = vec![];
        let page = self.pages.last();
        if r.kind == Kind::Mix { v.push(Item::new("Open", Act::Open(r.clone()))); if let Some(mut a) = Row::of(&r.by) { a.title = r.album.clone(); a.img = r.img.clone(); v.push(Item::new("Go to artist", Act::Open(a))) } return v }
        if matches!(r.kind, Kind::Track | Kind::Episode) {
            v.push(Item::new("Play next", Act::Next));
            v.push(Item::new("Add to queue", Act::Queue));
            if r.kind == Kind::Track { v.push(Item::new("Go to radio", Act::Radio)) }
            for (n, u) in r.sub.split(", ").zip(r.by.split(' ').filter(|b| !b.is_empty())).take(4) { if let Some(mut a) = Row::of(u) { a.title = n.into(); let one = r.by.split(' ').count() < 2; v.push(Item::new(if one { "Go to artist".into() } else { format!("Go to {n}") }, Act::Open(a))) } }
            if let Some(mut a) = Row::of(&r.album) { a.img = r.img.clone(); v.push(Item::new(if a.kind == Kind::Show { "Go to podcast" } else { "Go to album" }, Act::Open(a))) }
            if self.now.row.as_ref().is_some_and(|n| n.uri == r.uri) { v.push(Item::new(if self.now.liked { "Remove from Liked" } else { "Like" }, Act::Like)) } else { v.push(Item::new("Like", Act::Save(true))) }
            v.push(Item::new("Add to playlist", Act::Lists));
            if spot.is_some() && (self.in_line() || page.and_then(|p| p.hero.as_ref()).is_some_and(|h| self.editable(h) || h.kind == Kind::Liked)) { v.push(Item::new(if self.in_line() { "Remove from queue" } else { "Remove from this list" }, Act::Take)) }
            v.push(Item::new("Copy link", Act::Copy));
            if r.kind == Kind::Track {
                v.push(Item::new("Never play this song", Act::Never(r.uri.clone(), r.title.clone())));
                if let Some(u) = r.by.split(' ').next().filter(|b| !b.is_empty()) { let n = r.sub.split(", ").next().unwrap_or(""); v.push(Item::new(format!("Never play {n}"), Act::Never(u.into(), n.into()))) }
            }
        } else {
            v.push(Item::new("Open", Act::Open(r.clone())));
            if matches!(r.kind, Kind::Album | Kind::Playlist | Kind::Show | Kind::Artist) {
                let have = self.data.values().flatten().any(|x| x.uri == r.uri && x.kind != Kind::Artist);
                if !self.editable(r) { v.push(Item::new(match (r.kind, have) { (Kind::Artist, _) => "Follow", (_, true) => "Remove from library", _ => "Save to library" }, Act::Save(!have))) }
            }
            if self.editable(r) { v.push(Item::new("Rename", Act::Rename)); v.push(Item::new("Delete", Act::Delete)) }
            if r.kind == Kind::Artist { v.push(Item::new(format!("Never play {}", r.title), Act::Never(r.uri.clone(), r.title.clone()))) }
            v.push(Item::new("Copy link", Act::Copy));
        }
        v
    }
    /// A playlist of your own, so songs can go in and out.
    pub(super) fn editable(&self, r: &Row) -> bool { r.kind == Kind::Playlist && r.by == "mine" }

    fn chosen(&mut self, n: usize) {
        let Some(open) = self.pop.take() else { return };
        match open {
            Pop::Bass => { self.pop = Some(Pop::Bass); self.pop_t = 1.0; self.bass.1 = n as u32; if self.bass.0 == 0 { self.bass.0 = self.bass.2.max(10) } self.keep_bass() }
            Pop::Name { text, act, of, .. } => if n == 0 { self.named(*act, text, of) },
            Pop::Menu { at, of, spot, items, .. } => if let Some(i) = items.get(n).cloned() { self.does(i.act, of, spot, at) },
        }
    }
    pub(super) fn does(&mut self, a: Act, of: Option<Row>, spot: Option<usize>, at: (f32, f32)) {
        match (a, of) {
            (Act::Next, Some(r)) => self.enqueue(r, true),
            (Act::Queue, Some(r)) => self.enqueue(r, false),
            (Act::Open(r), _) => self.go_to(r),
            (Act::Radio, Some(r)) => self.radio_of(r),
            (Act::Like, _) => self.hit(Hit::Like),
            (Act::Copy, Some(r)) => { let kind = r.uri.split(':').nth(1).unwrap_or("track").to_string(); self.copy = Some(format!("https://open.spotify.com/{kind}/{}", r.id())); self.say("Link copied") }
            (Act::Never(u, n), of) => {
                lineup::ban(&u, &n);
                self.say(format!("Hum won't pick {n} any more. The three dots at the top can undo it."));
                let had = self.queue.len();
                let mine = self.mine.min(had);
                let tail: Vec<Row> = self.queue.drain(mine..).filter(|q| !lineup::banned(q)).collect();
                self.queue.extend(tail);
                self.extra = self.extra.min(self.queue.len() - mine);
                if self.queue.len() != had { self.reordered() }
                let _ = of;
                if self.now.row.as_ref().is_some_and(lineup::banned) { self.next() }
            }
            (Act::Take, Some(r)) => if self.in_line() { if let Some(s) = spot { self.more_hits(Hit::Drop(s)) } } else { self.take_out(r, spot) },
            (Act::Lists, of) => {
                let mut items = vec![Item::new("New playlist", Act::New)];
                items.extend(self.data.get("playlists").into_iter().flatten().filter(|p| self.editable(p)).map(|p| Item::new(p.title.clone(), Act::Into(p.clone())).note(&p.right)));
                (self.pop_scroll, self.pop_t) = (0.0, 0.3);
                self.pop = Some(Pop::Menu { at, of, spot, title: "Add to playlist".into(), items });
            }
            (Act::Sheet(items), of) => { (self.pop_scroll, self.pop_t) = (0.0, 0.3); self.pop = Some(Pop::Menu { at, of, spot, title: String::new(), items }) }
            (Act::Rename, Some(r)) => self.pop = Some(Pop::Name { title: "Rename playlist".into(), text: r.title.clone(), act: Box::new(Act::Rename), of: Some(r) }),
            (Act::Delete, Some(r)) => self.pop = Some(Pop::Name { title: format!("Delete {}?", r.title), text: String::new(), act: Box::new(Act::Delete), of: Some(r) }),
            (Act::New, of) => self.pop = Some(Pop::Name { title: "New playlist".into(), text: String::new(), act: Box::new(Act::New), of }),
            (a, of) => self.act_more(a, of),
        }
    }

    pub(super) fn pop_wheel(&mut self, d: f32) -> bool { match &self.pop { Some(Pop::Menu { .. }) => { self.pop_scroll -= d * 3.0; true } Some(Pop::Bass) => { self.bass.0 = (self.bass.0 as f32 + d * 5.0).clamp(0.0, 100.0) as u32; self.keep_bass(); true } Some(_) => true, None => false } }
    pub(super) fn pop_key(&mut self, vk: u32, ctrl: bool) -> bool {
        match (&mut self.pop, vk) {
            (None, _) => return false,
            (Some(_), 27) => self.pop = None,
            (Some(Pop::Name { text, .. }), 8) => { if ctrl { text.clear() } else { text.pop(); } }
            (Some(Pop::Name { .. }), 13) => self.chosen(0),
            (Some(Pop::Name { .. }), _) => return !ctrl,
            (Some(Pop::Menu { items, .. }), 38 | 40 | 13) => {
                let n = items.len();
                let cur = match self.hover { Some(Hit::Pop(i)) if i < n => Some(i), _ => None };
                if vk == 13 { if let Some(i) = cur { self.chosen(i) } return true }
                let idle: Vec<bool> = items.iter().map(|i| matches!(i.act, Act::Nothing)).collect();
                let step = if vk == 40 { 1 } else { n - 1 };
                let mut i = cur.unwrap_or(if vk == 40 { n - 1 } else { 0 });
                for _ in 0..n { i = (i + step) % n; if !idle[i] { break } }
                self.hover = Some(Hit::Pop(i));
                // The marked line stays in view.
                self.pop_scroll = self.pop_scroll.clamp((i + 1).saturating_sub(MOST) as f32, i as f32);
            }
            (Some(Pop::Bass), 37 | 39) => { self.bass.0 = (self.bass.0 as i32 + if vk == 39 { 5 } else { -5 }).clamp(0, 100) as u32; self.keep_bass() }
            _ => return false,
        }
        true
    }
    /// What a button is for, shown once the pointer has rested on it.
    pub(super) fn hint(&self, h: Hit) -> Option<(&'static str, &'static str)> {
        Some(match h {
            Hit::Toggle => (if self.now.playing { "Pause" } else { "Play" }, "Space"), Hit::Prev => ("Previous", "Ctrl+Left"), Hit::Next => ("Next", "Ctrl+Right"),
            Hit::Line => ("Queue", "Ctrl+U"), Hit::Bass => ("Bass boost", "Ctrl+B"), Hit::Shuffle => (if self.now.shuffle { "Shuffle is on" } else { "Shuffle is off" }, "Ctrl+S"),
            Hit::Repeat => (match self.now.repeat.as_str() { "context" => "Repeating the list", "track" => "Repeating this song", _ => "Repeat is off" }, "Ctrl+R"),
            Hit::Like => (if self.now.liked { "Liked" } else { "Like" }, "Ctrl+L"), Hit::Quiet => (if self.now.volume > 0.0 { "Mute" } else { "Unmute" }, ""), Hit::Moon => ("Devices, timer and more", ""),
            _ => return None,
        })
    }
    pub(super) fn tip(&mut self, p: &mut Pen) {
        let Some((h, _)) = self.tip_of.filter(|_| self.tip_t > 0.01) else { return };
        let Some((name, key)) = self.hint(h) else { return };
        let Some(z) = self.zones.iter().rev().find(|z| z.1 == h).map(|z| z.0) else { return };
        let (t, nw, kw) = (self.tip_t, p.width(Font::Tag, name), if key.is_empty() { 0.0 } else { p.width(Font::Small, key) + 10.0 });
        let w = nw + kw + 22.0;
        let below = z[1] < HEAD;
        let (x, y) = ((z[0] + z[2] / 2.0 - w / 2.0).clamp(8.0, self.size.0 - w - 8.0), if below { z[1] + z[3] + 6.0 - 4.0 * (1.0 - t) } else { self.bar().y - 34.0 + 4.0 * (1.0 - t) });
        p.glass(x, y, w, 26.0, 9.0, mix(self.isle, 0, 0.25), t);
        p.text(Font::Tag, name, x + 11.0, y + 17.5, nw + 1.0, WHITE, t);
        if kw > 0.0 { p.text(Font::Small, key, x + 21.0 + nw, y + 17.5, kw, WHITE, 0.5 * t); }
    }
    pub(super) fn pop_typed(&mut self, c: char) -> bool {
        match &mut self.pop { Some(Pop::Name { text, act, .. }) => { if !matches!(**act, Act::Delete) && text.chars().count() < 100 { text.push(c) } true } Some(_) => { self.pop = None; false } None => false }
    }
}

pub(super) fn list_icon(p: &mut Pen, x: f32, y: f32, c: u32, a: f32) {
    p.path(&[(x - 7.0, y - 7.0), (x - 1.8, y - 4.0), (x - 7.0, y - 1.0)], c, a);
    for (dy, l) in [(-4.0, 1.0), (1.0, -7.0), (5.5, -7.0)] { p.line((x + l, y + dy), (x + 7.0, y + dy), 1.4, c, a) }
}
/// Bars that rise from low to high notes. The low one jumps.
pub(super) fn bass_icon(p: &mut Pen, x: f32, y: f32, k: f32, c: u32, a: f32) {
    for (i, h) in [11.0 + 4.0 * k, 7.5 + 2.0 * k, 5.0, 3.0].into_iter().enumerate() { p.round(x - 7.2 + i as f32 * 4.0, y + 6.0 - h, 2.4, h, 1.2, c, a) }
}
