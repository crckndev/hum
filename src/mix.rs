//! What plays next. Spotify's player forgets shuffle every time it starts and only ever names the next
//! ten songs, so Hum keeps the running order itself: everything ahead, and what you've heard lately.
use crate::store::{self, Row};
use std::{cell::Cell, collections::{HashMap, HashSet, VecDeque}, sync::Mutex};

/// The most songs Spotify takes in one go.
pub const WINDOW: usize = 100;
const KEEP: usize = 1500;
/// One song heard: which, when, and what it is called, for the same recording exists under several addresses.
#[derive(Clone)]
struct Heard { id: String, at: u64, name: (String, String) }
static HEARD: Mutex<Option<VecDeque<Heard>>> = Mutex::new(None);
fn today() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

/// A number below `n`. Seeded from Windows once per thread.
pub fn rnd(n: usize) -> usize {
    thread_local! { static S: Cell<u64> = const { Cell::new(0) } }
    S.with(|s| {
        let mut x = s.get();
        if x == 0 { x = u64::from_le_bytes(crate::api::noise(8).try_into().unwrap()) | 1 }
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        s.set(x);
        ((x >> 32) * n.max(1) as u64 >> 32) as usize
    })
}

fn with<T>(f: impl FnOnce(&mut VecDeque<Heard>) -> T) -> T {
    let mut h = HEARD.lock().unwrap();
    f(h.get_or_insert_with(|| std::fs::read_to_string(store::path("heard")).unwrap_or_default().lines().map(|l| {
        let mut p = l.split('\x1f');
        let mut n = || p.next().unwrap_or("").to_string();
        // Older files only have the address. Those songs count as heard two days ago.
        Heard { id: n(), at: n().parse().unwrap_or(today() - 2 * 86400), name: (n(), n()) }
    }).collect()))
}
/// Notes that a song has started, so it isn't picked again soon.
pub fn heard(r: &Row) {
    let id = r.id().to_string();
    with(|h| {
        if h.back().is_some_and(|b| b.id == id) { return }
        h.retain(|x| x.id != id);
        h.push_back(Heard { id, at: today(), name: (name(r), lead(r)) });
        while h.len() > KEEP { h.pop_front(); }
        let all: String = h.iter().map(|x| format!("{}\x1f{}\x1f{}\x1f{}\n", x.id, x.at, x.name.0, x.name.1)).collect();
        store::save("heard", all.as_bytes());
    })
}
/// How many songs ago each one was last heard, 0 being the latest.
fn ages() -> HashMap<String, usize> { with(|h| h.iter().rev().enumerate().map(|(i, x)| (x.id.clone(), i)).collect()) }

/// What has been heard, by address and by name, with how many songs and how many seconds ago.
#[derive(Default)]
pub struct Past { id: HashMap<String, (usize, u64)>, name: HashMap<(String, String), (usize, u64)> }
impl Past {
    fn now() -> Past {
        let t = today();
        with(|h| { let mut p = Past::default(); for (i, x) in h.iter().rev().enumerate() { let a = (i, t.saturating_sub(x.at)); p.id.entry(x.id.clone()).or_insert(a); if !x.name.0.is_empty() { p.name.entry(x.name.clone()).or_insert(a); } } p })
    }
    fn ago(&self, r: &Row) -> Option<(usize, u64)> { self.id.get(r.id()).into_iter().chain(self.name.get(&(name(r), lead(r)))).min().copied() }
}

/// Songs skipped early this session, by artist, and what you never want to hear again, kept for good.
static COOL: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);
static NEVER: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
pub fn skipped(r: &Row) { *COOL.lock().unwrap().get_or_insert_default().entry(lead(r)).or_insert(0) += 1 }
fn never<T>(f: impl FnOnce(&mut HashMap<String, String>) -> T) -> T { f(NEVER.lock().unwrap().get_or_insert_with(|| std::fs::read_to_string(store::path("never")).unwrap_or_default().lines().map(|l| l.split_once('\x1f').unwrap_or((l, ""))).map(|(u, n)| (u.into(), n.into())).collect())) }
fn keep_never(n: &HashMap<String, String>) { store::save("never", n.iter().map(|(u, n)| format!("{u}\x1f{n}\n")).collect::<String>().as_bytes()) }
/// Keeps a song or an artist out of everything Hum picks by itself. The lists you made stay as they are.
pub fn ban(uri: &str, name: &str) { if uri.is_empty() { return } never(|n| { n.insert(uri.into(), name.replace(['\n', '\x1f'], " ")); keep_never(n) }) }
pub fn unban(uri: &str) { never(|n| { n.remove(uri); keep_never(n) }) }
/// Everything banned, by name.
pub fn bans() -> Vec<(String, String)> { let mut v: Vec<(String, String)> = never(|n| n.iter().map(|(u, n)| (u.clone(), if n.is_empty() { "Unnamed".into() } else { n.clone() })).collect()); v.sort_by_key(|b| b.1.to_lowercase()); v }
pub fn banned(r: &Row) -> bool { never(|n| !n.is_empty() && (n.contains_key(&r.uri) || r.by.split(' ').any(|b| n.contains_key(b)))) }

