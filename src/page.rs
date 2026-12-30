//! What pages can do beyond showing a list: search in full, find and sort inside a list, playlists of your
//! own, places to play, and the sleep timer.
use super::{pop::Item, *};

pub(super) const CHIPS: [&str; 7] = ["All", "Songs", "Artists", "Albums", "Playlists", "Podcasts", "Episodes"];
const NAMES: [&str; 6] = ["Songs", "Artists", "Albums", "Playlists", "Podcasts", "Episodes"];

/// A link or an address pasted into the search field.
fn address(s: &str) -> Option<String> {
    let s = s.trim();
    let rest = if let Some(r) = s.split_once("open.spotify.com/") { r.1.split(['?', '#']).next()?.trim_end_matches('/').replace('/', ":") } else { s.strip_prefix("spotify:")?.to_string() };
    let mut p: Vec<&str> = rest.split(':').filter(|x| !x.is_empty() && !x.starts_with("intl-")).collect();
    let id = p.pop()?;
    let kind = p.pop()?;
    let uri = format!("spotify:{kind}:{id}");
    (id.len() == 22 && Row::of(&uri).is_some()).then_some(uri)
}

impl App {
    // ---- search -------------------------------------------------------------------------

    pub(super) fn query(&mut self, q: String) {
        // What you own answers at once, the rest of Spotify a moment later.
        let own = self.own_matches(&q);
        let searched = self.data.get("searched").cloned().unwrap_or_default();
        let p = self.page();
        p.query = Some(q.clone());
        p.goal = 0.0;
        p.note.clear();
        p.sel = None;
        p.laid.1 = usize::MAX;
        let (page, kind) = (p.id, p.chip);
        if q.trim().is_empty() {
            p.secs = if searched.is_empty() { vec![] } else { vec![Sec { title: "Recent searches".into(), style: Style::Rows, rows: searched }] };
            p.loading = false;
            return;
        }
        if let Some(uri) = address(&q) { p.loading = true; p.secs.clear(); let _ = self.jobs.send(Job::Look(page, uri)); return }
        if kind == 0 {
            p.secs.retain(|s| s.title != "In your library");
            if !own.is_empty() { let at = p.secs.first().is_some_and(|s| s.title == "Top result") as usize; p.secs.insert(at, Sec { title: "In your library".into(), style: Style::Rows, rows: own }) }
        }
        p.loading = true;
        let _ = self.jobs.send(Job::Search { page, q, kind, offset: 0 });
    }
    fn own_matches(&self, q: &str) -> Vec<Row> {
        let q = q.trim().to_lowercase();
        if q.chars().count() < 2 { return vec![] }
        let mut v: Vec<(u8, Row)> = vec![];
        let liked = store::load_rows("lists/liked").unwrap_or_default();
        for r in ["playlists", "following", "albums", "shows", "books", "recent", "top", "artists"].iter().filter_map(|n| self.data.get(*n)).flatten().chain(&liked) {
            let (t, s) = (r.title.to_lowercase(), r.sub.to_lowercase());
            let k = if t.starts_with(&q) { 0 } else if t.split(' ').any(|w| w.starts_with(&q)) { 1 } else if s.split(", ").any(|w| w.starts_with(&q)) { 2 } else { continue };
            if !v.iter().any(|x| x.1.uri == r.uri) { v.push((k, r.clone())) }
        }
        v.sort_by_key(|x| x.0);
        v.into_iter().take(4).map(|x| x.1).collect()
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn found(&mut self, page: u64, kind: u8, offset: usize, best: Option<Row>, found: Vec<Vec<Row>>, total: usize) {
        let Some(p) = self.pages.iter_mut().find(|p| p.id == page && p.chip == kind) else { return };
        p.loading = false;
        p.laid.1 = usize::MAX;
        if kind > 0 {
            let rows = found.into_iter().nth(kind as usize - 1).unwrap_or_default();
            p.seen = offset + 10;
            p.total = if rows.is_empty() { p.seen } else { total.min(1000) };
            let style = if matches!(kind, 1 | 6) { Style::Rows } else { Style::Grid };
            if offset == 0 || p.secs.is_empty() { if p.secs.is_empty() { p.age = 0.0 } p.secs = vec![Sec { title: String::new(), style, rows }]; self.hot.clear() }
            else { let have: std::collections::HashSet<String> = p.secs[0].rows.iter().map(|r| r.uri.clone()).collect(); p.secs[0].rows.extend(rows.into_iter().filter(|r| !have.contains(&r.uri))) }
            return;
        }
        let first = p.secs.is_empty();
        let own = p.secs.iter().position(|s| s.title == "In your library").map(|i| p.secs.remove(i));
        p.secs = vec![];
        if let Some(b) = best { p.secs.push(Sec { title: "Top result".into(), style: Style::Rows, rows: vec![b] }) }
        p.secs.extend(own);
        p.secs.extend(NAMES.into_iter().zip([Style::Rows, Style::Shelf, Style::Shelf, Style::Shelf, Style::Shelf, Style::Rows]).zip(found).filter(|(_, r)| !r.is_empty()).map(|((t, style), rows)| Sec { title: t.into(), style, rows }));
        p.sel = Some(1);
        (p.seen, p.total) = (0, 0);
        if first { p.age = 0.0 }
        self.hot.clear();
    }
    /// Keeps what you opened from a search, so the empty search page can offer it again.
    pub(super) fn remember(&mut self, r: &Row) {
        if self.page().query.is_none() { return }
        let v = self.data.entry("searched").or_default();
        v.retain(|x| x.uri != r.uri);
        v.insert(0, r.clone());
        v.truncate(16);
        let v = v.clone();
        store::save_rows("searched", &v);
    }
    pub(super) fn chips(&mut self, p: &mut Pen, ac: u32, y: f32, cur: u8, t: f32) {
        let mut x = PAD;
        for (i, n) in CHIPS.iter().enumerate() {
            let (w, on, k) = (p.width(Font::Tag, n) + 26.0, cur as usize == i, Hit::Chip(i));
            let hov = self.hover == Some(k);
            p.round(x, y, w, 30.0, 15.0, if on { ac } else { WHITE }, if on { 0.95 } else if hov { 0.15 } else { 0.07 } * t);
            p.text(Font::Tag, n, x + 13.0, y + 19.5, w, if on { INK } else { WHITE }, if on { 1.0 } else { 0.85 } * t);
            if y > HEAD - 12.0 { self.zone(x, y, w, 30.0, k) }
            x += w + 8.0;
        }
    }

    // ---- find and sort inside a list ----------------------------------------------------

    fn whole(&mut self) {
        let p = self.page();
        if p.all.is_empty() { if let Some(h) = p.hero.clone() { let page = p.id; if p.secs.first().is_some_and(|s| s.rows.len() >= p.total && p.total > 0) { p.all = p.secs[0].rows.clone() } else { p.loading = true; let _ = self.jobs.send(Job::Whole { page, row: h }); } } }
        self.arrange();
    }
    /// Shows of a list what is looked for, in the order that was asked for.
    pub(super) fn arrange(&mut self) { self.arrange_at(self.pages.len() - 1) }
    pub(super) fn arrange_at(&mut self, i: usize) {
        let p = &mut self.pages[i];
        if p.all.is_empty() || p.secs.is_empty() { return }
        let q = p.find.clone().unwrap_or_default().trim().to_lowercase();
        let mut v: Vec<Row> = p.all.iter().filter(|r| q.is_empty() || r.title.to_lowercase().contains(&q) || r.sub.to_lowercase().contains(&q)).cloned().collect();
        match p.sort { 1 => v.sort_by_key(|r| r.title.to_lowercase()), 2 => v.sort_by_key(|r| (r.sub.to_lowercase(), r.album.clone())), 3 => v.sort_by_key(|r| r.ms), 4 => v.reverse(), _ => {} }
        p.secs[0].rows = v;
        (p.seen, p.total, p.laid.1, p.goal) = (p.all.len(), p.all.len(), usize::MAX, 0.0);
        self.hot.clear();
    }
    pub(super) fn finding(&self) -> bool { self.pages.last().is_some_and(|p| p.find.is_some()) }
    pub(super) fn find_typed(&mut self, c: Option<char>) {
        if let Some(f) = &mut self.page().find { match c { Some(c) => f.push(c), None => { f.pop(); } } }
        self.arrange();
    }

    // ---- buttons ------------------------------------------------------------------------

    pub(super) fn even_more(&mut self, h: Hit) {
        let hero = self.pages.last().and_then(|p| p.hero.clone());
        match h {
            Hit::Chip(i) => { let p = self.page(); if p.chip != i as u8 { p.chip = i as u8; p.secs.clear(); let q = p.query.clone().unwrap_or_default(); self.settle(); self.query(q) } }
            Hit::Find => { let p = self.page(); if p.find.is_some() { p.find = None; self.arrange() } else { p.find = Some(String::new()); self.whole() } }
            Hit::Sort => {
                let now = self.page().sort;
                let items = ["Your order", "Title", "Artist", "Length", "Last added first"].iter().enumerate().map(|(i, n)| Item::new(*n, Act::Sort(i as u8)).on(now == i as u8)).collect();
                self.menu_at(items, "", hero);
            }
            Hit::More => if let Some(r) = hero { let items = self.menu_for(&r, None).into_iter().filter(|i| i.name != "Open").collect(); self.menu_at(items, "", Some(r)) },
            Hit::Follow => if let Some(r) = hero { let on = !self.page().saved; self.page().saved = on; let _ = self.ctl.send(Job::Save { row: r, on }); },
            Hit::Phone => { let _ = self.ctl.send(Job::Devices); let i = vec![Item::new("Looking for devices", Act::Nothing)]; self.menu_at(i, "Play on", None) }
            Hit::Moon => self.settings_menu(),
            Hit::All => self.show_history(),
            Hit::Keep => { self.pop_t = 0.0; let text = hero.filter(|h| h.kind == Kind::Mix).map_or(String::new(), |h| h.title); self.pop = Some(Pop::Name { title: "Save as a playlist".into(), text, act: Box::new(Act::Keep), of: None }) }
            Hit::Again => if let Some(row) = hero { let p = self.page(); p.loading = true; let page = p.id; let _ = self.jobs.send(Job::Open { page, row, offset: 0 }); },
            Hit::Words(on) => self.turn_words(on),
            Hit::Sing(i) => if let Some(ms) = self.words.as_ref().filter(|w| w.timed()).and_then(|w| w.lines.get(i)).map(|l| l.0) { self.seek(ms as f64) },
            Hit::New => self.act_new(),
            _ => {}
        }
    }
    fn act_new(&mut self) { self.pop_t = 0.0; self.pop = Some(Pop::Name { title: "New playlist".into(), text: String::new(), act: Box::new(Act::New), of: None }) }
    pub(super) fn menu_at(&mut self, items: Vec<Item>, title: &str, of: Option<Row>) {
        (self.pop_scroll, self.pop_t) = (0.0, 0.0);
        let at = (self.mouse, self.at_y + 10.0);
        self.pop = Some(Pop::Menu { at, of, spot: None, title: title.into(), items });
    }
    pub(super) fn devices(&mut self, v: Vec<(String, String, bool)>) {
        if let Some(Pop::Menu { items, title, .. }) = &mut self.pop { if title == "Play on" {
            *items = v.into_iter().map(|(id, n, on)| Item::new(if n == crate::engine::DEVICE { "This PC".into() } else { n.clone() }, Act::Device(id, n)).on(on)).collect();
            if items.is_empty() { items.push(Item::new("Open Spotify on your phone or speaker first", Act::Nothing)) }
        } }
    }
    /// The timer, loudness and speakers, one level down each.
    fn settings_menu(&mut self) {
        let now = api::now();
        let left = self.sleep_at.map(|t| format!("{} min left", ((t - now) / 60e3).ceil().max(1.0))).or(self.sleep_song.then(|| "after this song".into())).unwrap_or_default();
        let sleep = [(0, "Off"), (15, "In 15 minutes"), (30, "In 30 minutes"), (45, "In 45 minutes"), (60, "In an hour"), (90, "In an hour and a half"), (1, "When this song ends")].iter().map(|(m, n)| Item::new(*n, Act::Sleep(*m)).on(match m { 0 => self.sleep_at.is_none() && !self.sleep_song, 1 => self.sleep_song, _ => false })).collect();
        let l = self.settings.get("loudness").to_string();
        let loud = [("off", "Off"), ("quiet", "Quiet"), ("normal", "Normal"), ("loud", "Loud")].iter().map(|(k, n)| Item::new(*n, Act::Loud(k)).on(l == *k || (l.is_empty() && *k == "normal"))).collect();
        let cur = self.settings.get("speaker").to_string();
        let mut speakers = vec![Item::new("Whatever Windows uses", Act::Speaker(String::new())).on(cur.is_empty())];
        speakers.extend(crate::bass::speakers().into_iter().map(|(id, n)| { let on = id == cur; Item::new(n, Act::Speaker(id)).on(on) }));
        let mut items = vec![Item::new("Play on another device", Act::Device(String::new(), String::new())), Item::new("Sleep timer", Act::Sheet(sleep)).note(&left), Item::new("Even out loudness", Act::Sheet(loud)), Item::new("Speakers", Act::Sheet(speakers)),
            Item::new("Similar songs after a list", Act::Similar).note(if self.similar { "On" } else { "Off" }), Item::new("History", Act::History).note("Ctrl+H")];
        let bans = lineup::bans();
        if !bans.is_empty() { let mut v = vec![Item::new("Click one to allow it again", Act::Nothing)]; v.extend(bans.into_iter().map(|(u, n)| { let what = if u.contains(":artist:") { "Artist" } else { "Song" }; Item::new(n, Act::Allow(u)).note(what) })); items.push(Item::new("Never played", Act::Sheet(v))) }
        let keys = [("Search", "Just type"), ("Play or pause", "Space"), ("Next, previous", "Ctrl+Right, Left"), ("5 seconds on, back", "Right, Left"), ("Louder, quieter", "Ctrl+Up, Down"), ("Shuffle", "Ctrl+S"), ("Repeat", "Ctrl+R"), ("Like", "Ctrl+L"), ("Queue", "Ctrl+U"), ("Lyrics", "Ctrl+Y"), ("Bass boost", "Ctrl+B"), ("Find in a list", "Ctrl+F"), ("New playlist", "Ctrl+N"), ("Mini player", "Ctrl+M"), ("History", "Ctrl+H"), ("Tabs", "Ctrl+1 to 6"), ("Bigger, smaller", "Ctrl+Plus, Minus")].iter().map(|(n, k)| Item::new(*n, Act::Nothing).note(k)).collect();
        items.push(Item::new("Keyboard shortcuts", Act::Sheet(keys)));
        if !self.quality.is_empty() && self.now.loaded { let q = self.quality.replace('_', " "); let mut c = q.chars(); let q = c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str()); items.push(Item::new("Sound quality", Act::Nothing).note(&q)) }
        items.push(Item::new(if self.mini { "Leave mini player" } else { "Mini player" }, Act::Mini).note("Ctrl+M"));
        items.push(Item::new("Tell me about updates", Act::Updates).note(if self.settings.get("updates") != "0" { "On" } else { "Off" }));
        if !self.newer.is_empty() { items.insert(0, Item::new(format!("Get Hum {}", self.newer), Act::Get).on(true)) }
        items.push(Item::new("Quit Hum", Act::Quit).note("Ctrl+Q"));
        self.menu_at(items, "", None);
    }
    pub(super) fn act_more(&mut self, a: Act, of: Option<Row>) {
        match (a, of) {
            (Act::Into(list), Some(song)) => { let _ = self.ctl.send(Job::Into { list, song }); }
            (Act::Save(on), Some(row)) => { let _ = self.ctl.send(Job::Save { row, on }); }
            (Act::Sort(n), _) => { self.page().sort = n; self.whole() }
            (Act::Device(id, _), _) if id.is_empty() => self.even_more(Hit::Phone),
            (Act::Device(id, n), _) => { let _ = self.ctl.send(Job::Transfer(id, n)); }
            (Act::Sleep(m), _) => {
                (self.sleep_at, self.sleep_song) = match m { 0 => (None, false), 1 => (None, true), m => (Some(api::now() + m as f64 * 60e3), false) };
                self.say(match m { 0 => "Sleep timer off".into(), 1 => "Stops when this song ends".into(), m => format!("Stops in {m} minutes") });
            }
            (Act::Loud(k), _) => { self.settings.set("loudness", k); self.renew() }
            (Act::Speaker(id), _) => { self.settings.set("speaker", &id); crate::bass::speaker(&id); self.renew() }
            (Act::Mini, _) => self.turn_mini(),
            (Act::Similar, _) => { self.similar = !self.similar; self.settings.set("similar", self.similar as u8); self.settings.save(); self.say(if self.similar { "Songs that fit follow when a list is over" } else { "The music stops when a list is over" }); if self.similar { self.asked = false; self.turned() } else if self.own && self.extra > 0 { self.forget_asked(); let n = self.queue.len() - self.extra.min(self.queue.len()); self.queue.truncate(n); self.extra = 0; self.asked = true; self.reordered() } }
            (Act::Allow(u), _) => { lineup::unban(&u); self.say("Allowed again") }
            (Act::History, _) => self.show_history(),
            (Act::Get, _) => crate::browse(crate::words::PAGE),
            (Act::Updates, _) => { let on = self.settings.get("updates") == "0"; self.settings.set("updates", on as u8); self.settings.save(); if !on { self.newer.clear() } self.say(if on { "Hum looks for a new version once a day" } else { "Hum doesn't look for new versions" }); if on { crate::words::newer() } }
            (Act::Quit, _) => self.quit = true,
            _ => {}
        }
    }
    /// Settings the engine only reads as it starts: a short stop, and on from the same spot.
    fn renew(&mut self) {
        self.settings.save();
        let (on, at) = (self.now.playing, self.position());
        self.put_away();
        if on { self.carry_on(at) }
    }
    pub(super) fn turn_mini(&mut self) { self.mini = !self.mini; self.pop = None; self.open_big = false; self.resize_mini = true; }

