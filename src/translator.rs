use std::collections::{HashMap, VecDeque};
use std::net::TcpListener;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::watch;

use crate::config::KoreanStyle;
use crate::languages::language_display_name;
use crate::profiles::TranslationProfile;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct LlamaServerHandle {
    child: Option<Child>,
    stderr_task: Option<tokio::task::JoinHandle<()>>,
    pub base_url: String,
    #[allow(dead_code)]
    pub port: u16,
}

impl LlamaServerHandle {
    pub async fn spawn(llama_server_path: &Path, model_path: &Path) -> Result<Self> {
        let port = pick_free_port()?;
        let base_url = format!("http://127.0.0.1:{port}");

        let mut cmd = Command::new(llama_server_path);
        cmd.arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("-m")
            .arg(model_path)
            .arg("-ngl")
            .arg("99")
            .arg("-c")
            .arg("4096")
            .arg("--parallel")
            .arg("1")
            .arg("--no-webui")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .stdin(Stdio::null())
            .kill_on_drop(true);

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn llama-server at {}", llama_server_path.display()))?;

        // Continuously drain stderr so the OS pipe buffer (4 KB on Windows) can never fill and deadlock llama-server.
        let (stderr_ring, stderr_task) = match child.stderr.take() {
            Some(stderr) => {
                let ring = Arc::new(StdMutex::new(VecDeque::with_capacity(30)));
                let task = tokio::spawn(drain_reader_to_ring(stderr, ring.clone(), 30));
                (ring, Some(task))
            }
            None => (Arc::new(StdMutex::new(VecDeque::new())), None),
        };

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()?;
        let health_url = format!("{base_url}/health");
        let deadline = Instant::now() + Duration::from_secs(90);

        while Instant::now() < deadline {
            if let Some(status) = child.try_wait()? {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let stderr_msg = format_ring_snippet(&stderr_ring);
                if let Some(task) = stderr_task {
                    task.abort();
                }
                bail!("llama-server exited early ({status}): {stderr_msg}");
            }

            if let Ok(resp) = client.get(&health_url).send().await
                && resp.status().is_success()
            {
                return Ok(Self { child: Some(child), stderr_task, base_url, port });
            }

            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        let _ = child.kill().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let stderr_msg = format_ring_snippet(&stderr_ring);
        if let Some(task) = stderr_task {
            task.abort();
        }
        bail!("timed out waiting for llama-server health at {health_url}: {stderr_msg}");
    }

    pub async fn shutdown(mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
    }
}

impl Drop for LlamaServerHandle {
    fn drop(&mut self) {
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
        }
    }
}

async fn drain_reader_to_ring<R: AsyncRead + Unpin + Send + 'static>(
    reader: R,
    ring: Arc<StdMutex<VecDeque<String>>>,
    max_lines: usize,
) {
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Ok(mut buf) = ring.lock() {
            if buf.len() >= max_lines {
                buf.pop_front();
            }
            buf.push_back(line);
        }
    }
}

fn format_ring_snippet(ring: &Arc<StdMutex<VecDeque<String>>>) -> String {
    ring.lock()
        .map(|buf| buf.iter().cloned().collect::<Vec<_>>().join("\n").trim().to_string())
        .unwrap_or_default()
}

fn pick_free_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").context("failed to bind ephemeral port")?;
    Ok(listener.local_addr()?.port())
}

pub fn api_v1_endpoint(base_url: &str, leaf: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let leaf = leaf.trim().trim_start_matches('/');
    if trimmed.ends_with("/v1") {
        format!("{trimmed}/{leaf}")
    } else {
        format!("{trimmed}/v1/{leaf}")
    }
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
    repeat_penalty: f32,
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
    content: String,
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
        let req = ChatRequest {
            model: &self.cfg.model_name,
            messages: vec![
                ChatMessage { role: "system", content: sys_prompt },
                ChatMessage { role: "user", content: user_prompt },
            ],
            temperature: 0.0,
            top_p: 0.9,
            repeat_penalty: 1.05,
            max_tokens: if batch_mode { 1024 } else { 256 },
            stream: false,
        };

        let mut req_builder = self.http.post(&url).json(&req);
        if let Some(key) = self
            .cfg
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            req_builder = req_builder.bearer_auth(key);
        }

        let resp = req_builder
            .send()
            .await
            .with_context(|| format!("translation request failed to {url}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("translation server returned {status}: {body}");
        }
        let body: ChatResponse = resp
            .json()
            .await
            .context("failed to parse chat completion JSON")?;
        body.choices
            .into_iter()
            .next()
            .map(|c| c.message.content.trim().to_string())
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

/// Parse `[N] translation` lines from batch model output.
pub fn parse_batch_translation(raw: &str, expected_count: usize) -> HashMap<usize, String> {
    let mut parsed: HashMap<usize, String> = HashMap::new();
    let mut current_idx: Option<usize> = None;

    for raw_line in raw.trim().lines() {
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

pub(crate) async fn wait_until_gen_changes(gen_rx: &mut watch::Receiver<u64>, expected_gen: u64) {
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
    let trimmed = s.trim();
    trimmed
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
        // Simulate run_translation_worker calling borrow() instead of borrow_and_update()
        tx.send(2).unwrap();
        let mut rx_clone = rx.clone();

        // Value is already 2 == expected_gen, so must NOT resolve immediately even though unseen
        let res = tokio::time::timeout(
            Duration::from_millis(50),
            wait_until_gen_changes(&mut rx_clone, 2),
        )
        .await;
        assert!(res.is_err(), "wait_until_gen_changes must not fire for matching generation");

        // Bumping generation to 3 must resolve immediately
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
        // Already mismatched -> returns immediately
        let res = tokio::time::timeout(
            Duration::from_millis(50),
            wait_until_gen_changes(&mut rx, 1),
        )
        .await;
        assert!(res.is_ok());

        // Sender dropped while value still matches -> must NOT cancel
        drop(tx);
        let res = tokio::time::timeout(
            Duration::from_millis(50),
            wait_until_gen_changes(&mut rx, 2),
        )
        .await;
        assert!(res.is_err(), "dropping sender must not spuriously cancel matching generation");
    }

    #[tokio::test]
    async fn stderr_drain_does_not_block_on_large_output() {
        use tokio::io::AsyncWriteExt;
        let (mut writer, reader) = tokio::io::duplex(4096);
        let ring = Arc::new(StdMutex::new(VecDeque::with_capacity(30)));
        let drain_task = tokio::spawn(drain_reader_to_ring(reader, ring.clone(), 30));

        // Write > 64 KB across 1000 lines (far larger than Windows 4 KB pipe buffer)
        let write_fut = async {
            for i in 0..1000 {
                let line = format!("llama log line {i:04}: ................................................\n");
                writer.write_all(line.as_bytes()).await.unwrap();
            }
            writer.shutdown().await.unwrap();
        };

        let res = tokio::time::timeout(Duration::from_secs(5), write_fut).await;
        assert!(res.is_ok(), "writer must not block while draining > 64 KB");
        tokio::time::timeout(Duration::from_secs(5), drain_task)
            .await
            .unwrap()
            .unwrap();

        let snippet = format_ring_snippet(&ring);
        let line_count = snippet.lines().count();
        assert_eq!(line_count, 30);
        assert!(snippet.contains("llama log line 0999:"));
        assert!(!snippet.contains("llama log line 0000:"));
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
}
