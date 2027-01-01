//! How a text clip is set: which font draws which character, where lines break, where each letter
//! stands and how large the box behind the text is. The preview (egui) and the export (FFmpeg's
//! `drawtext`) both draw what [`layout`] says, so they can't drift apart. All lengths are in em:
//! times the font size they fit every zoom and every export size.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use unicode_normalization::char::is_combining_mark;

/// Height of a line at line spacing 1
pub const LINE: f32 = 1.25;

/// A font that may draw characters of a text
#[derive(Clone, Debug)]
pub struct Face {
    /// File path of a chosen font, `text:…` for the fallbacks
    pub name: String,
    pub data: &'static [u8],
    pub index: u32,
    /// Letters are drawn at this share of the font size
    pub scale: f32,
}

/// Name of the font of texts without a chosen one
pub const INTER: &str = "text:inter";

static INTER_DATA: &[u8] = include_bytes!("../../cl-app/assets/fonts/Inter-Regular.ttf");

/// What draws the characters a chosen font lacks, in this order
static FALLBACKS: LazyLock<Vec<Face>> = LazyLock::new(|| {
    let bundled = |name: &str, data, scale| Some(Face { name: name.into(), data, index: 0, scale });
    let system = |name: &str, files: &[&str]| {
        let data = files.iter().find_map(|f| font_bytes(Path::new(f)).filter(|d| parses(d, 0)))?;
        Some(Face { name: name.into(), data, index: 0, scale: 1.0 })
    };
    [
        bundled(INTER, INTER_DATA, 1.0),
        system("text:system", &["C:/Windows/Fonts/segoeui.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/System/Library/Fonts/SFNS.ttf"]),
        // macOS: SFNS has no Hebrew and Arabic
        system("text:more", &["/System/Library/Fonts/Supplemental/Arial.ttf"]),
        // the sizes egui gives them
        bundled("text:emoji", epaint_default_fonts::NOTO_EMOJI_REGULAR, 0.81),
        bundled("text:icons", epaint_default_fonts::EMOJI_ICON, 0.9),
        system("text:symbols", &["C:/Windows/Fonts/seguisym.ttf"]),
    ]
    .into_iter()
    .flatten()
    .collect()
});

pub fn fallbacks() -> &'static [Face] {
    &FALLBACKS
}

/// Content of a font file, read once.
/// shortcut: never freed, also not after the font was removed; there are few and they are small
fn font_bytes(path: &Path) -> Option<&'static [u8]> {
    type Stamp = (u64, Option<std::time::SystemTime>);
    static READ: LazyLock<Mutex<HashMap<PathBuf, (Stamp, &'static [u8])>>> = LazyLock::new(Default::default);
    let m = std::fs::metadata(path).ok()?;
    let stamp = (m.len(), m.modified().ok());
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, d)) = read.get(path).filter(|r| r.0 == stamp) {
        return Some(d);
    }
    let d: &'static [u8] = std::fs::read(path).ok()?.leak();
    read.insert(path.to_path_buf(), (stamp, d));
    Some(d)
}

fn parses(data: &[u8], index: u32) -> bool {
    rustybuzz::Face::from_slice(data, index).is_some()
}

/// The fonts for a text: the chosen one (file, index), then the fallbacks. Without a chosen one, or if
/// its file can't be read, Inter comes first.
pub fn faces(chosen: Option<&(PathBuf, u32)>) -> Vec<Face> {
    let own = chosen.and_then(|(path, index)| {
        let data = font_bytes(path).filter(|d| parses(d, *index))?;
        Some(Face { name: path.to_string_lossy().into_owned(), data, index: *index, scale: 1.0 })
    });
    own.into_iter().chain(FALLBACKS.iter().cloned()).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    /// Byte in the text
    pub at: usize,
    /// The character, or a box if no font has it
    pub ch: char,
    /// The character that looks like it does here, for drawing one by one: brackets are turned around in
    /// right-to-left text, Arabic letters joined; a space if its picture is in the one before
    pub look: char,
    /// Index into the fonts
    pub face: usize,
    /// Left edge from the left end of the line
    pub x: f32,
    pub w: f32,
    /// Where it is drawn from there (right, up): accents on their letter
    pub shift: (f32, f32),
    /// First character of its glyph; the others of a ligature and accents have no place of their own
    pub first: bool,
    /// Runs from right to left
    pub rtl: bool,
}

/// Brackets as they look in right-to-left text
fn turned(c: char) -> char {
    const PAIRS: &str = "()[]{}<>«»‹›≤≥";
    PAIRS.chars().position(|p| p == c).and_then(|i| PAIRS.chars().nth(i ^ 1)).unwrap_or(c)
}