    pub(super) fn named(&mut self, a: Act, text: String, of: Option<Row>) {
        let name = text.trim().to_string();
        if name.is_empty() && !matches!(a, Act::Delete) { return }
        match (a, of) {
            (Act::New, song) => { let _ = self.ctl.send(Job::Make { name, songs: song.into_iter().filter(|s| matches!(s.kind, Kind::Track | Kind::Episode)).collect() }); }
            (Act::Keep, _) => {
                let mut songs: Vec<Row> = self.pages.last().map(|p| p.secs.iter().flat_map(|s| &s.rows).filter(|r| matches!(r.kind, Kind::Track | Kind::Episode)).cloned().collect()).unwrap_or_default();
                songs.truncate(500);
                if songs.is_empty() { return self.say("There are no songs here to save") }
                let _ = self.ctl.send(Job::Make { name, songs });
            }
            (Act::Rename, Some(list)) => { for p in &mut self.pages { if let Some(h) = p.hero.as_mut().filter(|h| h.uri == list.uri) { h.title = name.clone() } } let _ = self.ctl.send(Job::Rename { list, name }); }
            (Act::Delete, Some(row)) => { if self.pages.last().and_then(|p| p.hero.as_ref()).is_some_and(|h| h.uri == row.uri) { self.pop() } if let Some(v) = self.data.get_mut("playlists") { v.retain(|x| x.uri != row.uri) } self.refresh_tabs(); let _ = self.ctl.send(Job::Save { row, on: false }); }
            _ => {}
        }
    }
    pub(super) fn take_out(&mut self, r: Row, spot: Option<usize>) {
        let Some(list) = self.pages.last().and_then(|p| p.hero.clone()) else { return };
        let p = self.page();
        if let Some(c) = spot.and_then(|s| p.cells.get(s)).copied() { { let rows = &mut p.secs[c.sec as usize].rows; let had = rows.len(); rows.retain(|x| x.uri != r.uri); let gone = had - rows.len(); p.all.retain(|x| x.uri != r.uri); p.total = p.total.saturating_sub(gone); p.seen = p.seen.saturating_sub(gone); p.laid.1 = usize::MAX } }
        self.hot.clear();
        self.say(format!("{} removed", r.title));
        let _ = self.ctl.send(Job::Out { list, uri: r.uri });
    }

