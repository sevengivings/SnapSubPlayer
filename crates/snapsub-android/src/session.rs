use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};

use snapsub_core::asr::{TinyAsrEngine, detect_language};
use snapsub_core::cache::{TimelineCache, format_entries_to_srt, parse_srt_str};
use snapsub_core::languages::{
    all_supported_languages, is_cjk_lang, normalize_lang_code, pack_for_lang, tzf_filename,
};
use snapsub_core::profiles::{
    DEFAULT_PROFILE_NAME, TranslationProfile, find_profile, parse_profiles_json,
};
use snapsub_core::style::KoreanStyle;
use snapsub_core::translator::{TranslationConfig, TranslatorClient, api_v1_endpoint};

#[derive(Debug, Clone, Deserialize)]
pub struct SessionInitConfig {
    pub tzf_path: Option<String>,
    pub vad_path: Option<String>,
    pub source_lang: String,
    #[serde(default = "default_target_lang")]
    pub target_lang: String,
    #[serde(default = "default_style_str")]
    pub style: String,
    #[serde(default = "default_threads")]
    pub threads: usize,
    #[serde(default = "default_beam")]
    pub beam: usize,
    #[serde(default)]
    pub translate: bool,
    pub api_url: Option<String>,
    pub api_model: Option<String>,
    pub api_key: Option<String>,
    #[serde(default)]
    pub context_terms: Vec<String>,
    #[serde(default)]
    pub profile_json: Option<String>,
    #[serde(default)]
    pub profile_name: Option<String>,
}

fn default_target_lang() -> String {
    "ko".to_string()
}

fn default_style_str() -> String {
    "polite".to_string()
}

fn default_threads() -> usize {
    4
}

fn default_beam() -> usize {
    4
}

