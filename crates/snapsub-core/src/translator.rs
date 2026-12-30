use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::languages::language_display_name;
use crate::profiles::TranslationProfile;
use crate::style::KoreanStyle;

pub fn api_v1_endpoint(base_url: &str, leaf: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let leaf = leaf.trim().trim_start_matches('/');
    if trimmed.ends_with("/v1") {
        format!("{trimmed}/{leaf}")
    } else {
        format!("{trimmed}/v1/{leaf}")
    }
}

fn extract_host(base_url: &str) -> Option<&str> {
    let trimmed = base_url.trim();
    let after_scheme = match trimmed.split_once("://") {
        Some((_, rest)) => rest,
        None => trimmed,
    };
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, hp)| hp);
    let host = if let Some(after_open) = host_port.strip_prefix('[') {
        after_open
            .split_once(']')
            .map(|(h, _)| h)
            .unwrap_or(after_open)
    } else {
        host_port.split_once(':').map_or(host_port, |(h, _)| h)
    };
    let host = host.trim();
    (!host.is_empty()).then_some(host)
}

pub fn should_send_repeat_penalty(base_url: &str) -> bool {
    let Some(host) = extract_host(base_url).map(str::to_ascii_lowercase) else {
        return true;
    };
    const EXACT_CLOUD_HOSTS: &[&str] = &[
        "api.openai.com",
        "api.anthropic.com",
        "api.groq.com",
        "api.mistral.ai",
        "api.x.ai",
        "api.deepseek.com",
        "api.together.xyz",
        "api.cerebras.ai",
        "api.fireworks.ai",
        "openrouter.ai",
        "api.openrouter.ai",
        "generativelanguage.googleapis.com",
        "api.perplexity.ai",
    ];
    const CLOUD_SUFFIXES: &[&str] = &[
        ".openai.com",
        ".openai.azure.com",
        ".googleapis.com",
        ".openrouter.ai",
    ];
    if EXACT_CLOUD_HOSTS.contains(&host.as_str()) {
        return false;
    }
    if CLOUD_SUFFIXES.iter().any(|suffix| host.ends_with(suffix)) {
        return false;
    }
    true
}

#[derive(Debug, Clone)]
pub struct TranslationConfig {
    pub base_url: String,
    pub model_name: String,
    pub api_key: Option<String>,
    pub source_lang: String,
    pub target_lang: String,
    pub style: KoreanStyle,
    pub context_terms: Vec<String>,
    pub profile: TranslationProfile,
}

#[derive(Clone)]
pub struct TranslatorClient {
    http: reqwest::Client,
    cfg: TranslationConfig,
    style: std::sync::Arc<std::sync::RwLock<KoreanStyle>>,
    profile: std::sync::Arc<std::sync::RwLock<TranslationProfile>>,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    temperature: f32,
    top_p: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    repeat_penalty: Option<f32>,
    max_tokens: u32,
    stream: bool,
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: String,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    #[serde(default)]
    content: Option<String>,
}

