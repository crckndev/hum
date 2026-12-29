//! A small CPU rasteriser drawing straight into a GDI bitmap. No GPU context means no
//! driver DLLs, which is most of what a normal app pays for at launch and in RAM.
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::*;

pub struct Image { pub w: i32, pub h: i32, pub px: Vec<u32> }

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub dc: HDC,
    bmp: HBITMAP,
    px: *mut u32,
    base: [i32; 4],
    clip: [i32; 4],
    acc: Vec<f32>,
    line: Vec<u32>,
}
unsafe impl Send for Canvas {}

#[inline(always)]
fn blend(d: &mut u32, c: u32, a: u32) {
    let ia = 256 - a;
    let rb = ((c & 0xff00ff) * a + (*d & 0xff00ff) * ia) >> 8 & 0xff00ff;
    let g = ((c & 0x00ff00) * a + (*d & 0x00ff00) * ia) >> 8 & 0x00ff00;
    *d = rb | g;
}

#[inline(always)]
fn lerp(a: u32, b: u32, t: u32) -> u32 {
    let i = 256 - t;
    let rb = ((b & 0xff00ff) * t + (a & 0xff00ff) * i) >> 8 & 0xff00ff;
    let g = ((b & 0x00ff00) * t + (a & 0x00ff00) * i) >> 8 & 0x00ff00;
    rb | g
}

/// Blends four neighbouring pixels at once. SSE2 is part of every x86-64 CPU.
#[inline(always)]
unsafe fn sample(p: *const u32, w: usize, fu: i16, fv: i16) -> u32 {
    use std::arch::x86_64::*;
    let z = _mm_setzero_si128();
    let a = _mm_unpacklo_epi8(_mm_loadl_epi64(p as _), z);
    let b = _mm_unpacklo_epi8(_mm_loadl_epi64(p.add(w) as _), z);
    let v = _mm_add_epi16(a, _mm_srai_epi16(_mm_mullo_epi16(_mm_sub_epi16(b, a), _mm_set1_epi16(fv)), 7));
    let r = _mm_unpackhi_epi64(v, v);
    let h = _mm_add_epi16(v, _mm_srai_epi16(_mm_mullo_epi16(_mm_sub_epi16(r, v), _mm_set1_epi16(fu)), 7));
    _mm_cvtsi128_si32(_mm_packus_epi16(h, h)) as u32 & 0xffffff
}

