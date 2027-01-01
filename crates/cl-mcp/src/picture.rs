//! Pictures for the client: single frames of the finished edit and an overview of a range (film
//! strip, loudness, cuts, words) in one image.

use crate::look::Shot;
use crate::sense::Spoken;
use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use cl_core::*;
use image::{Rgb, RgbImage};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::result::Result;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub type Fonts = HashMap<String, (PathBuf, u32)>;

/// Larger pictures are scaled down by the usual models anyway
pub const MAX_W: u32 = 1568;

pub fn jpeg(img: &RgbImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(img).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Says in `v` which chosen fonts of the texts between `from` and `to` are not there: those texts are
/// drawn in Inter, which nobody would notice otherwise.
pub fn note_missing(v: &mut serde_json::Value, p: &Project, fonts: &Fonts, (from, to): (Time, Time)) {
    let mut gone = std::collections::BTreeSet::new();
    for (inside, tl) in p.levels() {
        for c in tl.tracks.iter().filter(|t| !t.hidden).flat_map(|t| &t.clips) {
            // times inside a compound clip are its own
            if let ClipContent::Text(st) = &c.content {
                if inside.is_some() || (c.start <= to && c.end() >= from) {
                    gone.extend(st.font_family.clone().filter(|f| !fonts.contains_key(f)));
                }
            }
        }
    }
    if !gone.is_empty() {
        name_missing(v, gone);
    }
}

pub fn name_missing(v: &mut serde_json::Value, gone: impl IntoIterator<Item = String>) {
    v["missing_fonts"] = gone.into_iter().collect();
    v["fonts_note"] = "Elapse does not have the fonts in missing_fonts, so their texts are drawn in Inter. Tell the user: they can import the font files, or choose a font from list_fonts.".into();
}

pub fn resolver(fonts: &Fonts) -> impl Fn(Option<&str>) -> Option<(PathBuf, u32)> + '_ {
    |fam| fam.and_then(|f| fonts.get(f).cloned())
}

/// Size with the project's aspect ratio, `w` wide at most, even
pub fn size(p: &Project, w: u32) -> (u32, u32) {
    let (pw, ph) = (p.settings.width.max(1) as f64, p.settings.height.max(1) as f64);
    // portrait: the height counts, otherwise 9:16 gets huge
    let f = (w as f64 / pw.max(ph * 9.0 / 16.0)).min(1.0);
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(16);
    (even(pw * f), even(ph * f))
}

fn read_frame(video: &Path, at: f64, (w, h): (u32, u32)) -> Result<RgbImage, String> {
    let f = cl_media::decode_frame(video, Time::from_secs_f64(at), w, h).map_err(|e| e.to_string())?;
    rgb(&f)
}

pub fn rgb(f: &cl_media::RgbaFrame) -> Result<RgbImage, String> {
    // over black: transparent stills
    let px = f.data.chunks_exact(4).flat_map(|c| [0, 1, 2].map(|i| (c[i] as u16 * c[3] as u16 / 255) as u8)).collect();
    RgbImage::from_raw(f.width, f.height, px).ok_or_else(|| "Picture can't be read".into())
}

/// Frame of the finished edit at `t`: texts, effects and transitions as in the export
pub fn finished(p: &Project, t: Time, wh: (u32, u32), fonts: &Fonts, cancel: &Arc<AtomicBool>) -> Result<RgbImage, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let out = dir.path().join("f.mp4");
    let frame = Time::from_secs_f64(1.0 / p.settings.fps.as_f64());
    let t = t.min(p.duration() - frame).max(Time::ZERO).snap_to_frame(p.settings.fps);
    let mut s = cl_export::ExportSettings::from_project(p);
    (s.width, s.height) = wh;
    s.include_audio = false;
    s.chapters = false;
    s.quality = cl_export::Quality::Higher;
    s.range = Some((t, t + frame + frame));
    let r = resolver(fonts);
    cl_export::render_missing_compounds(p, &r, cancel, s.range).map_err(|e| e.to_string())?;
    let job = cl_export::build(p, &s, &r, &out).map_err(|e| e.to_string())?;
    cl_export::run(&job, cancel.clone(), |_| {}).map_err(|e| e.to_string())?;
    read_frame(&out, 0.0, wh)
}

/// Frame of a source file that is on the screen at `at`, fitted into `w` × `w`
pub fn source(m: &MediaRef, at: f64, w: u32) -> Result<RgbImage, String> {
    let (w, h) = cl_media::fit_size(m.width.max(1), m.height.max(1), w, w);
    if m.kind == MediaKind::Image {
        return read_frame(&m.path, 0.0, (w, h));
    }
    let frame = m.fps.map(|f| f.as_f64()).filter(|f| *f > 0.0).map(|f| 1.0 / f);
    // the last frame stays until the end
    let at = at.min(m.duration.as_secs_f64() - frame.unwrap_or(0.05)).max(0.0);
    // a seek gives the first frame FROM there on, which between two frames is the one after
    let at = frame.map_or(at, |f| (at - f + 0.0005).max(0.0));
    // the sound may go on after the last picture: that one then
    read_frame(&m.path, at, (w, h)).or_else(|e| {
        let mut last = None;
        let _ = cl_media::decode_frames_each(&m.path, Time::from_secs_f64((at - 2.0).max(0.0)), u32::MAX, w, h, None, None, &mut |_, f| last = Some(f));
        last.map_or(Err(e), |f| rgb(&f))
    })
}