/// Turns songs with how well they belong here into a running order: the closest mostly first, never by rote,
/// at most a few by anyone, and nothing you have heard today, skipped or banned. Only when there is hardly
/// anything else does it go back to what was heard longer ago than the last fifty songs.
pub fn station(near: Vec<(Row, f32)>, after: &[Row], seed: &str, n: usize) -> Vec<Row> { tune(near, after, seed, n, &Past::now()) }
fn tune(mut near: Vec<(Row, f32)>, after: &[Row], seed: &str, n: usize, past: &Past) -> Vec<Row> {
    // The tenth song by someone says less than the first by somebody new.
    near.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut nth: HashMap<String, i32> = HashMap::new();
    for (r, w) in &mut near { let k = nth.entry(lead(r)).or_insert(0); *w *= 0.85f32.powi(*k); *k += 1 }
    let cool = COOL.lock().unwrap().clone().unwrap_or_default();
    near.retain(|(r, _)| !banned(r) && r.ms > 45_000 && r.ms < 900_000);
    let top = near.iter().map(|x| x.1).fold(1e-6, f32::max);
    // Drawing the largest of `random ^ (1 / weight)` picks by weight without putting anything back.
    let mut keyed: Vec<(bool, f32, Row)> = near.into_iter().filter_map(|(r, w)| {
        let mut w = (w / top).max(1e-4).powf(1.3);
        let mut stale = false;
        if let Some((songs, secs)) = past.ago(&r) {
            if songs < 50 { return None }
            stale = songs < 200 || secs < 86_400;
            w *= if secs < 4 * 86_400 { 0.2 } else { 0.6 };
        }
        if let Some(&c) = cool.get(&lead(&r)) { w *= 0.4f32.powi(c as i32) }
        let u = (rnd(1 << 20) as f32 + 1.0) / (1u32 << 20) as f32;
        Some((stale, u.ln() / w, r))
    }).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
    let seed = seed.to_lowercase();
    let mut by: HashMap<String, usize> = HashMap::new();
    let mut pick: Vec<Row> = vec![];
    let mut names: HashSet<(String, String)> = after.iter().map(|r| (name(r), lead(r))).collect();
    for (stale, _, r) in keyed {
        // Fewer new songs are better than a heard one, as long as there are some.
        if stale && pick.len() >= 12.min(n) { break }
        let l = lead(&r);
        // A guest spot by the artist it all started from counts as theirs.
        let home = !seed.is_empty() && all(&r).any(|a| a == seed);
        let c = by.entry(if home { seed.clone() } else { l.clone() }).or_insert(0);
        if *c >= if home { n / 7 + 1 } else { n / 20 + 2 } || !names.insert((name(&r), l)) { continue }
        *c += 1;
        pick.push(r);
        if pick.len() >= n { break }
    }
    apart(pick, after)
}
/// Moves songs just far enough that an artist doesn't come round again right away.
fn apart(rows: Vec<Row>, after: &[Row]) -> Vec<Row> {
    let mut left: VecDeque<Row> = rows.into();
    let mut last: VecDeque<HashSet<String>> = after.iter().rev().take(3).map(|r| all(r).collect()).collect();
    let mut out = Vec::with_capacity(left.len());
    while !left.is_empty() {
        // Furthest apart first: three songs between the same artist if possible, else two, else one.
        let i = (1..=last.len()).rev().find_map(|gap| left.iter().take(40).position(|r| !last.iter().take(gap).any(|l| all(r).any(|a| l.contains(&a))))).unwrap_or(0);
        let r = left.remove(i).unwrap();
        last.push_front(all(&r).collect());
        last.truncate(3);
        out.push(r);
    }
    out
}

/// Leaves out everything heard in the last few hundred songs.
pub fn unheard(rows: Vec<Row>) -> Vec<Row> { let a = ages(); rows.into_iter().filter(|r| !a.contains_key(r.id())).collect() }