#[derive(Debug, Clone, Serialize)]
pub struct SupportedLanguageDto {
    pub code: &'static str,
    pub display_name: &'static str,
    pub pack_gz: &'static str,
    pub tzf_name: String,
    pub is_cjk: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PackInfoDto {
    pub ok: bool,
    pub code: Option<&'static str>,
    pub display_name: Option<&'static str>,
    pub pack_gz: Option<&'static str>,
    pub tzf_name: Option<String>,
    pub is_cjk: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetectLangResult {
    pub ok: bool,
    pub lang: Option<String>,
    pub confidence: f32,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiTestResult {
    pub ok: bool,
    pub message: String,
    pub model: Option<String>,
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowResult {
    pub ok: bool,
    pub inserted: usize,
    pub translated: usize,
    pub cancelled: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActiveSubtitleDto {
    pub visible: bool,
    pub id: Option<u64>,
    pub original: String,
    pub translated: Option<String>,
    pub total_cues: usize,
    pub translated_cues: usize,
    pub pending_translations: usize,
    pub translate_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SrtExportResult {
    pub ok: bool,
    pub source_lang: String,
    pub total_cues: usize,
    pub translated_cues: usize,
    pub translated_srt: String,
    pub translated_only_srt: String,
    pub original_srt: String,
    pub covered: Vec<[f64; 2]>,
}

pub fn parse_korean_style(raw: &str) -> KoreanStyle {
    match raw.trim().to_ascii_lowercase().as_str() {
        "banmal" => KoreanStyle::Banmal,
        "strict-banmal" | "strict_banmal" | "strictbanmal" => KoreanStyle::StrictBanmal,
        _ => KoreanStyle::Polite,
    }
}

pub fn supported_languages_json() -> String {
    let list: Vec<SupportedLanguageDto> = all_supported_languages()
        .iter()
        .map(|info| SupportedLanguageDto {
            code: info.code,
            display_name: info.display_name,
            pack_gz: info.pack_gz,
            tzf_name: tzf_filename(info.pack_gz),
            is_cjk: info.is_cjk,
        })
        .collect();
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string())
}

pub fn pack_for_lang_json(lang: &str) -> String {
    let dto = match normalize_lang_code(lang) {
        Some(code) => {
            let pack_gz = pack_for_lang(code);
            PackInfoDto {
                ok: pack_gz.is_some(),
                code: Some(code),
                display_name: snapsub_core::languages::lang_info(code).map(|i| i.display_name),
                pack_gz,
                tzf_name: pack_gz.map(tzf_filename),
                is_cjk: is_cjk_lang(code),
            }
        }
        None => PackInfoDto {
            ok: false,
            code: None,
            display_name: None,
            pack_gz: None,
            tzf_name: None,
            is_cjk: false,
        },
    };
    serde_json::to_string(&dto).unwrap_or_else(|_| r#"{"ok":false}"#.to_string())
}

pub fn decompress_gzip_atomic(src: &Path, dst: &Path) -> Result<()> {
    let file = std::fs::File::open(src)
        .with_context(|| format!("failed to open gzip source {}", src.display()))?;
    let mut decoder = GzDecoder::new(file);

    if let Some(parent) = dst.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create dir {}", parent.display()))?;
    }

    let part_path = dst.with_extension(format!(
        "{}.part",
        dst.extension().and_then(|e| e.to_str()).unwrap_or("bin")
    ));
    let _ = std::fs::remove_file(&part_path);
    let mut out = std::fs::File::create(&part_path)
        .with_context(|| format!("failed to create temp file {}", part_path.display()))?;
    std::io::copy(&mut decoder, &mut out)
        .with_context(|| format!("failed to decompress {} -> {}", src.display(), dst.display()))?;
    out.flush()?;
    drop(out);

    let _ = std::fs::remove_file(dst);
    std::fs::rename(&part_path, dst)
        .with_context(|| format!("failed to move {} -> {}", part_path.display(), dst.display()))?;
    Ok(())
}

pub fn detect_language_from_files(tinylid_path: &Path, vad_path: &Path, pcm: &[f32]) -> DetectLangResult {
    match detect_language(tinylid_path, vad_path, pcm) {
        Ok((lang, confidence)) => {
            let normalized = normalize_lang_code(&lang)
                .map(ToString::to_string)
                .unwrap_or(lang);
            DetectLangResult {
                ok: true,
                lang: Some(normalized),
                confidence,
                error: None,
            }
        }
        Err(err) => DetectLangResult {
            ok: false,
            lang: None,
            confidence: 0.0,
            error: Some(format!("{err:#}")),
        },
    }
}

fn parse_models_response(v: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    let push_unique = |out: &mut Vec<String>, raw: &str| {
        let id = raw.trim();
        if !id.is_empty() && !out.iter().any(|existing| existing == id) {
            out.push(id.to_string());
        }
    };

    if let Some(arr) = v.get("data").and_then(|d| d.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|id| id.as_str()) {
                push_unique(&mut out, id);
            }
        }
    }

    if out.is_empty()
        && let Some(arr) = v.get("models").and_then(|d| d.as_array())
    {
        for item in arr {
            if let Some(id) = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(|id| id.as_str())
            {
                push_unique(&mut out, id);
            }
        }
    }

    out
}

pub fn test_api_connection(api_url: &str, api_key: Option<&str>) -> ApiTestResult {
    let base = api_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return ApiTestResult {
            ok: false,
            message: "API URL이 비어 있습니다.".to_string(),
            model: None,
            models: Vec::new(),
        };
    }

    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            return ApiTestResult {
                ok: false,
                message: format!("런타임 초기화 실패: {err}"),
                model: None,
                models: Vec::new(),
            };
        }
    };

    rt.block_on(async move {
        let http = match reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
        {
            Ok(c) => c,
            Err(err) => {
                return ApiTestResult {
                    ok: false,
                    message: format!("HTTP 클라이언트 오류: {err}"),
                    model: None,
                    models: Vec::new(),
                };
            }
        };

        let models_url = api_v1_endpoint(base, "models");
        let mut req = http.get(&models_url);
        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            req = req.bearer_auth(key);
        }

        if let Ok(resp) = req.send().await
            && resp.status().is_success()
        {
            let models = resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .map(|v| parse_models_response(&v))
                .unwrap_or_default();
            let detected = models.first().cloned();
            let message = match models.len() {
                0 => "연결 성공 (/v1/models 응답)".to_string(),
                1 => format!("연결 성공 ({})", models[0]),
                n => format!("연결 성공 ({n}개 모델)"),
            };
            return ApiTestResult {
                ok: true,
                message,
                model: detected,
                models,
            };
        }

        let health_root = base.strip_suffix("/v1").unwrap_or(base);
        let health_url = format!("{health_root}/health");
        let mut hreq = http.get(&health_url);
        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            hreq = hreq.bearer_auth(key);
        }

