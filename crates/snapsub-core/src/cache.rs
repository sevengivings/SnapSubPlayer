use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::asr::{normalize_for_dedup, segments_similar};

const MIN_DISPLAY_S: f64 = 1.4;

#[derive(Debug, Clone, PartialEq)]
pub struct SrtCue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SidecarSubtitles {
    pub translated_srt: Option<PathBuf>,
    pub original_srt: Option<(String, PathBuf)>,
}

#[derive(Debug, Clone)]
pub struct SubtitleEntry {
    pub id: u64,
    pub start: f64,
    pub end: f64,
    pub original: String,
    pub translated: Option<String>,
    pub generation: u64,
    pub edited: bool,
}

#[derive(Debug, Default)]
pub struct TimelineCache {
    next_id: u64,
    entries: Vec<SubtitleEntry>,
    covered: Vec<(f64, f64)>,
}

impl TimelineCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a new subtitle segment, deduplicating overlapping windows and preferring richer text.
    /// Returns `Some(id)` if a new entry was inserted (and needs translation), or `None` if an
    /// existing same-generation entry was kept.
    pub fn insert_segment(
        &mut self,
        start: f64,
        end: f64,
        original: String,
        generation: u64,
    ) -> Option<u64> {
        let end = end.max(start + 0.05);
        let norm_new = normalize_for_dedup(&original);
        if norm_new.is_empty() {
            return None;
        }

        let mut remove_indices = Vec::new();
        for (idx, existing) in self.entries.iter().enumerate() {
            let gap = if existing.end < start {
                start - existing.end
            } else if end < existing.start {
                existing.start - end
            } else {
                0.0
            };
            let norm_existing = normalize_for_dedup(&existing.original);
            let (shorter_len, contained) = {
                let len_a = norm_existing.chars().count();
                let len_b = norm_new.chars().count();
                let (s, l) = if len_a <= len_b {
                    (&norm_existing, &norm_new)
                } else {
                    (&norm_new, &norm_existing)
                };
                (s.chars().count(), l.contains(s.as_str()))
            };
            let adjacent_dup = existing.generation == generation
                && ((gap <= 1.5 && (norm_existing == norm_new || (shorter_len >= 3 && contained)))
                    || (gap <= 0.8 && shorter_len <= 2 && norm_existing == norm_new));

            let overlaps = heavily_overlaps(existing.start, existing.end, start, end)
                || ((existing.start - start).abs() <= 1.0
                    && (existing.end - end).abs() <= 1.2
                    && segments_similar(&existing.original, &original));
            if !overlaps && !adjacent_dup {
                continue;
            }
            if existing.edited {
                return None;
            }
            if existing.generation == generation {
                if norm_existing == norm_new {
                    return None;
                }
                if existing.original.chars().count() >= original.chars().count() {
                    return None;
                }
            }
            remove_indices.push(idx);
        }

        for idx in remove_indices.into_iter().rev() {
            self.entries.remove(idx);
        }

        let id = self.next_id;
        self.next_id += 1;
        self.entries.push(SubtitleEntry {
            id,
            start,
            end,
            original,
            translated: None,
            generation,
            edited: false,
        });
        self.entries.sort_by(|a, b| a.start.total_cmp(&b.start));
        Some(id)
    }

    pub fn set_translation(&mut self, id: u64, text: String) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            if entry.edited {
                return false;
            }
            entry.translated = Some(text);
            return true;
        }
        false
    }

    /// Explicitly overwrite an entry's translation due to a user-initiated retranslation,
    /// even if the entry is marked `edited`.
    pub fn set_retranslation(&mut self, id: u64, text: String) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.translated = Some(text);
            entry.edited = true;
            return true;
        }
        false
    }

    pub fn untranslated_in_range(&self, start: f64, end: f64) -> Vec<(u64, f64, String)> {
        self.entries
            .iter()
            .filter(|e| !e.edited && e.translated.is_none() && e.end >= start - 0.5 && e.start <= end)
            .map(|e| (e.id, e.start, e.original.clone()))
            .collect()
    }

    pub fn update_entry(&mut self, id: u64, original: String, translated: Option<String>) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.original = original.trim().to_string();
            entry.translated = translated
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            entry.edited = true;
            return true;
        }
        false
    }

    pub fn delete_entry(&mut self, id: u64) -> bool {
        if let Some(pos) = self.entries.iter().position(|e| e.id == id) {
            self.entries.remove(pos);
            return true;
        }
        false
    }

    pub fn recent_context_before(&self, id: u64, max_items: usize) -> Vec<(String, String)> {
        let Some(idx) = self.entries.iter().position(|e| e.id == id) else {
            return Vec::new();
        };
        let mut ctx: Vec<(String, String)> = self.entries[..idx]
            .iter()
            .rev()
            .filter_map(|e| {
                let tr = e.translated.as_deref()?.trim();
                if tr.is_empty() {
                    return None;
                }
                Some((e.original.clone(), tr.to_string()))
            })
            .take(max_items)
            .collect();
        ctx.reverse();
        ctx
    }

    pub fn mark_covered(&mut self, start: f64, end: f64) {
        if end <= start {
            return;
        }
        self.covered.push((start, end));
        self.covered.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut merged: Vec<(f64, f64)> = Vec::with_capacity(self.covered.len());
        for (s, e) in self.covered.drain(..) {
            if let Some(last) = merged.last_mut()
                && s <= last.1 + 0.5
            {
                last.1 = last.1.max(e);
            } else {
                merged.push((s, e));
            }
        }
        self.covered = merged;
    }

    pub fn is_range_covered(&self, start: f64, end: f64) -> bool {
        self.covered.iter().any(|&(s, e)| s <= start + 0.25 && e >= end - 0.25)
    }

    pub fn next_uncovered_from(&self, t: f64) -> f64 {
        for &(s, e) in &self.covered {
            if s <= t + 0.25 && e > t {
                return e;
            }
        }
        t
    }

    pub fn covered_ahead_of(&self, t: f64) -> f64 {
        (self.next_uncovered_from(t) - t).max(0.0)
    }

    pub fn uncovered_gaps(&self, duration_s: f64) -> Vec<(f64, f64)> {
        if duration_s <= 0.75 {
            return Vec::new();
        }
        let mut gaps = Vec::new();
        let mut cursor = 0.0f64;
        for &(s, e) in &self.covered {
            let cs = s.clamp(0.0, duration_s);
            let ce = e.clamp(0.0, duration_s);
            if ce <= cs {
                continue;
            }
            if cs - cursor > 0.75 {
                gaps.push((cursor, cs));
            }
            cursor = cursor.max(ce);
        }
        if duration_s - cursor > 0.75 {
            gaps.push((cursor, duration_s));
        }
        gaps
    }

    pub fn covered_seconds(&self, duration_s: f64) -> f64 {
        if duration_s <= 0.0 {
            return 0.0;
        }
        self.covered
            .iter()
            .map(|&(s, e)| (e.clamp(0.0, duration_s) - s.clamp(0.0, duration_s)).max(0.0))
            .sum::<f64>()
            .min(duration_s)
    }

    pub fn coverage_ratio(&self, duration_s: f64) -> f32 {
        if duration_s <= 0.5 {
            return 0.0;
        }
        if self.uncovered_gaps(duration_s).is_empty() {
            return 1.0;
        }
        (self.covered_seconds(duration_s) / duration_s).clamp(0.0, 0.999) as f32
    }

    pub fn all_untranslated(&self) -> Vec<(u64, f64, String)> {
        self.entries
            .iter()
            .filter(|e| !e.edited && e.translated.is_none())
            .map(|e| (e.id, e.start, e.original.clone()))
            .collect()
    }

    pub fn untranslated_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| !e.edited && e.translated.is_none())
            .count()
    }

    /// Insert a segment discovered by background backfill (generation = 0).
    /// Preserves any existing overlapping/adjacent entry that is edited, already translated,
    /// or came from foreground playback (`generation != 0`).
    pub fn insert_segment_backfill(&mut self, start: f64, end: f64, original: String) -> Option<u64> {
        let end = end.max(start + 0.05);
        let norm_new = normalize_for_dedup(&original);
        if norm_new.is_empty() {
            return None;
        }

        let mut remove_indices = Vec::new();
        for (idx, existing) in self.entries.iter().enumerate() {
            let gap = if existing.end < start {
                start - existing.end
            } else if end < existing.start {
                existing.start - end
            } else {
                0.0
            };
            let norm_existing = normalize_for_dedup(&existing.original);
            let (shorter_len, contained) = {
                let len_a = norm_existing.chars().count();
                let len_b = norm_new.chars().count();
                let (s, l) = if len_a <= len_b {
                    (&norm_existing, &norm_new)
                } else {
                    (&norm_new, &norm_existing)
                };
                (s.chars().count(), l.contains(s.as_str()))
            };
            let adjacent_dup = (gap <= 1.5 && (norm_existing == norm_new || (shorter_len >= 3 && contained)))
                || (gap <= 0.8 && shorter_len <= 2 && norm_existing == norm_new);

            let overlaps = heavily_overlaps(existing.start, existing.end, start, end)
                || ((existing.start - start).abs() <= 1.0
                    && (existing.end - end).abs() <= 1.2
                    && segments_similar(&existing.original, &original));
            if !overlaps && !adjacent_dup {
                continue;
            }
            if existing.edited || existing.translated.is_some() || existing.generation != 0 {
                return None;
            }
            if norm_existing == norm_new {
                return None;
            }
            if existing.original.chars().count() >= original.chars().count() {
                return None;
            }
            remove_indices.push(idx);
        }

        for idx in remove_indices.into_iter().rev() {
            self.entries.remove(idx);
        }

        let id = self.next_id;
        self.next_id += 1;
        self.entries.push(SubtitleEntry {
            id,
            start,
            end,
            original,
            translated: None,
            generation: 0,
            edited: false,
        });
        self.entries.sort_by(|a, b| a.start.total_cmp(&b.start));
        Some(id)
    }

    pub fn active_at(&self, t: f64) -> Option<&SubtitleEntry> {
        for (i, entry) in self.entries.iter().enumerate().rev() {
            let min_end = entry.end.max(entry.start + MIN_DISPLAY_S);
            let effective_end = if let Some(next) = self.entries.get(i + 1) {
                min_end.min((next.start - 0.05).max(entry.end))
            } else {
                min_end + 0.15
            };
            if entry.start <= t + 0.05 && t <= effective_end {
                return Some(entry);
            }
        }
        None
    }

    pub fn active_display_at(&self, t: f64) -> Option<(u64, String, Option<String>)> {
        self.active_at(t)
            .map(|e| (e.id, e.original.clone(), e.translated.clone()))
    }

    pub fn covered_ranges(&self) -> Vec<(f64, f64)> {
        self.covered.clone()
    }

    pub fn entries(&self) -> &[SubtitleEntry] {
        &self.entries
    }

    pub fn export_srt(&self, path: &Path, use_translated: bool) -> Result<usize> {
        export_entries_to_srt(&self.entries, path, use_translated)
    }

    pub fn export_srt_pair(
        &self,
        path: &Path,
        use_translated: bool,
        source_lang: Option<&str>,
    ) -> Result<(usize, Option<(PathBuf, usize)>)> {
        export_entries_srt_pair(&self.entries, path, use_translated, source_lang)
    }

    pub fn load_from_srts(
        &mut self,
        translated: Option<&[SrtCue]>,
        original: Option<&[SrtCue]>,
    ) -> usize {
        self.entries.clear();
        self.covered.clear();
        self.next_id = 0;

        let mut max_end = 0.0f64;
        match (translated, original) {
            (Some(tr_cues), Some(orig_cues)) => {
                let direct_pair = tr_cues.len() == orig_cues.len()
                    && tr_cues
                        .iter()
                        .zip(orig_cues.iter())
                        .all(|(t, o)| (t.start - o.start).abs() <= 0.5);
                for (i, tr) in tr_cues.iter().enumerate() {
                    let orig_text = if direct_pair {
                        orig_cues[i].text.clone()
                    } else {
                        orig_cues
                            .iter()
                            .filter(|o| {
                                let overlap = o.end.min(tr.end) - o.start.max(tr.start);
                                overlap > 0.0 || (o.start - tr.start).abs() <= 0.75
                            })
                            .min_by(|a, b| {
                                (a.start - tr.start)
                                    .abs()
                                    .total_cmp(&(b.start - tr.start).abs())
                            })
                            .map(|o| o.text.clone())
                            .unwrap_or_else(|| tr.text.clone())
                    };
                    let id = self.next_id;
                    self.next_id += 1;
                    max_end = max_end.max(tr.end);
                    self.entries.push(SubtitleEntry {
                        id,
                        start: tr.start,
                        end: tr.end.max(tr.start + 0.05),
                        original: orig_text,
                        translated: Some(tr.text.clone()),
                        generation: 1,
                        edited: false,
                    });
                }
            }
            (Some(tr_cues), None) => {
                for tr in tr_cues {
                    let id = self.next_id;
                    self.next_id += 1;
                    max_end = max_end.max(tr.end);
                    self.entries.push(SubtitleEntry {
                        id,
                        start: tr.start,
                        end: tr.end.max(tr.start + 0.05),
                        original: tr.text.clone(),
                        translated: Some(tr.text.clone()),
                        generation: 1,
                        edited: false,
                    });
                }
            }
            (None, Some(orig_cues)) => {
                for orig in orig_cues {
                    let id = self.next_id;
                    self.next_id += 1;
                    max_end = max_end.max(orig.end);
                    self.entries.push(SubtitleEntry {
                        id,
                        start: orig.start,
                        end: orig.end.max(orig.start + 0.05),
                        original: orig.text.clone(),
                        translated: None,
                        generation: 1,
                        edited: false,
                    });
                }
            }
            (None, None) => return 0,
        }

        self.entries.sort_by(|a, b| a.start.total_cmp(&b.start));
        self.mark_covered(0.0, max_end.max(1.0) + 3600.0);
        self.entries.len()
    }

    pub fn load_partial_cache(
        &mut self,
        translated: Option<&[SrtCue]>,
        original: Option<&[SrtCue]>,
        covered_ranges: &[(f64, f64)],
    ) -> usize {
        self.entries.clear();
        self.covered.clear();
        self.next_id = 0;

        let orig_cues = original.filter(|c| !c.is_empty());
        let tr_cues = translated.filter(|c| !c.is_empty());

        match (orig_cues, tr_cues) {
            (Some(origs), maybe_trs) => {
                for orig in origs {
                    let matched_tr = maybe_trs.and_then(|trs| {
                        trs.iter()
                            .filter(|t| {
                                let overlap = t.end.min(orig.end) - t.start.max(orig.start);
                                overlap > 0.0 || (t.start - orig.start).abs() <= 0.5
                            })
                            .min_by(|a, b| {
                                (a.start - orig.start)
                                    .abs()
                                    .total_cmp(&(b.start - orig.start).abs())
                            })
                            .map(|t| t.text.clone())
                    });
                    let id = self.next_id;
                    self.next_id += 1;
                    self.entries.push(SubtitleEntry {
                        id,
                        start: orig.start,
                        end: orig.end.max(orig.start + 0.05),
                        original: orig.text.clone(),
                        translated: matched_tr,
                        generation: 1,
                        edited: false,
                    });
                }
            }
            (None, Some(trs)) => {
                for tr in trs {
                    let id = self.next_id;
                    self.next_id += 1;
                    self.entries.push(SubtitleEntry {
                        id,
                        start: tr.start,
                        end: tr.end.max(tr.start + 0.05),
                        original: tr.text.clone(),
                        translated: Some(tr.text.clone()),
                        generation: 1,
                        edited: false,
                    });
                }
            }
            (None, None) => return 0,
        }

        self.entries.sort_by(|a, b| a.start.total_cmp(&b.start));
        for &(start, end) in covered_ranges {
            if end > start {
                self.mark_covered(start, end);
            }
        }
        self.entries.len()
    }
}