impl TranslatorClient {
    pub fn new(cfg: TranslationConfig) -> Result<Self> {
        let style = std::sync::Arc::new(std::sync::RwLock::new(cfg.style));
        let profile = std::sync::Arc::new(std::sync::RwLock::new(cfg.profile.clone()));
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self { http, cfg, style, profile })
    }

    pub fn set_style(&self, style: KoreanStyle) {
        if let Ok(mut guard) = self.style.write() {
            *guard = style;
        }
    }

    pub fn style(&self) -> KoreanStyle {
        self.style.read().map(|g| *g).unwrap_or(self.cfg.style)
    }

    pub fn set_profile(&self, profile: TranslationProfile) {
        if let Ok(mut guard) = self.profile.write() {
            *guard = profile;
        }
    }

    pub fn profile(&self) -> TranslationProfile {
        self.profile.read().map(|g| g.clone()).unwrap_or_else(|_| self.cfg.profile.clone())
    }

    /// Translate a batch of source lines. Returns `Ok(None)` if cancelled by a generation bump.
    pub async fn translate_batch_cancelable(
        &self,
        lines: &[String],
        recent_context: &[(String, String)],
        expected_gen: u64,
        mut gen_rx: watch::Receiver<u64>,
    ) -> Result<Option<Vec<String>>> {
        if lines.is_empty() {
            return Ok(Some(Vec::new()));
        }

        if *gen_rx.borrow_and_update() != expected_gen {
            return Ok(None);
        }

        let fut = self.translate_batch(lines, recent_context);
        tokio::select! {
            res = fut => res.map(Some),
            _ = wait_until_gen_changes(&mut gen_rx, expected_gen) => Ok(None),
        }
    }

    pub async fn translate_batch(
        &self,
        lines: &[String],
        recent_context: &[(String, String)],
    ) -> Result<Vec<String>> {
        if lines.is_empty() {
            return Ok(Vec::new());
        }

        if lines.len() == 1 {
            let one = self.request_chat(&lines[0], false, recent_context).await?;
            return Ok(vec![clean_translated_line(&one)]);
        }

        let numbered = lines
            .iter()
            .enumerate()
            .map(|(i, s)| format!("[{}] {}", i + 1, s.trim()))
            .collect::<Vec<_>>()
            .join("\n");

        let raw = self.request_chat(&numbered, true, recent_context).await?;
        let parsed = parse_batch_translation(&raw, lines.len());

        let mut out = Vec::with_capacity(lines.len());
        for (i, orig) in lines.iter().enumerate() {
            if let Some(t) = parsed.get(&(i + 1))
                && !t.trim().is_empty()
            {
                out.push(t.clone());
            } else {
                // Single-line fallback for any missing index
                let single = self.request_chat(orig, false, recent_context).await?;
                out.push(clean_translated_line(&single));
            }
        }
        Ok(out)
    }

    async fn request_chat(
        &self,
        source_text: &str,
        batch_mode: bool,
        recent_context: &[(String, String)],
    ) -> Result<String> {
        let current_style = self.style();
        let current_profile = self.profile();
        let sys_prompt = build_system_prompt(
            &self.cfg.source_lang,
            &self.cfg.target_lang,
            batch_mode,
            current_style,
            &self.cfg.context_terms,
            &current_profile,
            source_text,
            recent_context,
        );
        let user_prompt = build_user_prompt(
            &self.cfg.model_name,
            &self.cfg.source_lang,
            &self.cfg.target_lang,
            batch_mode,
            current_style,
            source_text,
        );

        let url = api_v1_endpoint(&self.cfg.base_url, "chat/completions");
        let mut req = ChatRequest {
            model: &self.cfg.model_name,
            messages: vec![
                ChatMessage { role: "system", content: sys_prompt },
                ChatMessage { role: "user", content: user_prompt },
            ],
            temperature: 0.0,
            top_p: 0.9,
            repeat_penalty: should_send_repeat_penalty(&self.cfg.base_url).then_some(1.05),
            max_tokens: if batch_mode { 1024 } else { 256 },
            stream: false,
        };

        let api_key = self
            .cfg
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty());

        let resp = loop {
            let mut req_builder = self.http.post(&url).json(&req);
            if let Some(key) = api_key {
                req_builder = req_builder.bearer_auth(key);
            }

            let resp = req_builder
                .send()
                .await
                .with_context(|| format!("translation request failed to {url}"))?;
            if resp.status().is_success() {
                break resp;
            }
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            if status == reqwest::StatusCode::BAD_REQUEST
                && req.repeat_penalty.is_some()
                && body.to_ascii_lowercase().contains("repeat_penalty")
            {
                req.repeat_penalty = None;
                continue;
            }
            bail!("translation server returned {status}: {body}");
        };
        let body: ChatResponse = resp
            .json()
            .await
            .context("failed to parse chat completion JSON")?;
        body.choices
            .into_iter()
            .next()
            .map(|c| strip_thinking_blocks(c.message.content.as_deref().unwrap_or("")))
            .ok_or_else(|| anyhow!("empty choices from translation server"))
    }
}