/// One row of a tiny colour grid stretched over the window: the look of a huge blur, computed as it is
/// drawn so nothing the size of the window has to stay in memory.
fn field(grid: &[[f32; 3]], w: i32, h: i32, y: i32, l: i32, out: &mut [u32]) {
    const D: [i32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let gh = grid.len() / GW;
    let f = y as f32 / h as f32 * (gh - 1) as f32;
    let (j, t) = (f as usize, f.fract());
    let mut line = [[0i32; 3]; GW + 1];
    for (i, c) in line.iter_mut().enumerate() {
        let i = i.min(GW - 1);
        let (p, q) = (grid[j * GW + i], grid[(j + 1).min(gh - 1) * GW + i]);
        for k in 0..3 { c[k] = ((p[k] + (q[k] - p[k]) * t) * 256.0) as i32 }
    }
    let step = (((GW - 1) << 16) as f32 / w as f32) as i32;
    let noise = std::array::from_fn(|k| D[((y & 3) * 4 + ((l + k as i32) & 3)) as usize] * 4096);
    // SAFETY: checked at run time; the answer is cached by the standard library.
    if FAST.with(|f| f.get()) && is_x86_feature_detected!("avx2") { unsafe { span_avx2(&line, step, step * l, &noise, out) } } else { span(&line, step, step * l, &noise, out) }
}
const GW: usize = crate::api::GRID;
thread_local! { static FAST: std::cell::Cell<bool> = const { std::cell::Cell::new(true) } }

fn span(line: &[[i32; 3]; GW + 1], step: i32, mut u: i32, noise: &[i32; 8], out: &mut [u32]) {
    for (x, d) in out.iter_mut().enumerate() {
        let (p, q, t) = (line[(u >> 16) as usize], line[(u >> 16) as usize + 1], u >> 8 & 255);
        let c = |k: usize| ((p[k] * 256 + (q[k] - p[k]) * t + noise[x & 3]) >> 16) as u32;
        *d = c(0) << 16 | c(1) << 8 | c(2);
        u += step;
    }
}

/// The same sums, eight pixels at a time.
#[target_feature(enable = "avx2")]
unsafe fn span_avx2(line: &[[i32; 3]; GW + 1], step: i32, mut u: i32, noise: &[i32; 8], out: &mut [u32]) {
    use std::arch::x86_64::*;
    let n = _mm256_loadu_si256(noise.as_ptr() as _);
    let ramp = _mm256_mullo_epi32(_mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7), _mm256_set1_epi32(step));
    let low = _mm256_set1_epi32(255);
    let mut groups = out.chunks_exact_mut(8);
    for px in &mut groups {
        let i = u >> 16;
        let at = _mm256_add_epi32(_mm256_set1_epi32(u), ramp);
        let t = _mm256_and_si256(_mm256_srli_epi32(at, 8), low);
        let cell = |i: usize| {
            let c = |k: usize| _mm256_srli_epi32(_mm256_add_epi32(_mm256_add_epi32(_mm256_set1_epi32(line[i][k] * 256), _mm256_mullo_epi32(_mm256_set1_epi32(line[i + 1][k] - line[i][k]), t)), n), 16);
            _mm256_or_si256(_mm256_or_si256(_mm256_slli_epi32(c(0), 16), _mm256_slli_epi32(c(1), 8)), c(2))
        };
        let mut v = cell(i as usize);
        // Eight pixels never span more than two grid cells at any window width this app allows.
        if (u + step * 7) >> 16 != i { v = _mm256_blendv_epi8(v, cell(i as usize + 1), _mm256_cmpgt_epi32(_mm256_srli_epi32(at, 16), _mm256_set1_epi32(i))) }
        _mm256_storeu_si256(px.as_mut_ptr() as _, v);
        u += step * 8;
    }
    span(line, step, u, noise, groups.into_remainder());
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ambient(grid: &[[f32; 3]], gw: usize, w: i32, h: i32) -> Image {
        let gh = grid.len() / gw;
        let mut px = vec![0u32; (w * h) as usize];
        const D: [i32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
        let mut line = vec![[0i32; 3]; gw + 1];
        let step = (((gw - 1) << 16) as f32 / w as f32) as i32;
        for y in 0..h {
            let f = y as f32 / h as f32 * (gh - 1) as f32;
            let (j, t) = (f as usize, f.fract());
            for (i, l) in line.iter_mut().enumerate() {
                let i = i.min(gw - 1);
                let (p, q) = (grid[j * gw + i], grid[(j + 1).min(gh - 1) * gw + i]);
                for k in 0..3 { l[k] = ((p[k] + (q[k] - p[k]) * t) * 256.0) as i32 }
            }
            let mut u = 0i32;
            for (x, d) in px[(y * w) as usize..((y + 1) * w) as usize].iter_mut().enumerate() {
                let (i, t) = ((u >> 16) as usize, u >> 8 & 255);
                let (p, q) = (line[i], line[i + 1]);
                let n = D[(y as usize & 3) * 4 + (x & 3)] * 16;
                let c = |k: usize| ((p[k] * 256 + (q[k] - p[k]) * t + n * 256) >> 16) as u32;
                *d = c(0) << 16 | c(1) << 8 | c(2);
                u += step;
            }
        }
        Image { w, h, px }
    }

    #[test]
    fn rows_match_the_stored_backdrop_exactly() {
        let grid: Vec<[f32; 3]> = (0..crate::api::GRID * 15).map(|i| [(i * 37 % 97) as f32, (i * 53 % 71) as f32 * 0.7, (i * 11 % 60) as f32 + 0.3]).collect();
        for (w, h) in [(1160, 740), (1920, 1080), (883, 561)] {
            let whole = ambient(&grid, crate::api::GRID, w, h);
            for (l, r) in [(0, w), (1, w - 2), (150, 1010.min(w)), (77, 80)] {
                let mut row = vec![0; (r - l) as usize];
                for (y, fast) in (0..h).flat_map(|y| [(y, true), (y, false)]) { FAST.with(|f| f.set(fast)); row.fill(0); field(&grid, w, h, y, l, &mut row); assert!(row == whole.px[(y * w + l) as usize..(y * w + r) as usize], "{w}x{h} row {y} from {l}") }
            }
        }
    }
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bits.is_null(), "no frame buffer");
            SelectObject(dc, bmp as _);
            Canvas { w, h, dc, bmp, px: bits as _, base: [0, 0, w, h], clip: [0, 0, w, h], acc: Vec::new(), line: Vec::new() }
        }
    }


    fn row(&mut self, y: i32) -> &mut [u32] {
        debug_assert!(y >= 0 && y < self.h);
        unsafe { std::slice::from_raw_parts_mut(self.px.add((y * self.w) as usize), self.w as usize) }
    }

    /// Limits all drawing to one damaged area, so what moves repaints only itself.
    pub fn damage(&mut self, r: Option<[i32; 4]>) {
        let f = [0, 0, self.w, self.h];
        self.base = r.map_or(f, |r| [r[0].clamp(0, f[2]), r[1].clamp(0, f[3]), r[2].clamp(0, f[2]), r[3].clamp(0, f[3])]);
        self.clip = self.base;
    }
    pub fn clip(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let b = self.base;
        self.clip = [(x as i32).clamp(b[0], b[2]), (y as i32).clamp(b[1], b[3]), ((x + w) as i32).clamp(b[0], b[2]), ((y + h) as i32).clamp(b[1], b[3])];
    }
    pub fn unclip(&mut self) { self.clip = self.base }
    pub fn misses(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let k = self.clip;
        x > k[2] as f32 || y > k[3] as f32 || x + w < k[0] as f32 || y + h < k[1] as f32
    }

    /// Rows outside `top..bottom` are left alone, for callers that cover them completely later in the frame.
    pub fn backdrop(&mut self, now: &[[f32; 3]], old: Option<&[[f32; 3]]>, t: f32, top: f32, bottom: f32) {
        let [l, tp, r, b] = self.clip;
        let (tp, b) = (tp.max(top as i32), b.min(bottom.ceil() as i32));
        if l >= r { return }
        let (w, h) = (self.w, self.h);
        let k = (t.clamp(0.0, 1.0) * 256.0) as u32;
        let mut was = std::mem::take(&mut self.line);
        was.resize((r - l) as usize, 0);
        for y in tp..b {
            let row = &mut self.row(y)[l as usize..r as usize];
            field(now, w, h, y, l, row);
            if let Some(o) = old.filter(|_| k < 256) { field(o, w, h, y, l, &mut was); for (d, &p) in row.iter_mut().zip(&was) { *d = lerp(p, *d, k) } }
        }
        self.line = was;
    }

    /// Lays the backdrop back over content, from strength `a` at the top row to `b` at the bottom.
    pub fn veil(&mut self, now: &[[f32; 3]], y0: f32, y1: f32, a: f32, b: f32) {
        let [l, t, r, bt] = self.clip;
        if l >= r { return }
        let (w, h) = (self.w, self.h);
        let mut src = std::mem::take(&mut self.line);
        src.resize((r - l) as usize, 0);
        for y in (y0 as i32).max(t)..(y1.ceil() as i32).min(bt) {
            let k = ((y as f32 + 0.5 - y0) / (y1 - y0)).clamp(0.0, 1.0);
            let k = ((a + (b - a) * k * k * (3.0 - 2.0 * k)) * 256.0) as u32;
            let row = &mut self.row(y)[l as usize..r as usize];
            if k >= 256 { field(now, w, h, y, l, row) } else if k > 0 { field(now, w, h, y, l, &mut src); for (d, &s) in row.iter_mut().zip(&src) { *d = lerp(*d, s, k) } }
        }
        self.line = src;
    }

    /// Draws a square picture as a disc of radius `r`, scaled to fit. Covers and thumbnails all use this.
    #[allow(clippy::too_many_arguments)]
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, im: &Image, a: f32) {
        if r < 0.5 || a <= 0.004 || im.w < 2 || self.misses(cx - r, cy - r, r * 2.0, r * 2.0) { return }
        let ga = a.min(1.0) * 256.0;
        let full = ga as u32;
        // A picture that already has the right size lands exactly on the pixels, so it stays as sharp as it is.
        let half = im.w as f32 * 0.5;
        let fits = (half - r).abs() < 0.6;
        let k = if fits { 1.0 } else { half / r };
        let at = |c: f32| if fits { half - 0.5 + c - ((c - half).round() + half) } else { half - 0.5 };
        let (hx, hy) = (at(cx), at(cy));
        let du = (k * 65536.0) as i32;
        let (w, m) = (im.w, im.w - 2);
        let [l, t, rt, b] = self.clip;
        for y in ((cy - r).floor() as i32).max(t)..((cy + r).ceil() as i32 + 1).min(b) {
            let dy = y as f32 + 0.5 - cy;
            let span = (r + 0.5) * (r + 0.5) - dy * dy;
            if span <= 0.0 { continue }
            let span = span.sqrt();
            let safe = ((r - 1.0) * (r - 1.0) - dy * dy).max(0.0).sqrt();
            let (x0, x1) = (((cx - span).floor() as i32).max(l), ((cx + span).ceil() as i32).min(rt));
            if x0 >= x1 { continue }
            let dx = x0 as f32 + 0.5 - cx;
            let mut u = ((dx * k + hx) * 65536.0).round() as i32;
            let v = ((dy * k + hy) * 65536.0).round() as i32;
            for (i, d) in self.row(y)[x0 as usize..x1 as usize].iter_mut().enumerate() {
                let o = ((v >> 16).clamp(0, m) * w + (u >> 16).clamp(0, m)) as usize;
                // SAFETY: both coordinates are clamped to [0, w-2], and the picture is w*w.
                let c = unsafe { sample(im.px.as_ptr().add(o), w as usize, (u >> 9 & 127) as i16, (v >> 9 & 127) as i16) };
                let ex = dx + i as f32;
                if ex.abs() < safe { if full >= 256 { *d = c } else { blend(d, c, full) } }
                else { blend(d, c, ((r - (ex * ex + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) * ga) as u32) }
                u = u.wrapping_add(du);
            }
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: u32, a: f32) {
        if r <= 0.0 || a <= 0.004 || self.misses(cx - r, cy - r, r * 2.0, r * 2.0) { return }
        let ga = a.min(1.0) * 256.0;
        let [l, t, rt, b] = self.clip;
        for y in ((cy - r).floor() as i32).max(t)..((cy + r).ceil() as i32 + 1).min(b) {
            let dy = y as f32 + 0.5 - cy;
            let span = ((r + 0.5) * (r + 0.5) - dy * dy).max(0.0).sqrt();
            let safe = ((r - 1.0) * (r - 1.0) - dy * dy).max(0.0).sqrt();
            let (x0, x1) = (((cx - span).floor() as i32).max(l), ((cx + span).ceil() as i32).min(rt));
            if x0 >= x1 { continue }
            for (i, d) in self.row(y)[x0 as usize..x1 as usize].iter_mut().enumerate() {
                let ex = x0 as f32 + i as f32 + 0.5 - cx;
                blend(d, c, if ex.abs() < safe { ga } else { (r - (ex * ex + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) * ga } as u32);
            }
        }
    }

    /// Soft shadow outside a disc of radius `r`, fading over `d` pixels. The covered middle is skipped.
    #[allow(clippy::too_many_arguments)]
    pub fn halo(&mut self, cx: f32, cy: f32, r: f32, d: f32, drop: f32, a: f32) {
        let (big, sy) = (r + d, cy + drop);
        if a <= 0.004 || self.misses(cx - big, sy - big, big * 2.0, big * 2.0) { return }
        let [l, t, rt, b] = self.clip;
        for y in ((sy - big) as i32).max(t)..((sy + big).ceil() as i32).min(b) {
            let (dy, ey) = (y as f32 + 0.5 - sy, y as f32 + 0.5 - cy);
            let span = (big * big - dy * dy).max(0.0).sqrt();
            let hole = ((r - 1.0) * (r - 1.0) - ey * ey).max(0.0).sqrt();
            let (x0, x1) = (((cx - span) as i32).max(l), ((cx + span).ceil() as i32).min(rt));
            let (h0, h1) = if hole > 1.0 { ((cx - hole).ceil() as i32, (cx + hole) as i32) } else { (x1, x1) };
            let row = self.row(y);
            for (p, q) in [(x0, h0.min(x1)), (h1.max(x0), x1)] { for x in p..q {
                let dx = x as f32 + 0.5 - cx;
                let k = (1.0 - ((dx * dx + dy * dy).sqrt() - r + d * 0.4) / (d * 1.4)).clamp(0.0, 1.0);
                blend(&mut row[x as usize], 0, (k * k * a * 256.0) as u32);
            } }
        }
    }

    /// Arc stroke with round ends. Angles in turns, clockwise from twelve o'clock.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, th: f32, from: f32, to: f32, c: u32, a: f32) {
        if to - from <= 0.0005 { return }
        let n = ((to - from) * 160.0).ceil().max(2.0) as usize;
        let at = |t: f32, r: f32| { let (s, k) = ((t - 0.25) * std::f32::consts::TAU).sin_cos(); (cx + r * k, cy + r * s) };
        let mut p = Vec::with_capacity(n * 2 + 24);
        let step = |i: usize| from + (to - from) * i as f32 / n as f32;
        for i in 0..=n { p.push(at(step(i), r + th / 2.0)) }
        // Half circle around the end point, starting on the outer or inner side.
        let cap = |p: &mut Vec<(f32, f32)>, t: f32, flip: f32| {
            let (mx, my) = at(t, r);
            for i in 1..8 { let (s, k) = ((t - 0.25) * std::f32::consts::TAU + flip + i as f32 / 8.0 * std::f32::consts::PI).sin_cos(); p.push((mx + k * th / 2.0, my + s * th / 2.0)) }
        };
        if to - from < 0.999 { cap(&mut p, to, 0.0) }
        for i in (0..=n).rev() { p.push(at(step(i), r - th / 2.0)) }
        if to - from < 0.999 { cap(&mut p, from, std::f32::consts::PI) }
        self.path(&p, c, a);
    }

    /// Axis-aligned rectangle with fractional edges, so slow motion never snaps to whole pixels.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32, a: f32) {
        let [cx0, cy0, cx1, cy1] = self.clip;
        let (x1, y1) = (x + w, y + h);
        for iy in (y.floor() as i32).max(cy0)..(y1.ceil() as i32).min(cy1) {
            let vy = (y1.min(iy as f32 + 1.0) - y.max(iy as f32)).clamp(0.0, 1.0);
            let (l, r) = ((x.floor() as i32).max(cx0), (x1.ceil() as i32).min(cx1));
            let row = self.row(iy);
            for ix in l..r {
                let vx = (x1.min(ix as f32 + 1.0) - x.max(ix as f32)).clamp(0.0, 1.0);
                blend(&mut row[ix as usize], c, (vx * vy * a * 256.0) as u32);
            }
        }
    }

    /// Anti-aliased polygon fill using signed-area accumulation.
    pub fn path(&mut self, pts: &[(f32, f32)], c: u32, a: f32) {
        if a <= 0.0 || pts.len() < 3 { return }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in pts { x0 = x0.min(p.0); x1 = x1.max(p.0); y0 = y0.min(p.1); y1 = y1.max(p.1); }
        if self.misses(x0, y0, x1 - x0, y1 - y0) { return }
        // One spare column on the left keeps rounding from pushing an edge out of the buffer.
        let (ox, oy) = (x0.floor() - 1.0, y0.floor());
        let (w, h) = ((x1.ceil() - ox) as usize + 3, (y1.ceil() - oy) as usize + 1);
        let mut acc = std::mem::take(&mut self.acc);
        acc.clear();
        acc.resize(w * h, 0.0);
        for i in 0..pts.len() {
            let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
            edge(&mut acc, w, h, (p.0 - ox, p.1 - oy), (q.0 - ox, q.1 - oy));
        }
        let [cx0, cy0, cx1, cy1] = self.clip;
        for j in 0..h {
            let y = oy as i32 + j as i32;
            if y < cy0 || y >= cy1 { continue }
            let row = self.row(y);
            let mut sum = 0.0;
            for i in 0..w {
                sum += acc[j * w + i];
                let x = ox as i32 + i as i32;
                if x >= cx0 && x < cx1 {
                    let k = (sum.abs().min(1.0) * a * 256.0) as u32;
                    if k > 0 { blend(&mut row[x as usize], c, k) }
                }
            }
        }
        self.acc = acc;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn round(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32, a: f32) {
        if self.misses(x, y, w, h) { return }
        let r = r.min(w / 2.0).min(h / 2.0);
        let mut p = Vec::with_capacity(36);
        for (cx, cy, start) in [(x + w - r, y + r, -90.0f32), (x + w - r, y + h - r, 0.0), (x + r, y + h - r, 90.0), (x + r, y + r, 180.0)] {
            for i in 0..=8 {
                let t = (start + i as f32 * 11.25).to_radians();
                p.push((cx + r * t.cos(), cy + r * t.sin()));
            }
        }
        self.path(&p, c, a);
    }

    /// Fills a rounded shape with whatever `paint` answers for a pixel: its place in the shape from the left and
    /// top, and how deep inside the edge it lies. Colour and strength in return. This is what glass is made of.
    pub fn sheet(&mut self, [x, y, w, h]: [f32; 4], r: f32, paint: impl Fn(f32, f32, f32) -> (u32, f32)) {
        if self.misses(x, y, w, h) || w <= 0.0 || h <= 0.0 { return }
        let r = r.min(w / 2.0).min(h / 2.0);
        let (cx, cy, hw, hh) = (x + w / 2.0, y + h / 2.0, w / 2.0 - r, h / 2.0 - r);
        let [cx0, cy0, cx1, cy1] = self.clip;
        let (l, t) = ((x.floor() as i32).max(cx0), (y.floor() as i32).max(cy0));
        let (rt, b) = (((x + w).ceil() as i32).min(cx1), ((y + h).ceil() as i32).min(cy1));
        if l >= rt { return }
        for iy in t..b {
            let py = iy as f32 + 0.5;
            let qy = (py - cy).abs() - hh;
            for (i, d) in self.row(iy)[l as usize..rt as usize].iter_mut().enumerate() {
                let px = (l + i as i32) as f32 + 0.5;
                let qx = (px - cx).abs() - hw;
                let deep = r - if qx > 0.0 && qy > 0.0 { qx.hypot(qy) } else { qx.max(qy) };
                if deep <= -0.5 { continue }
                let (c, a) = paint(px - x, py - y, deep);
                let a = (a * (deep + 0.5).min(1.0)).clamp(0.0, 1.0);
                if a > 0.002 { blend(d, c, (a * 256.0) as u32) }
            }
        }
    }

    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), t: f32, c: u32, al: f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = (dx * dx + dy * dy).sqrt().max(1e-3);
        let (nx, ny) = (-dy / l * t / 2.0, dx / l * t / 2.0);
        self.path(&[(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)], c, al);
    }

    /// Coverage mask, used for glyphs.
    pub fn mask(&mut self, x: i32, y: i32, w: i32, h: i32, m: &[u8], c: u32, a: u32) {
        let [cx0, cy0, cx1, cy1] = self.clip;
        let (l, r) = (x.max(cx0), (x + w).min(cx1));
        if l >= r { return }
        for iy in y.max(cy0)..(y + h).min(cy1) {
            let src = &m[((iy - y) * w + (l - x)) as usize..((iy - y) * w + (r - x)) as usize];
            for (d, &k) in self.row(iy)[l as usize..r as usize].iter_mut().zip(src) {
                if k != 0 { blend(d, c, (k as u32 * a + 127) / 255) }
            }
        }
    }

}