pub fn export_entries_srt_pair(
    entries: &[SubtitleEntry],
    path: &Path,
    use_translated: bool,
    source_lang: Option<&str>,
) -> Result<(usize, Option<(PathBuf, usize)>)> {
    let main_count = export_entries_to_srt(entries, path, use_translated)?;
    let companion = if use_translated
        && let Some(lang) = source_lang.map(str::trim).filter(|s| !s.is_empty())
        && entries.iter().any(|e| {
            e.translated
                .as_deref()
                .is_some_and(|t| t.trim() != e.original.trim())
        })
        && let Some(orig_path) = companion_original_srt_path(path, lang)
    {
        let orig_count = export_entries_to_srt(entries, &orig_path, false)?;
        Some((orig_path, orig_count))
    } else {
        None
    };
    Ok((main_count, companion))
}

pub fn parse_srt_file(path: &Path) -> Result<Vec<SrtCue>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read SRT {}", path.display()))?;
    Ok(parse_srt_str(&raw))
}

pub fn parse_srt_str(input: &str) -> Vec<SrtCue> {
    let stripped = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let normalized = stripped.replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = Vec::new();

    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.len() < 2 {
            continue;
        }
        let Some((ts_idx, start, end)) = lines
            .iter()
            .enumerate()
            .find_map(|(i, line)| parse_srt_timestamp_line(line).map(|(s, e)| (i, s, e)))
        else {
            continue;
        };
        let text = lines[ts_idx + 1..]
            .iter()
            .map(|l| l.trim())
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            continue;
        }
        cues.push(SrtCue {
            start,
            end: end.max(start + 0.05),
            text,
        });
    }
    cues
}

