use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::AppPaths;

pub const DEFAULT_PROFILE_NAME: &str = "없음";

fn default_match_mode() -> String {
    "exact".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationTerm {
    pub source: String,
    pub target: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextCorrection {
    pub source: String,
    pub target: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleFilter {
    pub pattern: String,
    #[serde(rename = "match", default = "default_match_mode")]
    pub match_mode: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationProfile {
    pub name: String,
    #[serde(default)]
    pub instruction: String,
    #[serde(default)]
    pub terms: Vec<TranslationTerm>,
    #[serde(default)]
    pub corrections: Vec<TextCorrection>,
    #[serde(default)]
    pub subtitle_filters: Vec<SubtitleFilter>,
}

impl Default for TranslationProfile {
    fn default() -> Self {
        Self {
            name: DEFAULT_PROFILE_NAME.to_string(),
            instruction: String::new(),
            terms: Vec::new(),
            corrections: Vec::new(),
            subtitle_filters: Vec::new(),
        }
    }
}

impl TranslationProfile {
    pub fn upsert_term(&mut self, source: String, target: String, note: String) -> bool {
        let src = source.trim().to_string();
        let tgt = target.trim().to_string();
        let nt = note.trim().to_string();
        if let Some(existing) = self.terms.iter_mut().find(|t| t.source.trim() == src) {
            existing.target = tgt;
            if !nt.is_empty() {
                existing.note = nt;
            }
            return false;
        }
        self.terms.push(TranslationTerm {
            source: src,
            target: tgt,
            note: nt,
        });
        true
    }

    pub fn upsert_correction(&mut self, source: String, target: String, note: String) -> bool {
        let src = source.trim().to_string();
        let tgt = target.trim().to_string();
        let nt = note.trim().to_string();
        if let Some(existing) = self.corrections.iter_mut().find(|c| c.source.trim() == src) {
            existing.target = tgt;
            if !nt.is_empty() {
                existing.note = nt;
            }
            return false;
        }
        self.corrections.push(TextCorrection {
            source: src,
            target: tgt,
            note: nt,
        });
        true
    }
}

/// Extract the minimal differing middle span between `old` and `new` by stripping common
/// Unicode character prefixes and suffixes. Falls back to the full trimmed strings if one
/// side becomes empty (pure insertion or deletion).
pub fn extract_changed_span(old: &str, new: &str) -> Option<(String, String)> {
    let old_t = old.trim();
    let new_t = new.trim();
    if old_t.is_empty() || new_t.is_empty() || old_t == new_t {
        return None;
    }

    let old_chars: Vec<char> = old_t.chars().collect();
    let new_chars: Vec<char> = new_t.chars().collect();

    let mut prefix = 0usize;
    let min_len = old_chars.len().min(new_chars.len());
    while prefix < min_len && old_chars[prefix] == new_chars[prefix] {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix < (old_chars.len() - prefix)
        && suffix < (new_chars.len() - prefix)
        && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let before: String = old_chars[prefix..old_chars.len() - suffix].iter().collect();
    let after: String = new_chars[prefix..new_chars.len() - suffix].iter().collect();
    let before_t = before.trim();
    let after_t = after.trim();
    if before_t.is_empty() || after_t.is_empty() {
        return Some((old_t.to_string(), new_t.to_string()));
    }
    Some((before_t.to_string(), after_t.to_string()))
}

#[derive(Debug, Serialize)]
struct ProfilesFile<'a> {
    profiles: &'a [TranslationProfile],
}

pub fn profiles_path(paths: &AppPaths) -> PathBuf {
    paths.home.join("config").join("translation-profiles.json")
}

pub fn default_profiles() -> Vec<TranslationProfile> {
    vec![
        TranslationProfile {
            name: DEFAULT_PROFILE_NAME.to_string(),
            instruction: String::new(),
            terms: Vec::new(),
            corrections: Vec::new(),
            subtitle_filters: Vec::new(),
        },
        TranslationProfile {
            name: "AV".to_string(),
            instruction: "성인 영상 자막의 맥락과 직접적인 표현을 임의로 순화하지 않는다. 화자의 말투와 관계를 유지하되, 원문보다 더 노골적으로 만들지는 않는다.".to_string(),
            terms: Vec::new(),
            corrections: Vec::new(),
            subtitle_filters: Vec::new(),
        },
        TranslationProfile {
            name: "애니메이션".to_string(),
            instruction: "캐릭터의 개성과 말투를 살려 번역한다. 고유명사, 기술명, 작품 내 용어는 문맥상 일관되게 유지한다.".to_string(),
            terms: Vec::new(),
            corrections: Vec::new(),
            subtitle_filters: Vec::new(),
        },
    ]
}

fn parse_profiles_json(raw_text: &str) -> Result<Vec<TranslationProfile>> {
    let cleaned = raw_text.trim_start_matches('\u{feff}');
    let root: Value = serde_json::from_str(cleaned).context("invalid translation profiles JSON")?;
    let mut out = Vec::new();
    let raw_profiles = root.get("profiles");

    if let Some(Value::Array(items)) = raw_profiles {
        for item in items {
            if let Some(p) = profile_from_value(item, "") {
                upsert_profile(&mut out, p);
            }
        }
    } else if let Some(Value::Object(map)) = raw_profiles {
        for (name, item) in map {
            if let Some(p) = profile_from_value(item, name) {
                upsert_profile(&mut out, p);
            }
        }
    }
    Ok(out)
}

fn profile_from_value(item: &Value, fallback_name: &str) -> Option<TranslationProfile> {
    let obj = item.as_object()?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_name)
        .trim()
        .to_string();
    if name.is_empty() {
        return None;
    }

    let instruction = obj
        .get("instruction")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let mut terms = Vec::new();
    if let Some(Value::Array(arr)) = obj.get("terms") {
        for raw_term in arr {
            let Some(t) = raw_term.as_object() else { continue };
            let source = t.get("source").and_then(Value::as_str).unwrap_or("").trim();
            let target = t.get("target").and_then(Value::as_str).unwrap_or("").trim();
            if !source.is_empty() && !target.is_empty() {
                terms.push(TranslationTerm {
                    source: source.to_string(),
                    target: target.to_string(),
                    note: t.get("note").and_then(Value::as_str).unwrap_or("").trim().to_string(),
                });
            }
        }
    }

    let mut corrections = Vec::new();
    if let Some(Value::Array(arr)) = obj.get("corrections") {
        for raw_rule in arr {
            let Some(r) = raw_rule.as_object() else { continue };
            let source = r.get("source").and_then(Value::as_str).unwrap_or("").trim();
            let target = r.get("target").and_then(Value::as_str).unwrap_or("").trim();
            if !source.is_empty() && !target.is_empty() {
                corrections.push(TextCorrection {
                    source: source.to_string(),
                    target: target.to_string(),
                    note: r.get("note").and_then(Value::as_str).unwrap_or("").trim().to_string(),
                });
            }
        }
    }

    let mut subtitle_filters = Vec::new();
    if let Some(Value::Array(arr)) = obj.get("subtitle_filters") {
        for raw_rule in arr {
            let Some(r) = raw_rule.as_object() else { continue };
            let pattern = r.get("pattern").and_then(Value::as_str).unwrap_or("").trim();
            if pattern.is_empty() {
                continue;
            }
            let raw_match = r
                .get("match")
                .and_then(Value::as_str)
                .unwrap_or("exact")
                .trim()
                .to_ascii_lowercase();
            let match_mode = if raw_match == "contains" {
                "contains".to_string()
            } else {
                "exact".to_string()
            };
            subtitle_filters.push(SubtitleFilter {
                pattern: pattern.to_string(),
                match_mode,
                note: r.get("note").and_then(Value::as_str).unwrap_or("").trim().to_string(),
            });
        }
    }

    Some(TranslationProfile {
        name,
        instruction,
        terms,
        corrections,
        subtitle_filters,
    })
}

fn upsert_profile(list: &mut Vec<TranslationProfile>, profile: TranslationProfile) {
    if let Some(existing) = list.iter_mut().find(|p| p.name == profile.name) {
        *existing = profile;
    } else {
        list.push(profile);
    }
}

pub fn load_profiles(path: &Path) -> Vec<TranslationProfile> {
    let defaults = default_profiles();
    if !path.is_file() {
        return defaults;
    }
    let Ok(raw) = std::fs::read_to_string(path) else {
        return defaults;
    };
    let Ok(mut loaded) = parse_profiles_json(&raw) else {
        return defaults;
    };
    if loaded.is_empty() {
        return defaults;
    }
    for def in defaults {
        if !loaded.iter().any(|p| p.name == def.name) {
            loaded.push(def);
        }
    }
    loaded
}

pub fn save_profiles(profiles: &[TranslationProfile], path: &Path) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let tmp = path.with_extension("json.part");
    let mut json = serde_json::to_string_pretty(&ProfilesFile { profiles })?;
    json.push('\n');
    std::fs::write(&tmp, json).with_context(|| format!("failed to write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("failed to save {}", path.display()))?;
    Ok(())
}

pub fn find_profile(profiles: &[TranslationProfile], name: &str) -> TranslationProfile {
    let target = name.trim();
    profiles
        .iter()
        .find(|p| p.name == target)
        .or_else(|| profiles.iter().find(|p| p.name == DEFAULT_PROFILE_NAME))
        .cloned()
        .unwrap_or_default()
}

pub fn import_profiles_from(src: &Path, existing: &mut Vec<TranslationProfile>) -> Result<usize> {
    let raw = std::fs::read_to_string(src)
        .with_context(|| format!("failed to read {}", src.display()))?;
    let imported = parse_profiles_json(&raw)?;
    let count = imported.len();
    for profile in imported {
        upsert_profile(existing, profile);
    }
    Ok(count)
}

impl TranslationProfile {
    /// Apply ASR text corrections and subtitle filters. Returns `None` if filtered out.
    pub fn apply_to_asr_text(&self, text: &str) -> Option<String> {
        let mut out = text.to_string();
        for rule in &self.corrections {
            if !rule.source.is_empty() && out.contains(&rule.source) {
                out = out.replace(&rule.source, &rule.target);
            }
        }
        let trimmed = out.trim();
        for filter in &self.subtitle_filters {
            if filter.pattern.is_empty() {
                continue;
            }
            let matched = if filter.match_mode == "contains" {
                trimmed.contains(&filter.pattern)
            } else {
                trimmed == filter.pattern
            };
            if matched {
                return None;
            }
        }
        Some(out)
    }

    /// Extract deduplicated phrases to bias TinyASR beam search.
    pub fn asr_context_phrases(&self) -> Vec<String> {
        let mut phrases = Vec::new();
        for term in &self.terms {
            let s = term.source.trim();
            if !s.is_empty() && !phrases.iter().any(|p| p == s) {
                phrases.push(s.to_string());
            }
        }
        for rule in &self.corrections {
            let s = rule.target.trim();
            if !s.is_empty() && !phrases.iter().any(|p| p == s) {
                phrases.push(s.to_string());
            }
        }
        phrases
    }

    /// Build the Kotoba-compatible instruction + matched-terminology section for system prompts.
    pub fn build_prompt_section(&self, source_text: &str) -> String {
        let mut parts = Vec::new();
        let instr = self.instruction.trim();
        if !instr.is_empty() {
            parts.push(format!("Additional translation instructions: {instr} "));
        }
        let matched: Vec<String> = self
            .terms
            .iter()
            .filter(|t| !t.source.is_empty() && source_text.contains(&t.source))
            .map(|t| {
                if t.note.trim().is_empty() {
                    format!("- {} => {}", t.source, t.target)
                } else {
                    format!("- {} => {} ({})", t.source, t.target, t.note.trim())
                }
            })
            .collect();
        if !matched.is_empty() {
            parts.push(format!(
                "Use the following terminology references when they fit the sentence and context. \
Do not blindly replace a word if that would make the translation unnatural or change its meaning:\n{}\n",
                matched.join("\n")
            ));
        }
        parts.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_kotoba_array_map_and_bom_formats() {
        let arr_json = "\u{feff}{\"profiles\":[{\"name\":\"작품A\",\"instruction\":\"지침\",\"terms\":[{\"source\":\"先輩\",\"target\":\"선배\",\"note\":\"호칭\"}],\"corrections\":[{\"source\":\"同点\",\"target\":\"童貞\"}],\"subtitle_filters\":[{\"pattern\":\"ご視聴\",\"match\":\"contains\"},{\"pattern\":\"ん\",\"match\":\"invalid\"}]}]}";
        let loaded = parse_profiles_json(arr_json).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "작품A");
        assert_eq!(loaded[0].terms[0].target, "선배");
        assert_eq!(loaded[0].terms[0].note, "호칭");
        assert_eq!(loaded[0].corrections[0].target, "童貞");
        assert_eq!(loaded[0].subtitle_filters[0].match_mode, "contains");
        assert_eq!(loaded[0].subtitle_filters[1].match_mode, "exact");

        let map_json = "{\"profiles\":{\"Custom\":{\"instruction\":\"테스트\",\"terms\":[{\"source\":\"A\",\"target\":\"B\"}]}}}";
        let map_loaded = parse_profiles_json(map_json).unwrap();
        assert_eq!(map_loaded.len(), 1);
        assert_eq!(map_loaded[0].name, "Custom");
        assert_eq!(map_loaded[0].terms[0].source, "A");
    }

    #[test]
    fn roundtrips_kotoba_json_schema_with_match_key() {
        let profile = TranslationProfile {
            name: "테스트".into(),
            instruction: "자연스럽게".into(),
            terms: vec![TranslationTerm { source: "先輩".into(), target: "선배".into(), note: "".into() }],
            corrections: vec![TextCorrection { source: "同点".into(), target: "童貞".into(), note: "".into() }],
            subtitle_filters: vec![SubtitleFilter {
                pattern: "チャンネル登録".into(),
                match_mode: "contains".into(),
                note: "아웃트로".into(),
            }],
        };
        let serialized = serde_json::to_string(&ProfilesFile { profiles: &[profile] }).unwrap();
        assert!(serialized.contains("\"match\":\"contains\""));
        assert!(!serialized.contains("match_mode"));
        let parsed = parse_profiles_json(&serialized).unwrap();
        assert_eq!(parsed[0].subtitle_filters[0].match_mode, "contains");
    }

    #[test]
    fn applies_corrections_and_subtitle_filters() {
        let profile = TranslationProfile {
            name: "AV".into(),
            corrections: vec![TextCorrection { source: "同点".into(), target: "童貞".into(), note: "".into() }],
            subtitle_filters: vec![
                SubtitleFilter { pattern: "ん".into(), match_mode: "exact".into(), note: "".into() },
                SubtitleFilter { pattern: "ご視聴".into(), match_mode: "contains".into(), note: "".into() },
            ],
            ..Default::default()
        };
        assert_eq!(profile.apply_to_asr_text("同点彼氏"), Some("童貞彼氏".into()));
        assert_eq!(profile.apply_to_asr_text("ん"), None);
        assert_eq!(profile.apply_to_asr_text("うん"), Some("うん".into()));
        assert_eq!(profile.apply_to_asr_text("ご視聴ありがとうございました"), None);
    }

    #[test]
    fn builds_prompt_only_with_matched_terms_and_extracts_asr_phrases() {
        let profile = TranslationProfile {
            name: "애니".into(),
            instruction: "캐릭터 말투 유지".into(),
            terms: vec![
                TranslationTerm { source: "先輩".into(), target: "선배".into(), note: "호칭".into() },
                TranslationTerm { source: "魔王".into(), target: "마왕".into(), note: "".into() },
            ],
            corrections: vec![TextCorrection { source: "同点".into(), target: "童貞".into(), note: "".into() }],
            subtitle_filters: Vec::new(),
        };
        let section = profile.build_prompt_section("先輩、おはようございます。");
        assert!(section.contains("캐릭터 말투 유지"));
        assert!(section.contains("先輩 => 선배 (호칭)"));
        assert!(!section.contains("魔王"));

        let phrases = profile.asr_context_phrases();
        assert_eq!(phrases, vec!["先輩", "魔王", "童貞"]);
    }

    #[test]
    fn extracts_changed_span_and_upserts_rules() {
        assert_eq!(
            extract_changed_span("同点に。", "童貞に。"),
            Some(("同点".into(), "童貞".into()))
        );
        assert_eq!(
            extract_changed_span("やっぱり同点じゃないの?", "やっぱり童貞じゃないの?"),
            Some(("同点".into(), "童貞".into()))
        );
        assert_eq!(extract_changed_span("同じ文", "同じ文"), None);
        assert_eq!(extract_changed_span("", "新規"), None);
        // Pure insertion falls back to full trimmed strings
        assert_eq!(
            extract_changed_span("안녕", "안녕하세요"),
            Some(("안녕".into(), "안녕하세요".into()))
        );

        let mut p = TranslationProfile::default();
        assert!(p.upsert_term("先輩".into(), "선배".into(), "".into()));
        assert!(!p.upsert_term("先輩".into(), "형".into(), "맥락 수정".into()));
        assert_eq!(p.terms.len(), 1);
        assert_eq!(p.terms[0].target, "형");
        assert_eq!(p.terms[0].note, "맥락 수정");

        assert!(p.upsert_correction("同点".into(), "童貞".into(), "".into()));
        assert!(!p.upsert_correction("同点".into(), "童貞".into(), "자주 오인식".into()));
        assert_eq!(p.corrections.len(), 1);
        assert_eq!(p.corrections[0].note, "자주 오인식");
    }
}