impl Drop for Canvas {
    fn drop(&mut self) { unsafe { DeleteDC(self.dc); DeleteObject(self.bmp as _); } }
}

fn edge(acc: &mut [f32], w: usize, h: usize, p: (f32, f32), q: (f32, f32)) {
    if p.1 == q.1 { return }
    let (dir, p, q) = if p.1 < q.1 { (1.0, p, q) } else { (-1.0, q, p) };
    let k = (q.0 - p.0) / (q.1 - p.1);
    let mut x = p.0;
    for y in p.1 as usize..h.min(q.1.ceil() as usize) {
        let o = y * w;
        let dy = (y as f32 + 1.0).min(q.1) - (y as f32).max(p.1);
        let xn = x + k * dy;
        let d = dy * dir;
        let (a, b) = if x < xn { (x, xn) } else { (xn, x) };
        let af = a.floor();
        let (ai, bi) = (af as usize, b.ceil() as usize);
        if bi <= ai + 1 {
            let m = 0.5 * (x + xn) - af;
            acc[o + ai] += d - d * m;
            acc[o + ai + 1] += d * m;
        } else {
            let s = 1.0 / (b - a);
            let fr = a - af;
            let a0 = 0.5 * s * (1.0 - fr) * (1.0 - fr);
            let e = b - b.ceil() + 1.0;
            let am = 0.5 * s * e * e;
            acc[o + ai] += d * a0;
            if bi == ai + 2 {
                acc[o + ai + 1] += d * (1.0 - a0 - am);
            } else {
                let a1 = s * (1.5 - fr);
                acc[o + ai + 1] += d * (a1 - a0);
                for i in ai + 2..bi - 1 { acc[o + i] += d * s }
                let a2 = a1 + (bi - ai - 3) as f32 * s;
                acc[o + bi - 1] += d * (1.0 - a2 - am);
            }
            acc[o + bi] += d * am;
        }
        x = xn;
    }
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let mut d = a;
    blend(&mut d, b, (t.clamp(0.0, 1.0) * 256.0) as u32);
    d
}

#[cfg(feature = "dev")]
impl Canvas {
    pub fn save(&mut self, p: &str) {
        let (w, h) = (self.w, self.h);
        let mut o = b"BM".to_vec();
        for v in [54 + (w * h * 4) as u32, 0, 54, 40, w as u32, (-h) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] { o.extend(v.to_le_bytes()) }
        for y in 0..h { for p in self.row(y) { o.extend((*p | 0xff000000).to_le_bytes()) } }
        let _ = std::fs::write(p, o);
    }
}
