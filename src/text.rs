//! DirectWrite shapes and rasterises; we cache both and blend glyphs ourselves.
use crate::gfx::Canvas;
use std::{cell::RefCell, collections::HashMap, ffi::c_void, rc::Rc};
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::{implement, w, Interface, IUnknown, Ref, Result, BOOL, PCWSTR};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Font { Hero, Title, Body, Strong, Small, Tag }
const FONTS: usize = 6;

struct Glyph { face: u16, id: u16, size: f32, x: f32, dy: f32 }
pub struct Shape { glyphs: Vec<Glyph>, pub width: f32 }
#[derive(Clone, Copy)]
struct Bits { x: i16, y: i16, w: u16, h: u16, at: u32 }

#[derive(Default)]
struct Out { faces: Vec<IDWriteFontFace>, glyphs: Vec<Glyph> }

#[implement(IDWriteTextRenderer)]
struct Sink(Rc<RefCell<Out>>);

impl IDWritePixelSnapping_Impl for Sink_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Result<BOOL> { Ok(true.into()) }
    fn GetCurrentTransform(&self, _: *const c_void, m: *mut DWRITE_MATRIX) -> Result<()> {
        unsafe { *m = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() } }
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const c_void) -> Result<f32> { Ok(1.0) }
}
impl IDWriteTextRenderer_Impl for Sink_Impl {
    fn DrawGlyphRun(&self, _: *const c_void, x: f32, y: f32, _: DWRITE_MEASURING_MODE, run: *const DWRITE_GLYPH_RUN,
        _: *const DWRITE_GLYPH_RUN_DESCRIPTION, _: Ref<IUnknown>) -> Result<()> {
        unsafe {
            let r = &*run;
            let Some(face) = r.fontFace.as_ref() else { return Ok(()) };
            let mut o = self.0.borrow_mut();
            let f = match o.faces.iter().position(|k| k.as_raw() == face.as_raw()) {
                Some(i) => i,
                None => { o.faces.push(face.clone()); o.faces.len() - 1 }
            };
            let rtl = r.bidiLevel & 1 == 1;
            let mut pen = x;
            for i in 0..r.glyphCount as usize {
                let adv = if r.glyphAdvances.is_null() { 0.0 } else { *r.glyphAdvances.add(i) };
                let (ox, oy) = if r.glyphOffsets.is_null() { (0.0, 0.0) } else { let g = *r.glyphOffsets.add(i); (g.advanceOffset, g.ascenderOffset) };
                if rtl { pen -= adv }
                o.glyphs.push(Glyph { face: f as u16, id: *r.glyphIndices.add(i), size: r.fontEmSize, x: if rtl { pen - ox } else { pen + ox }, dy: y - oy });
                if !rtl { pen += adv }
            }
        }
        Ok(())
    }
    fn DrawUnderline(&self, _: *const c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
    fn DrawStrikethrough(&self, _: *const c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
    fn DrawInlineObject(&self, _: *const c_void, _: f32, _: f32, _: Ref<IDWriteInlineObject>, _: BOOL, _: BOOL, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
}

pub struct Text {
    dw: IDWriteFactory2,
    formats: Vec<IDWriteTextFormat>,
    out: Rc<RefCell<Out>>,
    sink: IDWriteTextRenderer,
    shapes: [HashMap<Box<str>, Rc<Shape>>; FONTS],
    bits: HashMap<(u16, u16, u32, u8), Bits>,
    arena: Vec<u8>,
}
// Built on a helper thread during launch, then owned by the UI thread only. The factory is free-threaded.
unsafe impl Send for Text {}

impl Text {
    pub fn new(scale: f32) -> Self {
        unsafe {
            let dw: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).expect("DirectWrite");
            let spec: [(PCWSTR, DWRITE_FONT_WEIGHT, f32); FONTS] = [
                (w!("Segoe UI Variable Display"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 32.0),
                (w!("Segoe UI Variable Display"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 16.0),
                (w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_NORMAL, 14.0),
                (w!("Segoe UI Variable Text"), DWRITE_FONT_WEIGHT_MEDIUM, 14.0),
                (w!("Segoe UI Variable Small"), DWRITE_FONT_WEIGHT_NORMAL, 12.5),
                (w!("Segoe UI Variable Small"), DWRITE_FONT_WEIGHT_MEDIUM, 12.5),
            ];
            let formats = spec.iter().map(|&(name, weight, size)| {
                let f = dw.CreateTextFormat(name, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size * scale, w!("en-us")).expect("font");
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                f
            }).collect();
            let out = Rc::new(RefCell::new(Out::default()));
            Text { dw, formats, sink: Sink(out.clone()).into(), out, shapes: Default::default(), bits: HashMap::new(), arena: Vec::new() }
        }
    }

    pub fn shape(&mut self, f: Font, s: &str) -> Rc<Shape> {
        if let Some(k) = self.shapes[f as usize].get(s) { return k.clone() }
        let u: Vec<u16> = s.encode_utf16().collect();
        let mut width = 0.0;
        self.out.borrow_mut().glyphs.clear();
        unsafe {
            if let Ok(l) = self.dw.CreateTextLayout(&u, &self.formats[f as usize], 1e5, 1e3) {
                let mut m = DWRITE_TEXT_METRICS::default();
                if l.GetMetrics(&mut m).is_ok() { width = m.widthIncludingTrailingWhitespace }
                let mut lm = [DWRITE_LINE_METRICS::default()];
                let mut n = 0;
                let _ = l.GetLineMetrics(Some(&mut lm), &mut n);
                let _ = l.Draw(None, &self.sink, 0.0, -lm[0].baseline);
            }
        }
        let shape = Rc::new(Shape { glyphs: std::mem::take(&mut self.out.borrow_mut().glyphs), width });
        let map = &mut self.shapes[f as usize];
        if map.len() > 1500 { map.clear() }
        map.insert(s.into(), shape.clone());
        shape
    }

    pub fn width(&mut self, f: Font, s: &str) -> f32 { self.shape(f, s).width }

    /// Draws one line with its baseline at `y`, ending in an ellipsis past `max`. Returns the drawn width.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, c: &mut Canvas, f: Font, s: &str, x: f32, y: f32, max: f32, col: u32, a: f32) -> f32 {
        if s.is_empty() || a <= 0.004 || max <= 0.0 { return 0.0 }
        let sh = self.shape(f, s);
        if c.misses(x - 4.0, y - 60.0, sh.width.min(max) + 8.0, 80.0) { return sh.width.min(max) }
        if sh.width <= max + 0.5 {
            self.run(c, &sh, x, y, f32::MAX, col, a);
            return sh.width;
        }
        let dots = self.shape(f, "…");
        let end = self.run(c, &sh, x, y, max - dots.width, col, a);
        self.run(c, &dots, x + end, y, f32::MAX, col, a);
        max
    }

    fn run(&mut self, c: &mut Canvas, sh: &Shape, x: f32, y: f32, max: f32, col: u32, a: f32) -> f32 {
        let al = (a.min(1.0) * 256.0) as u32;
        let base = y.round();
        for (i, g) in sh.glyphs.iter().enumerate() {
            let next = sh.glyphs.get(i + 1).map_or(sh.width, |n| n.x);
            if next > max { return g.x }
            let px = x + g.x;
            let q = ((px - px.floor()) * 4.0) as u8;
            let b = self.glyph(g, q);
            if b.w > 0 {
                let at = b.at as usize;
                c.mask(px.floor() as i32 + b.x as i32, (base + g.dy).round() as i32 + b.y as i32, b.w as i32, b.h as i32, &self.arena[at..at + b.w as usize * b.h as usize], col, al);
            }
        }
        sh.width
    }

    fn glyph(&mut self, g: &Glyph, q: u8) -> Bits {
        let key = (g.face, g.id, g.size.to_bits(), q);
        if let Some(b) = self.bits.get(&key) { return *b }
        if self.arena.len() > 3 << 20 { self.arena.clear(); self.bits.clear() }
        let mut b = Bits { x: 0, y: 0, w: 0, h: 0, at: self.arena.len() as u32 };
        unsafe {
            let face = self.out.borrow().faces[g.face as usize].clone();
            let (id, adv, off) = (g.id, 0.0f32, DWRITE_GLYPH_OFFSET::default());
            let mut run = DWRITE_GLYPH_RUN { fontFace: std::mem::ManuallyDrop::new(Some(face)), fontEmSize: g.size, glyphCount: 1, glyphIndices: &id, glyphAdvances: &adv, glyphOffsets: &off, isSideways: false.into(), bidiLevel: 0 };
            if let Ok(an) = self.dw.CreateGlyphRunAnalysis(&run, None, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_MEASURING_MODE_NATURAL, DWRITE_GRID_FIT_MODE_DISABLED, DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE, q as f32 / 4.0, 0.0) {
                if let Ok(r) = an.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1) {
                    let (w, h) = (r.right - r.left, r.bottom - r.top);
                    if w > 0 && h > 0 {
                        let at = self.arena.len();
                        self.arena.resize(at + (w * h) as usize, 0);
                        if an.CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &r, &mut self.arena[at..]).is_ok() {
                            b = Bits { x: r.left as i16, y: r.top as i16, w: w as u16, h: h as u16, at: at as u32 };
                        }
                    }
                }
            }
            std::mem::ManuallyDrop::drop(&mut run.fontFace);
        }
        self.bits.insert(key, b);
        b
    }
}