    /// The mini player: cover, song, three buttons and the slider.
    pub(super) fn small(&mut self, p: &mut Pen, ac: u32) {
        let (w, h) = self.size;
        let mood = std::mem::take(&mut self.mood);
        let s = p.s;
        p.c.veil(&mood, 0.0, h * s, 1.0, 1.0);
        self.mood = mood;
        let Some(r) = self.now.row.clone() else { p.text(Font::Strong, "Nothing playing", 24.0, h / 2.0 + 5.0, w, WHITE, 0.9); return };
        let (cy, cx) = (h / 2.0 - 3.0, 42.0);
        if let Some((im, a)) = self.covers.get(&r.img, self.px(28.0)) { p.disc(cx, cy, 28.0, &im, a) }
        let x = w - 150.0;
        self.place(p, Font::Strong, &r, 84.0, cy - 2.0, x - 104.0, 1.0, 1.0);
        self.names(p, Font::Small, &r, 84.0, cy + 15.0, x - 104.0, 0.6, 1.0);
        for (k, dx) in [(Hit::Prev, 10.0), (Hit::Toggle, 50.0), (Hit::Next, 90.0)] {
            let (bx, a) = (x + dx, self.lit(k, 0.8));
            self.zone(bx - 18.0, cy - 20.0, 36.0, 40.0, k);
            match k { Hit::Toggle => { let z = 17.0 * self.press.v; p.circle(bx, cy, z, 0xfaf8f5, 1.0); play_icon(p, bx, cy, z * 0.72, self.morph, INK, 1.0) } Hit::Prev => skip_icon(p, bx, cy, -11.0, a), _ => skip_icon(p, bx, cy, 11.0, a) }
        }
        // Out of the corner it goes back to its full size.
        let (mx, a) = (w - 20.0, self.lit(Hit::Expand, 0.5));
        self.zone(mx - 12.0, 4.0, 28.0, 28.0, Hit::Expand);
        for d in [-1.0f32, 1.0] { p.line((mx + d * 4.5, 18.0 - d * 4.5), (mx + d * 0.8, 18.0 - d * 0.8), 1.3, WHITE, a); p.line((mx + d * 4.5, 18.0 - d * 4.5), (mx + d * 1.0, 18.0 - d * 4.5), 1.3, WHITE, a); p.line((mx + d * 4.5, 18.0 - d * 4.5), (mx + d * 4.5, 18.0 - d * 1.0), 1.3, WHITE, a) }
        let (f, g) = (self.through(), self.ring);
        let th = 4.0 + 3.0 * g;
        self.zone(0.0, h - 14.0, w, 14.0, Hit::Seek);
        p.rect(0.0, h - th, w, th, WHITE, 0.14);
        p.rect(0.0, h - th, w * f, th, ac, 1.0);
        if g > 0.01 { p.circle((w * f).clamp(7.0, w - 7.0), h - 6.0, 5.5 * g, WHITE, 1.0) }
    }

