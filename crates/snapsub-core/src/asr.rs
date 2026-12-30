use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use tinyasr::{Models, Transcription, Word};

use crate::languages::{lid_candidate_codes, tinyasr_code_for};

#[derive(Debug, Clone)]
pub struct AsrSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Run `tinylid` (78-language Whisper-tiny encoder + Silero VAD) on 16 kHz mono PCM.
pub fn detect_language(tinylid_path: &Path, vad_path: &Path, pcm: &[f32]) -> Result<(String, f32)> {
    let vad_bytes = std::fs::read(vad_path)
        .with_context(|| format!("failed to read VAD file {}", vad_path.display()))?;
    let mut lid = tinyasr::lid::Model::from_file(tinylid_path)
        .map_err(|e| anyhow!("failed to load tinylid {}: {e}", tinylid_path.display()))?;
    lid.set_vad(&vad_bytes)
        .map_err(|e| anyhow!("failed to set VAD on tinylid: {e}"))?;

    let candidates = lid_candidate_codes();
    match lid.detect(pcm, &candidates) {
        Some((lang, prob)) => Ok((lang, prob)),
        None => anyhow::bail!("no speech detected for automatic language identification"),
    }
}

#[derive(Clone)]
pub struct TinyAsrEngine {
    models: Arc<Models>,
    lang_code: String,
    is_cjk: bool,
    beam: usize,
    context_phrases: Vec<String>,
}

impl TinyAsrEngine {
    pub fn load(
        tzf_path: &Path,
        vad_path: &Path,
        lang_code: &str,
        is_cjk: bool,
        threads: usize,
        beam: usize,
        context_phrases: Vec<String>,
    ) -> Result<Self> {
        let mut models = Models::load_file(tzf_path, vad_path)
            .map_err(|e| anyhow!("failed to load TinyASR model {}: {e}", tzf_path.display()))?;
        models.set_threads(threads.max(1));

        Ok(Self {
            models: Arc::new(models),
            lang_code: tinyasr_code_for(lang_code),
            is_cjk,
            beam: beam.max(1),
            context_phrases,
        })
    }

    pub fn new_transcription(&self) -> Result<Transcription<'_>> {
        let mut tr = Transcription::new(&self.models, &self.lang_code, self.beam)
            .map_err(|e| anyhow!("failed to create TinyASR transcription: {e}"))?;
        if !self.context_phrases.is_empty() {
            let refs: Vec<&str> = self.context_phrases.iter().map(String::as_str).collect();
            tr.set_context_phrases(&refs, tinyasr::DEFAULT_CONTEXT_SCORE);
        }
        Ok(tr)
    }

    pub fn transcribe_chunk(&self, pcm: &[f32], offset_s: f64) -> Result<Vec<AsrSegment>> {
        if pcm.is_empty() {
            return Ok(Vec::new());
        }
        let mut tr = self.new_transcription()?;
        tr.push(pcm);
        tr.finish();
        let mut segs = Vec::new();
        for words in tr {
            segs.extend(words_to_segments(&words, offset_s, self.is_cjk));
        }
        Ok(segs)
    }

    pub fn is_cjk(&self) -> bool {
        self.is_cjk
    }
}

pub fn normalize_for_dedup(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '。' | '、' | '！' | '？' | '.' | ',' | '!' | '?' | '…' | '・'
                        | ';' | ':' | '；' | '：' | '"' | '\'' | '「' | '」' | '『' | '』'
                        | '(' | ')' | '（' | '）'
                )
        })
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn segments_similar(a: &str, b: &str) -> bool {
    let na = normalize_for_dedup(a);
    let nb = normalize_for_dedup(b);
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    let (shorter, longer) = if na.chars().count() <= nb.chars().count() {
        (&na, &nb)
    } else {
        (&nb, &na)
    };
    let short_len = shorter.chars().count();
    if short_len >= 2 && longer.contains(shorter.as_str()) {
        return true;
    }
    // Multiset character overlap ratio (symmetric Dice-like against shorter length)
    let mut counts = std::collections::HashMap::<char, usize>::new();
    for ch in longer.chars() {
        *counts.entry(ch).or_insert(0) += 1;
    }
    let mut matched = 0usize;
    for ch in shorter.chars() {
        if let Some(c) = counts.get_mut(&ch)
            && *c > 0
        {
            *c -= 1;
            matched += 1;
        }
    }
    (matched as f64 / short_len as f64) >= 0.65
}

fn starts_with_punct(text: &str) -> bool {
    let Some(ch) = text.chars().next() else {
        return false;
    };
    matches!(
        ch,
        '.' | ',' | '!' | '?' | ';' | ':' | ')' | ']' | '}' | '"' | '\''
            | '。' | '、' | '！' | '？' | '」' | '』' | '）' | '】' | '…' | '・'
    )
}

fn is_sentence_end(text: &str) -> bool {
    let trimmed = text.trim_end();
    trimmed.ends_with(['.', '!', '?', '。', '！', '？'])
}

fn is_clause_end(text: &str) -> bool {
    let trimmed = text.trim_end();
    trimmed.ends_with([',', '、', ';', ':', '；', '：'])
}

fn join_words(words: &[Word], is_cjk: bool) -> String {
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        let text = w.text.trim();
        if text.is_empty() {
            continue;
        }
        let no_space = i == 0 || w.join || is_cjk || starts_with_punct(text);
        if !no_space && !out.is_empty() && !out.ends_with('\n') {
            out.push(' ');
        }
        out.push_str(text);
    }
    out.trim().to_string()
}

