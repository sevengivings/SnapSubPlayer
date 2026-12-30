use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use snapsub_core::asr::{TinyAsrEngine, detect_language};
use snapsub_core::cache::{TimelineCache, parse_srt_str};
use snapsub_core::languages::{
    all_supported_languages, is_cjk_lang, normalize_lang_code, pack_for_lang, tzf_filename,
};
use snapsub_core::profiles::TranslationProfile;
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

pub fn test_api_connection(api_url: &str, api_key: Option<&str>) -> ApiTestResult {
    let base = api_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return ApiTestResult {
            ok: false,
            message: "API URL이 비어 있습니다.".to_string(),
            model: None,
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
            let detected = resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| {
                    v.get("data")
                        .and_then(|d| d.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|m| m.get("id"))
                        .and_then(|id| id.as_str())
                        .map(ToString::to_string)
                });
            let message = match &detected {
                Some(id) => format!("연결 성공 ({id})"),
                None => "연결 성공 (/v1/models 응답)".to_string(),
            };
            return ApiTestResult {
                ok: true,
                message,
                model: detected,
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
            },
            Ok(resp) => ApiTestResult {
                ok: false,
                message: format!("서버 응답 오류 ({})", resp.status()),
                model: None,
            },
            Err(err) => ApiTestResult {
                ok: false,
                message: format!("연결 실패: {err}"),
                model: None,
            },
        }
    })
}

pub struct AndroidSession {
    rt: tokio::runtime::Runtime,
    asr: Option<TinyAsrEngine>,
    cache: Mutex<TimelineCache>,
    translator: Option<TranslatorClient>,
    generation: AtomicU64,
    gen_tx: watch::Sender<u64>,
    gen_rx: watch::Receiver<u64>,
    #[allow(dead_code)]
    source_lang: String,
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
        let is_cjk = is_cjk_lang(&source_lang);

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
                    cfg.context_terms.clone(),
                )?;
                Some(engine)
            }
            _ => None,
        };

        let translator = if cfg.translate {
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
                        target_lang: cfg.target_lang,
                        style: parse_korean_style(&cfg.style),
                        context_terms: cfg.context_terms,
                        profile: TranslationProfile::default(),
                    })?;
                    Some(client)
                }
                None => None,
            }
        } else {
            None
        };

        let (gen_tx, gen_rx) = watch::channel(1u64);
        Ok(Self {
            rt,
            asr,
            cache: Mutex::new(TimelineCache::new()),
            translator,
            generation: AtomicU64::new(1),
            gen_tx,
            gen_rx,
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
        cache.load_from_srts(tr_cues.as_deref(), orig_cues.as_deref())
    }

    pub fn bump_generation(&self) -> u64 {
        let next = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.gen_tx.send(next);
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
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        match cache.active_display_at(pos_s) {
            Some((id, original, translated)) => ActiveSubtitleDto {
                visible: true,
                id: Some(id),
                original,
                translated,
            },
            None => ActiveSubtitleDto {
                visible: false,
                id: None,
                original: String::new(),
                translated: None,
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

        let pending_items: Vec<(u64, String)> = {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.mark_covered(offset_s, window_end_s);
            let mut items = Vec::new();
            for seg in segments {
                if let Some(id) = cache.insert_segment(seg.start, seg.end, seg.text.clone(), expected_gen) {
                    items.push((id, seg.text));
                }
            }
            items
        };

        let inserted = pending_items.len();
        if pending_items.is_empty() || self.translator.is_none() {
            return WindowResult {
                ok: true,
                inserted,
                translated: 0,
                cancelled: false,
                error: None,
            };
        }

        let (translated, cancelled, error) = self.translate_items(&pending_items, expected_gen);
        WindowResult {
            ok: error.is_none(),
            inserted,
            translated,
            cancelled,
            error,
        }
    }

    pub fn translate_untranslated_range(
        &self,
        start_s: f64,
        end_s: f64,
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

        if self.translator.is_none() {
            return WindowResult {
                ok: true,
                inserted: 0,
                translated: 0,
                cancelled: false,
                error: None,
            };
        }

        let missing: Vec<(u64, String)> = {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .untranslated_in_range(start_s, end_s)
                .into_iter()
                .map(|(id, _, text)| (id, text))
                .collect()
        };

        if missing.is_empty() {
            return WindowResult {
                ok: true,
                inserted: 0,
                translated: 0,
                cancelled: false,
                error: None,
            };
        }

        let (translated, cancelled, error) = self.translate_items(&missing, expected_gen);
        WindowResult {
            ok: error.is_none(),
            inserted: 0,
            translated,
            cancelled,
            error,
        }
    }

    fn translate_items(
        &self,
        items: &[(u64, String)],
        expected_gen: u64,
    ) -> (usize, bool, Option<String>) {
        let Some(translator) = self.translator.clone() else {
            return (0, false, None);
        };

        let mut total_translated = 0usize;
        for batch in items.chunks(8) {
            if self.generation.load(Ordering::SeqCst) != expected_gen {
                return (total_translated, true, None);
            }
            let recent_ctx = {
                let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                cache.recent_context_before(batch[0].0, 3)
            };
            let texts: Vec<String> = batch.iter().map(|(_, s)| s.clone()).collect();
            let gen_rx = self.gen_rx.clone();

            let res = self.rt.block_on(async {
                translator
                    .translate_batch_cancelable(&texts, &recent_ctx, expected_gen, gen_rx)
                    .await
            });

            match res {
                Ok(Some(results)) => {
                    let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                    for ((id, _), tr_text) in batch.iter().zip(results.into_iter()) {
                        if cache.set_translation(*id, tr_text) {
                            total_translated += 1;
                        }
                    }
                }
                Ok(None) => return (total_translated, true, None),
                Err(err) => return (total_translated, false, Some(format!("{err:#}"))),
            }
        }
        (total_translated, false, None)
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
}