fn all(r: &Row) -> impl Iterator<Item = String> + '_ { r.sub.split(", ").filter(|a| *a != "Guest").map(|a| a.to_lowercase()) }
pub fn lead(r: &Row) -> String { r.sub.split(", ").next().unwrap_or("").to_lowercase() }
/// The same recording often exists several times: single, album, deluxe, remaster.
fn name(r: &Row) -> String { let t = r.title.to_lowercase(); let end = t.find(" (").into_iter().chain(t.find(" - ")).min().unwrap_or(t.len()); if end == 0 { t } else { t[..end].to_string() } }
pub fn same(a: &Row, b: &Row) -> bool { a.uri == b.uri || (!a.title.is_empty() && name(a) == name(b) && lead(a) == lead(b)) }

/// Shuffles `rows` to follow `after`: songs not heard lately first, then the rest from longest ago, never
/// twice the same song, and the same artist kept apart wherever there is a choice.
pub fn order(rows: Vec<Row>, after: &[Row]) -> Vec<Row> { arrange(rows, after, &ages()) }
/// A list once more from the start, for repeating it: every song, in a new order, with what was just heard and
/// what is still to come (`ahead`) as late in it as possible.
pub fn round(rows: Vec<Row>, ahead: &[Row]) -> Vec<Row> { again(rows, ahead, ages()) }
fn again(rows: Vec<Row>, ahead: &[Row], ages: HashMap<String, usize>) -> Vec<Row> {
    let n = ahead.len();
    let mut old: HashMap<String, usize> = ages.into_iter().map(|(k, a)| (k, a + n)).collect();
    for (i, r) in ahead.iter().enumerate() { old.insert(r.id().into(), n - 1 - i); }
    let v = arrange(rows, &[], &old);
    let mut v = apart(v, &ahead[n.saturating_sub(3)..]);
    // In a tiny list keeping artists apart must not bring the same song twice in a row.
    if v.len() > 1 && ahead.last().is_some_and(|l| same(l, &v[0])) { let f = v.remove(0); v.push(f) }
    v
}
fn arrange(rows: Vec<Row>, after: &[Row], ages: &HashMap<String, usize>) -> Vec<Row> {
    let mut ids: HashSet<String> = after.iter().map(|r| r.uri.clone()).collect();
    let mut names: HashSet<(String, String)> = after.iter().map(|r| (name(r), lead(r))).collect();
    let rows: Vec<Row> = rows.into_iter().filter(|r| !r.uri.is_empty() && ids.insert(r.uri.clone()) && (r.title.is_empty() || names.insert((name(r), lead(r))))).collect();
    // In a short list everything has been heard lately, so only its newer two thirds wait.
    let recent = ages.len().min(rows.len() * 2 / 3).max(1);
    let mut keyed: Vec<(usize, Row)> = rows.into_iter().map(|r| {
        let k = match ages.get(r.id()) { Some(&a) if a < recent => 1_000_000 + (recent - a) * 1_000_000 / recent + rnd(150_000), _ => rnd(1_000_000) };
        (k, r)
    }).collect();
    keyed.sort_by_key(|k| k.0);
    apart(keyed.into_iter().map(|k| k.1).collect(), after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Kind;
    fn song(n: usize, by: usize) -> Row { Row { sub: format!("Artist {by}, Guest"), uri: format!("spotify:track:{n}"), ..Row::new(Kind::Track, &format!("Song {n}")) } }

    #[test]
    fn every_song_plays_once_and_artists_stay_apart() {
        let rows: Vec<Row> = (0..200).map(|i| song(i, i % 12)).collect();
        for _ in 0..50 {
            let o = arrange(rows.clone(), &rows[..1], &HashMap::new());
            assert_eq!(o.len(), 199);
            assert_eq!(o.iter().map(|r| &r.uri).collect::<HashSet<_>>().len(), 199);
            for w in o[..150].windows(4) { assert_eq!(w.iter().map(lead).collect::<HashSet<_>>().len(), 4) }
            assert_ne!(lead(&o[0]), lead(&rows[0]));
        }
    }

    #[test]
    fn what_was_just_heard_comes_last() {
        let rows: Vec<Row> = (0..30).map(|i| song(i, i)).collect();
        // Songs 0 to 9 were heard, 0 the latest.
        let ages = (0..10).map(|i| (i.to_string(), i)).collect();
        for _ in 0..50 {
            let o = arrange(rows.clone(), &[], &ages);
            let at = |n: usize| o.iter().position(|r| r.uri == rows[n].uri).unwrap();
            assert!((0..10).all(|n| at(n) >= 20), "unheard songs go first");
            assert!(at(0) > at(9), "the latest one goes last");
        }
    }

    #[test]
    fn a_station_stays_close_and_varied() {
        // Twenty artists, the first ones belong here most. A skipped one fades.
        let near: Vec<(Row, f32)> = (0..400).map(|i| { let mut r = song(i, i % 20); r.ms = 200_000; (r, 20.0 - (i % 20) as f32) }).collect();
        let mut close = 0;
        for _ in 0..40 {
            let o = station(near.clone(), &[], "artist 0", 40);
            assert_eq!(o.len(), 40);
            for w in o[..30].windows(3) { assert_eq!(w.iter().map(lead).collect::<HashSet<_>>().len(), 3) }
            assert!(o.iter().filter(|r| lead(r) == "artist 0").count() <= 6);
            close += o[..10].iter().filter(|r| lead(r)[7..].parse::<usize>().unwrap() < 10).count();
        }
        assert!(close > 220, "only {close} of 400 early songs were close ones");
    }

    #[test]
    fn a_station_never_brings_back_what_was_just_heard() {
        let near: Vec<(Row, f32)> = (0..300).map(|i| { let mut r = song(i, i % 60); r.ms = 200_000; (r, 5.0) }).collect();
        // The first 180 were heard today, the last fifty of them only just.
        let mut past = Past::default();
        for i in 0..180usize { past.id.insert(i.to_string(), (i, 3600)); }
        for _ in 0..50 {
            let o = tune(near.clone(), &[], "", 40, &past);
            assert_eq!(o.len(), 40);
            assert!(o.iter().all(|r| r.id().parse::<usize>().unwrap() >= 180), "picked something heard today");
        }
        // With nothing new left it goes back, but never to the last fifty.
        for i in 180..300usize { past.id.insert(i.to_string(), (i, 3600)); }
        let o = tune(near.clone(), &[], "", 40, &past);
        assert!(o.len() >= 12 && o.iter().all(|r| r.id().parse::<usize>().unwrap() >= 50), "{}", o.len());
        // The same recording under another address counts as heard too.
        let mut p = Past::default();
        p.name.insert((name(&near[7].0), lead(&near[7].0)), (3, 60));
        assert!((0..30).all(|_| !tune(near[..20].to_vec(), &[], "", 20, &p).iter().any(|r| r.uri == near[7].0.uri)));
    }

    #[test]
    fn repeating_a_list_plays_all_of_it_before_any_song_again() {
        for size in [2usize, 3, 5, 9, 33, 120] {
            let rows: Vec<Row> = (0..size).map(|i| song(i, i % 7)).collect();
            let (mut line, mut heard) = (arrange(rows.clone(), &[], &HashMap::new()), Vec::<Row>::new());
            while heard.len() < size * 6 {
                heard.push(line.remove(0));
                if line.len() <= 3 {
                    let ages: HashMap<String, usize> = heard.iter().rev().enumerate().rev().map(|(i, r)| (r.id().to_string(), i)).collect();
                    let ahead: Vec<Row> = heard.last().into_iter().chain(&line).cloned().collect();
                    line.extend(again(rows.clone(), &ahead, ages));
                }
            }
            for w in heard.windows(2) { assert_ne!(w[0].uri, w[1].uri, "{size} songs: twice in a row") }
            // Any stretch of half the list has no song twice.
            let k = (size / 2).max(2);
            for w in heard.windows(k) { assert_eq!(w.iter().map(|r| &r.uri).collect::<HashSet<_>>().len(), k, "{size} songs") }
            for r in &rows { let c = heard.iter().filter(|h| h.uri == r.uri).count(); assert!((4..=8).contains(&c), "{size} songs: one came {c} times in six rounds") }
        }
    }

    #[test]
    fn it_really_shuffles() {
        let rows: Vec<Row> = (0..100).map(|i| song(i, i)).collect();
        let mut firsts = HashSet::new();
        for _ in 0..400 { firsts.insert(arrange(rows.clone(), &[], &HashMap::new())[0].uri.clone()); }
        assert!(firsts.len() > 85, "only {} different first songs", firsts.len());
    }

    #[test]
    fn versions_of_one_song_count_as_one() {
        let mut a = song(1, 1); a.title = "Night Ferry".into();
        let mut b = song(2, 1); b.title = "Night Ferry - Remastered 2011".into();
        let mut c = song(3, 1); c.title = "Night Ferry (feat. Someone)".into();
        assert_eq!(arrange(vec![a, b, c], &[], &HashMap::new()).len(), 1);
    }
}
