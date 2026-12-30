//! Lyrics, from lrclib.net, a free collection anyone can add to. Nothing is asked until you open them, and then
//! only for the song that's playing: its title and artist. And the other small question asked outside Spotify:
//! whether there is a newer Hum.
use crate::{net::{enc, Http}, post, store::{self, Row}, Ev};
use serde_json::Value;
use std::time::Duration;

/// Looks them up without holding anything else up, and answers with `Ev::Words`.
pub fn fetch(r: &Row) {
    let r = r.clone();
    let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || {
        let file = format!("lyrics/{}", r.id());
        let text = std::fs::read_to_string(store::path(&file)).ok().filter(|t| !t.is_empty() || store::age(&file) < 3 * 86400).or_else(|| {
            let t = ask(&r)?;
            store::save(&file, t.as_bytes());
            store::prune("lyrics", 6 << 20);
            Some(t)
        });
        post(Ev::Words(r.uri.clone(), parse(&text.unwrap_or_default())));
    });
}

pub const PAGE: &str = "https://github.com/crckndev/hum/releases/latest";
/// Asks GitHub for the newest version and answers with `Ev::Newer` if that isn't this one.
pub fn newer() {
    let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(|| {
        let Some(r) = Http::new().send("GET", "https://api.github.com/repos/crckndev/hum/releases/latest", "Accept: application/vnd.github+json", &[]).ok().filter(|r| r.status == 200) else { return };
        let v: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        let tag = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v');
        if let (Some(a), Some(b)) = (version(tag), version(env!("CARGO_PKG_VERSION"))) { if a > b { post(Ev::Newer(tag.into())) } }
    });
}
fn version(s: &str) -> Option<[u32; 3]> { let v: Vec<u32> = s.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?; v.try_into().ok() }

/// Nothing means it couldn't be reached. An empty answer means nobody has added this song.
fn ask(r: &Row) -> Option<String> {
    let who = r.sub.split(", ").next().unwrap_or("");
    let mut h = Http::new();
    for (i, title) in [r.title.as_str(), plain(&r.title)].into_iter().enumerate() {
        if i == 1 && title == r.title { break }
        let url = format!("https://lrclib.net/api/search?track_name={}&artist_name={}", enc(title), enc(who));
        let got = (0..2).find_map(|n| { if n > 0 { std::thread::sleep(Duration::from_millis(500)) } h.send("GET", &url, "Accept: application/json", &[]).ok().filter(|a| a.status == 200) })?;
        let v: Value = serde_json::from_slice(&got.body).ok()?;
        if let Some(t) = best(&v, r.ms) { return Some(t) }
    }
    Some(String::new())
}
/// The title without what is in brackets or behind a dash, such as who else is on it.
fn plain(t: &str) -> &str { let end = [" (", " [", " - "].iter().filter_map(|c| t.find(c)).min().unwrap_or(t.len()); if end == 0 { t } else { &t[..end] } }
/// The entry closest in length, with times if any has them. Another length means another recording, out of step.
fn best(v: &Value, ms: u32) -> Option<String> {
    let off = |e: &Value| (e["duration"].as_f64().unwrap_or(0.0) - ms as f64 / 1000.0).abs();
    let mut a: Vec<&Value> = v.as_array()?.iter().filter(|e| off(e) < 12.0).collect();
    a.sort_by(|a, b| off(a).total_cmp(&off(b)));
    let text = |e: &Value, k: &str| e[k].as_str().filter(|t| !t.trim().is_empty()).map(String::from);
    a.iter().filter(|e| off(e) < 3.0).find_map(|e| text(e, "syncedLyrics")).or_else(|| a.iter().find_map(|e| text(e, "plainLyrics")))
}
/// Lines like `[01:23.45]words`, sometimes with several times, or no times at all.
fn parse(s: &str) -> Vec<(u32, String)> {
    let mut v: Vec<(u32, String)> = vec![];
    let mut timed = false;
    for l in s.lines() {
        let (mut rest, mut at) = (l.trim(), vec![]);
        while let Some((t, r)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(ms) = t.split_once(':').and_then(|(m, s)| Some(m.trim().parse::<u32>().ok()? * 60_000 + (s.trim().parse::<f32>().ok().filter(|s| (0.0..60.0).contains(s))? * 1000.0) as u32)) else { break };
            at.push(ms);
            rest = r.trim_start();
        }
        // Lines about the file, such as [ar:Someone].
        if at.is_empty() && rest.starts_with('[') && rest.ends_with(']') && rest.contains(':') { continue }
        timed |= !at.is_empty();
        if at.is_empty() { v.push((0, rest.into())) } else { for t in at { v.push((t, rest.into())) } }
    }
    if timed { v.retain(|l| l.0 > 0 || !l.1.is_empty()); v.sort_by_key(|l| l.0) }
    while v.last().is_some_and(|l| l.1.is_empty()) { v.pop(); }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions_compare_by_number() {
        assert!(version("1.10.0") > version("1.9.3") && version("2.0.0") > version("1.99.9"));
        for s in ["", "1.0", "1.0.0-beta", "latest"] { assert_eq!(version(s), None, "{s}") }
    }
    #[test]
    fn times_are_read_and_sorted() {
        let v = parse("[ar:Nobody]\n[00:12.50]first\n[00:30.00][00:20.25]twice\n[00:41.00]\n[00:50.00]last\n[01:00.00]");
        assert_eq!(v, vec![(12500, "first".into()), (20250, "twice".into()), (30000, "twice".into()), (41000, "".into()), (50000, "last".into())]);
        assert_eq!(parse("no times\n\nhere\n"), vec![(0, "no times".into()), (0, "".into()), (0, "here".into())]);
        assert!(parse("").is_empty());
    }
    #[test]
    fn the_right_recording_is_chosen() {
        let v = serde_json::json!([{ "duration": 300.0, "syncedLyrics": "[00:01.00]live" }, { "duration": 201.0, "plainLyrics": "plain" }, { "duration": 202.0, "syncedLyrics": "[00:01.00]right", "plainLyrics": "right" }]);
        assert_eq!(best(&v, 201_000).as_deref(), Some("[00:01.00]right"));
        assert_eq!(best(&v, 400_000), None);
        assert_eq!(plain("Night Ferry (feat. Someone) - Live"), "Night Ferry");
    }
}