/// Letters of one font and direction as text for `drawtext`. It turns right-to-left letters around by
/// itself, but takes every line for a left-to-right one: spaces and brackets at the ends need a
/// direction mark beside them, signs without letters are turned here. `turns`: false for an FFmpeg that
/// can't turn letters around (`cl_media::drawtext_turns`); it gets them as they stand from left to right.
pub fn drawn(run: &[Glyph], turns: bool) -> String {
    let logical = run.iter().map(|g| g.ch);
    if run.iter().all(|g| !g.rtl) {
        logical.collect()
    } else if turns && run.iter().any(|g| right_to_left(g.ch)) {
        ['\u{200F}'].into_iter().chain(logical).chain(['\u{200F}']).collect()
    } else {
        // accents stay behind their letter; the later letters of a ligature are already in its first one
        let letters: Vec<&[Glyph]> = run.chunk_by(|_, g| joins(g.ch)).collect();
        letters.into_iter().rev().flatten().filter(|g| g.look != ' ' || g.ch == ' ').map(|g| g.look).collect()
    }
}

/// Nothing to see here
pub fn blank(c: char) -> bool {
    c.is_whitespace() || invisible(c)
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub glyphs: Vec<Glyph>,
    pub width: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub lines: Vec<Line>,
    /// Widest line
    pub width: f32,
    /// Height of the first font, which sets the lines
    pub tall: f32,
    /// Per font: from the middle of a line down to its baseline
    pub baselines: Vec<f32>,
}

impl Layout {
    /// How far the letters of the first and last line reach out of the block of lines that are `pitch`
    /// em apart: the box behind the text holds them too
    pub fn over(&self, pitch: f32) -> f32 {
        ((self.tall - pitch) / 2.0).max(0.0)
    }
}

/// Do these letters need the glyph replacements of their font? Only right-to-left ones: for all others
/// they stay off in preview and export. egui draws one glyph per character, so ligatures and
/// swashes, or the arrow Inter makes of `->`, would only show in the export.
/// shortcut: Hindi, Khmer and the like come out without their joined signs, as `drawtext` always drew them
pub fn joined(mut chars: impl Iterator<Item = char>) -> bool {
    chars.any(right_to_left)
}

/// Has the font a (blank) space?
pub fn has_space(face: &Face) -> bool {
    rustybuzz::Face::from_slice(face.data, face.index).is_some_and(|f| f.glyph_index(' ').is_some_and(|g| g.0 != 0))
}

/// The font as a file for `drawtext`, which shapes by itself and always takes the first font of a
/// collection. `joined`: see [`joined`].
pub fn font_for_drawtext(face: &Face, joined: bool) -> Vec<u8> {
    let mut d = face.data.to_vec();
    let u32_at = |d: &[u8], at: usize| d.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let mut dir = 0;
    if d.starts_with(b"ttcf") {
        let Some(at) = u32_at(&d, 12 + 4 * face.index as usize) else { return d };
        d[12..16].copy_from_slice(&(at as u32).to_be_bytes());
        dir = at;
    }
    if !joined {
        // another name for the table (still in alphabetical order): shapers don't find it
        let tables = d.get(dir + 4..dir + 6).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize);
        if let Some(at) = (0..tables).map(|i| dir + 12 + i * 16).find(|at| d.get(*at..at + 4) == Some(b"GSUB")) {
            d[at..at + 4].copy_from_slice(b"GSUA");
        }
    }
    d
}

/// Space between text and the edge of its box (sideways, above and below) for a font size in pixels;
/// `k`: pixels per project pixel
pub fn box_pad(size: f32, k: f32) -> (f32, f32) {
    let b = (size * 0.25).max(4.0 * k);
    (b, b * 0.6)
}

/// Sets `text`; `wrap`: longest line in em. The results are kept: a preview asks for the same ones in
/// every frame.
pub fn layout(faces: &[Face], text: &str, wrap: Option<f32>) -> Arc<Layout> {
    type Key = (String, Option<i64>, usize, u32);
    static KEPT: LazyLock<Mutex<HashMap<Key, Arc<Layout>>>> = LazyLock::new(Default::default);
    // coarse, so that rounding at another zoom or export size never moves a line break
    let wrap = wrap.filter(|w| w.is_finite()).map(|w| (w as f64 * 1000.0).round() as i64);
    let key = (text.to_string(), wrap, faces.first().map_or(0, |f| f.data.as_ptr() as usize), faces.first().map_or(0, |f| f.index));
    if let Some(l) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return l.clone();
    }
    let l = Arc::new(Setter::new(faces).set(text, wrap.map_or(f32::INFINITY, |w| w as f32 / 1000.0)));
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if kept.len() >= 1000 {
        kept.clear();
    }
    kept.insert(key, l.clone());
    l
}

