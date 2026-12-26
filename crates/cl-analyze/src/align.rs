//! Exact word times: the words are known (from the speech recognition), a small CTC model finds where
//! each of them lies in the sound. Parakeet itself only knows steps of 80 ms.
//!
//! Measured on 70 German sentences (FLEURS) against an independent alignment: start of a word off by
//! 50 ms (median) and 190 ms (90 %) before, 15 ms and 55 ms after.

use std::path::Path;

use ort::value::Tensor;

use crate::asr::Word;
use crate::{session, Models};

pub const MODEL_DIR: &str = "word-timing";
const SR: usize = 16_000;
/// Seconds per output step
const STEP: f64 = 0.02;
/// The model reacts this much after the sound of a word begins
const LAG: f64 = 0.015;
/// Farther away from the recognizer's time than this is a mistake of the alignment
const MAX_MOVE: f64 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    De,
    En,
}

impl Lang {
    pub fn file(self) -> &'static str {
        match self {
            Lang::De => "de.onnx",
            Lang::En => "en.onnx",
        }
    }
    fn blank(self) -> usize {
        match self {
            Lang::De => 32,
            Lang::En => 0,
        }
    }
    /// Output between two words
    fn gap(self) -> usize {
        match self {
            Lang::De => 0,
            Lang::En => 4,
        }
    }
    fn letter(self, c: char) -> Option<usize> {
        match self {
            Lang::De => match c {
                'a'..='z' => Some(c as usize - 'a' as usize + 1),
                'ß' => Some(27),
                'ä' => Some(28),
                'ö' => Some(29),
                'ü' => Some(30),
                _ => None,
            },
            // order of the model's vocabulary
            Lang::En => "etaonihsrdlumwcfgypbvk'xjqz".chars().position(|x| x == c).map(|i| i + 5),
        }
    }
}

/// Language of a text if it is one of those with a model. By small words, which every sentence has.
pub fn language(words: &[Word]) -> Option<Lang> {
    const DE: &[&str] = &["der", "die", "das", "und", "ist", "nicht", "ich", "wir", "sie", "es", "ein", "eine", "zu", "mit", "auf", "von", "den", "dem", "auch", "aber", "ja", "wie", "dann", "noch", "sich", "hat", "sind", "du", "im", "für"];
    const EN: &[&str] = &["the", "and", "is", "not", "you", "we", "it", "to", "of", "with", "that", "this", "i", "are", "have", "but", "for", "be", "they", "my", "your", "what", "so", "do", "on", "it's", "a", "just", "at", "he"];
    let count = |l: &[&str]| words.iter().filter(|w| l.contains(&w.text.to_lowercase().trim_matches(|c: char| !c.is_alphanumeric()))).count();
    let (de, en) = (count(DE), count(EN));
    let n = de.max(en);
    // „die“, „so“, „was“ exist in both: one language has to be clearly ahead
    (n * 12 >= words.len() && n > 0 && de.min(en) * 2 <= n).then_some(if de > en { Lang::De } else { Lang::En })
}

pub struct Aligner {
    session: ort::session::Session,
    lang: Lang,
}

impl Aligner {
    /// `None` if the model for this language is not installed
    pub fn load(models: &Models, lang: Lang) -> Option<Result<Self, String>> {
        let f = models.word_timing()?.join(lang.file());
        Some(session(models, Path::new(&f)).map(|session| Self { session, lang }))
    }