pub fn build_system_prompt(
    source_lang: &str,
    target_lang: &str,
    batch_mode: bool,
    style: KoreanStyle,
    context_terms: &[String],
    profile: &TranslationProfile,
    source_text: &str,
    recent_context: &[(String, String)],
) -> String {
    let src_name = language_display_name(source_lang);
    let tgt_name = if target_lang.eq_ignore_ascii_case("ko") {
        "Korean"
    } else {
        language_display_name(target_lang)
    };

    let mut prompt = format!(
        "You are a professional video subtitle translator. Translate the following text from {src_name} to {tgt_name}. \
Many subtitles are short everyday speech, casual reactions, or interjections. \
Translate them into natural spoken subtitle style. Keep short reactions concise. \
If ASR text is slightly noisy, choose one concise plausible translation without explaining uncertainty. "
    );

    if target_lang.eq_ignore_ascii_case("ko") {
        let style_instr = match style {
            KoreanStyle::Polite => {
                "Always use natural polite Korean speech style (~요/~세요). Do not use banmal. "
            }
            KoreanStyle::Banmal => {
                "Use natural informal Korean speech style (~어/~야/~지). Avoid polite endings unless required. "
            }
            KoreanStyle::StrictBanmal => {
                "Use strict informal Korean speech style (banmal). Never use polite endings. "
            }
        };
        prompt.push_str(style_instr);
    }

    let profile_section = profile.build_prompt_section(source_text);
    if !profile_section.is_empty() {
        prompt.push('\n');
        prompt.push_str(&profile_section);
        prompt.push(' ');
    }

    if !context_terms.is_empty() {
        prompt.push_str("Domain terms / names for reference: ");
        prompt.push_str(&context_terms.join(", "));
        prompt.push_str(". ");
    }

    if !recent_context.is_empty() {
        prompt.push_str("\nPrevious dialogue context (do NOT re-translate or output these lines):\n");
        for (src, tgt) in recent_context.iter().rev().take(3).rev() {
            prompt.push_str(&format!("- {src} => {tgt}\n"));
        }
    }

    if batch_mode {
        prompt.push_str(
            "The input contains lines numbered [N]. Translate each line separately and prefix the output with the same [N]. \
Do not merge or renumber lines. Output only the translated text.",
        );
    } else {
        prompt.push_str(
            "Do not include any introductory remarks, explanations, or notes. Output only the translated text.",
        );
    }
    prompt
}

pub fn build_user_prompt(
    model_name: &str,
    source_lang: &str,
    target_lang: &str,
    batch_mode: bool,
    style: KoreanStyle,
    text: &str,
) -> String {
    let uses_hymt3 = model_name.to_ascii_lowercase().contains("hy-mt3");
    if !uses_hymt3 || !target_lang.eq_ignore_ascii_case("ko") {
        return text.to_string();
    }
    let src_label = if source_lang.eq_ignore_ascii_case("ja") {
        "일본어 자막"
    } else {
        "자막"
    };
    let header = match (batch_mode, style) {
        (true, KoreanStyle::Polite) => format!(
            "다음 {src_label}을 모두 자연스러운 한국어 존댓말(해요체, ~요/~세요)로 번역하세요. [N] 번호 형식을 유지하고 번역문만 출력하세요:"
        ),
        (true, KoreanStyle::Banmal) => format!(
            "다음 {src_label}을 자연스러운 한국어 반말(~어/~야/~지)로 번역하세요. [N] 번호 형식을 유지하고 번역문만 출력하세요:"
        ),
        (true, KoreanStyle::StrictBanmal) => format!(
            "다음 {src_label}을 존댓말 없이 모두 한국어 반말(~어/~야/~지)로 번역하세요. [N] 번호 형식을 유지하고 번역문만 출력하세요:"
        ),
        (false, KoreanStyle::Polite) => format!(
            "다음 {src_label}을 자연스러운 한국어 존댓말(해요체, ~요/~세요)로 번역하고 번역문만 출력하세요:"
        ),
        (false, KoreanStyle::Banmal) => format!(
            "다음 {src_label}을 자연스러운 한국어 반말(~어/~야/~지)로 번역하고 번역문만 출력하세요:"
        ),
        (false, KoreanStyle::StrictBanmal) => format!(
            "다음 {src_label}을 존댓말 없이 한국어 반말(~어/~야/~지)로 번역하고 번역문만 출력하세요:"
        ),
    };
    format!("{header}\n\n{text}")
}

/// Remove `<think>...</think>` and `<thought>...</thought>` reasoning blocks
/// (case-insensitive), dropping unclosed trailing blocks so internal reasoning
/// never leaks into subtitles.
pub fn strip_thinking_blocks(raw: &str) -> String {
    let mut out = raw.to_string();
    for (open_tag, close_tag) in [("<think>", "</think>"), ("<thought>", "</thought>")] {
        loop {
            let lower = out.to_ascii_lowercase();
            let Some(start) = lower.find(open_tag) else {
                break;
            };
            let content_start = start + open_tag.len();
            if let Some(rel_end) = lower[content_start..].find(close_tag) {
                let end = content_start + rel_end + close_tag.len();
                out.replace_range(start..end, "");
            } else {
                out.truncate(start);
                break;
            }
        }
    }
    out.trim().to_string()
}