fn invisible(c: char) -> bool {
    matches!(c, '\r' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}')
}

/// Goes with the letter before: accents, and the later parts of a Korean syllable
fn joins(c: char) -> bool {
    (is_combining_mark(c) && !invisible(c)) || matches!(c, '\u{1160}'..='\u{11FF}')
}

/// Arabic letters that join the one after them
fn joins_next(c: char) -> bool {
    matches!(c, '\u{620}' | '\u{626}' | '\u{628}' | '\u{62A}'..='\u{62E}' | '\u{633}'..='\u{647}' | '\u{649}' | '\u{64A}' | '\u{678}'..='\u{687}' | '\u{69A}'..='\u{6BF}' | '\u{6C1}' | '\u{6C2}' | '\u{6CC}' | '\u{6CE}' | '\u{6D0}' | '\u{6D1}')
}

fn right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}')
}

fn cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{20000}'..='\u{2FA1F}')
}

/// May a line start with this after a Chinese or Japanese character?
fn may_start(c: char) -> bool {
    !")]｝〕〉》」』】〙〗〟'\"｠»ヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖ々〻‐゠–〜?!‼⁇⁈⁉・、:;,。.".contains(c)
}

/// Parts of a line in the order they stand from left to right, and whether each runs right to left
fn directions(line: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    if !line.chars().any(right_to_left) {
        return vec![(0..line.len(), false)];
    }
    let info = unicode_bidi::BidiInfo::new(line, None);
    let mut v = Vec::new();
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        v.extend(runs.into_iter().map(|r| (r.clone(), levels[r.start].is_rtl())));
    }
    v
}

struct Setter<'a> {
    faces: &'a [Face],
    parsed: Vec<Option<rustybuzz::Face<'static>>>,
}

impl<'a> Setter<'a> {
    fn new(faces: &'a [Face]) -> Self {
        Self { faces, parsed: faces.iter().map(|f| rustybuzz::Face::from_slice(f.data, f.index)).collect() }
    }

    fn has(&self, face: usize, c: char) -> bool {
        // egui leaves these out of its icon font too: they look like other letters there
        !(self.faces[face].name == "text:icons" && ('Ｓ'..='Ｙ').contains(&c)) && self.parsed[face].as_ref().is_some_and(|f| f.glyph_index(c).is_some_and(|g| g.0 != 0))
    }

    fn first_with(&self, c: char) -> Option<usize> {
        (0..self.faces.len()).find(|f| self.has(*f, c))
    }

    fn set(&self, text: &str, wrap: f32) -> Layout {
        let mut lines = Vec::new();
        let mut start = 0;
        for para in text.split('\n') {
            let mut glyphs = self.pick(para, start);
            start += para.len() + 1;
            self.shape(&mut glyphs);
            for r in breaks(&glyphs, wrap) {
                let mut line = glyphs[r].to_vec();
                let width = self.shape(&mut line);
                lines.push(Line { glyphs: line, width });
            }
        }
        let width = lines.iter().map(|l| l.width).fold(0.0, f32::max);
        let (tall, baselines) = self.heights();
        Layout { lines, width, tall, baselines }
    }