/// How many frames a video file has: as its header says, otherwise from its length
pub fn frame_count(m: &MediaRef) -> u64 {
    let run = || {
        let o = cl_media::ffprobe_command().ok()?.args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=nb_frames", "-of", "csv=p=0"]).arg(&m.path).stdin(std::process::Stdio::null()).output().ok()?;
        String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(',').parse::<u64>().ok().filter(|n| *n > 0)
    };
    run().unwrap_or_else(|| (m.duration.as_secs_f64() * m.fps.map_or(0.0, |f| f.as_f64())).round() as u64)
}

const BG: Rgb<u8> = Rgb([18, 18, 21]);
const DIM: Rgb<u8> = Rgb([130, 130, 140]);
const TEXT: Rgb<u8> = Rgb([232, 232, 236]);
const WAVE: Rgb<u8> = Rgb([92, 170, 150]);
const PAUSE: Rgb<u8> = Rgb([60, 40, 44]);
const CUT: Rgb<u8> = Rgb([255, 107, 91]);

pub struct Pen(Option<FontVec>);

impl Pen {
    pub fn new() -> Self {
        // the labels hold spoken words of any language: the system font knows more letters than Inter
        let f = cl_fonts::text::fallbacks();
        let f = f.iter().find(|f| f.name == "text:system").unwrap_or(&f[0]);
        Self(FontVec::try_from_vec(f.data.to_vec()).ok())
    }

    fn width(&self, s: &str, px: f32) -> i32 {
        let Some(f) = &self.0 else { return 0 };
        let f = f.as_scaled(PxScale::from(px));
        s.chars().map(|c| f.h_advance(f.glyph_id(c))).sum::<f32>().ceil() as i32
    }

    fn text(&self, img: &mut RgbImage, (x, y): (i32, i32), px: f32, color: Rgb<u8>, s: &str) {
        let Some(font) = &self.0 else { return };
        let f = font.as_scaled(PxScale::from(px));
        let mut at = x as f32;
        for c in s.chars() {
            let g = f.glyph_id(c);
            let glyph = g.with_scale_and_position(PxScale::from(px), ab_glyph::point(at, y as f32 + f.ascent()));
            at += f.h_advance(g);
            let Some(o) = font.outline_glyph(glyph) else { continue };
            let b = o.px_bounds();
            o.draw(|gx, gy, a| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if let Some(p) = pixel(img, px, py) {
                    for i in 0..3 {
                        p.0[i] = (p.0[i] as f32 + (color.0[i] as f32 - p.0[i] as f32) * a.clamp(0.0, 1.0)) as u8;
                    }
                }
            });
        }
    }
}

fn pixel(img: &mut RgbImage, x: i32, y: i32) -> Option<&mut Rgb<u8>> {
    (x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height()).then(|| img.get_pixel_mut(x as u32, y as u32))
}

fn fill(img: &mut RgbImage, (x0, y0): (i32, i32), (x1, y1): (i32, i32), c: Rgb<u8>) {
    for y in y0..y1 {
        for x in x0..x1 {
            if let Some(p) = pixel(img, x, y) {
                *p = c;
            }
        }
    }
}

pub struct Overview<'a> {
    pub from: Time,
    pub to: Time,
    /// Height of the pictures in the film strip
    pub strip: i32,
    /// `None`: this picture could not be made
    pub shots: &'a [(Shot, Option<RgbImage>)],
    /// Linear loudness, 100 values/s
    pub env: &'a [f32],
    pub pauses: &'a [(Time, Time)],
    pub cuts: &'a [Time],
    /// Cuts inside compound clips and on other tracks
    pub inner: &'a [Time],
    pub words: &'a [Spoken],
}