        match hreq.send().await {
            Ok(resp) if resp.status().is_success() => ApiTestResult {
                ok: true,
                message: "연결 성공 (/health 정상)".to_string(),
                model: None,
                models: Vec::new(),
            },
            Ok(resp) => ApiTestResult {
                ok: false,
                message: format!("서버 응답 오류 ({})", resp.status()),
                model: None,
                models: Vec::new(),
            },
            Err(err) => ApiTestResult {
                ok: false,
                message: format!("연결 실패: {err}"),
                model: None,
                models: Vec::new(),
            },
        }
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileSummaryItem {
    pub name: String,
    pub terms: usize,
    pub corrections: usize,
    pub filters: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfilesParseResult {
    pub ok: bool,
    pub profiles: Vec<ProfileSummaryItem>,
    pub error: Option<String>,
}

pub fn parse_profiles_summary_json(raw: &str) -> String {
    let result = match parse_profiles_json(raw) {
        Ok(list) => ProfilesParseResult {
            ok: true,
            profiles: list
                .into_iter()
                .map(|p| ProfileSummaryItem {
                    name: p.name,
                    terms: p.terms.len(),
                    corrections: p.corrections.len(),
                    filters: p.subtitle_filters.len(),
                })
                .collect(),
            error: None,
        },
        Err(err) => ProfilesParseResult {
            ok: false,
            profiles: Vec::new(),
            error: Some(format!("{err:#}")),
        },
    };
    serde_json::to_string(&result)
        .unwrap_or_else(|_| r#"{"ok":false,"profiles":[],"error":"serialize failed"}"#.to_string())
}

pub struct AndroidSession {
    #[allow(dead_code)]
    rt: tokio::runtime::Runtime,
    asr: Option<TinyAsrEngine>,
    cache: Arc<Mutex<TimelineCache>>,
    translator: Option<TranslatorClient>,
    profile: TranslationProfile,
    has_translator: bool,
    generation: Arc<AtomicU64>,
    gen_tx: watch::Sender<u64>,
    playback_pos_bits: Arc<AtomicU64>,
    translate_notify: Arc<Notify>,
    shutdown: Arc<AtomicBool>,
    last_translate_error: Arc<Mutex<Option<String>>>,
    #[allow(dead_code)]
    source_lang: String,
}

impl Drop for AndroidSession {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.translate_notify.notify_waiters();
    }
}

async fn run_android_translation_worker(
    translator: TranslatorClient,
    cache: Arc<Mutex<TimelineCache>>,
    generation: Arc<AtomicU64>,
    gen_rx: watch::Receiver<u64>,
    playback_pos_bits: Arc<AtomicU64>,
    notify: Arc<Notify>,
    shutdown: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
) {
    let mut completed_batches = 0u64;
    while !shutdown.load(Ordering::SeqCst) {
        let (batch, recent_ctx) = {
            let pos = f64::from_bits(playback_pos_bits.load(Ordering::Relaxed));
            let c = cache.lock().unwrap_or_else(|e| e.into_inner());
            let mut pending = c.untranslated_in_range((pos - 2.0).max(0.0), pos + 120.0);
            if pending.is_empty() {
                pending = c.all_untranslated();
            }
            if pending.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                // Fast-start: keep the very first batches small so translated subtitles appear ASAP.
                let urgent = pending[0].1 <= pos + 15.0;
                let max_batch = if urgent && completed_batches < 2 { 2 } else { 6 };
                let chosen: Vec<(u64, String)> = pending
                    .into_iter()
                    .take(max_batch)
                    .map(|(id, _, text)| (id, text))
                    .collect();
                let ctx = c.recent_context_before(chosen[0].0, 3);
                (chosen, ctx)
            }
        };

        if batch.is_empty() {
            tokio::select! {
                _ = notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
            continue;
        }

        let expected_gen = generation.load(Ordering::SeqCst);
        let texts: Vec<String> = batch.iter().map(|(_, s)| s.clone()).collect();
        match translator
            .translate_batch_cancelable(&texts, &recent_ctx, expected_gen, gen_rx.clone())
            .await
        {
            Ok(Some(results)) => {
                let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
                for ((id, _), tr_text) in batch.iter().zip(results.into_iter()) {
                    c.set_translation(*id, tr_text);
                }
                drop(c);
                completed_batches = completed_batches.saturating_add(1);
                if let Ok(mut err_slot) = last_error.lock() {
                    *err_slot = None;
                }
            }
            Ok(None) => {
                // Generation bumped (seek): immediately loop to prioritize the new playback position.
                continue;
            }
            Err(err) => {
                if let Ok(mut err_slot) = last_error.lock() {
                    *err_slot = Some(format!("{err:#}"));
                }
                tokio::select! {
                    _ = notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(1500)) => {}
                }
            }
        }
    }
}

impl AndroidSession {
    pub fn create(cfg: SessionInitConfig) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .context("failed to build tokio runtime for AndroidSession")?;