fn parse_srt_timestamp_line(line: &str) -> Option<(f64, f64)> {
    let (lhs, rhs) = line.split_once("-->")?;
    let start = parse_srt_time(lhs.trim())?;
    let rhs_token = rhs.trim().split_whitespace().next()?;
    let end = parse_srt_time(rhs_token)?;
    Some((start, end))
}

fn parse_srt_time(token: &str) -> Option<f64> {
    let (hms, ms_str) = token.split_once(',').or_else(|| token.split_once('.'))?;
    let mut parts = hms.split(':');
    let h: f64 = parts.next()?.trim().parse().ok()?;
    let m: f64 = parts.next()?.trim().parse().ok()?;
    let s: f64 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let ms_digits = ms_str.trim();
    let ms: f64 = ms_digits.parse().ok()?;
    let scale = match ms_digits.len() {
        1 => 10.0,
        2 => 100.0,
        3 => 1000.0,
        _ => 10_f64.powi(ms_digits.len() as i32),
    };
    Some(h * 3600.0 + m * 60.0 + s + ms / scale)
}

pub fn discover_sidecar_srts(
    media_path: &Path,
    preferred_lang: &str,
    target_lang: &str,
) -> SidecarSubtitles {
    let mut out = SidecarSubtitles::default();
    let tr_candidate = default_translated_srt_path(media_path);
    if tr_candidate.is_file() {
        out.translated_srt = Some(tr_candidate);
    }

    let pref = preferred_lang.trim();
    let target_norm = crate::languages::normalize_lang_code(target_lang);
    let pref_norm = if pref.eq_ignore_ascii_case("auto") || pref.is_empty() {
        None
    } else {
        crate::languages::normalize_lang_code(pref)
    };

    if let Some(code) = pref_norm {
        let candidate = default_original_srt_path(media_path, code);
        if candidate.is_file() {
            out.original_srt = Some((code.to_string(), candidate));
            return out;
        }
    }

    let (Some(parent), Some(stem)) = (
        media_path.parent(),
        media_path.file_stem().and_then(|s| s.to_str()),
    ) else {
        return out;
    };
    let stem_lower = stem.to_ascii_lowercase();
    let prefix = format!("{stem_lower}.");

    if let Ok(entries) = std::fs::read_dir(parent) {
        let mut found: Vec<(String, PathBuf)> = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let fname_lower = fname.to_ascii_lowercase();
            let Some(code_raw) = fname_lower
                .strip_prefix(&prefix)
                .and_then(|s| s.strip_suffix(".srt"))
            else {
                continue;
            };
            if code_raw.is_empty() {
                continue;
            }
            let Some(norm) = crate::languages::normalize_lang_code(code_raw) else {
                continue;
            };
            if target_norm == Some(norm) && pref_norm != Some(norm) {
                continue;
            }
            found.push((norm.to_string(), p));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        out.original_srt = found.into_iter().next();
    }
    out
}