/// Parse `[N] translation` lines from batch model output.
pub fn parse_batch_translation(raw: &str, expected_count: usize) -> HashMap<usize, String> {
    let mut parsed: HashMap<usize, String> = HashMap::new();
    let mut current_idx: Option<usize> = None;

    let cleaned = strip_thinking_blocks(raw);
    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((idx, rest)) = parse_numbered_prefix(line) {
            if idx >= 1 && idx <= expected_count {
                parsed.insert(idx, clean_translated_line(rest));
                current_idx = Some(idx);
            } else {
                current_idx = None;
            }
        } else if let Some(idx) = current_idx
            && let Some(existing) = parsed.get_mut(&idx)
        {
            let appended = format!("{} {}", existing, clean_translated_line(line));
            *existing = appended.trim().to_string();
        }
    }

    parsed
}

fn parse_numbered_prefix(line: &str) -> Option<(usize, &str)> {
    // Strict: `[N] text`
    if let Some(after_open) = line.strip_prefix('[')
        && let Some(close) = after_open.find(']')
        && let Ok(n) = after_open[..close].trim().parse::<usize>()
    {
        return Some((n, after_open[close + 1..].trim()));
    }
    // Fallback: `N. text` or `N) text`
    let digit_end = line.find(|c: char| !c.is_ascii_digit()).unwrap_or(0);
    if digit_end > 0 {
        let rest = &line[digit_end..];
        if let Some(after_sep) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))
            && let Ok(n) = line[..digit_end].parse::<usize>()
        {
            return Some((n, after_sep.trim()));
        }
    }
    None
}