    /// Which font draws which character
    fn pick(&self, para: &str, start: usize) -> Vec<Glyph> {
        let glyph = |at: usize, ch, face| Glyph { at: start + at, ch, look: ch, face, x: 0.0, w: 0.0, shift: (0.0, 0.0), first: true, rtl: false };
        // right-to-left letters join: one font for all of them, and for whatever else it has
        let rtl: Vec<char> = para.chars().filter(|c| right_to_left(*c)).collect();
        let main = (!rtl.is_empty()).then(|| (0..self.faces.len()).find(|f| rtl.iter().all(|c| self.has(*f, *c)))).flatten();
        let find = |c: char| main.filter(|f| self.has(*f, c)).or_else(|| self.first_with(c));
        let mut v = Vec::new();
        let mut chars = para.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            match c {
                '\t' => v.extend([glyph(at, ' ', find(' ').unwrap_or(0)); 4]),
                // joiners say how letters connect
                '\u{200C}' | '\u{200D}' if main.is_some_and(|m| v.last().is_some_and(|g: &Glyph| g.face == m)) => v.push(glyph(at, c, main.unwrap_or(0))),
                c if invisible(c) => {}
                c => {
                    let mut letter = vec![(at, c)];
                    while let Some(m) = chars.next_if(|(_, m)| joins(*m)) {
                        letter.push(m);
                    }
                    // a letter with accents of its own: in the first font that has all of it
                    if letter.len() > 1 && !right_to_left(c) {
                        if let Some((f, l)) = (0..self.faces.len()).find_map(|f| Some((f, self.compose(f, &letter)?))) {
                            v.extend(l.into_iter().map(|(at, c)| glyph(at, c, f)));
                            continue;
                        }
                    }
                    for (at, c) in letter {
                        let (c, f) = match find(c) {
                            Some(f) => (c, f),
                            None => ['◻', '?'].into_iter().find_map(|c| Some((c, self.first_with(c)?))).unwrap_or((c, 0)),
                        };
                        v.push(glyph(at, c, f));
                    }
                }
            }
        }
        v
    }

    /// A letter and its accents, put together as far as `face` has them; `None` if it lacks one
    fn compose(&self, face: usize, letter: &[(usize, char)]) -> Option<Vec<(usize, char)>> {
        let mut v = vec![letter[0]];
        for (at, mark) in &letter[1..] {
            match unicode_normalization::char::compose(v[0].1, *mark).filter(|c| self.has(face, *c)) {
                Some(c) => v[0].1 = c,
                None => v.push((*at, *mark)),
            }
        }
        v.iter().all(|(_, c)| self.has(face, *c)).then_some(v)
    }

    /// Places the letters of a line (with kerning, like `drawtext`) and returns its width
    fn shape(&self, line: &mut [Glyph]) -> f32 {
        let mut starts = Vec::with_capacity(line.len());
        let mut s = String::new();
        for g in line.iter() {
            starts.push(s.len());
            s.push(g.ch);
        }
        let index = |at: usize| starts.partition_point(|s| *s < at);
        let mut x = 0.0;
        // parts in one direction, from left to right: numbers and Latin words in an Arabic line run
        // the other way
        for (part, rtl) in directions(&s) {
            let part = &mut line[index(part.start)..index(part.end)];
            part.iter_mut().for_each(|g| g.rtl = rtl);
            let mut runs: Vec<&mut [Glyph]> = part.chunk_by_mut(|a, b| a.face == b.face).collect();
            if rtl {
                runs.reverse();
            }
            for run in runs {
                x = self.shape_run(run, x);
            }
        }
        x
    }

    /// Letters of one font and direction from `x` on; returns where they end
    fn shape_run(&self, run: &mut [Glyph], mut x: f32) -> f32 {
        let (face, rtl) = (run[0].face, run[0].rtl);
        let Some(f) = &self.parsed[face] else { return x };
        let em = self.faces[face].scale / f.units_per_em() as f32;
        let mut buf = rustybuzz::UnicodeBuffer::new();
        for (i, g) in run.iter_mut().enumerate() {
            buf.add(g.ch, i as u32);
            (g.x, g.w, g.shift, g.first) = (x, 0.0, (0.0, 0.0), false);
            g.look = if rtl { turned(g.ch) } else { g.ch };
        }
        buf.set_cluster_level(rustybuzz::BufferClusterLevel::Characters);
        buf.set_direction(if rtl { rustybuzz::Direction::RightToLeft } else { rustybuzz::Direction::LeftToRight });
        let join = joined(run.iter().map(|g| g.ch));
        if !join {
            // `drawtext` shapes everything as Latin: the rules of other scripts give other widths
            buf.set_script(rustybuzz::script::LATIN);
        }
        buf.guess_segment_properties();
        let off = [b"ccmp", b"locl", b"rlig", b"calt", b"clig", b"liga", b"rclt", b"rvrn"].map(|t| rustybuzz::Feature::new(rustybuzz::ttf_parser::Tag::from_bytes(t), 0, ..));
        let out = rustybuzz::shape(f, if join { &[] } else { &off }, buf);
        for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
            let g = &mut run[info.cluster as usize];
            if !g.first {
                // `drawtext` moves marks sideways only. Arabic vowels it misplaces altogether: the
                // preview shows those where they belong.
                let up = if join { pos.y_offset as f32 * em } else { 0.0 };
                (g.x, g.shift, g.first) = (x, (pos.x_offset as f32 * em, up), true);
                let same = |c: &char| f.glyph_index(*c).is_some_and(|id| id.0 as u32 == info.glyph_id);
                if join && !same(&g.look) {
                    // Unicode has the joined forms as characters too: the one with this picture
                    g.look = ('\u{FB1D}'..='\u{FDFF}').chain('\u{FE70}'..='\u{FEFC}').find(same).unwrap_or(g.look);
                }
            }
            let w = pos.x_advance as f32 * em;
            g.w += w;
            x += w;
        }
        if join {
            self.lam_alef(face, run);
        }
        // the letters of a ligature share its place
        for group in run.chunk_by_mut(|_, b| !b.first) {
            let (n, x, w) = (group.len(), group[0].x, group[0].w / group.len() as f32);
            for (i, g) in group.iter_mut().enumerate() {
                (g.x, g.w) = (x + if rtl { n - 1 - i } else { i } as f32 * w, w);
                if i > 0 {
                    g.look = ' ';
                } else if rtl {
                    // its picture begins at the left end of all of them
                    g.shift.0 -= (n - 1) as f32 * w;
                }
            }
        }
        for g in run.iter_mut().skip(1).filter(|g| joins(g.ch)) {
            g.first = false;
        }
        x
    }

    /// Some fonts (Segoe UI) set lam and alef as two halves that are no characters: the one for both then
    fn lam_alef(&self, face: usize, run: &mut [Glyph]) {
        for i in 1..run.len() {
            // vowel marks may stand between them
            let Some(lam) = run[..i].iter().rposition(|g| !is_combining_mark(g.ch)) else { continue };
            let both = match (run[lam].ch, run[i].ch) {
                ('\u{644}', '\u{622}') => 0xFEF5,
                ('\u{644}', '\u{623}') => 0xFEF7,
                ('\u{644}', '\u{625}') => 0xFEF9,
                ('\u{644}', '\u{627}') => 0xFEFB,
                _ => continue,
            };
            // joined to the letter before: the next form
            let before = run[..lam].iter().rev().map(|g| g.ch).find(|c| !is_combining_mark(*c));
            let c = char::from_u32(both + before.is_some_and(joins_next) as u32).filter(|c| self.has(face, *c));
            if let Some(c) = c.filter(|_| run[i].first && run[lam].look == run[lam].ch) {
                run[lam].look = c;
                // alef is the left one
                run[lam].x = run[i].x;
                run[lam].w += run[i].w;
                run[i].first = false;
            }
        }
    }

    /// Height of the first font; per font, how far below the middle of a line its baseline is: each is
    /// centered with its ascent and descent
    fn heights(&self) -> (f32, Vec<f32>) {
        let of = |f: &Option<rustybuzz::Face>| {
            f.as_ref().map_or((0.9, 0.25), |f| {
                let k = 1.0 / f.units_per_em() as f32;
                (f.ascender() as f32 * k, -f.descender() as f32 * k)
            })
        };
        let tall = self.parsed.first().map_or(1.0, |f| of(f).0 + of(f).1);
        (tall, self.parsed.iter().zip(self.faces).map(|(f, face)| (of(f).0 - of(f).1) / 2.0 * face.scale).collect())
    }
}