pub fn format_entries_to_srt(
    entries: &[SubtitleEntry],
    use_translated: bool,
    fallback_to_original: bool,
) -> (String, usize) {
    let mut out = String::new();
    let mut count = 0usize;
    for entry in entries {
        let text = if use_translated {
            if fallback_to_original {
                entry.translated.as_deref().unwrap_or(&entry.original)
            } else {
                match entry.translated.as_deref() {
                    Some(t) => t,
                    None => continue,
                }
            }
        } else {
            entry.original.as_str()
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        count += 1;
        out.push_str(&format!(
            "{count}\n{} --> {}\n{trimmed}\n\n",
            format_srt_time(entry.start),
            format_srt_time(entry.end),
        ));
    }
    (out, count)
}

pub fn export_entries_to_srt(
    entries: &[SubtitleEntry],
    path: &Path,
    use_translated: bool,
) -> Result<usize> {
    let (out, count) = format_entries_to_srt(entries, use_translated, true);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, out)
        .with_context(|| format!("failed to write SRT {}", path.display()))?;
    Ok(count)
}

fn heavily_overlaps(a_start: f64, a_end: f64, b_start: f64, b_end: f64) -> bool {
    let overlap = a_end.min(b_end) - a_start.max(b_start);
    if overlap <= 0.0 {
        return false;
    }
    let min_dur = (a_end - a_start).min(b_end - b_start).max(0.05);
    overlap / min_dur > 0.6
}