pub async fn wait_until_gen_changes(gen_rx: &mut watch::Receiver<u64>, expected_gen: u64) {
    loop {
        if *gen_rx.borrow_and_update() != expected_gen {
            return;
        }
        if gen_rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

pub fn clean_translated_line(s: &str) -> String {
    let stripped = strip_thinking_blocks(s);
    stripped
        .trim_matches(|c| c == '"' || c == '\u{201C}' || c == '\u{201D}')
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_batch_translation_strict_and_fallback() {
        let raw = "[1] 안녕하세요.\n[2] 오늘 날씨 좋네요.\n3. 감사합니다.";
        let map = parse_batch_translation(raw, 3);
        assert_eq!(map.get(&1).map(String::as_str), Some("안녕하세요."));
        assert_eq!(map.get(&2).map(String::as_str), Some("오늘 날씨 좋네요."));
        assert_eq!(map.get(&3).map(String::as_str), Some("감사합니다."));
    }

    #[test]
    fn builds_hymt3_user_style_prompt() {
        let p = build_user_prompt("Hy-MT3-7B-Q4_K_M.gguf", "ja", "ko", true, KoreanStyle::Polite, "[1] こんにちは");
        assert!(p.contains("존댓말"));
        assert!(p.contains("[1] こんにちは"));

        let p_other = build_user_prompt("other-model", "ja", "ko", true, KoreanStyle::Polite, "[1] こんにちは");
        assert_eq!(p_other, "[1] こんにちは");
    }

    #[test]
    fn builds_system_prompt_with_profile_and_matched_terms() {
        use crate::profiles::TranslationTerm;
        let profile = TranslationProfile {
            name: "애니".into(),
            instruction: "고유명사를 유지하세요.".into(),
            terms: vec![
                TranslationTerm { source: "勇者".into(), target: "용사".into(), note: "".into() },
                TranslationTerm { source: "魔王".into(), target: "마왕".into(), note: "".into() },
            ],
            ..Default::default()
        };
        let sys = build_system_prompt("ja", "ko", true, KoreanStyle::Banmal, &[], &profile, "[1] 勇者よ!", &[]);
        assert!(sys.contains("고유명사를 유지하세요."));
        assert!(sys.contains("勇者 => 용사"));
        assert!(!sys.contains("魔王"));
    }

    #[tokio::test]
    async fn wait_until_gen_changes_ignores_stale_unseen_update_for_same_gen() {
        let (tx, rx) = watch::channel(1u64);
        tx.send(2).unwrap();
        let mut rx_clone = rx.clone();

        let res = tokio::time::timeout(
            Duration::from_millis(50),
            wait_until_gen_changes(&mut rx_clone, 2),
        )
        .await;
        assert!(res.is_err(), "wait_until_gen_changes must not fire for matching generation");

        tx.send(3).unwrap();
        let res = tokio::time::timeout(
            Duration::from_millis(200),
            wait_until_gen_changes(&mut rx_clone, 2),
        )
        .await;
        assert!(res.is_ok(), "wait_until_gen_changes must fire when generation changes");
    }

    #[tokio::test]
    async fn wait_until_gen_changes_handles_mismatch_and_closed_sender() {
        let (tx, mut rx) = watch::channel(2u64);
        let res = tokio::time::timeout(
            Duration::from_millis(50),
            wait_until_gen_changes(&mut rx, 1),
        )
        .await;
        assert!(res.is_ok());

        drop(tx);
        let res = tokio::time::timeout(
            Duration::from_millis(50),
            wait_until_gen_changes(&mut rx, 2),
        )
        .await;
        assert!(res.is_err(), "dropping sender must not spuriously cancel matching generation");
    }

    #[test]
    fn normalizes_api_v1_endpoints() {
        assert_eq!(
            api_v1_endpoint("http://127.0.0.1:8080", "chat/completions"),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
        assert_eq!(
            api_v1_endpoint("http://127.0.0.1:8080/", "/models"),
            "http://127.0.0.1:8080/v1/models"
        );
        assert_eq!(
            api_v1_endpoint("https://api.openai.com/v1", "chat/completions"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            api_v1_endpoint("https://openrouter.ai/api/v1/", "models"),
            "https://openrouter.ai/api/v1/models"
        );
    }

    #[test]
    fn strips_thinking_and_thought_blocks() {
        assert_eq!(
            strip_thinking_blocks("<think>内部思考中...</think>\n안녕하세요."),
            "안녕하세요."
        );
        assert_eq!(
            strip_thinking_blocks("<thought>translate politely</thought>반갑습니다."),
            "반갑습니다."
        );
        assert_eq!(
            strip_thinking_blocks("<THINK>draft 1</THINK>감사합니다.<think>draft 2</think>"),
            "감사합니다."
        );
        assert_eq!(
            strip_thinking_blocks("네, 알겠어요.<think>truncated reasoning without closing tag"),
            "네, 알겠어요."
        );
        assert_eq!(strip_thinking_blocks("<think>unclosed only"), "");
    }

    #[test]
    fn parses_batch_translation_after_thinking_block() {
        let raw = "<think>まず1行目を訳して、次に2行目。</think>\n[1] 안녕하세요.\n[2] 괜찮아요.";
        let map = parse_batch_translation(raw, 2);
        assert_eq!(map.get(&1).map(String::as_str), Some("안녕하세요."));
        assert_eq!(map.get(&2).map(String::as_str), Some("괜찮아요."));
    }

    #[test]
    fn omits_repeat_penalty_for_cloud_hosts_only() {
        assert!(!should_send_repeat_penalty("https://api.openai.com/v1"));
        assert!(!should_send_repeat_penalty("https://my-resource.openai.azure.com/openai/deployments/gpt-4o"));
        assert!(!should_send_repeat_penalty("https://generativelanguage.googleapis.com/v1beta/openai"));
        assert!(!should_send_repeat_penalty("https://openrouter.ai/api/v1"));
        assert!(!should_send_repeat_penalty("https://api.groq.com/openai/v1"));
        assert!(!should_send_repeat_penalty("https://api.deepseek.com/v1"));

        assert!(should_send_repeat_penalty("http://127.0.0.1:8080"));
        assert!(should_send_repeat_penalty("http://192.168.0.10:11434"));
        assert!(should_send_repeat_penalty("https://ollama.example.duckdns.org/v1"));
    }

    #[test]
    fn chat_request_serializes_optional_repeat_penalty() {
        let without = ChatRequest {
            model: "gpt-4o-mini",
            messages: vec![],
            temperature: 0.0,
            top_p: 0.9,
            repeat_penalty: None,
            max_tokens: 256,
            stream: false,
        };
        let v_without = serde_json::to_value(&without).unwrap();
        assert!(v_without.get("repeat_penalty").is_none());

        let with = ChatRequest {
            model: "gemma3:4b",
            messages: vec![],
            temperature: 0.0,
            top_p: 0.9,
            repeat_penalty: Some(1.05),
            max_tokens: 256,
            stream: false,
        };
        let v_with = serde_json::to_value(&with).unwrap();
        assert!(v_with.get("repeat_penalty").is_some());
    }
}
