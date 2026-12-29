//! Draws the app icon (a single humming wave on a flat plum tile) and embeds it.
use std::{env, fs, path::Path};

fn icon(n: usize) -> Vec<u8> {
    let s = n as f32;
    let mut px = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (mut tile, mut wave) = (0.0f32, 0.0f32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let u = (x as f32 + (sx as f32 + 0.5) / 4.0) / s;
                    let v = (y as f32 + (sy as f32 + 0.5) / 4.0) / s;
                    let (r, m) = (0.24, 0.03);
                    let qx = ((u - 0.5).abs() - (0.5 - m - r)).max(0.0);
                    let qy = ((v - 0.5).abs() - (0.5 - m - r)).max(0.0);
                    if (qx * qx + qy * qy).sqrt() < r { tile += 1.0 / 16.0; }
                    // Distance to a decaying sine, sampled as round dots along the curve.
                    let mut d = 9.0f32;
                    for i in 0..=96 {
                        let t = i as f32 / 96.0;
                        let env = (t * std::f32::consts::PI).sin();
                        let cx = 0.2 + 0.6 * t;
                        let cy = 0.5 + 0.2 * env * (t * std::f32::consts::TAU * 1.5).sin();
                        d = d.min(((u - cx).powi(2) + (v - cy).powi(2)).sqrt());
                    }
                    if d < 0.052 { wave += 1.0 / 16.0; }
                }
            }
            let mix = |a: f32, b: f32| a + (b - a) * wave;
            let i = (y * n + x) * 4;
            px[i] = mix(92.0, 214.0) as u8;
            px[i + 1] = mix(52.0, 232.0) as u8;
            px[i + 2] = mix(78.0, 255.0) as u8;
            px[i + 3] = (tile * 255.0) as u8;
        }
    }
    px
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let sizes = [16usize, 20, 24, 32, 40, 48, 64, 128];
    let mut dir = vec![0u8, 0, 1, 0, sizes.len() as u8, 0];
    let mut body = Vec::new();
    let base = 6 + 16 * sizes.len();
    for n in sizes {
        let px = icon(n);
        let mask = (n + 31) / 32 * 4 * n;
        let mut img = Vec::new();
        for v in [40u32, n as u32, 2 * n as u32, 1 | (32 << 16), 0, (px.len() + mask) as u32, 0, 0, 0, 0] {
            img.extend(v.to_le_bytes());
        }
        for y in (0..n).rev() { img.extend(&px[y * n * 4..(y + 1) * n * 4]); }
        img.resize(img.len() + mask, 0);
        dir.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        dir.extend((img.len() as u32).to_le_bytes());
        dir.extend(((base + body.len()) as u32).to_le_bytes());
        body.extend(img);
    }
    dir.extend(body);
    let ico = Path::new(&env::var("OUT_DIR").unwrap()).join("hum.ico");
    fs::write(&ico, dir).unwrap();
    let mut r = winresource::WindowsResource::new();
    r.set_icon(ico.to_str().unwrap());
    r.set("ProductName", "Hum").set("FileDescription", "Hum");
    r.compile().unwrap();
    // Anything the first frame does not need is loaded on first use, not at launch.
    for d in ["winhttp", "crypt32", "bcrypt", "shell32", "ole32"] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{d}.dll");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
}
