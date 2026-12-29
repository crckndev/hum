// Stands in for soloist.exe: passes every connection on to the pretend Spotify.
use std::{net::{TcpListener, TcpStream}, thread, io::copy, env};
fn main() {
    let a: Vec<String> = env::args().collect();
    let Some(i) = a.iter().position(|x| x == "-w") else { return };
    let to = env::var("HUM_ENGINE").unwrap();
    for c in TcpListener::bind(&a[i + 1]).unwrap().incoming().flatten() {
        let Ok(s) = TcpStream::connect(&to) else { std::process::exit(1) };
        let (mut c2, mut s2) = (c.try_clone().unwrap(), s.try_clone().unwrap());
        let (mut c, mut s) = (c, s);
        thread::spawn(move || { let _ = copy(&mut c2, &mut s2); std::process::exit(0) });
        let _ = copy(&mut s, &mut c);
        std::process::exit(3);
    }
}