pub fn default_translated_srt_path(media_path: &Path) -> PathBuf {
    media_path.with_extension("srt")
}

pub fn default_original_srt_path(media_path: &Path, lang_code: &str) -> PathBuf {
    let stem = media_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("subtitles");
    media_path.with_file_name(format!("{stem}.{lang_code}.srt"))
}

pub fn default_srt_path(media_path: &Path, lang_code: &str) -> PathBuf {
    default_original_srt_path(media_path, lang_code)
}

pub fn companion_original_srt_path(translated_srt_path: &Path, lang_code: &str) -> Option<PathBuf> {
    let code = lang_code.trim().to_ascii_lowercase();
    if code.is_empty() {
        return None;
    }
    let fname = translated_srt_path.file_name()?.to_str()?;
    let suffix = format!(".{code}.srt");
    if fname.to_ascii_lowercase().ends_with(&suffix) {
        return None;
    }
    let stem = translated_srt_path.file_stem()?.to_str()?;
    Some(translated_srt_path.with_file_name(format!("{stem}.{code}.srt")))
}

pub fn format_srt_time(seconds: f64) -> String {
    let ms_total = (seconds.max(0.0) * 1000.0).round() as u64;
    let h = ms_total / 3_600_000;
    let m = (ms_total % 3_600_000) / 60_000;
    let s = (ms_total % 60_000) / 1000;
    let ms = ms_total % 1000;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

/// Find other entries whose original and/or translated text matches the pre-edit values
/// of `edited_id`, returning `(id, start, new_original, new_translated)` updates.
pub fn find_bulk_edit_updates(
    entries: &[SubtitleEntry],
    edited_id: u64,
    old_orig: &str,
    old_tr: Option<&str>,
    new_orig: &str,
    new_tr: Option<&str>,
) -> Vec<(u64, f64, String, Option<String>)> {
    let old_o = old_orig.trim();
    let new_o = new_orig.trim();
    let old_t = old_tr.map(str::trim).filter(|s| !s.is_empty());
    let new_t = new_tr.map(str::trim).filter(|s| !s.is_empty());

    let orig_changed = !old_o.is_empty() && old_o != new_o;
    let tr_changed = old_t.is_some() && old_t != new_t;
    if !orig_changed && !tr_changed {
        return Vec::new();
    }

    let mut updates = Vec::new();
    for e in entries {
        if e.id == edited_id {
            continue;
        }
        let orig_match = orig_changed && e.original.trim() == old_o;
        let tr_match = tr_changed && e.translated.as_deref().map(str::trim) == old_t;
        if !orig_match && !tr_match {
            continue;
        }
        let next_orig = if orig_match {
            new_o.to_string()
        } else {
            e.original.clone()
        };
        let next_tr = if tr_match {
            new_t.map(ToString::to_string)
        } else {
            e.translated.clone()
        };
        updates.push((e.id, e.start, next_orig, next_tr));
    }
    updates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_merge_and_lookup() {
        let mut cache = TimelineCache::new();
        cache.mark_covered(0.0, 10.0);
        cache.mark_covered(10.2, 25.0);
        cache.mark_covered(100.0, 130.0);

        assert!(cache.is_range_covered(2.0, 20.0));
        assert!(!cache.is_range_covered(20.0, 50.0));
        assert!((cache.next_uncovered_from(5.0) - 25.0).abs() < 1e-6);
        assert!((cache.covered_ahead_of(5.0) - 20.0).abs() < 1e-6);
        assert!((cache.covered_ahead_of(50.0)).abs() < 1e-6);
        assert!((cache.next_uncovered_from(50.0) - 50.0).abs() < 1e-6);
    }

    #[test]
    fn deduplicates_overlap_and_formats_srt() {
        let mut cache = TimelineCache::new();
        let id1 = cache.insert_segment(1.0, 3.0, "old".into(), 1).unwrap();
        cache.set_translation(id1, "옛날".into());
        let id2 = cache.insert_segment(1.1, 3.1, "new".into(), 2).unwrap();
        cache.set_translation(id2, "새것".into());

        assert_eq!(cache.entries().len(), 1);
        assert_eq!(cache.active_at(2.0).unwrap().translated.as_deref(), Some("새것"));
        assert_eq!(format_srt_time(3661.234), "01:01:01,234");
    }

    #[test]
    fn dedup_keeps_longer_same_gen_and_preserves_translation() {
        let mut cache = TimelineCache::new();
        let id1 = cache.insert_segment(5.6, 6.3, "お疲れさま。".into(), 1).unwrap();
        cache.set_translation(id1, "수고하셨어요.".into());
        // Exact same text (ignoring punctuation) from overlapping window must be skipped
        assert_eq!(cache.insert_segment(5.62, 6.35, "お疲れさま".into(), 1), None);
        assert_eq!(cache.entries().len(), 1);
        assert_eq!(cache.entries()[0].translated.as_deref(), Some("수고하셨어요."));

        // Shorter similar text in same gen must also be skipped
        let id2 = cache.insert_segment(72.4, 73.5, "もちろん満足。".into(), 1).unwrap();
        assert_eq!(cache.insert_segment(72.4, 72.7, "もちろん。".into(), 1), None);
        assert_eq!(cache.entries()[1].id, id2);

        // Longer richer text in same gen replaces shorter entry
        let id3 = cache.insert_segment(10.0, 10.6, "何?".into(), 1).unwrap();
        let id4 = cache.insert_segment(10.0, 11.2, "急に何?".into(), 1).unwrap();
        assert_ne!(id3, id4);
        assert_eq!(cache.entries()[1].original, "急に何?");
        assert_eq!(cache.entries()[2].id, id2);
    }

    #[test]
    fn active_at_enforces_min_display_duration_clamped_before_next() {
        let mut cache = TimelineCache::new();
        cache.insert_segment(44.36, 44.41, "何?".into(), 1);
        // 44.36 + 1.4 = 45.76 -> visible at 45.2s even though raw end was 44.41s
        assert_eq!(cache.active_at(45.2).map(|e| e.original.as_str()), Some("何?"));

        // Clamped before next entry starting at 45.0
        cache.insert_segment(45.0, 46.0, "次".into(), 1);
        assert_eq!(cache.active_at(44.9).map(|e| e.original.as_str()), Some("何?"));
        assert_eq!(cache.active_at(45.0).map(|e| e.original.as_str()), Some("次"));
    }

    #[test]
    fn suppresses_adjacent_duplicates_within_gap() {
        let mut cache = TimelineCache::new();
        assert!(cache.insert_segment(10.0, 10.6, "ちょっと待って。".into(), 1).is_some());
        // Exact repeat within 1.5s gap -> suppressed
        assert_eq!(cache.insert_segment(11.5, 12.1, "ちょっと待って".into(), 1), None);
        // Shorter substring (>=3 chars) within 1.5s gap -> suppressed
        assert_eq!(cache.insert_segment(11.8, 12.2, "ちょっと".into(), 1), None);
        // Short utterance (<=2 chars) within 0.8s gap -> suppressed
        assert!(cache.insert_segment(20.0, 20.1, "うん。".into(), 1).is_some());
        assert_eq!(cache.insert_segment(20.7, 20.8, "うん".into(), 1), None);
        // Distinct nearby line -> kept
        assert!(cache.insert_segment(20.9, 21.3, "はい。".into(), 1).is_some());
        // Same short utterance after > 0.8s gap -> kept
        assert!(cache.insert_segment(22.0, 22.1, "うん。".into(), 1).is_some());
        assert_eq!(cache.entries().len(), 4);
    }

    #[test]
    fn update_entry_sets_edited_and_blocks_asr_overwrite() {
        let mut cache = TimelineCache::new();
        let id = cache.insert_segment(10.0, 11.0, "同点に。".into(), 1).unwrap();
        assert!(cache.update_entry(id, "童貞に。".into(), Some("동정에게.".into())));
        assert!(cache.entries()[0].edited);
        assert_eq!(cache.entries()[0].original, "童貞に。");
        assert_eq!(cache.entries()[0].translated.as_deref(), Some("동정에게."));

        // Even a longer overlapping ASR segment in a newer generation must not overwrite manual edit
        assert_eq!(cache.insert_segment(10.0, 11.5, "同点にずっとですね。".into(), 2), None);
        assert_eq!(cache.entries().len(), 1);
        assert_eq!(cache.entries()[0].original, "童貞に。");
        assert_eq!(cache.entries()[0].translated.as_deref(), Some("동정에게."));
    }

    #[test]
    fn delete_entry_and_recent_context_before() {
        let mut cache = TimelineCache::new();
        let id1 = cache.insert_segment(1.0, 2.0, "おはよう。".into(), 1).unwrap();
        cache.set_translation(id1, "안녕하세요.".into());
        let id2 = cache.insert_segment(3.0, 4.0, "元気?".into(), 1).unwrap();
        cache.set_translation(id2, "잘 지내세요?".into());
        let id3 = cache.insert_segment(5.0, 6.0, "うん。".into(), 1).unwrap();

        let ctx = cache.recent_context_before(id3, 3);
        assert_eq!(
            ctx,
            vec![
                ("おはよう。".into(), "안녕하세요.".into()),
                ("元気?".into(), "잘 지내세요?".into()),
            ]
        );
        assert!(cache.delete_entry(id2));
        assert!(!cache.delete_entry(id2));
        assert_eq!(cache.entries().len(), 2);
    }

    #[test]
    fn set_translation_respects_edited_and_untranslated_in_range_filters() {
        let mut cache = TimelineCache::new();
        let id1 = cache.insert_segment(1.0, 2.0, "one".into(), 1).unwrap();
        let id2 = cache.insert_segment(5.0, 6.0, "two".into(), 1).unwrap();
        let id3 = cache.insert_segment(8.0, 9.0, "three".into(), 1).unwrap();
        let id4 = cache.insert_segment(20.0, 21.0, "four".into(), 1).unwrap();

        cache.set_translation(id1, "하나".into());
        assert!(cache.update_entry(id2, "two-edited".into(), None));
        assert!(!cache.set_translation(id2, "should-not-overwrite".into()));
        assert_eq!(cache.entries()[1].translated, None);
        assert!(cache.set_retranslation(id2, "둘-재번역".into()));
        assert_eq!(cache.entries()[1].translated.as_deref(), Some("둘-재번역"));
        assert!(cache.entries()[1].edited);

        let missing = cache.untranslated_in_range(4.0, 15.0);
        assert_eq!(missing, vec![(id3, 8.0, "three".into())]);

        let missing_all = cache.untranslated_in_range(0.0, 25.0);
        assert_eq!(
            missing_all,
            vec![(id3, 8.0, "three".into()), (id4, 20.0, "four".into())]
        );
    }

    #[test]
    fn uncovered_gaps_and_coverage_ratio() {
        let mut cache = TimelineCache::new();
        assert_eq!(cache.uncovered_gaps(100.0), vec![(0.0, 100.0)]);
        assert_eq!(cache.coverage_ratio(100.0), 0.0);

        cache.mark_covered(10.0, 40.0);
        cache.mark_covered(60.0, 99.6);
        assert_eq!(cache.uncovered_gaps(100.0), vec![(0.0, 10.0), (40.0, 60.0)]);
        assert!((cache.covered_seconds(100.0) - 69.6).abs() < 1e-6);
        assert!((cache.coverage_ratio(100.0) - 0.696).abs() < 1e-3);

        // Close remaining gaps (leaving <= 0.75s tolerance) -> 100%
        cache.mark_covered(0.0, 10.0);
        cache.mark_covered(40.0, 60.0);
        assert!(cache.uncovered_gaps(100.0).is_empty());
        assert_eq!(cache.coverage_ratio(100.0), 1.0);
    }

    #[test]
    fn backfill_preserves_foreground_translated_and_edited_entries() {
        let mut cache = TimelineCache::new();
        // Foreground entry (gen=1)
        let fg_id = cache.insert_segment(10.0, 11.0, "short".into(), 1).unwrap();
        // Edited entry
        let ed_id = cache.insert_segment(20.0, 21.0, "orig".into(), 0).unwrap();
        cache.update_entry(ed_id, "edited".into(), None);
        // Backfill entry with translation
        let tr_id = cache.insert_segment_backfill(30.0, 31.0, "hello".into()).unwrap();
        cache.set_translation(tr_id, "안녕".into());
        // Plain untranslated backfill entry
        let bg_id = cache.insert_segment_backfill(40.0, 41.0, "hi".into()).unwrap();

        // Backfill must NOT replace foreground, edited, or translated entries even if longer
        assert_eq!(cache.insert_segment_backfill(10.0, 11.2, "much longer foreground".into()), None);
        assert_eq!(cache.insert_segment_backfill(20.0, 21.2, "much longer edited".into()), None);
        assert_eq!(cache.insert_segment_backfill(30.0, 31.2, "much longer translated".into()), None);

        // Backfill MAY replace a shorter untranslated gen=0 entry
        let bg_id2 = cache.insert_segment_backfill(40.0, 41.2, "hi there everyone".into()).unwrap();
        assert_ne!(bg_id, bg_id2);

        assert_eq!(cache.untranslated_count(), 2);
        let all_un = cache.all_untranslated();
        assert_eq!(all_un.len(), 2);
        assert_eq!(all_un[0].0, fg_id);
        assert_eq!(all_un[1].0, bg_id2);
    }

    #[test]
    fn parses_srt_with_bom_crlf_and_multiline_and_roundtrips() {
        let raw = "\u{FEFF}1\r\n00:00:01,250 --> 00:00:03,500\r\n안녕하세요\r\n반갑습니다\r\n\r\n2\r\n00:01:02.000 --> 00:01:04.125 X1:10\r\n잘 가요\r\n";
        let cues = parse_srt_str(raw);
        assert_eq!(cues.len(), 2);
        assert!((cues[0].start - 1.25).abs() < 1e-6);
        assert!((cues[0].end - 3.5).abs() < 1e-6);
        assert_eq!(cues[0].text, "안녕하세요\n반갑습니다");
        assert!((cues[1].start - 62.0).abs() < 1e-6);
        assert!((cues[1].end - 64.125).abs() < 1e-6);
        assert_eq!(cues[1].text, "잘 가요");
    }

    #[test]
    fn companion_path_and_sidecar_discovery_and_pair_export() {
        let p = Path::new(r"C:\Videos\demo.srt");
        assert_eq!(
            companion_original_srt_path(p, "ja"),
            Some(PathBuf::from(r"C:\Videos\demo.ja.srt"))
        );
        assert_eq!(companion_original_srt_path(Path::new(r"C:\Videos\demo.ja.srt"), "ja"), None);

        let dir = std::env::temp_dir().join(format!("snapsub_srt_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let media = dir.join("SampleClip.mp4");
        std::fs::write(&media, b"").unwrap();
        let tr_path = dir.join("SampleClip.srt");
        let ja_path = dir.join("sampleclip.ja.srt");

        let mut cache = TimelineCache::new();
        let id1 = cache.insert_segment(1.0, 2.0, "おはよう。".into(), 1).unwrap();
        cache.set_translation(id1, "좋은 아침.".into());
        let (main_n, comp) = cache.export_srt_pair(&tr_path, true, Some("ja")).unwrap();
        assert_eq!(main_n, 1);
        let (comp_path, comp_n) = comp.unwrap();
        assert_eq!(comp_n, 1);
        assert!(comp_path.is_file());

        // Rename to test case-insensitive sidecar discovery
        let _ = std::fs::rename(&comp_path, &ja_path);
        let found = discover_sidecar_srts(&media, "auto", "ko");
        assert_eq!(found.translated_srt.as_deref(), Some(tr_path.as_path()));
        assert_eq!(found.original_srt.as_ref().map(|(c, _)| c.as_str()), Some("ja"));

        // Single-language translated load should not create redundant companion file
        let tr_cues = parse_srt_file(&tr_path).unwrap();
        let mut c2 = TimelineCache::new();
        assert_eq!(c2.load_from_srts(Some(&tr_cues), None), 1);
        assert!(c2.is_range_covered(0.0, 100.0));
        let single_out = dir.join("single.srt");
        let (_, comp2) = c2.export_srt_pair(&single_out, true, Some("ja")).unwrap();
        assert!(comp2.is_none());

        // Paired load keeps both original and translated
        let ja_cues = parse_srt_file(&ja_path).unwrap();
        let mut c3 = TimelineCache::new();
        assert_eq!(c3.load_from_srts(Some(&tr_cues), Some(&ja_cues)), 1);
        assert_eq!(c3.entries()[0].original, "おはよう。");
        assert_eq!(c3.entries()[0].translated.as_deref(), Some("좋은 아침."));

        // Original-only load marks translated as None
        let mut c4 = TimelineCache::new();
        assert_eq!(c4.load_from_srts(None, Some(&ja_cues)), 1);
        assert_eq!(c4.entries()[0].original, "おはよう。");
        assert_eq!(c4.entries()[0].translated, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_bulk_edit_updates_matches_original_and_translated() {
        let mut cache = TimelineCache::new();
        let id1 = cache.insert_segment(1.0, 2.0, "はい。".into(), 1).unwrap();
        cache.set_translation(id1, "예.".into());
        let id2 = cache.insert_segment(5.0, 6.0, "はい。".into(), 1).unwrap();
        cache.set_translation(id2, "네.".into());
        let id3 = cache.insert_segment(9.0, 10.0, "うん。".into(), 1).unwrap();
        cache.set_translation(id3, "예.".into());
        let id4 = cache.insert_segment(13.0, 14.0, "いいえ。".into(), 1).unwrap();
        cache.set_translation(id4, "아니오.".into());

        // No change -> empty
        assert!(find_bulk_edit_updates(cache.entries(), id1, "はい。", Some("예."), "はい。", Some("예.")).is_empty());

        // Translation-only change matches id3 (same pre-edit translation)
        let tr_only = find_bulk_edit_updates(cache.entries(), id1, "はい。", Some("예."), "はい。", Some("응."));
        assert_eq!(tr_only, vec![(id3, 9.0, "うん。".into(), Some("응.".into()))]);

        // Original-only change matches id2 (same pre-edit original)
        let orig_only = find_bulk_edit_updates(cache.entries(), id1, "はい。", Some("예."), "はい!", Some("예."));
        assert_eq!(orig_only, vec![(id2, 5.0, "はい!".into(), Some("네.".into()))]);

        // Both changed matches id2 (orig) and id3 (tr), excluding id1 and id4
        let both = find_bulk_edit_updates(cache.entries(), id1, "はい。", Some("예."), "はい!", Some("응."));
        assert_eq!(
            both,
            vec![
                (id2, 5.0, "はい!".into(), Some("네.".into())),
                (id3, 9.0, "うん。".into(), Some("응.".into())),
            ]
        );

        // Untranslated pre-edit value must not match other untranslated entries
        let id5 = cache.insert_segment(20.0, 21.0, "あ。".into(), 1).unwrap();
        let id6 = cache.insert_segment(25.0, 26.0, "い。".into(), 1).unwrap();
        let none_match = find_bulk_edit_updates(cache.entries(), id5, "あ。", None, "あ。", Some("아."));
        assert!(none_match.iter().all(|(id, ..)| *id != id6));
    }

    #[test]
    fn partial_cache_roundtrips_untranslated_and_exact_coverage() {
        let mut cache = TimelineCache::new();
        cache.mark_covered(0.0, 20.0);
        let id1 = cache.insert_segment(1.0, 3.0, "こんにちは".into(), 1).unwrap();
        let _id2 = cache.insert_segment(5.0, 7.0, "ありがとう".into(), 1).unwrap();
        cache.set_translation(id1, "안녕하세요".into());

        let (tr_only_srt, tr_count) = format_entries_to_srt(cache.entries(), true, false);
        let (orig_srt, orig_count) = format_entries_to_srt(cache.entries(), false, true);
        let covered = cache.covered_ranges();
        assert_eq!(tr_count, 1);
        assert_eq!(orig_count, 2);
        assert_eq!(covered, vec![(0.0, 20.0)]);

        let tr_cues = parse_srt_str(&tr_only_srt);
        let orig_cues = parse_srt_str(&orig_srt);

        let mut restored = TimelineCache::new();
        let loaded = restored.load_partial_cache(Some(&tr_cues), Some(&orig_cues), &covered);
        assert_eq!(loaded, 2);
        assert!(restored.is_range_covered(0.0, 20.0));
        assert!(!restored.is_range_covered(20.0, 40.0));
        assert_eq!(restored.untranslated_count(), 1);
        assert_eq!(restored.entries()[0].translated.as_deref(), Some("안녕하세요"));
        assert!(restored.entries()[1].translated.is_none());
    }
}