/// Lines of a paragraph: after a space if there is one, otherwise after a hyphen, a punctuation mark
/// or, in a word longer than the line, anywhere. The spaces at a break belong to no line.
fn breaks(g: &[Glyph], wrap: f32) -> Vec<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    // best place so far: (how good, last character of the line)
    let mut best: [Option<usize>; 3] = [None; 3];
    let mut width = 0.0;
    for i in 0..g.len() {
        let space = g[i].ch.is_whitespace() && g[i].ch != '\u{A0}';
        width += g[i].w;
        while !space && i > start && width > wrap {
            // only where a glyph starts
            let anywhere = (start + 1..=i).rev().find(|k| g[*k].first).map(|k| k - 1);
            let Some(k) = best.iter().flatten().next().copied().or(anywhere) else { break };
            let end = (start..=k).rev().find(|e| !g[*e].ch.is_whitespace()).map_or(start, |e| e + 1);
            lines.push(start..end);
            start = k + 1;
            width = g[start..=i].iter().map(|g| g.w).sum();
            best = best.map(|b| b.filter(|b| *b >= start));
        }
        let next = g.get(i + 1).map(|g| g.ch);
        let c = g[i].ch;
        if space || (cjk(c) && next.is_none_or(may_start)) || (!c.is_ascii_punctuation() && next.is_some_and(cjk) && !cjk(c)) {
            best[0] = Some(i);
        } else if c == '-' {
            best[1] = Some(i);
        } else if c.is_ascii_punctuation() {
            best[2] = Some(i);
        }
    }
    lines.push(start..g.len());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str, wrap: f32) -> Vec<String> {
        layout(&faces(None), text, Some(wrap)).lines.iter().map(|l| l.glyphs.iter().map(|g| g.ch).collect()).collect()
    }

    #[test]
    fn lines_break_at_the_best_place() {
        assert_eq!(lines("one two three", 4.0), ["one two", "three"]);
        assert_eq!(lines("one\n\ntwo", 4.0), ["one", "", "two"]);
        // the space that no longer fits does not take its word along
        let w = layout(&faces(None), "one two", None).width;
        assert_eq!(lines("one two three", w + 0.01), ["one two", "three"]);
        assert_eq!(lines("super-long", 3.5), ["super-", "long"]);
        // a word longer than the line breaks inside, nothing gets lost
        let l = lines("Donaudampfschiff", 3.0);
        assert!(l.len() > 2 && l.concat() == "Donaudampfschiff", "{l:?}");
        // narrower than a letter: one letter per line, no endless loop
        assert_eq!(lines("abc", 0.01), ["a", "b", "c"]);
        // several spaces in a line stay
        assert_eq!(lines("D  E", 99.0), ["D  E"]);
        assert_eq!(lines("", 1.0), [""]);
    }

    #[test]
    fn inter_comes_first_and_others_fill_its_gaps() {
        let f = faces(None);
        assert_eq!(f[0].name, INTER);
        // a rocket: the system font of Linux has faces like 😀 itself
        let l = layout(&f, "a🚀\u{FE0F}b", None);
        let g = &l.lines[0].glyphs;
        assert_eq!(g.iter().map(|g| f[g.face].name.as_str()).collect::<Vec<_>>(), [INTER, "text:emoji", INTER]);
        assert_eq!(g.iter().map(|g| g.at).collect::<Vec<_>>(), [0, 1, 8]);
        assert!(g.windows(2).all(|w| (w[0].x + w[0].w - w[1].x).abs() < 1e-4) && l.width > g[2].x);
        // no font has it: the same box for preview and export
        assert_eq!(layout(&f, "\u{10FFFD}", None).lines[0].glyphs[0].ch, '◻');
    }

    #[test]
    fn letters_are_kerned_and_not_replaced() {
        let w = |t: &str| layout(&faces(None), t, None).width;
        assert!(w("AV") < w("A") + w("V") - 0.01);
        // three letters, three glyphs
        let l = layout(&faces(None), "3x4 ->", None);
        assert!(l.lines[0].glyphs.iter().all(|g| g.first));
        // the file for the export gives the same glyphs without switches
        let ids = |d: &[u8]| {
            let mut b = rustybuzz::UnicodeBuffer::new();
            b.push_str("->");
            rustybuzz::shape(&rustybuzz::Face::from_slice(d, 0).unwrap(), &[], b).glyph_infos().iter().map(|g| g.glyph_id).collect::<Vec<_>>()
        };
        let inter = &faces(None)[0];
        assert_eq!(font_for_drawtext(inter, true), INTER_DATA);
        assert_ne!(ids(INTER_DATA), ids(&font_for_drawtext(inter, false)), "Inter no longer replaces");
        assert!(joined("a عام".chars()) && !joined("नमस्ते Ωμέγα -> 漢字 😀".chars()));
    }

    /// `drawtext` can't choose a font of a collection: the wanted one is put first
    #[test]
    fn the_wanted_font_of_a_collection_comes_first() {
        let n = INTER_DATA.len();
        // two directories in one file: the second is Inter's, moved behind the header
        let tables = u16::from_be_bytes([INTER_DATA[4], INTER_DATA[5]]) as usize;
        let mut d = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
        d.extend([0, 0, 0, 0]);
        d.extend(20u32.to_be_bytes());
        d.extend(&INTER_DATA[..12 + tables * 16]);
        let shift = d.len() as u32;
        for i in 0..tables {
            let at = 20 + 12 + i * 16 + 8;
            let o = u32::from_be_bytes(d[at..at + 4].try_into().unwrap()) + shift;
            d[at..at + 4].copy_from_slice(&o.to_be_bytes());
        }
        d.extend(INTER_DATA);
        assert!(d.len() > n);
        let face = Face { name: "x.ttc".into(), data: d.leak(), index: 1, scale: 1.0 };
        assert!(!parses(face.data, 0) && parses(face.data, 1));
        let out = font_for_drawtext(&face, false);
        let f = rustybuzz::Face::from_slice(&out, 0).unwrap();
        assert!(f.glyph_index('A').is_some() && f.tables().gsub.is_none());
    }

    /// Words of a right-to-left text stay in one font, also around spaces and digits
    #[test]
    fn right_to_left_text_is_one_piece() {
        let f = faces(None);
        let l = layout(&f, "عام 2026 كان", None);
        let g = &l.lines[0].glyphs;
        if f[g[0].face].name != "text:system" {
            eprintln!("skipped (no system font with Arabic)");
            return;
        }
        assert!(g.iter().all(|x| x.face == g[0].face));
        assert!(g[0].x > g[g.len() - 1].x, "the first word stands on the right");
        // the number between them reads from left to right
        assert!(g[4..8].iter().map(|x| x.ch).eq("2026".chars()) && g[4..8].windows(2).all(|w| w[0].x < w[1].x), "{g:?}");
        // a line that begins with Latin letters: those stay on the left
        let l = layout(&f, "abc عام", None);
        let g = &l.lines[0].glyphs;
        assert!(g[0].x < g[2].x && g[2].x < g[6].x && g[6].x < g[4].x, "{g:?}");
    }

    /// Letters of a line from left to right
    fn seen(faces: &[Face], text: &str) -> String {
        let l = layout(faces, text, None);
        let mut g: Vec<Glyph> = l.lines[0].glyphs.clone();
        g.sort_by(|a, b| a.x.total_cmp(&b.x));
        g.iter().map(|g| g.ch).collect()
    }

    /// Bug: parts in different fonts always stood from left to right, so an emoji in a Hebrew or
    /// Arabic line turned the order of the words around
    #[test]
    fn an_emoji_keeps_the_order_of_a_right_to_left_line() {
        let f = faces(None);
        if !f.iter().any(|f| rustybuzz::Face::from_slice(f.data, f.index).is_some_and(|f| f.glyph_index('ש').is_some() && f.glyph_index('م').is_some())) {
            eprintln!("skipped (no system font with Hebrew and Arabic)");
            return;
        }
        assert_eq!(seen(&f, "שלום 😀 עולם טוב"), "שלום 😀 עולם טוב".chars().rev().collect::<String>());
        let rev = |t: &str| t.chars().rev().collect::<String>();
        assert_eq!(seen(&f, "مرحبا ✔ بالعالم 2026"), format!("2026{}", rev("مرحبا ✔ بالعالم ")));
        assert_eq!(seen(&f, "שלום 😀 abc טוב"), format!("{}abc{}", rev(" טוב"), rev("שלום 😀 ")));
        // begins with Latin letters: from left to right, with the Hebrew words turned
        assert_eq!(seen(&f, "abc 😀 שלום עולם"), format!("abc 😀 {}", rev("שלום עולם")));
        // no gaps and no overlaps
        for t in ["שלום 😀 עולם טוב", "مرحبا ✔ بالعالم 2026"] {
            let l = layout(&f, t, None);
            let mut g = l.lines[0].glyphs.clone();
            g.sort_by(|a, b| a.x.total_cmp(&b.x));
            assert!(g.windows(2).all(|w| (w[0].x + w[0].w - w[1].x).abs() < 1e-3), "{t}");
        }
    }

    /// Bug: an accent written on its own (as macOS does in file names) came from another font than its letter
    #[test]
    fn accents_stay_in_the_font_of_their_letter() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../cl-app/assets/fonts/LuckiestGuy-Regular.ttf");
        let f = faces(Some(&(p, 0)));
        let l = layout(&f, "Cafe\u{301} scho\u{308}n", None);
        assert!(l.lines[0].glyphs.iter().all(|g| g.face == 0), "{:?}", l.lines[0].glyphs);
        assert!((l.width - layout(&f, "Café schön", None).width).abs() < 1e-4);
        // no such letter in the font: letter and accent together from the same other one
        let g = &layout(&f, "x\u{323}", None).lines[0].glyphs;
        assert!(g.iter().all(|x| x.face == g[0].face && (x.x - g[0].x) < x.w.max(g[0].w) + 0.01), "{g:?}");
    }

    /// An FFmpeg without FriBidi (macOS) draws what it gets from left to right: Hebrew came out mirrored
    #[test]
    fn right_to_left_text_is_turned_here_if_ffmpeg_cannot() {
        let run = |t: &str| {
            let g = |(at, ch)| Glyph { at, ch, look: turned(ch), face: 0, x: 0.0, w: 0.0, shift: (0.0, 0.0), first: true, rtl: true };
            t.char_indices().map(g).collect::<Vec<_>>()
        };
        assert_eq!(drawn(&run("(אב) ג"), true), "\u{200F}(אב) ג\u{200F}");
        assert_eq!(drawn(&run("(אב) ג"), false).chars().collect::<Vec<_>>(), ['ג', ' ', '(', 'ב', 'א', ')']);
        // the point stays behind its letter, the second half of a ligature is left out
        let mut l = run("א\u{5B8}ב\u{5D2}");
        l[3].look = ' ';
        assert_eq!(drawn(&l, false).chars().collect::<Vec<_>>(), ['ב', 'א', '\u{5B8}']);
    }

    /// Arabic letters drawn one by one look joined, a ligature is drawn once
    #[test]
    fn arabic_letters_have_their_joined_forms() {
        let f = faces(None);
        let l = layout(&f, "بيت لا سلا", None);
        let g = &l.lines[0].glyphs;
        if f[g[0].face].name != "text:system" {
            eprintln!("skipped (no system font with Arabic)");
            return;
        }
        // beh at the start, yeh in the middle, teh at the end; lam-alef
        assert_eq!(g.iter().map(|g| g.look).collect::<Vec<_>>(), ['\u{FE91}', '\u{FEF4}', '\u{FE96}', ' ', '\u{FEFB}', ' ', ' ', '\u{FEB3}', '\u{FEFC}', ' ']);
        assert!((g[4].x + g[4].shift.0 - g[5].x).abs() < 1e-4);
        // a vowel mark between lam and alef
        let l = layout(&f, "سلَا", None);
        let g = &l.lines[0].glyphs;
        assert_eq!(g.iter().map(|g| g.look).collect::<Vec<_>>(), ['\u{FEB3}', '\u{FEFC}', '\u{64E}', ' ']);
        assert!((g[1].x + g[1].shift.0).abs() < 1e-4 && (g[1].w - g[0].x).abs() < 1e-4, "{g:?}");
    }

    /// Bug: Arial has letters with their points as one glyph; the points were missing in the preview.
    /// Not compared with the export: `drawtext` misplaces points and vowel marks.
    #[test]
    fn hebrew_points_are_drawn() {
        let p = Path::new("C:/Windows/Fonts/arial.ttf");
        if !p.is_file() {
            assert!(!cfg!(windows), "Arial is missing");
            eprintln!("skipped (no Arial)");
            return;
        }
        let l = layout(&faces(Some(&(p.into(), 0))), "שָׁלוֹם", None);
        let looks: Vec<char> = l.lines[0].glyphs.iter().map(|g| g.look).filter(|c| *c != ' ').collect();
        // shin with its dot, qamats, lamed, vav with holam, mem
        assert_eq!(looks, ['\u{FB2A}', '\u{5B8}', '\u{5DC}', '\u{FB4B}', '\u{5DD}']);
    }

    /// Lines are centered with ascent and descent of the font (as in the export up to 0.31.0), however
    /// far apart they are
    #[test]
    fn tall_fonts_are_centered() {
        for (file, tall) in [("Pacifico-Regular.ttf", true), ("Anton-Regular.ttf", true), ("Inter-Regular.ttf", false)] {
            let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../cl-app/assets/fonts").join(file);
            let d = std::fs::read(&p).unwrap();
            let f = rustybuzz::Face::from_slice(&d, 0).unwrap();
            let k = 1.0 / f.units_per_em() as f32;
            let (asc, desc) = (f.ascender() as f32 * k, -f.descender() as f32 * k);
            let l = layout(&faces(Some(&(p, 0))), "gj", None);
            assert!((l.baselines[0] + (asc + desc) / 2.0 - asc).abs() < 1e-4 && (l.tall - asc - desc).abs() < 1e-4);
            assert_eq!(l.over(LINE) > 0.0, tall, "{file}");
            assert_eq!(l.over(2.0 * LINE), 0.0);
        }
    }

    /// A word that fits on a line of its own moves down whole
    #[test]
    fn only_words_wider_than_a_line_break_inside() {
        let w = layout(&faces(None), "www.elapse-studio.com", None).width;
        assert_eq!(lines("Mehr auf www.elapse-studio.com", w + 0.01), ["Mehr auf", "www.elapse-studio.com"]);
        assert_eq!(lines("Mehr auf www.elapse-studio.com hier", w - 0.5), ["Mehr auf", "www.elapse-", "studio.com hier"]);
        assert_eq!(lines("Ein gut-gemeinter Satz", layout(&faces(None), "Ein gut-gemein", None).width), ["Ein", "gut-gemeinter", "Satz"]);
    }

    #[test]
    fn an_unreadable_font_gives_way_to_inter() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.ttf");
        std::fs::write(&p, b"no font").unwrap();
        assert_eq!(faces(Some(&(p, 0)))[0].name, INTER);
        assert_eq!(faces(Some(&(d.path().join("gone.ttf"), 0)))[0].name, INTER);
    }
}