    /// Put `words` (times in seconds of `wave`, 16 kHz) where they are in the sound.
    /// Words the model cannot place keep their times.
    pub fn refine(&mut self, wave: &[f32], words: &mut [Word]) -> Result<(), String> {
        if words.is_empty() || wave.len() < SR / 2 {
            return Ok(());
        }
        let e = |e: ort::Error| e.to_string();
        let n = wave.len() as f32;
        let mean = wave.iter().sum::<f32>() / n;
        let dev = (wave.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n + 1e-7).sqrt();
        let x: Vec<f32> = wave.iter().map(|v| (v - mean) / dev).collect();
        let x = Tensor::from_array(([1usize, x.len()], x)).map_err(e)?;
        let out = self.session.run(ort::inputs!["input_values" => x]).map_err(e)?;
        let (s, logits) = out[0].try_extract_tensor::<f32>().map_err(e)?;
        let (steps, v) = (s[1] as usize, s[2] as usize);
        let probs = Probs::new(logits, steps, v, self.lang);
        let mut toks = Vec::new();
        let mut owner = Vec::new();
        for (i, w) in words.iter().enumerate() {
            if i > 0 {
                toks.push(Tok::Out(self.lang.gap()));
                owner.push(None);
            }
            let before = toks.len();
            toks.extend(w.text.to_lowercase().chars().filter_map(|c| self.lang.letter(c)).map(Tok::Out));
            // „2026“: spoken, but not in these letters
            if w.text.chars().any(|c| c.is_ascii_digit()) || toks.len() == before {
                toks.truncate(before);
                toks.push(Tok::Any);
            }
            owner.resize(toks.len(), Some(i));
        }
        let Some(places) = viterbi(&probs, &toks) else { return Ok(()) };
        let mut found: Vec<Option<(usize, usize)>> = vec![None; words.len()];
        for (o, (a, b)) in owner.iter().zip(places) {
            if let Some(i) = o {
                let f = found[*i].get_or_insert((a, b));
                f.1 = b;
            }
        }
        for (w, f) in words.iter_mut().zip(found) {
            let Some((a, b)) = f else { continue };
            let (a, b) = ((a as f64 * STEP - LAG).max(0.0), (b + 1) as f64 * STEP);
            if (a - w.start).abs() < MAX_MOVE && (b - w.end).abs() < MAX_MOVE {
                (w.start, w.end) = (a, b);
            }
        }
        order(words);
        edges(wave, words);
        Ok(())
    }
}

/// Times never run backwards, even where a word kept its old ones
fn order(words: &mut [Word]) {
    for i in 1..words.len() {
        let (l, r) = words.split_at_mut(i);
        let (p, w) = (&mut l[i - 1], &mut r[0]);
        w.start = w.start.max(p.start);
        if p.end > w.start {
            p.end = w.start.max(p.start + 0.01);
            w.start = w.start.max(p.end);
        }
        w.end = w.end.max(w.start + 0.01);
    }
}

/// Where a recording is loud and where it is quiet
pub(crate) struct Level {
    env: Vec<f32>,
    limit: f32,
}

impl Level {
    const RATE: f64 = 200.0;

    /// `None`: music or noise throughout, no pause to see
    pub(crate) fn new(wave: &[f32]) -> Option<Self> {
        const HOP: usize = SR / 200;
        let env: Vec<f32> = (0..wave.len() / HOP)
            .map(|i| {
                let s = &wave[(i * HOP).saturating_sub(HOP / 2)..((i + 1) * HOP + HOP / 2).min(wave.len())];
                crate::audio::db((s.iter().map(|v| v * v).sum::<f32>() / s.len().max(1) as f32).sqrt())
            })
            .collect();
        let mut sorted = env.clone();
        sorted.sort_by(f32::total_cmp);
        let pick = |q: f64| sorted.get(((sorted.len() - 1) as f64 * q) as usize).copied().unwrap_or(-120.0);
        if env.is_empty() {
            return None;
        }
        let (low, high) = (pick(0.05).max(-90.0), pick(0.95));
        (high - low >= 12.0).then(|| Self { env, limit: low + (high - low) * 0.25 })
    }