/// Convert a TinyASR `Vec<Word>` piece into one or more subtitle-sized `AsrSegment`s.
pub fn words_to_segments(words: &[Word], offset_s: f64, is_cjk: bool) -> Vec<AsrSegment> {
    if words.is_empty() {
        return Vec::new();
    }

    let max_chars = if is_cjk { 42 } else { 84 };
    let max_dur_s = 6.5_f64;
    let soft_chars = if is_cjk { 22 } else { 42 };

    let mut segments = Vec::new();
    let mut start_idx = 0usize;

    while start_idx < words.len() {
        let seg_start = words[start_idx].start as f64;
        let mut char_count = 0usize;
        let mut split_at = words.len();
        let mut last_soft_break: Option<usize> = None;

        for i in start_idx..words.len() {
            let w = &words[i];
            char_count += w.text.chars().count();
            if !is_cjk && i > start_idx && !w.join {
                char_count += 1;
            }
            let dur = (w.end as f64) - seg_start;

            if i + 1 < words.len() && is_sentence_end(&w.text) && char_count >= 6 {
                split_at = i + 1;
                break;
            }
            if i + 1 < words.len() && is_clause_end(&w.text) && char_count >= soft_chars {
                last_soft_break = Some(i + 1);
            }
            if char_count >= max_chars || dur >= max_dur_s {
                if let Some(brk) = last_soft_break {
                    split_at = brk;
                    break;
                }
                if i + 1 < words.len() {
                    split_at = i + 1;
                    break;
                }
            }
        }

        let slice = &words[start_idx..split_at];
        let text = clean_asr_text(&join_words(slice, is_cjk));
        if !text.is_empty() {
            let start = (slice.first().map(|w| w.start).unwrap_or(0.0) as f64 + offset_s).max(0.0);
            let mut end = slice.last().map(|w| w.end).unwrap_or(0.0) as f64 + offset_s;
            if end <= start {
                end = start + 0.1;
            }
            segments.push(AsrSegment { start, end, text });
        }
        start_idx = split_at;
    }

    segments
}

/// Remove duplicate trailing punctuation artifacts emitted by TinyASR (e.g. `。.` or `?.`).
pub fn clean_asr_text(text: &str) -> String {
    let mut s = text.trim().to_string();
    loop {
        let before = s.clone();
        s = s
            .replace("。.", "。")
            .replace("！.", "！")
            .replace("？.", "？")
            .replace("!.", "!")
            .replace("?.", "?")
            .replace("。。", "。");
        if s == before {
            break;
        }
    }
    s.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, start: f32, end: f32, join: bool) -> Word {
        Word { text: text.to_string(), start, end, join }
    }

    #[test]
    fn joins_cjk_without_spaces_and_offsets_time() {
        let words = vec![
            w("こんにちは", 0.5, 1.0, false),
            w("世界。", 1.0, 1.6, true),
        ];
        let segs = words_to_segments(&words, 10.0, true);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text, "こんにちは世界。");
        assert!((segs[0].start - 10.5).abs() < 1e-4);
        assert!((segs[0].end - 11.6).abs() < 1e-4);
    }

    #[test]
    fn respects_join_flag_and_punct_for_latin() {
        let words = vec![
            w("Hello", 0.0, 0.4, false),
            w("world", 0.4, 0.8, false),
            w("!", 0.8, 0.9, true),
            w("How", 1.0, 1.2, false),
            w("are", 1.2, 1.4, false),
            w("you?", 1.4, 1.7, false),
        ];
        let segs = words_to_segments(&words, 0.0, false);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].text, "Hello world!");
        assert_eq!(segs[1].text, "How are you?");
    }

    #[test]
    fn splits_long_cjk_line_at_clause() {
        let words = vec![
            w("今日はとてもいい天気なので", 0.0, 2.0, false),
            w("外で散歩をしようと", 2.0, 4.0, true),
            w("思っています、", 4.0, 5.0, true),
            w("本当に楽しみですね。", 5.0, 7.5, true),
        ];
        let segs = words_to_segments(&words, 0.0, true);
        assert!(segs.len() >= 2);
        assert!(segs[0].text.contains("思っています、"));
    }

    #[test]
    fn normalizes_and_detects_similar_segments() {
        assert_eq!(normalize_for_dedup("お疲れさま。"), "お疲れさま");
        assert_eq!(normalize_for_dedup("Hello, World!"), "helloworld");
        assert!(segments_similar("お疲れさま。", "お疲れさま"));
        assert!(segments_similar("もちろん", "もちろん満足。"));
        assert!(segments_similar("ちょっと触んないです。", "ちょっと触んないで。"));
        assert!(!segments_similar("お疲れさま。", "急に何?"));
    }

    #[test]
    fn cleans_duplicate_trailing_punctuation() {
        assert_eq!(clean_asr_text("ちょっと。."), "ちょっと。");
        assert_eq!(clean_asr_text("何ね？."), "何ね？");
        assert_eq!(clean_asr_text("やば！."), "やば！");
        assert_eq!(clean_asr_text("Wait!."), "Wait!");
        assert_eq!(clean_asr_text("Really?."), "Really?");
        assert_eq!(clean_asr_text("うん。。。."), "うん。");
    }
}