        let source_lang = normalize_lang_code(&cfg.source_lang)
            .unwrap_or("ja")
            .to_string();
        let target_lang = normalize_lang_code(&cfg.target_lang)
            .unwrap_or_else(|| {
                let trimmed = cfg.target_lang.trim();
                if trimmed.is_empty() { "ko" } else { trimmed }
            })
            .to_string();
        let same_language = source_lang.eq_ignore_ascii_case(&target_lang);
        let is_cjk = is_cjk_lang(&source_lang);

        let profile = match (
            cfg.profile_json.as_deref().filter(|s| !s.trim().is_empty()),
            cfg.profile_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != DEFAULT_PROFILE_NAME),
        ) {
            (Some(raw), Some(name)) => parse_profiles_json(raw)
                .map(|list| find_profile(&list, name))
                .unwrap_or_default(),
            _ => TranslationProfile::default(),
        };

        let mut merged_context_terms = cfg.context_terms.clone();
        for phrase in profile.asr_context_phrases() {
            if !merged_context_terms.iter().any(|existing| existing == &phrase) {
                merged_context_terms.push(phrase);
            }
        }

        let asr = match (
            cfg.tzf_path.as_deref().filter(|s| !s.trim().is_empty()),
            cfg.vad_path.as_deref().filter(|s| !s.trim().is_empty()),
        ) {
            (Some(tzf), Some(vad)) => {
                let tzf_path = Path::new(tzf);
                let vad_path = Path::new(vad);
                if !tzf_path.is_file() {
                    bail!("TinyASR model not found: {}", tzf_path.display());
                }
                if !vad_path.is_file() {
                    bail!("Silero VAD model not found: {}", vad_path.display());
                }
                let engine = TinyAsrEngine::load(
                    tzf_path,
                    vad_path,
                    &source_lang,
                    is_cjk,
                    cfg.threads.clamp(1, 8),
                    cfg.beam.clamp(1, 6),
                    merged_context_terms.clone(),
                )?;
                Some(engine)
            }
            _ => None,
        };

        let translator = if cfg.translate && !same_language {
            let api_url = cfg
                .api_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match api_url {
                Some(url) => {
                    let model_name = cfg
                        .api_model
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("hy-mt3")
                        .to_string();
                    let api_key = cfg
                        .api_key
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    let client = TranslatorClient::new(TranslationConfig {
                        base_url: url.to_string(),
                        model_name,
                        api_key,
                        source_lang: source_lang.clone(),
                        target_lang,
                        style: parse_korean_style(&cfg.style),
                        context_terms: merged_context_terms.clone(),
                        profile: profile.clone(),
                    })?;
                    Some(client)
                }
                None => None,
            }
        } else {
            None
        };

        let has_translator = translator.is_some();
        let cache = Arc::new(Mutex::new(TimelineCache::new()));
        let generation = Arc::new(AtomicU64::new(1));
        let (gen_tx, gen_rx) = watch::channel(1u64);
        let playback_pos_bits = Arc::new(AtomicU64::new(0.0f64.to_bits()));
        let translate_notify = Arc::new(Notify::new());
        let shutdown = Arc::new(AtomicBool::new(false));
        let last_translate_error = Arc::new(Mutex::new(None));