    /// Quiet stretches of at least `min` s inside `a`..`b` (s)
    pub(crate) fn quiet(&self, a: f64, b: f64, min: f64) -> Vec<(f64, f64)> {
        let at = |t: f64| ((t.max(0.0) * Self::RATE) as usize).min(self.env.len());
        let (a, b, min) = (at(a), at(b), (min * Self::RATE).round() as usize);
        let mut out = Vec::new();
        let mut from = None;
        for i in a..=b {
            match (i < b && self.env[i] < self.limit, from) {
                (true, None) => from = Some(i),
                (false, Some(f)) => {
                    if i - f >= min {
                        out.push((f as f64 / Self::RATE, i as f64 / Self::RATE));
                    }
                    from = None;
                }
                _ => {}
            }
        }
        out
    }

    /// Loud stretches of at least `min` s inside `a`..`b`; pauses under `join` s do not divide them
    fn loud(&self, a: f64, b: f64, join: f64, min: f64) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        let mut from = a;
        for (x, y) in self.quiet(a, b, join).into_iter().chain([(b, b)]) {
            if x - from >= min {
                out.push((from, x));
            }
            from = y;
        }
        out
    }
}

/// Longest time a word like this takes when spoken
fn longest(text: &str) -> f64 {
    0.6 + 0.12 * text.chars().count() as f64
}

/// The recognizer often notices the last word before a pause only after it. Such a word goes back to
/// the sound in front of the pause that no other word has. Never the first word: before it there is
/// only the click or breath a recording begins with.
pub(crate) fn settle(level: &Level, words: &mut [Word]) {
    for i in 1..words.len() {
        let from = words[i - 1].end;
        let w = &words[i];
        let quiet: f64 = level.quiet(w.start, w.end, 0.03).iter().map(|q| q.1 - q.0).sum();
        if quiet * 2.0 < w.end - w.start && w.end - w.start <= longest(&w.text) {
            continue;
        }
        // the first pause after the previous word, not one right behind it
        let pause = level.quiet(from, w.end, 0.2).into_iter().find(|q| q.0 - from >= 0.1);
        if let Some((end, _)) = pause.filter(|q| q.0 - from <= longest(&w.text)) {
            let start = level.quiet(from, end, 0.03).first().filter(|q| q.0 - from < 0.03).map_or(from, |q| q.1);
            (words[i].start, words[i].end) = (start, end);
        }
    }
}

/// Sound without a word, long enough for a few of them: speech the recognizer left out, or no speech
pub(crate) fn holes(level: &Level, words: &[Word], total: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for i in 0..=words.len() {
        let a = if i == 0 { 0.0 } else { words[i - 1].end };
        let b = words.get(i).map_or(total, |w| w.start);
        out.extend(level.loud(a, b, 0.4, 1.2));
    }
    out
}

/// At a pause the loudness knows better than the model: letters are found in the middle of their
/// sound, so a word would lose its last 50–100 ms.
fn edges(wave: &[f32], words: &mut [Word]) {
    let Some(level) = Level::new(wave) else { return };
    let quiet = |a: f64, b: f64| level.quiet(a, b, 0.08);
    let total = wave.len() as f64 / SR as f64;
    for i in 0..=words.len() {
        let from = if i == 0 { 0.0 } else { (words[i - 1].start + words[i - 1].end) / 2.0 };
        let to = if i == words.len() { total } else { (words[i].start + words[i].end) / 2.0 };
        let q = quiet(from, to);
        let (Some(first), Some(last)) = (q.first(), q.last()) else { continue };
        if i > 0 {
            let w = &mut words[i - 1];
            // farther away it is something else, e.g. a breath
            if first.0 - w.end < 0.35 && first.0 > w.start + 0.03 {
                w.end = first.0;
            }
        }
        if i < words.len() {
            let w = &mut words[i];
            if w.start - last.1 < 0.25 && last.1 < w.end - 0.03 {
                w.start = last.1;
            }
        }
    }
    order(words);
}

#[derive(Clone, Copy, PartialEq)]
enum Tok {
    Out(usize),
    /// Any speech
    Any,
}