    // ---- lists Hum puts together --------------------------------------------------------

    /// A handful of mixes for today, drawn from the artists you play most. Tomorrow it's others.
    pub(super) fn mixes(&self) -> Vec<Row> {
        let Some(who) = self.data.get("artists").filter(|a| a.len() > 2) else { return vec![] };
        let day = (api::now() / 86400e3) as u32;
        let mut v: Vec<(u32, &Row)> = who.iter().take(24).map(|a| (a.uri.bytes().fold(day.wrapping_mul(2654435761), |h, b| (h ^ b as u32).wrapping_mul(16777619)).rotate_left(13).wrapping_mul(2654435761), a)).collect();
        v.sort_by_key(|x| x.0);
        ["mix:new", "mix:top"].iter().filter_map(|u| self.mix_row(u)).chain(v.into_iter().take(6).map(|x| mix_of(x.1))).collect()
    }
    /// One of them by its address.
    pub(super) fn mix_row(&self, uri: &str) -> Option<Row> {
        let id = uri.strip_prefix("mix:")?;
        let named = |t: &str, s: &str| Some(Row { uri: uri.into(), sub: s.into(), ..Row::new(Kind::Mix, t) });
        match id {
            "new" => named("New to you", "Artists you don't know"),
            "top" => named("On repeat", "Your top songs lately"),
            _ => self.data.get("artists").into_iter().flatten().find(|a| a.id() == id).map(mix_of).or_else(|| self.pages.iter().filter_map(|p| p.hero.as_ref()).find(|h| h.uri == uri).cloned()),
        }
    }