/// Film strip over the loudness curve over the words, all on one time axis
pub fn overview(o: &Overview) -> RgbImage {
    const RULER: i32 = 20;
    const WAVE_H: i32 = 84;
    const ROW: i32 = 17;
    const TIMES: i32 = 15;
    let w = MAX_W as i32;
    let span = (o.to - o.from).0.max(1) as f64;
    let x_of = |t: Time| ((t - o.from).0 as f64 / span * w as f64).round() as i32;
    // the pictures and a line with their times
    let strip = if o.shots.is_empty() { 0 } else { o.strip + TIMES };
    let rows = if o.words.is_empty() { 0 } else { 4 };
    let mut img = RgbImage::from_pixel(w as u32, (RULER + strip + WAVE_H + rows * ROW + 8) as u32, BG);
    let pen = Pen::new();
    for (s, pic) in o.shots {
        // a gap on the right, a wider one where the pictures are not all there is
        let wide = (s.x.1 - s.x.0 - if s.dense { 6 } else { 1 }).max(1) as u32;
        if let Some(pic) = pic {
            let cut = image::imageops::crop_imm(pic, pic.width().saturating_sub(wide) / 2, 0, wide.min(pic.width()), pic.height()).to_image();
            image::imageops::replace(&mut img, &cut, s.x.0 as i64 + (wide.saturating_sub(cut.width()) / 2) as i64, RULER as i64);
        }
        if s.dense {
            let x = x_of(s.at);
            fill(&mut img, (x - 1, RULER - 4), (x + 1, RULER), TEXT);
            fill(&mut img, (x - 1, RULER + o.strip), (x + 1, RULER + o.strip + 3), TEXT);
        }
        let t = s.at.as_secs_f64();
        if let Some(l) = [format!("{t:.3}"), format!("{t:.2}"), format!("{t:.1}")].iter().find(|l| pen.width(l, 12.0) + 3 <= wide as i32) {
            pen.text(&mut img, (s.x.0 + (wide as i32 - pen.width(l, 12.0)) / 2, RULER + o.strip + 1), 12.0, DIM, l);
        }
    }
    let wave_y = RULER + strip;
    for (a, b) in o.pauses {
        fill(&mut img, (x_of(*a), wave_y), (x_of(*b), wave_y + WAVE_H), PAUSE);
    }
    let peak = o.env.iter().copied().fold(0.0f32, f32::max).max(1e-4);
    for x in 0..w {
        let n = o.env.len();
        let (a, b) = ((x as usize * n) / w as usize, (((x as usize + 1) * n) / w as usize).max((x as usize * n) / w as usize + 1).min(n));
        let v = o.env.get(a..b).map_or(0.0, |v| v.iter().copied().fold(0.0f32, f32::max));
        // decibels: quiet speech stays visible (−48 dB … 0)
        let h = ((1.0 + 20.0 * (v / peak).max(1e-6).log10() / 48.0).max(0.0) * (WAVE_H - 8) as f32) as i32;
        fill(&mut img, (x, wave_y + WAVE_H - 4 - h), (x + 1, wave_y + WAVE_H - 4), WAVE);
    }
    // ruler: 6 to 16 steps with a round length
    let secs = span / 1e6;
    let step = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0].into_iter().find(|s| secs / s <= 16.0).unwrap_or(3600.0);
    let mut k = (o.from.as_secs_f64() / step).ceil() as i64;
    while k as f64 * step <= o.to.as_secs_f64() {
        let x = x_of(Time::from_secs_f64(k as f64 * step));
        fill(&mut img, (x, RULER - 5), (x + 1, RULER), DIM);
        let label = if step < 1.0 { format!("{:.1}", k as f64 * step) } else { format!("{}", (k as f64 * step) as i64) };
        pen.text(&mut img, (x + 3, 1), 14.0, DIM, &format!("{label}s"));
        k += 1;
    }
    for (cuts, color) in [(o.inner, DIM), (o.cuts, CUT)] {
        for x in cuts.iter().map(|c| x_of(*c)) {
            // through a picture that stands for several clips a line would divide what is one frame
            let through = o.shots.iter().any(|(s, _)| s.dense && s.x.0 + 1 < x && x < s.x.1 - 1);
            fill(&mut img, (x - 1, if through { wave_y } else { RULER }), (x + 1, wave_y + WAVE_H), color);
        }
    }
    // words under their time, each in the first row with room
    let mut free = [0i32; 4];
    for s in o.words {
        let x = x_of(s.from);
        if let Some(r) = free.iter().position(|f| *f <= x) {
            let y = wave_y + WAVE_H + 4 + r as i32 * ROW;
            fill(&mut img, (x, y + 2), (x + 1, y + ROW - 2), DIM);
            pen.text(&mut img, (x + 3, y), 14.0, TEXT, &s.text);
            free[r] = x + 3 + pen.width(&s.text, 14.0) + 6;
        }
    }
    img
}

/// Pictures side by side in rows, each with a caption
pub fn sheet(cells: &[(String, RgbImage)], columns: u32) -> RgbImage {
    let (cw, ch) = cells.iter().fold((16, 16), |(w, h), c| (c.1.width().max(w), c.1.height().max(h)));
    let rows = (cells.len() as u32).div_ceil(columns).max(1);
    let mut img = RgbImage::from_pixel(columns * (cw + 4), rows * (ch + 24), BG);
    let pen = Pen::new();
    for (i, (label, pic)) in cells.iter().enumerate() {
        let (x, y) = ((i as u32 % columns) * (cw + 4) + 2, (i as u32 / columns) * (ch + 24));
        pen.text(&mut img, (x as i32 + 2, y as i32 + 3), 15.0, TEXT, label);
        image::imageops::replace(&mut img, pic, x as i64, y as i64 + 22);
    }
    img
}
