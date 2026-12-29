//! Blocking HTTPS over WinHTTP: Windows' own TLS and proxy settings, nothing bundled.
use std::{collections::HashMap, ffi::c_void, ptr::{null, null_mut}};
use windows_sys::Win32::Networking::WinHttp::*;

pub struct Http { session: *mut c_void, hosts: HashMap<String, *mut c_void> }
unsafe impl Send for Http {}
pub struct Reply { pub status: u32, pub body: Vec<u8>, pub retry: u32 }

fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
struct Handle(*mut c_void);
impl Drop for Handle { fn drop(&mut self) { unsafe { if !self.0.is_null() { WinHttpCloseHandle(self.0); } } } }

impl Http {
    /// Nothing is opened, and no networking code is loaded, until the first request.
    pub fn new() -> Self { Http { session: null_mut(), hosts: HashMap::new() } }

    fn open(&mut self) {
        unsafe {
            let session = WinHttpOpen(w(concat!("Hum/", env!("CARGO_PKG_VERSION"))).as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0);
            WinHttpSetTimeouts(session, 8000, 8000, 15000, 20000);
            let z: u32 = 3; // gzip + deflate
            WinHttpSetOption(session, WINHTTP_OPTION_DECOMPRESSION, &z as *const _ as _, 4);
            self.session = session;
        }
    }
    /// Drops every connection. The next request opens fresh ones.
    pub fn close(&mut self) {
        unsafe { for (_, h) in self.hosts.drain() { WinHttpCloseHandle(h); } if !self.session.is_null() { WinHttpCloseHandle(self.session); } }
        self.session = null_mut();
    }

    pub fn send(&mut self, method: &str, url: &str, headers: &str, body: &[u8]) -> Result<Reply, String> {
        let rest = url.strip_prefix("https://").ok_or("not https")?;
        let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        #[cfg(feature = "dev")]
        if let Some(r) = crate::dev::fake(method, host, path, body) { return r }
        if self.session.is_null() { self.open() }
        let offline = || "Can't reach Spotify. Check your connection.".to_string();
        unsafe {
            let c = match self.hosts.get(host) {
                Some(c) => *c,
                None => {
                    let c = WinHttpConnect(self.session, w(host).as_ptr(), 443, 0);
                    if c.is_null() { return Err(offline()) }
                    self.hosts.insert(host.into(), c);
                    c
                }
            };
            let r = Handle(WinHttpOpenRequest(c, w(method).as_ptr(), w(path).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE));
            if r.0.is_null() { return Err(offline()) }
            let h = w(headers);
            let (hp, hl) = if headers.is_empty() { (null(), 0) } else { (h.as_ptr(), h.len() as u32 - 1) };
            if WinHttpSendRequest(r.0, hp, hl, body.as_ptr() as _, body.len() as u32, body.len() as u32, 0) == 0 || WinHttpReceiveResponse(r.0, null_mut()) == 0 {
                return Err(offline());
            }
            let num = |q: u32| { let (mut v, mut n) = (0u32, 4u32); WinHttpQueryHeaders(r.0, q | WINHTTP_QUERY_FLAG_NUMBER, null(), &mut v as *mut _ as _, &mut n, null_mut()); v };
            let (status, retry) = (num(WINHTTP_QUERY_STATUS_CODE), num(WINHTTP_QUERY_RETRY_AFTER));
            let mut out = Vec::new();
            loop {
                let at = out.len();
                out.resize(at + 32768, 0u8);
                let mut n = 0;
                if WinHttpReadData(r.0, out[at..].as_mut_ptr() as _, 32768, &mut n) == 0 { return Err(offline()) }
                out.truncate(at + n as usize);
                if n == 0 { break }
            }
            Ok(Reply { status, body: out, retry })
        }
    }
}

impl Drop for Http { fn drop(&mut self) { self.close() } }

pub fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { o.push(b as char) } else { o += &format!("%{b:02X}") }
    }
    o
}