    // ---- what has played ----------------------------------------------------------------

    /// Writes down a song once it has really been listened to for a bit.
    pub(super) fn note_played(&mut self) {
        let Some(r) = self.now.row.as_ref().filter(|r| !r.title.is_empty() && r.uri != self.noted) else { return };
        if !self.now.playing || self.position() < 20e3 { return }
        self.noted = r.uri.clone();
        store::append_rows("history", &[Row { right: format!("{:.0}", api::now() / 1000.0), ..r.clone() }]);
    }
    fn show_history(&mut self) {
        self.pop = None;
        self.open_big = false;
        if self.pages.last().and_then(|p| p.hero.as_ref()).is_some_and(|h| h.kind == Kind::History) { return self.pop() }
        let mut all = store::load_rows("history").unwrap_or_default();
        if all.len() > 900 { all.drain(..all.len() - 600); store::save_rows("history", &all) }
        // Days begin at midnight where you are.
        let shift = unsafe { use windows_sys::Win32::System::SystemInformation::*; let (mut l, mut u) = (std::mem::zeroed(), std::mem::zeroed()); GetLocalTime(&mut l); GetSystemTime(&mut u); let m = |t: &windows_sys::Win32::Foundation::SYSTEMTIME| t.wDay as i64 * 1440 + t.wHour as i64 * 60 + t.wMinute as i64; let d = m(&l) - m(&u); if d > 1440 { d - 1440 * ((d + 720) / 1440) } else if d < -1440 { d + 1440 * ((720 - d) / 1440) } else { d } } * 60;
        let day = |s: i64| (s + shift).div_euclid(86400);
        let today = day((api::now() / 1000.0) as i64);
        let mut secs: Vec<Sec> = vec![];
        for mut r in all.into_iter().rev() {
            let d = today - day(r.right.parse().unwrap_or(0));
            let title = match d { ..=0 => "Today".to_string(), 1 => "Yesterday".into(), 2..=6 => ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"][(today - d).rem_euclid(7) as usize].into(), _ => "Earlier".into() };
            r.right = clock(r.ms);
            if secs.last().is_none_or(|s| s.title != title) { secs.push(Sec { title, style: Style::Lines, rows: vec![] }) }
            secs.last_mut().unwrap().rows.push(r);
        }
        let mut p = self.blank();
        let mut h = Row::new(Kind::History, "History");
        h.uri = "history".into();
        h.sub = "What you've played on this PC".into();
        p.hero = Some(h);
        p.note = "Songs show up here once you've listened to them for a bit.".into();
        p.secs = secs;
        self.pages.push(p);
        self.flight = None;
        self.settle();
    }

    // ---- where you were in a podcast ----------------------------------------------------

    /// Where to go on with an episode, or 0. Songs always start at the beginning.
    pub(super) fn place_of(&self, r: &Row) -> u64 { if r.kind != Kind::Episode { return 0 } self.places.get(r.id()).filter(|p| **p > 10_000 && **p < u32::MAX).map_or(0, |p| *p as u64) }
    pub(super) fn where_left(&mut self) { if let Some(at) = self.now.row.as_ref().map(|r| self.place_of(r)).filter(|a| *a > 0) { self.seek(at as f64) } }
    pub(super) fn keep_place(&mut self) {
        let Some(r) = self.now.row.as_ref().filter(|r| r.kind == Kind::Episode && r.ms > 0) else { return };
        let at = self.position();
        let at = if at > r.ms as f64 - 30e3 { u32::MAX } else { at as u32 };
        if at < 10_000 || self.places.insert(r.id().into(), at) == Some(at) { return }
        store::save("places", self.places.iter().map(|(k, v)| format!("{k} {v}\n")).collect::<String>().as_bytes());
    }
    /// What stands at the right end of a row: for an episode that was begun, how much of it is left.
    pub(super) fn right_of(&self, r: &Row) -> String {
        match self.places.get(r.id()).filter(|_| r.kind == Kind::Episode) { Some(&u32::MAX) => "Played".into(), Some(p) => format!("{} min left", (r.ms.saturating_sub(*p) / 60_000).max(1)), None => r.right.clone() }
    }

    /// The time the sleep timer goes off.
    pub(super) fn asleep(&mut self) {
        if self.sleep_at.is_some_and(|t| api::now() >= t) {
            self.sleep_at = None;
            if self.now.playing { self.toggle() }
            self.say("Good night");
        }
    }
}

/// The mix that starts from an artist. Its name is kept where a song has its album.
fn mix_of(a: &Row) -> Row { Row { uri: format!("mix:{}", a.id()), sub: "Songs that go together".into(), img: a.img.clone(), by: a.uri.clone(), album: a.title.clone(), ..Row::new(Kind::Mix, &format!("{} mix", a.title)) } }

#[cfg(test)]
mod tests {
    #[test]
    fn pasted_links_are_understood() {
        let f = super::address;
        for s in ["https://open.spotify.com/track/21pPbfE4QD8wcHTK1DpWpL?si=abc", "open.spotify.com/intl-de/track/21pPbfE4QD8wcHTK1DpWpL", "spotify:track:21pPbfE4QD8wcHTK1DpWpL"] { assert_eq!(f(s).as_deref(), Some("spotify:track:21pPbfE4QD8wcHTK1DpWpL"), "{s}") }
        assert_eq!(f("https://open.spotify.com/user/x/playlist/37i9dQZF1DXcBWIGoYBM5M").as_deref(), Some("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M"));
        for s in ["deftones", "spotify", "https://example.com/track/21pPbfE4QD8wcHTK1DpWpL", "open.spotify.com/search/x"] { assert_eq!(f(s), None, "{s}") }
    }
}