        if let Some(tr_client) = translator.clone() {
            rt.spawn(run_android_translation_worker(
                tr_client,
                Arc::clone(&cache),
                Arc::clone(&generation),
                gen_rx,
                Arc::clone(&playback_pos_bits),
                Arc::clone(&translate_notify),
                Arc::clone(&shutdown),
                Arc::clone(&last_translate_error),
            ));
        }

        Ok(Self {
            rt,
            asr,
            cache,
            translator,
            profile,
            has_translator,
            generation,
            gen_tx,
            playback_pos_bits,
            translate_notify,
            shutdown,
            last_translate_error,
            source_lang,
        })
    }

    pub fn load_srts(&self, translated: Option<&str>, original: Option<&str>) -> usize {
        let tr_cues = translated
            .filter(|s| !s.trim().is_empty())
            .map(parse_srt_str);
        let orig_cues = original
            .filter(|s| !s.trim().is_empty())
            .map(parse_srt_str);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let count = cache.load_from_srts(tr_cues.as_deref(), orig_cues.as_deref());
        drop(cache);
        if count > 0 && self.has_translator {
            self.translate_notify.notify_one();
        }
        count
    }

    pub fn load_partial_cache(
        &self,
        translated: Option<&str>,
        original: Option<&str>,
        covered: &[(f64, f64)],
    ) -> usize {
        let tr_cues = translated
            .filter(|s| !s.trim().is_empty())
            .map(parse_srt_str);
        let orig_cues = original
            .filter(|s| !s.trim().is_empty())
            .map(parse_srt_str);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let count = cache.load_partial_cache(tr_cues.as_deref(), orig_cues.as_deref(), covered);
        let has_untranslated = cache.untranslated_count() > 0;
        drop(cache);
        if has_untranslated && self.has_translator {
            self.translate_notify.notify_one();
        }
        count
    }

    pub fn export_srt_data(&self) -> SrtExportResult {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let entries = cache.entries();
        let total_cues = entries.len();
        let (translated_srt, _) = format_entries_to_srt(entries, true, true);
        let (translated_only_srt, translated_cues) = format_entries_to_srt(entries, true, false);
        let (original_srt, _) = format_entries_to_srt(entries, false, true);
        let covered = cache
            .covered_ranges()
            .into_iter()
            .map(|(s, e)| [s, e])
            .collect();
        SrtExportResult {
            ok: true,
            source_lang: self.source_lang.clone(),
            total_cues,
            translated_cues,
            translated_srt,
            translated_only_srt,
            original_srt,
            covered,
        }
    }

    pub fn bump_generation(&self) -> u64 {
        let next = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.gen_tx.send(next);
        if self.has_translator {
            self.translate_notify.notify_one();
        }
        next
    }

    pub fn is_range_covered(&self, start_s: f64, end_s: f64) -> bool {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.is_range_covered(start_s, end_s)
    }

    pub fn next_uncovered_from(&self, t: f64) -> f64 {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.next_uncovered_from(t)
    }

    pub fn covered_ahead_of(&self, t: f64) -> f64 {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.covered_ahead_of(t)
    }

    pub fn active_subtitle_at(&self, pos_s: f64) -> ActiveSubtitleDto {
        self.playback_pos_bits
            .store(pos_s.max(0.0).to_bits(), Ordering::Relaxed);
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let total_cues = cache.entries().len();
        let pending_translations = if self.has_translator {
            cache.untranslated_count()
        } else {
            0
        };
        let translated_cues = total_cues.saturating_sub(pending_translations);
        let active = cache.active_display_at(pos_s);
        drop(cache);
        let translate_error = self
            .last_translate_error
            .lock()
            .ok()
            .and_then(|e| e.clone());

        match active {
            Some((id, original, translated)) => ActiveSubtitleDto {
                visible: true,
                id: Some(id),
                original,
                translated,
                total_cues,
                translated_cues,
                pending_translations,
                translate_error,
            },
            None => ActiveSubtitleDto {
                visible: false,
                id: None,
                original: String::new(),
                translated: None,
                total_cues,
                translated_cues,
                pending_translations,
                translate_error,
            },
        }
    }

    pub fn set_style(&self, style: KoreanStyle) {
        if let Some(tr) = &self.translator {
            tr.set_style(style);
        }
    }

    pub fn transcribe_and_translate_window(
        &self,
        pcm: &[f32],
        offset_s: f64,
        window_end_s: f64,
        expected_gen: u64,
    ) -> WindowResult {
        if self.generation.load(Ordering::SeqCst) != expected_gen {
            return WindowResult {
                ok: true,
                inserted: 0,
                translated: 0,
                cancelled: true,
                error: None,
            };
        }

        {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.is_range_covered(offset_s, window_end_s) {
                return WindowResult {
                    ok: true,
                    inserted: 0,
                    translated: 0,
                    cancelled: false,
                    error: None,
                };
            }
        }

        let Some(asr) = &self.asr else {
            return WindowResult {
                ok: false,
                inserted: 0,
                translated: 0,
                cancelled: false,
                error: Some("ASR engine is not initialized".to_string()),
            };
        };

        let segments = match asr.transcribe_chunk(pcm, offset_s) {
            Ok(s) => s,
            Err(err) => {
                return WindowResult {
                    ok: false,
                    inserted: 0,
                    translated: 0,
                    cancelled: false,
                    error: Some(format!("{err:#}")),
                };
            }
        };

        if self.generation.load(Ordering::SeqCst) != expected_gen {
            return WindowResult {
                ok: true,
                inserted: 0,
                translated: 0,
                cancelled: true,
                error: None,
            };
        }

        let inserted = {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.mark_covered(offset_s, window_end_s);
            let mut count = 0usize;
            for seg in segments {
                let Some(cleaned) = self.profile.apply_to_asr_text(&seg.text) else {
                    continue;
                };
                if cache
                    .insert_segment(seg.start, seg.end, cleaned, expected_gen)
                    .is_some()
                {
                    count += 1;
                }
            }
            count
        };

        if inserted > 0 && self.has_translator {
            self.translate_notify.notify_one();
        }

        WindowResult {
            ok: true,
            inserted,
            translated: 0,
            cancelled: false,
            error: None,
        }
    }

    pub fn translate_untranslated_range(
        &self,
        _start_s: f64,
        _end_s: f64,
        expected_gen: u64,
    ) -> WindowResult {
        if self.generation.load(Ordering::SeqCst) != expected_gen {
            return WindowResult {
                ok: true,
                inserted: 0,
                translated: 0,
                cancelled: true,
                error: None,
            };
        }

        if self.has_translator {
            self.translate_notify.notify_one();
        }

        WindowResult {
            ok: true,
            inserted: 0,
            translated: 0,
            cancelled: false,
            error: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    #[test]
    fn lists_supported_languages_and_resolves_pack() {
        let langs_json = supported_languages_json();
        let v: serde_json::Value = serde_json::from_str(&langs_json).unwrap();
        let arr = v.as_array().unwrap();
        assert!(arr.len() >= 50);
        assert!(arr.iter().any(|item| item["code"] == "ja" && item["tzf_name"] == "ja.tzf"));

        let zh: serde_json::Value = serde_json::from_str(&pack_for_lang_json("zh-CN")).unwrap();
        assert_eq!(zh["ok"], true);
        assert_eq!(zh["code"], "zh");
        assert_eq!(zh["pack_gz"], "zh.tzf.gz");
        assert_eq!(zh["tzf_name"], "zh.tzf");
        assert_eq!(zh["is_cjk"], true);

        let bad: serde_json::Value = serde_json::from_str(&pack_for_lang_json("zz")).unwrap();
        assert_eq!(bad["ok"], false);
    }

    #[test]
    fn parses_korean_styles() {
        assert_eq!(parse_korean_style("polite"), KoreanStyle::Polite);
        assert_eq!(parse_korean_style("banmal"), KoreanStyle::Banmal);
        assert_eq!(parse_korean_style("strict-banmal"), KoreanStyle::StrictBanmal);
        assert_eq!(parse_korean_style("unknown"), KoreanStyle::Polite);
    }

    #[test]
    fn session_loads_srts_tracks_generation_and_returns_active_subtitle() {
        let cfg = SessionInitConfig {
            tzf_path: None,
            vad_path: None,
            source_lang: "ja".to_string(),
            target_lang: "ko".to_string(),
            style: "polite".to_string(),
            threads: 2,
            beam: 2,
            translate: false,
            api_url: None,
            api_model: None,
            api_key: None,
            context_terms: Vec::new(),
            profile_json: None,
            profile_name: None,
        };
        let session = AndroidSession::create(cfg).unwrap();
        let orig_srt = "1\n00:00:01,000 --> 00:00:03,000\nこんにちは\n";
        let tr_srt = "1\n00:00:01,000 --> 00:00:03,000\n안녕하세요\n";
        let loaded = session.load_srts(Some(tr_srt), Some(orig_srt));
        assert_eq!(loaded, 1);

        assert!(session.is_range_covered(0.0, 60.0));
        assert!(session.covered_ahead_of(0.0) >= 60.0);
        assert!(session.next_uncovered_from(0.0) >= 60.0);

        let hidden = session.active_subtitle_at(0.2);
        assert!(!hidden.visible);

        let active = session.active_subtitle_at(1.5);
        assert!(active.visible);
        assert_eq!(active.original, "こんにちは");
        assert_eq!(active.translated.as_deref(), Some("안녕하세요"));
        assert_eq!(active.total_cues, 1);
        assert_eq!(active.translated_cues, 1);
        assert_eq!(active.pending_translations, 0);

        let g2 = session.bump_generation();
        assert_eq!(g2, 2);
        let stale = session.transcribe_and_translate_window(&[], 0.0, 4.0, 1);
        assert!(stale.cancelled);
    }

    #[test]
    fn decompresses_gzip_atomically() {
        let dir = std::env::temp_dir().join(format!("snapsub_android_gz_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("sample.tzf.gz");
        let dst = dir.join("sample.tzf");

        let payload = b"tinyasr-dummy-payload-1234567890";
        let file = std::fs::File::create(&src).unwrap();
        let mut enc = GzEncoder::new(file, Compression::default());
        enc.write_all(payload).unwrap();
        enc.finish().unwrap();

        decompress_gzip_atomic(&src, &dst).unwrap();
        let got = std::fs::read(&dst).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got, payload);
    }

    #[test]
    fn parses_and_deduplicates_model_list() {
        let openai = serde_json::json!({
            "data": [
                { "id": "hy-mt3-7b" },
                { "id": "  " },
                { "id": "qwen2.5:14b" },
                { "id": "hy-mt3-7b" },
                { "id": " llama3.3:8b " }
            ]
        });
        assert_eq!(
            parse_models_response(&openai),
            vec!["hy-mt3-7b", "qwen2.5:14b", "llama3.3:8b"]
        );

        let fallback = serde_json::json!({
            "models": [
                { "name": "gemma3:12b" },
                { "id": "mistral:7b" },
                { "name": "gemma3:12b" }
            ]
        });
        assert_eq!(
            parse_models_response(&fallback),
            vec!["gemma3:12b", "mistral:7b"]
        );
    }

    #[test]
    fn disables_translator_when_source_matches_target_lang() {
        let session = AndroidSession::create(SessionInitConfig {
            tzf_path: None,
            vad_path: None,
            source_lang: "ko".to_string(),
            target_lang: "ko".to_string(),
            style: "polite".to_string(),
            threads: 2,
            beam: 4,
            translate: true,
            api_url: Some("http://127.0.0.1:11434".to_string()),
            api_model: Some("test-model".to_string()),
            api_key: None,
            context_terms: vec![],
            profile_json: None,
            profile_name: None,
        })
        .unwrap();

        assert!(!session.has_translator);
        let orig_srt = "1\n00:00:01,000 --> 00:00:03,000\n안녕하세요\n";
        assert_eq!(session.load_srts(None, Some(orig_srt)), 1);

        let active = session.active_subtitle_at(1.5);
        assert!(active.visible);
        assert_eq!(active.original, "안녕하세요");
        assert!(active.translated.is_none());
        assert_eq!(active.pending_translations, 0);
    }

    #[test]
    fn exports_and_restores_partial_cache() {
        let session = AndroidSession::create(SessionInitConfig {
            tzf_path: None,
            vad_path: None,
            source_lang: "ja".to_string(),
            target_lang: "ko".to_string(),
            style: "polite".to_string(),
            threads: 2,
            beam: 4,
            translate: false,
            api_url: None,
            api_model: None,
            api_key: None,
            context_terms: vec![],
            profile_json: None,
            profile_name: None,
        })
        .unwrap();

        let orig = "1\n00:00:01,000 --> 00:00:03,000\nこんにちは\n\n2\n00:00:05,000 --> 00:00:07,000\nじゃあね\n";
        let tr = "1\n00:00:01,000 --> 00:00:03,000\n안녕하세요\n";
        let count = session.load_partial_cache(Some(tr), Some(orig), &[(0.0, 10.0)]);
        assert_eq!(count, 2);
        assert!(session.is_range_covered(0.0, 10.0));
        assert!(!session.is_range_covered(10.0, 30.0));

        let exported = session.export_srt_data();
        assert!(exported.ok);
        assert_eq!(exported.source_lang, "ja");
        assert_eq!(exported.total_cues, 2);
        assert_eq!(exported.translated_cues, 1);
        assert!(exported.translated_only_srt.contains("안녕하세요"));
        assert!(!exported.translated_only_srt.contains("じゃあね"));
        assert!(exported.translated_srt.contains("じゃあね"));
        assert_eq!(exported.covered, vec![[0.0, 10.0]]);
    }

    #[test]
    fn skips_window_when_already_covered() {
        let session = AndroidSession::create(SessionInitConfig {
            tzf_path: None,
            vad_path: None,
            source_lang: "ja".to_string(),
            target_lang: "ko".to_string(),
            style: "polite".to_string(),
            threads: 2,
            beam: 4,
            translate: false,
            api_url: None,
            api_model: None,
            api_key: None,
            context_terms: vec![],
            profile_json: None,
            profile_name: None,
        })
        .unwrap();

        let orig = "1\n00:00:22,000 --> 00:00:25,000\nおかえり\n";
        let tr = "1\n00:00:22,000 --> 00:00:25,000\n다녀왔어\n";
        assert_eq!(session.load_partial_cache(Some(tr), Some(orig), &[(20.0, 40.0)]), 1);

        let skipped = session.transcribe_and_translate_window(&[], 22.0, 26.0, 1);
        assert!(skipped.ok);
        assert_eq!(skipped.inserted, 0);
        assert!(!skipped.cancelled);

        let active = session.active_subtitle_at(23.0);
        assert!(active.visible);
        assert_eq!(active.original, "おかえり");
        assert_eq!(active.translated.as_deref(), Some("다녀왔어"));
    }

    #[test]
    fn parses_profiles_summary_and_applies_profile_rules() {
        let raw = r#"{
            "profiles": [
                {
                    "name": "테스트",
                    "instruction": "자연스럽게 번역",
                    "terms": [{"source": "田中", "target": "다나카"}],
                    "corrections": [{"source": "誤字", "target": "正字"}],
                    "subtitle_filters": [{"pattern": "무음"}]
                }
            ]
        }"#;
        let summary_json = parse_profiles_summary_json(raw);
        let v: serde_json::Value = serde_json::from_str(&summary_json).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["profiles"][0]["name"], "테스트");
        assert_eq!(v["profiles"][0]["terms"], 1);
        assert_eq!(v["profiles"][0]["corrections"], 1);
        assert_eq!(v["profiles"][0]["filters"], 1);

        let session = AndroidSession::create(SessionInitConfig {
            tzf_path: None,
            vad_path: None,
            source_lang: "ja".to_string(),
            target_lang: "ko".to_string(),
            style: "polite".to_string(),
            threads: 2,
            beam: 4,
            translate: false,
            api_url: None,
            api_model: None,
            api_key: None,
            context_terms: vec![],
            profile_json: Some(raw.to_string()),
            profile_name: Some("테스트".to_string()),
        })
        .unwrap();
        assert_eq!(session.profile.name, "테스트");
        assert_eq!(
            session.profile.apply_to_asr_text("誤字です").as_deref(),
            Some("正字です")
        );
        assert!(session.profile.apply_to_asr_text("무음").is_none());
    }
}