struct Probs {
    log: Vec<f32>,
    any: Vec<f32>,
    v: usize,
    steps: usize,
    blank: usize,
}

impl Probs {
    fn new(logits: &[f32], steps: usize, v: usize, lang: Lang) -> Self {
        let mut log = Vec::with_capacity(steps * v);
        let mut any = Vec::with_capacity(steps);
        for r in logits.chunks_exact(v).take(steps) {
            let m = r.iter().copied().fold(f32::MIN, f32::max);
            let sum = r.iter().map(|x| (x - m).exp()).sum::<f32>().ln() + m;
            log.extend(r.iter().map(|x| x - sum));
            let row = &log[log.len() - v..];
            any.push(row.iter().enumerate().filter(|(i, _)| *i != lang.blank() && *i != lang.gap()).map(|x| *x.1).fold(f32::MIN, f32::max));
        }
        Self { log, any, v, steps, blank: lang.blank() }
    }
    fn at(&self, t: usize, k: Tok) -> f32 {
        match k {
            Tok::Out(i) => self.log[t * self.v + i],
            Tok::Any => self.any[t],
        }
    }
}

/// First and last step of every token on the best path; `None` if the sound is too short for the text.
fn viterbi(p: &Probs, toks: &[Tok]) -> Option<Vec<(usize, usize)>> {
    // blank, token, blank, token … blank
    let l = 2 * toks.len() + 1;
    let state = |s: usize| if s % 2 == 0 { Tok::Out(p.blank) } else { toks[s / 2] };
    const NEVER: f32 = -1e9;
    let mut d = vec![NEVER; l];
    d[0] = p.at(0, state(0));
    d[1] = p.at(0, state(1));
    let mut back = vec![0u8; p.steps * l];
    for t in 1..p.steps {
        // from high to low: the old values are still there
        for s in (0..l).rev() {
            let mut best = (d[s], 0u8);
            if s >= 1 && d[s - 1] > best.0 {
                best = (d[s - 1], 1);
            }
            // two different letters may follow each other without a blank
            if s >= 3 && s % 2 == 1 && state(s) != state(s - 2) && d[s - 2] > best.0 {
                best = (d[s - 2], 2);
            }
            back[t * l + s] = best.1;
            d[s] = best.0 + p.at(t, state(s));
        }
    }
    let mut s = if d[l - 1] > d[l - 2] { l - 1 } else { l - 2 };
    if d[s] < NEVER / 2.0 {
        return None;
    }
    let mut out = vec![(usize::MAX, 0); toks.len()];
    for t in (0..p.steps).rev() {
        if s % 2 == 1 {
            let o = &mut out[s / 2];
            o.0 = t;
            o.1 = o.1.max(t);
        }
        s -= back[t * l + s] as usize;
    }
    out.iter().all(|o| o.0 != usize::MAX).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(a: f64, b: f64, t: &str) -> Word {
        Word { start: a, end: b, text: t.into() }
    }

    #[test]
    fn languages_by_small_words() {
        let l = |s: &str| language(&s.split(' ').map(|t| w(0.0, 0.1, t)).collect::<Vec<_>>());
        assert_eq!(l("Das ist nicht der Punkt, und das weißt du."), Some(Lang::De));
        assert_eq!(l("This is not the point, and you know it."), Some(Lang::En));
        assert_eq!(l("Je ne sais pas pourquoi elle part demain matin"), None);
        assert_eq!(l("Hallo"), None);
    }

    #[test]
    fn letters_match_the_vocabularies() {
        // spot checks against the vocab.json of both models
        let en = |c| Lang::En.letter(c);
        assert_eq!([en('e'), en('t'), en('u'), en('\''), en('z'), en('k'), en('j')], [5, 6, 16, 27, 31, 26, 29].map(Some));
        assert_eq!([Lang::De.letter('a'), Lang::De.letter('z'), Lang::De.letter('ü')], [Some(1), Some(26), Some(30)]);
        assert_eq!((Lang::De.letter('é'), Lang::En.letter('ü')), (None, None));
    }

    #[test]
    fn viterbi_places_tokens() {
        // 3 outputs: 0 = blank, 1, 2; steps: 0 0 1 1 0 2 0
        let seq = [0, 0, 1, 1, 0, 2, 0];
        let log: Vec<f32> = seq.iter().flat_map(|k| (0..3).map(move |i| if i == *k { -0.1 } else { -5.0 })).collect();
        let p = Probs { any: vec![-1.0; 7], log, v: 3, steps: 7, blank: 0 };
        assert_eq!(viterbi(&p, &[Tok::Out(1), Tok::Out(2)]), Some(vec![(2, 3), (5, 5)]));
        // more letters than steps
        assert_eq!(viterbi(&p, &[Tok::Out(1); 8]), None);
    }

    /// `on`: loud stretches (s)
    fn sound(total: f64, on: &[(f64, f64)]) -> Vec<f32> {
        (0..(total * SR as f64) as usize)
            .map(|i| {
                let t = i as f64 / SR as f64;
                if on.iter().any(|o| (o.0..o.1).contains(&t)) { 0.3 * (i as f32 * 0.4).sin() } else { 0.0005 }
            })
            .collect()
    }

    /// Found with an agent cutting a real talk: „statt.“ lay in the middle of the pause behind it,
    /// and 11 s after another pause had no text at all.
    #[test]
    fn late_words_go_back_and_skipped_speech_is_found() {
        let level = Level::new(&sound(12.0, &[(0.5, 2.0), (3.5, 6.0), (6.2, 8.0), (9.0, 9.3), (10.0, 11.0)])).unwrap();
        // noticed in the pause; stretched over the sentence that was left out
        for late in [w(2.5, 2.9, "statt."), w(3.6, 8.0, "statt.")] {
            let mut words = [w(0.5, 1.4, "Polofeldern"), late, w(10.0, 11.0, "Danach")];
            settle(&level, &mut words);
            assert!((words[1].start - 1.4).abs() < 0.02 && (words[1].end - 2.0).abs() < 0.02, "{words:?}");
            let h = holes(&level, &words, 12.0);
            assert!(h.len() == 1 && (h[0].0 - 3.5).abs() < 0.02 && (h[0].1 - 8.0).abs() < 0.02, "too short sounds are no hole: {h:?}");
        }
        // a click at the start is not the first word
        let mut first = [w(3.4, 3.6, "Die"), w(3.6, 4.2, "Polizei")];
        settle(&level, &mut first);
        assert_eq!(first[0].start, 3.4);
        let mut good = [w(0.5, 1.4, "a"), w(1.4, 2.0, "b"), w(3.5, 4.0, "c")];
        settle(&level, &mut good);
        assert_eq!(good, [w(0.5, 1.4, "a"), w(1.4, 2.0, "b"), w(3.5, 4.0, "c")]);
    }

    #[test]
    fn at_a_pause_the_sound_decides() {
        let mut wave = vec![0.0005f32; SR * 2];
        for (i, v) in wave.iter_mut().enumerate() {
            let t = i as f64 / SR as f64;
            if (0.3..0.9).contains(&t) || (1.4..1.8).contains(&t) {
                *v = 0.3 * (i as f32 * 0.4).sin();
            }
        }
        let mut words = [w(0.33, 0.5, "a"), w(0.52, 0.8, "b"), w(1.45, 1.7, "c")];
        edges(&wave, &mut words);
        let near = |a: f64, b: f64| (a - b).abs() < 0.015;
        assert!(near(words[0].start, 0.3) && near(words[1].end, 0.9) && near(words[2].start, 1.4) && near(words[2].end, 1.8), "{words:?}");
        // no pause between the first two: untouched
        assert_eq!((words[0].end, words[1].start), (0.5, 0.52));
    }
}
