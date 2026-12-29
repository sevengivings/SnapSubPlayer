use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tokio::sync::{Mutex, mpsc, watch};

use crate::asr::{TinyAsrEngine, detect_language, words_to_segments};
use crate::audio_pipe::{AudioPipe, SAMPLE_RATE, extract_sample_pcm};
use crate::cache::{
    SubtitleEntry, TimelineCache, default_original_srt_path, default_translated_srt_path,
    discover_sidecar_srts, format_srt_time, parse_srt_file,
};
use crate::config::{AppPaths, KoreanStyle, ModelPreset, default_asr_threads, detect_recommended_preset, resolve_model_preset};
use crate::downloader::{ensure_modernz_osc, ensure_silero_vad, ensure_tinyasr_pack, ensure_tinylid, ensure_translation_model};
use crate::languages::{is_cjk_lang, language_display_name, normalize_lang_code, pack_for_lang};
use crate::mpv::{MpvController, MpvEvent, OverlayContent, OverlayStyle};
use crate::profiles::TranslationProfile;
use crate::translator::{LlamaServerHandle, TranslationConfig, TranslatorClient};

#[derive(Debug, Clone)]
pub enum EngineCommand {
    SetBilingual(bool),
    SetFontSize(u32),
    SetStyle(KoreanStyle),
    SetProfile(TranslationProfile),
    SetBackgroundBackfill(bool),
    SeekTo(f64),
    UpdateEntry {
        id: u64,
        original: String,
        translated: Option<String>,
    },
    BatchUpdateEntries(Vec<(u64, String, Option<String>)>),
    RetranslateEntry {
        id: u64,
        original: String,
    },
    DeleteEntry(u64),
    SaveSrt(Option<PathBuf>),
    CompleteAndSaveSrt(PathBuf),
    CancelCompleteExport,
    Stop,
}

#[derive(Debug, Clone)]
pub struct EngineSnapshot {
    pub status: String,
    pub detected_lang: Option<String>,
    pub asr_model: Option<String>,
    pub loaded_srt_label: Option<String>,
    pub has_translator: bool,
    pub playback_pos: f64,
    pub duration_s: Option<f64>,
    pub buffer_ahead_s: f64,
    pub coverage_pct: f32,
    pub untranslated_count: usize,
    pub backfill_enabled: bool,
    pub backfill_active: bool,
    pub complete_export_target: Option<PathBuf>,
    pub bilingual: bool,
    pub font_size: u32,
    pub style: KoreanStyle,
    pub active_id: Option<u64>,
    pub entries: Vec<SubtitleEntry>,
    pub running: bool,
    pub paused: bool,
    pub last_retranslated: Option<(u64, u64, Option<String>)>,
    pub last_notice: Option<String>,
}

impl Default for EngineSnapshot {
    fn default() -> Self {
        Self {
            status: "대기 중".to_string(),
            detected_lang: None,
            asr_model: None,
            loaded_srt_label: None,
            has_translator: false,
            playback_pos: 0.0,
            duration_s: None,
            buffer_ahead_s: 0.0,
            coverage_pct: 0.0,
            untranslated_count: 0,
            backfill_enabled: true,
            backfill_active: false,
            complete_export_target: None,
            bilingual: false,
            font_size: 34,
            style: KoreanStyle::Polite,
            active_id: None,
            entries: Vec::new(),
            running: false,
            paused: false,
            last_retranslated: None,
            last_notice: None,
        }
    }
}

#[derive(Clone)]
pub struct SessionOptions {
    pub media_path: PathBuf,
    pub lang: String,
    pub target: String,
    pub style: KoreanStyle,
    pub model_spec: Option<String>,
    pub profile: TranslationProfile,
    pub translate: bool,
    pub bilingual: bool,
    pub font_size: u32,
    pub api_url: Option<String>,
    pub api_key: Option<String>,
    pub lookahead_s: f64,
    pub background_backfill: bool,
    pub use_existing_srt: bool,
    pub asr_window_s: f64,
    pub asr_step_s: f64,
    pub threads: Option<usize>,
    pub context_terms: Vec<String>,
    pub save_srt: Option<PathBuf>,
    pub show_original_while_translating: bool,
    pub mpv_args: Vec<String>,
    pub headless_exit_on_eof: bool,
}

struct BusyGuard(Arc<AtomicBool>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

struct TranslationJob {
    id: u64,
    generation: u64,
    start: f64,
    text: String,
    fast_start: bool,
}

pub struct PreparedPipeline {
    pub ffmpeg_path: PathBuf,
    pub asr: TinyAsrEngine,
    pub asr_pack_name: String,
    #[allow(dead_code)]
    pub source_lang: String,
    pub llama_server: Option<LlamaServerHandle>,
    pub translator: Option<TranslatorClient>,
    pub model_label: String,
}

pub async fn prepare_pipeline(paths: &AppPaths, opts: &SessionOptions) -> Result<PreparedPipeline> {
    if !opts.media_path.is_file() {
        bail!("media file not found: {}", opts.media_path.display());
    }
    let ffmpeg_path = paths
        .find_ffmpeg()
        .context("ffmpeg not found. Run 'snapsub setup' (or click '자동 설치 / 다운로드' in GUI), install ffmpeg, or place it in runtime/ffmpeg/.")?;

    let vad_path = ensure_silero_vad(paths).await?;

    let source_lang = if opts.lang.eq_ignore_ascii_case("auto") {
        let tinylid_path = ensure_tinylid(paths).await?;
        let sample_pcm = extract_sample_pcm(&ffmpeg_path, &opts.media_path, 0.0, 12.0).await?;
        if sample_pcm.len() < SAMPLE_RATE as usize {
            bail!("audio too short for automatic language detection; pass --lang <code>");
        }
        let (detected, prob) = tokio::task::spawn_blocking(move || {
            detect_language(&tinylid_path, &vad_path, &sample_pcm)
        })
        .await??;
        let norm = normalize_lang_code(&detected)
            .with_context(|| format!("detected unsupported language code '{detected}'"))?;
        println!(
            "Auto-detected language: {} ({norm}, confidence {:.1}%)",
            language_display_name(norm),
            prob * 100.0
        );
        norm.to_string()
    } else {
        normalize_lang_code(&opts.lang)
            .with_context(|| format!("unsupported language code '{}'. Run 'snapsub models' to list supported codes.", opts.lang))?
            .to_string()
    };

    let vad_path = paths.vad_path();
    let pack_gz = pack_for_lang(&source_lang)
        .with_context(|| format!("no TinyASR pack found for language '{source_lang}'"))?;
    let tzf_path = ensure_tinyasr_pack(paths, pack_gz).await?;
    let threads = opts.threads.unwrap_or_else(default_asr_threads);

    let mut context_phrases = opts.context_terms.clone();
    for phrase in opts.profile.asr_context_phrases() {
        if !context_phrases.iter().any(|p| p == &phrase) {
            context_phrases.push(phrase);
        }
    }
    if let Some(stem) = opts.media_path.file_stem().and_then(|s| s.to_str())
        && !stem.trim().is_empty()
        && !context_phrases.iter().any(|p| p == stem)
    {
        context_phrases.push(stem.to_string());
    }

    let is_cjk = is_cjk_lang(&source_lang);
    let src_for_load = source_lang.clone();
    println!("Loading TinyASR model ({pack_gz}, lang={src_for_load}, threads={threads})...");
    let asr = tokio::task::spawn_blocking(move || {
        TinyAsrEngine::load(&tzf_path, &vad_path, &src_for_load, is_cjk, threads, 4, context_phrases)
    })
    .await??;

    let (llama_server, translator, model_label) = prepare_translator_only(paths, opts, &source_lang).await?;

    let asr_pack_name = crate::languages::tzf_filename(pack_gz);
    Ok(PreparedPipeline {
        ffmpeg_path,
        asr,
        asr_pack_name,
        source_lang,
        llama_server,
        translator,
        model_label,
    })
}

fn infer_lang_from_text(text: &str) -> &'static str {
    let mut has_cjk = false;
    for ch in text.chars() {
        match ch {
            '\u{3040}'..='\u{30FF}' => return "ja",
            '\u{AC00}'..='\u{D7AF}' => return "ko",
            '\u{4E00}'..='\u{9FFF}' => has_cjk = true,
            _ => {}
        }
    }
    if has_cjk { "zh" } else { "en" }
}

async fn prepare_translator_only(
    paths: &AppPaths,
    opts: &SessionOptions,
    source_lang: &str,
) -> Result<(Option<LlamaServerHandle>, Option<TranslatorClient>, String)> {
    if !opts.translate {
        return Ok((None, None, String::new()));
    }
    if let Some(api_url) = &opts.api_url {
        let model_name = opts
            .model_spec
            .clone()
            .unwrap_or_else(|| "hy-mt3".to_string());
        let client = TranslatorClient::new(TranslationConfig {
            base_url: api_url.clone(),
            model_name: model_name.clone(),
            api_key: opts.api_key.clone(),
            source_lang: source_lang.to_string(),
            target_lang: opts.target.clone(),
            style: opts.style,
            context_terms: opts.context_terms.clone(),
            profile: opts.profile.clone(),
        })?;
        println!("Using external translation API: {api_url} (model={model_name})");
        Ok((None, Some(client), model_name))
    } else {
        let llama_path = paths
            .find_llama_server()
            .context("llama-server not found. Run 'snapsub setup' first.")?;
        let (model_path, label) = resolve_local_gguf(paths, opts.model_spec.as_deref()).await?;
        println!("Starting embedded llama-server ({label})...");
        let started = Instant::now();
        let server = LlamaServerHandle::spawn(&llama_path, &model_path).await?;
        println!("Embedded llama-server ready at {} ({:.1}s)", server.base_url, started.elapsed().as_secs_f64());

        let client = TranslatorClient::new(TranslationConfig {
            base_url: server.base_url.clone(),
            model_name: label.clone(),
            api_key: None,
            source_lang: source_lang.to_string(),
            target_lang: opts.target.clone(),
            style: opts.style,
            context_terms: opts.context_terms.clone(),
            profile: opts.profile.clone(),
        })?;
        Ok((Some(server), Some(client), label))
    }
}

async fn resolve_local_gguf(paths: &AppPaths, spec: Option<&str>) -> Result<(PathBuf, String)> {
    if let Some(s) = spec {
        let p = Path::new(s);
        if p.is_file() {
            let label = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("custom.gguf")
                .to_string();
            return Ok((p.to_path_buf(), label));
        }
        let preset: ModelPreset = resolve_model_preset(s)
            .with_context(|| format!("unknown model preset '{s}'. Use 1.8b, 7b, 30b, or a local .gguf path."))?;
        let path = ensure_translation_model(paths, preset).await?;
        return Ok((path, preset.filename.to_string()));
    }

    let preset = detect_recommended_preset();
    println!("Recommended translation model: {} ({})", preset.label, preset.approx_size);
    let path = ensure_translation_model(paths, preset).await?;
    Ok((path, preset.filename.to_string()))
}

/// Headless end-to-end transcription (+ optional translation) without mpv.
pub async fn run_transcribe(paths: &AppPaths, opts: SessionOptions) -> Result<()> {
    let pipeline = prepare_pipeline(paths, &opts).await?;
    let t0 = Instant::now();
    let mut pipe = AudioPipe::spawn(&pipeline.ffmpeg_path, &opts.media_path, 0.0)?;
    let mut all_pcm = Vec::new();
    loop {
        let chunk = pipe.read_samples(SAMPLE_RATE as usize).await?;
        if chunk.is_empty() {
            break;
        }
        all_pcm.extend_from_slice(&chunk);
    }
    let audio_dur = all_pcm.len() as f64 / SAMPLE_RATE as f64;

    let asr = pipeline.asr.clone();
    let window_s = opts.asr_window_s;
    let step_s = opts.asr_step_s.max(0.5);
    let segments = tokio::task::spawn_blocking(move || -> Result<_> {
        if window_s <= 0.0 {
            let mut tr = asr.new_transcription()?;
            tr.push(&all_pcm);
            tr.finish();
            let mut segs = Vec::new();
            for words in tr {
                segs.extend(words_to_segments(&words, 0.0, asr.is_cjk()));
            }
            return Ok(segs);
        }

        let window_samples = (window_s * SAMPLE_RATE as f64) as usize;
        let step_samples = (step_s * SAMPLE_RATE as f64) as usize;
        let mut segs = Vec::new();
        let mut pos = 0usize;
        while pos < all_pcm.len() {
            let end = (pos + window_samples).min(all_pcm.len());
            if pos > 0 && end - pos <= (SAMPLE_RATE as usize / 2) {
                break;
            }
            let offset_s = pos as f64 / SAMPLE_RATE as f64;
            segs.extend(asr.transcribe_chunk(&all_pcm[pos..end], offset_s)?);
            if end >= all_pcm.len() {
                break;
            }
            pos += step_samples;
        }
        Ok(segs)
    })
    .await??;

    let mut cache = TimelineCache::new();
    for seg in &segments {
        if let Some(corrected) = opts.profile.apply_to_asr_text(&seg.text) {
            cache.insert_segment(seg.start, seg.end, corrected, 0);
        }
    }

    let asr_elapsed = t0.elapsed().as_secs_f64();
    let rtf = if asr_elapsed > 0.0 { audio_dur / asr_elapsed } else { 0.0 };
    println!(
        "ASR done: {} segment(s) ({} raw) from {:.2}s audio in {:.2}s ({:.1}x realtime)",
        cache.entries().len(),
        segments.len(),
        audio_dur,
        asr_elapsed,
        rtf
    );

    if let Some(translator) = &pipeline.translator
        && !cache.entries().is_empty()
    {
        let tx_start = Instant::now();
        let pending_items: Vec<(u64, String)> = cache
            .entries()
            .iter()
            .map(|e| (e.id, e.original.clone()))
            .collect();
        let mut recent_context: Vec<(String, String)> = Vec::new();
        for batch in pending_items.chunks(12) {
            let texts: Vec<String> = batch.iter().map(|(_, s)| s.clone()).collect();
            let translated = translator.translate_batch(&texts, &recent_context).await?;
            for ((id, orig), tr) in batch.iter().zip(translated.into_iter()) {
                cache.set_translation(*id, tr.clone());
                recent_context.push((orig.clone(), tr));
                if recent_context.len() > 4 {
                    recent_context.remove(0);
                }
            }
        }
        println!("Translation done in {:.2}s ({})", tx_start.elapsed().as_secs_f64(), pipeline.model_label);
    }

    for entry in cache.entries() {
        let s = format_srt_time(entry.start);
        let e = format_srt_time(entry.end);
        println!("[{s} --> {e}] {}", entry.original);
        if let Some(tr) = &entry.translated {
            println!("                      => {tr}");
        }
    }

    if let Some(out_path) = &opts.save_srt {
        let (count, companion) = cache.export_srt_pair(
            out_path,
            pipeline.translator.is_some(),
            Some(pipeline.source_lang.as_str()),
        )?;
        match companion {
            Some((orig_path, orig_n)) => println!(
                "Saved {count} subtitle(s) to {} (+ {orig_n} original line(s) to {})",
                out_path.display(),
                orig_path.display()
            ),
            None => println!("Saved {count} subtitle(s) to {}", out_path.display()),
        }
    }

    if let Some(server) = pipeline.llama_server {
        server.shutdown().await;
    }
    Ok(())
}

/// Interactive playback with mpv IPC, lookahead ASR, seek debounce, and 2-stage translation.
pub async fn run_play(paths: &AppPaths, opts: SessionOptions) -> Result<()> {
    run_play_with_control(paths, opts, None, None).await
}

pub async fn run_play_with_control(
    paths: &AppPaths,
    opts: SessionOptions,
    mut cmd_rx: Option<mpsc::UnboundedReceiver<EngineCommand>>,
    snapshot_tx: Option<watch::Sender<EngineSnapshot>>,
) -> Result<()> {
    let mut cur_bilingual = opts.bilingual;
    let mut cur_font_size = opts.font_size.clamp(20, 60);
    let mut cur_style = opts.style;
    let mut cur_backfill_enabled = opts.background_backfill;
    let mut complete_export_target: Option<PathBuf> = None;
    let mut complete_sweep_sent = false;
    let mut untranslated_retries: std::collections::HashMap<u64, u8> = std::collections::HashMap::new();
    let mut media_duration: Option<f64> = None;
    let mut last_notice: Option<String> = None;

    if let Some(tx) = &snapshot_tx {
        let _ = tx.send(EngineSnapshot {
            status: "모델 및 런타임 준비 중...".to_string(),
            bilingual: cur_bilingual,
            font_size: cur_font_size,
            style: cur_style,
            backfill_enabled: cur_backfill_enabled,
            running: true,
            ..EngineSnapshot::default()
        });
    }

    let mpv_path = paths
        .find_mpv()
        .context("mpv not found. Run 'snapsub setup' first.")?;

    let mut initial_cache = TimelineCache::new();
    let mut asr_ctx: Option<(PathBuf, TinyAsrEngine)> = None;
    let asr_model_label: Option<String>;
    let mut loaded_srt_label: Option<String> = None;
    let detected_lang: Option<String>;
    let mut llama_server: Option<LlamaServerHandle> = None;
    let mut translator: Option<TranslatorClient> = None;
    let mut loaded_translated_srt = false;

    let sidecars = if opts.use_existing_srt {
        discover_sidecar_srts(&opts.media_path, &opts.lang, &opts.target)
    } else {
        Default::default()
    };

    if let Some(tr_path) = sidecars.translated_srt {
        let tr_cues = parse_srt_file(&tr_path)?;
        let (orig_lang, orig_cues) = if let Some((code, op)) = sidecars.original_srt {
            match parse_srt_file(&op) {
                Ok(cues) if !cues.is_empty() => (Some(code), Some(cues)),
                _ => (Some(code), None),
            }
        } else {
            (None, None)
        };
        let loaded_n = initial_cache.load_from_srts(Some(&tr_cues), orig_cues.as_deref());
        loaded_translated_srt = true;
        detected_lang = orig_lang.clone();
        let tr_name = tr_path.file_name().and_then(|s| s.to_str()).unwrap_or("subtitles.srt");
        let label = match (&orig_lang, &orig_cues) {
            (Some(code), Some(_)) => format!("기존 자막 로드: {tr_name} + {code}.srt ({loaded_n}줄)"),
            _ => format!("기존 자막 로드: {tr_name} ({loaded_n}줄)"),
        };
        println!("{label}");
        last_notice = Some(label.clone());
        loaded_srt_label = Some(label);
        asr_model_label = Some("자막 파일 로드".to_string());
    } else if let Some((orig_lang, orig_path)) = sidecars.original_srt {
        let orig_cues = parse_srt_file(&orig_path)?;
        let loaded_n = initial_cache.load_from_srts(None, Some(&orig_cues));
        detected_lang = Some(orig_lang.clone());
        let orig_name = orig_path.file_name().and_then(|s| s.to_str()).unwrap_or("orig.srt");
        let label = format!("원문 자막 로드: {orig_name} ({loaded_n}줄)");
        println!("{label}");
        last_notice = Some(label.clone());
        loaded_srt_label = Some(label);
        asr_model_label = Some(format!("원문 파일 ({orig_name})"));
        let (srv, tr, _) = prepare_translator_only(paths, &opts, &orig_lang).await?;
        llama_server = srv;
        translator = tr;
    } else {
        let pipeline = prepare_pipeline(paths, &opts).await?;
        detected_lang = Some(pipeline.source_lang);
        asr_model_label = Some(pipeline.asr_pack_name);
        asr_ctx = Some((pipeline.ffmpeg_path, pipeline.asr));
        llama_server = pipeline.llama_server;
        translator = pipeline.translator;
    }

    let mpv_config_dir = match ensure_modernz_osc(paths).await {
        Ok(dir) => Some(dir),
        Err(err) => {
            tracing::warn!("ModernZ OSC unavailable, falling back to built-in mpv OSC: {err}");
            None
        }
    };
    let mut mpv_args = opts.mpv_args.clone();
    if opts.headless_exit_on_eof && !mpv_args.iter().any(|a| a.starts_with("--keep-open")) {
        mpv_args.push("--keep-open=no".to_string());
    }
    let (mpv, mut mpv_rx) = MpvController::spawn(&mpv_path, &opts.media_path, mpv_config_dir.as_deref(), &mpv_args).await?;
    let mpv = Arc::new(Mutex::new(mpv));
    println!("mpv IPC connected. Playing {}", opts.media_path.display());

    let use_translated_export = translator.is_some() || loaded_translated_srt;
    let has_translator = translator.is_some();

    let lazy_translator = Arc::new(Mutex::new(translator.clone()));
    let lazy_llama_server = Arc::new(Mutex::new(llama_server));
    let lazy_init_lock = Arc::new(Mutex::new(()));
    let has_translator_flag = Arc::new(AtomicBool::new(has_translator));
    let teardown_flag = Arc::new(AtomicBool::new(false));
    let cur_style_shared = Arc::new(std::sync::RwLock::new(cur_style));
    let retranslate_seq = Arc::new(AtomicU64::new(0));
    let last_retranslated: Arc<Mutex<Option<(u64, u64, Option<String>)>>> = Arc::new(Mutex::new(None));
    let (bg_notice_tx, mut bg_notice_rx) = mpsc::unbounded_channel::<String>();

    let cache = Arc::new(Mutex::new(initial_cache));
    let live_profile = Arc::new(std::sync::RwLock::new(opts.profile.clone()));
    let generation = Arc::new(AtomicU64::new(1));
    let (gen_tx, gen_rx) = watch::channel(1u64);
    let (pos_tx, pos_rx) = watch::channel(0.0f64);
    let (backfill_allowed_tx, backfill_allowed_rx) = watch::channel(cur_backfill_enabled);
    let (style_tx, style_rx) = watch::channel(OverlayStyle {
        font_size: cur_font_size,
        bilingual: cur_bilingual,
    });
    let (job_tx, job_rx) = mpsc::unbounded_channel::<TranslationJob>();
    let (bg_job_tx, bg_job_rx) = mpsc::unbounded_channel::<TranslationJob>();
    let fg_asr_busy = Arc::new(AtomicBool::new(asr_ctx.is_some()));
    let tx_busy = Arc::new(AtomicBool::new(false));
    let mut backfill_worker: Option<tokio::task::JoinHandle<()>> = None;

    // Spawn initial ASR lookahead worker from 0.0 (only when no sidecar SRT was loaded)
    let mut active_worker: Option<tokio::task::JoinHandle<()>> = asr_ctx.as_ref().map(|(ffmpeg_path, asr)| {
        spawn_lookahead_worker(
            ffmpeg_path.clone(),
            opts.media_path.clone(),
            asr.clone(),
            cache.clone(),
            live_profile.clone(),
            job_tx.clone(),
            pos_rx.clone(),
            gen_rx.clone(),
            fg_asr_busy.clone(),
            1,
            0.0,
            0.0,
            opts.lookahead_s,
            opts.asr_window_s,
            opts.asr_step_s,
        )
    });

    // If original-only SRT was loaded and translation is enabled, prioritize lines near 0.0 right away
    if asr_ctx.is_none() && has_translator {
        let initial_missing = {
            let c = cache.lock().await;
            c.untranslated_in_range(0.0, opts.lookahead_s)
        };
        for (i, (id, start, text)) in initial_missing.into_iter().enumerate() {
            let _ = job_tx.send(TranslationJob {
                id,
                generation: 1,
                start,
                text,
                fast_start: i < 2,
            });
        }
    }

    // Spawn translation worker if enabled
    let tx_task = translator.clone().map(|tr| {
        tokio::spawn(run_translation_worker(
            tr,
            cache.clone(),
            job_rx,
            bg_job_rx,
            gen_rx.clone(),
            tx_busy.clone(),
        ))
    });

    // Spawn overlay sync loop
    let overlay_mpv = mpv.clone();
    let overlay_cache = cache.clone();
    let overlay_pos = pos_rx.clone();
    let show_orig = opts.show_original_while_translating;
    let overlay_task = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(50));
        let mut last_shown: Option<(OverlayContent, OverlayStyle)> = None;
        loop {
            ticker.tick().await;
            let pos = *overlay_pos.borrow();
            let ostyle = *style_rx.borrow();
            let desired = {
                let c = overlay_cache.lock().await;
                match c.active_display_at(pos) {
                    Some((_, orig, tr)) => {
                        let has_distinct_pair = tr
                            .as_deref()
                            .is_some_and(|t| t.trim() != orig.trim());
                        if ostyle.bilingual && (has_translator || has_distinct_pair) {
                            OverlayContent::Bilingual { original: orig, translated: tr }
                        } else if let Some(translated) = tr {
                            OverlayContent::Single { text: translated, pending: false }
                        } else if !has_translator {
                            OverlayContent::Single { text: orig, pending: false }
                        } else if show_orig {
                            OverlayContent::Single { text: orig, pending: true }
                        } else {
                            OverlayContent::Clear
                        }
                    }
                    None => OverlayContent::Clear,
                }
            };

            let key = (desired, ostyle);
            if last_shown.as_ref() != Some(&key) {
                let m = overlay_mpv.lock().await;
                let _ = m.set_overlay(&key.0, key.1).await;
                last_shown = Some(key);
            }
        }
    });

    // Main event loop with seek debouncing & live runtime control
    let play_started = Instant::now();
    let mut last_pos = 0.0f64;
    let mut is_paused = false;
    let mut pending_seek: Option<Instant> = None;
    let mut overlay_ok_count: u64 = 0;
    let mut overlay_err_count: u64 = 0;
    let mut time_pos_events: u64 = 0;
    let mut debounce_tick = tokio::time::interval(Duration::from_millis(50));
    let mut backfill_tick = tokio::time::interval(Duration::from_millis(300));
    let mut snapshot_tick = tokio::time::interval(Duration::from_millis(150));

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                println!("\nInterrupted; shutting down...");
                break;
            }
            maybe_notice = bg_notice_rx.recv() => {
                if let Some(msg) = maybe_notice {
                    last_notice = Some(msg);
                }
            }
            maybe_cmd = async {
                match cmd_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(cmd) = maybe_cmd else {
                    continue;
                };
                match cmd {
                    EngineCommand::SetBilingual(val) => {
                        cur_bilingual = val;
                        let _ = style_tx.send(OverlayStyle { font_size: cur_font_size, bilingual: cur_bilingual });
                        let label = if cur_bilingual { "ON" } else { "OFF" };
                        last_notice = Some(format!("원문 병기: {label}"));
                        let m = mpv.lock().await;
                        let _ = m.show_osd_text(&format!("원문 병기: {label}"), 1400).await;
                    }
                    EngineCommand::SetFontSize(fs) => {
                        cur_font_size = fs.clamp(20, 60);
                        let _ = style_tx.send(OverlayStyle { font_size: cur_font_size, bilingual: cur_bilingual });
                        last_notice = Some(format!("자막 크기: {cur_font_size}"));
                        let m = mpv.lock().await;
                        let _ = m.show_osd_text(&format!("자막 크기: {cur_font_size}"), 1200).await;
                    }
                    EngineCommand::SetStyle(new_style) => {
                        cur_style = new_style;
                        if let Ok(mut g) = cur_style_shared.write() {
                            *g = cur_style;
                        }
                        if let Some(tr) = lazy_translator.lock().await.as_ref() {
                            tr.set_style(cur_style);
                        }
                        last_notice = Some(format!("말투: {}", cur_style.display_ko()));
                        let m = mpv.lock().await;
                        let _ = m.show_osd_text(&format!("말투: {}", cur_style.display_ko()), 1400).await;
                    }
                    EngineCommand::SetProfile(new_profile) => {
                        let name = new_profile.name.clone();
                        if let Ok(mut guard) = live_profile.write() {
                            *guard = new_profile.clone();
                        }
                        if let Some(tr) = lazy_translator.lock().await.as_ref() {
                            tr.set_profile(new_profile);
                        }
                        last_notice = Some(format!("프로필 적용: {name}"));
                        let m = mpv.lock().await;
                        let _ = m.show_osd_text(&format!("프로필: {name}"), 1400).await;
                    }
                    EngineCommand::SetBackgroundBackfill(val) => {
                        cur_backfill_enabled = val;
                        let allow = cur_backfill_enabled || complete_export_target.is_some();
                        let _ = backfill_allowed_tx.send(allow);
                        if !allow
                            && let Some(h) = backfill_worker.take()
                        {
                            h.abort();
                        }
                        let label = if val { "ON" } else { "OFF" };
                        last_notice = Some(format!("전체 자동 채우기: {label}"));
                        let m = mpv.lock().await;
                        let _ = m.show_osd_text(&format!("전체 자동 채우기: {label}"), 1400).await;
                    }
                    EngineCommand::CompleteAndSaveSrt(out_path) => {
                        complete_export_target = Some(out_path);
                        complete_sweep_sent = false;
                        untranslated_retries.clear();
                        let _ = backfill_allowed_tx.send(true);
                        last_notice = Some("빈 구간 추출·번역 완료 후 전체 SRT를 저장합니다...".to_string());
                        let m = mpv.lock().await;
                        let _ = m.show_osd_text("전체 SRT 생성 중...", 1800).await;
                    }
                    EngineCommand::CancelCompleteExport => {
                        complete_export_target = None;
                        let _ = backfill_allowed_tx.send(cur_backfill_enabled);
                        if !cur_backfill_enabled
                            && let Some(h) = backfill_worker.take()
                        {
                            h.abort();
                        }
                        last_notice = Some("전체 SRT 생성을 취소했습니다.".to_string());
                    }
                    EngineCommand::SeekTo(target) => {
                        let m = mpv.lock().await;
                        let _ = m.seek_absolute(target).await;
                    }
                    EngineCommand::UpdateEntry { id, original, translated } => {
                        let updated = {
                            let mut c = cache.lock().await;
                            c.update_entry(id, original, translated)
                        };
                        if updated {
                            last_notice = Some("자막을 수정했습니다.".to_string());
                        }
                    }
                    EngineCommand::BatchUpdateEntries(updates) => {
                        let applied = {
                            let mut c = cache.lock().await;
                            let mut n = 0usize;
                            for (id, original, translated) in updates {
                                if c.update_entry(id, original, translated) {
                                    n += 1;
                                }
                            }
                            n
                        };
                        if applied > 0 {
                            last_notice = Some(format!("자막 {applied}건을 함께 수정했습니다."));
                        }
                    }
                    EngineCommand::RetranslateEntry { id, original } => {
                        let ctx = {
                            let c = cache.lock().await;
                            c.recent_context_before(id, 3)
                        };
                        if opts.translate {
                            let paths_bg = paths.clone();
                            let mut opts_bg = opts.clone();
                            opts_bg.style = cur_style_shared.read().map(|g| *g).unwrap_or(cur_style);
                            opts_bg.profile = live_profile.read().map(|g| g.clone()).unwrap_or_else(|_| opts.profile.clone());
                            let detected_bg = detected_lang.clone();
                            let lazy_tr_bg = lazy_translator.clone();
                            let lazy_srv_bg = lazy_llama_server.clone();
                            let init_lock_bg = lazy_init_lock.clone();
                            let has_tr_bg = has_translator_flag.clone();
                            let teardown_bg = teardown_flag.clone();
                            let notice_tx_bg = bg_notice_tx.clone();
                            let retr_seq_bg = retranslate_seq.clone();
                            let last_retr_bg = last_retranslated.clone();
                            let already_ready = has_translator_flag.load(Ordering::SeqCst);
                            last_notice = Some(if already_ready {
                                "원문으로 재번역 중...".to_string()
                            } else {
                                "번역 서버 준비 후 재번역 중...".to_string()
                            });
                            tokio::spawn(async move {
                                let tr = {
                                    let _init_guard = init_lock_bg.lock().await;
                                    let existing = lazy_tr_bg.lock().await.clone();
                                    if let Some(t) = existing {
                                        t
                                    } else {
                                        if teardown_bg.load(Ordering::SeqCst) {
                                            return;
                                        }
                                        let src_lang = detected_bg
                                            .clone()
                                            .or_else(|| {
                                                if !opts_bg.lang.eq_ignore_ascii_case("auto") {
                                                    normalize_lang_code(&opts_bg.lang).map(ToString::to_string)
                                                } else {
                                                    None
                                                }
                                            })
                                            .unwrap_or_else(|| infer_lang_from_text(&original).to_string());
                                        match prepare_translator_only(&paths_bg, &opts_bg, &src_lang).await {
                                            Ok((srv, Some(client), _)) => {
                                                if teardown_bg.load(Ordering::SeqCst) {
                                                    if let Some(s) = srv {
                                                        s.shutdown().await;
                                                    }
                                                    return;
                                                }
                                                *lazy_srv_bg.lock().await = srv;
                                                *lazy_tr_bg.lock().await = Some(client.clone());
                                                has_tr_bg.store(true, Ordering::SeqCst);
                                                let _ = notice_tx_bg.send("번역 서버 준비 완료. 재번역 중...".to_string());
                                                client
                                            }
                                            Ok((srv, None, _)) => {
                                                if let Some(s) = srv {
                                                    s.shutdown().await;
                                                }
                                                let seq = retr_seq_bg.fetch_add(1, Ordering::SeqCst) + 1;
                                                *last_retr_bg.lock().await = Some((seq, id, None));
                                                let _ = notice_tx_bg.send("번역기를 초기화할 수 없습니다.".to_string());
                                                return;
                                            }
                                            Err(err) => {
                                                tracing::warn!("Lazy translator init failed: {err}");
                                                let seq = retr_seq_bg.fetch_add(1, Ordering::SeqCst) + 1;
                                                *last_retr_bg.lock().await = Some((seq, id, None));
                                                let _ = notice_tx_bg.send(format!("번역 서버 시작 실패: {err}"));
                                                return;
                                            }
                                        }
                                    }
                                };
                                match tr.translate_batch(&[original], &ctx).await {
                                    Ok(res) => {
                                        let seq = retr_seq_bg.fetch_add(1, Ordering::SeqCst) + 1;
                                        if let Some(new_tr) = res.into_iter().next() {
                                            *last_retr_bg.lock().await = Some((seq, id, Some(new_tr)));
                                            let _ = notice_tx_bg.send("재번역 완료 (확인 후 [저장]을 눌러 반영하세요)".to_string());
                                        } else {
                                            *last_retr_bg.lock().await = Some((seq, id, None));
                                            let _ = notice_tx_bg.send("재번역 결과가 비어 있습니다.".to_string());
                                        }
                                    }
                                    Err(err) => {
                                        tracing::warn!("Retranslate entry {id} failed: {err}");
                                        let seq = retr_seq_bg.fetch_add(1, Ordering::SeqCst) + 1;
                                        *last_retr_bg.lock().await = Some((seq, id, None));
                                        let _ = notice_tx_bg.send(format!("재번역 실패: {err}"));
                                    }
                                }
                            });
                        } else {
                            let seq = retranslate_seq.fetch_add(1, Ordering::SeqCst) + 1;
                            *last_retranslated.lock().await = Some((seq, id, None));
                            last_notice = Some("번역이 비활성화되어 재번역할 수 없습니다.".to_string());
                        }
                    }
                    EngineCommand::DeleteEntry(id) => {
                        let deleted = {
                            let mut c = cache.lock().await;
                            c.delete_entry(id)
                        };
                        if deleted {
                            last_notice = Some("자막을 삭제했습니다.".to_string());
                        }
                    }
                    EngineCommand::SaveSrt(custom_path) => {
                        let out_path = custom_path
                            .or_else(|| opts.save_srt.clone())
                            .unwrap_or_else(|| {
                                if use_translated_export {
                                    default_translated_srt_path(&opts.media_path)
                                } else {
                                    let code = detected_lang.as_deref().unwrap_or(&opts.target);
                                    default_original_srt_path(&opts.media_path, code)
                                }
                            });
                        let res = {
                            let c = cache.lock().await;
                            c.export_srt_pair(&out_path, use_translated_export, detected_lang.as_deref())
                        };
                        match res {
                            Ok((count, companion)) => {
                                let comp_suffix = companion
                                    .as_ref()
                                    .and_then(|(p, _)| p.file_name().and_then(|n| n.to_str()))
                                    .map(|name| format!(" (+ 원문 {name})"))
                                    .unwrap_or_default();
                                let msg = format!("SRT 저장 완료 ({count}줄){comp_suffix}: {}", out_path.display());
                                println!("{msg}");
                                last_notice = Some(msg);
                                let m = mpv.lock().await;
                                let _ = m.show_osd_text(&format!("SRT 저장 완료 ({count}줄){comp_suffix}"), 2200).await;
                            }
                            Err(err) => {
                                let msg = format!("SRT 저장 실패: {err}");
                                tracing::warn!("{msg}");
                                last_notice = Some(msg);
                            }
                        }
                    }
                    EngineCommand::Stop => {
                        println!("Stop requested; shutting down...");
                        break;
                    }
                }
            }
            maybe_ev = mpv_rx.recv() => {
                match maybe_ev {
                    Some(MpvEvent::TimePos(t)) => {
                        time_pos_events += 1;
                        if (t - last_pos).abs() > 2.5 && time_pos_events > 2 {
                            pending_seek = Some(Instant::now());
                        }
                        last_pos = t;
                        let _ = pos_tx.send(t);
                    }
                    Some(MpvEvent::Duration(d)) => {
                        media_duration = Some(d);
                    }
                    Some(MpvEvent::Pause(p)) => {
                        is_paused = p;
                    }
                    Some(MpvEvent::Seek) => {
                        pending_seek = Some(Instant::now());
                    }
                    Some(MpvEvent::PlaybackRestart) => {
                        if !(last_pos < 1.5 && play_started.elapsed() < Duration::from_secs(3)) {
                            pending_seek = Some(Instant::now());
                        }
                    }
                    Some(MpvEvent::ClientMessage(args)) => {
                        if let Some(action) = args.first().map(String::as_str) {
                            match action {
                                "snapsub-toggle-bilingual" => {
                                    cur_bilingual = !cur_bilingual;
                                    let _ = style_tx.send(OverlayStyle { font_size: cur_font_size, bilingual: cur_bilingual });
                                    let label = if cur_bilingual { "ON" } else { "OFF" };
                                    last_notice = Some(format!("원문 병기: {label}"));
                                    let m = mpv.lock().await;
                                    let _ = m.show_osd_text(&format!("원문 병기: {label}"), 1600).await;
                                }
                                "snapsub-cycle-style" => {
                                    cur_style = cur_style.next();
                                    if let Ok(mut g) = cur_style_shared.write() {
                                        *g = cur_style;
                                    }
                                    if let Some(tr) = lazy_translator.lock().await.as_ref() {
                                        tr.set_style(cur_style);
                                    }
                                    last_notice = Some(format!("말투: {}", cur_style.display_ko()));
                                    let m = mpv.lock().await;
                                    let _ = m.show_osd_text(&format!("말투: {}", cur_style.display_ko()), 1600).await;
                                }
                                "snapsub-font-up" => {
                                    cur_font_size = (cur_font_size + 4).clamp(20, 60);
                                    let _ = style_tx.send(OverlayStyle { font_size: cur_font_size, bilingual: cur_bilingual });
                                    last_notice = Some(format!("자막 크기: {cur_font_size}"));
                                    let m = mpv.lock().await;
                                    let _ = m.show_osd_text(&format!("자막 크기: {cur_font_size}"), 1400).await;
                                }
                                "snapsub-font-down" => {
                                    cur_font_size = cur_font_size.saturating_sub(4).clamp(20, 60);
                                    let _ = style_tx.send(OverlayStyle { font_size: cur_font_size, bilingual: cur_bilingual });
                                    last_notice = Some(format!("자막 크기: {cur_font_size}"));
                                    let m = mpv.lock().await;
                                    let _ = m.show_osd_text(&format!("자막 크기: {cur_font_size}"), 1400).await;
                                }
                                "snapsub-save-srt" => {
                                    let out_path = opts.save_srt.clone().unwrap_or_else(|| {
                                        if use_translated_export {
                                            default_translated_srt_path(&opts.media_path)
                                        } else {
                                            let code = detected_lang.as_deref().unwrap_or(&opts.target);
                                            default_original_srt_path(&opts.media_path, code)
                                        }
                                    });
                                    let (res, pct_suffix) = {
                                        let c = cache.lock().await;
                                        let res = c.export_srt_pair(&out_path, use_translated_export, detected_lang.as_deref());
                                        let suffix = media_duration
                                            .filter(|d| c.coverage_ratio(*d) < 0.999)
                                            .map(|d| format!(" · 전체 {:.0}%", c.coverage_ratio(d) * 100.0))
                                            .unwrap_or_default();
                                        (res, suffix)
                                    };
                                    match res {
                                        Ok((count, companion)) => {
                                            let comp_suffix = companion
                                                .as_ref()
                                                .and_then(|(p, _)| p.file_name().and_then(|n| n.to_str()))
                                                .map(|name| format!(" (+ 원문 {name})"))
                                                .unwrap_or_default();
                                            let msg = format!("SRT 저장 완료 ({count}줄{pct_suffix}){comp_suffix}: {}", out_path.display());
                                            println!("{msg}");
                                            last_notice = Some(msg);
                                            let m = mpv.lock().await;
                                            let _ = m.show_osd_text(&format!("SRT 저장 완료 ({count}줄{pct_suffix})"), 2200).await;
                                        }
                                        Err(err) => {
                                            let msg = format!("SRT 저장 실패: {err}");
                                            tracing::warn!("{msg}");
                                            last_notice = Some(msg);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Some(MpvEvent::IpcReply { error }) => {
                        if error == "success" {
                            overlay_ok_count += 1;
                        } else {
                            overlay_err_count += 1;
                            tracing::warn!("mpv IPC error: {error}");
                        }
                    }
                    Some(MpvEvent::EndFile) if opts.headless_exit_on_eof => {
                        println!("Playback reached EOF; exiting headless mode.");
                        break;
                    }
                    Some(MpvEvent::Disconnected) | None => {
                        println!("mpv closed.");
                        break;
                    }
                    Some(_) => {}
                }
            }
            _ = debounce_tick.tick() => {
                if let Some(at) = pending_seek
                    && at.elapsed() >= Duration::from_millis(200)
                {
                    pending_seek = None;
                    let seek_t = last_pos;
                    if seek_t < 1.5
                        && generation.load(Ordering::SeqCst) == 1
                        && play_started.elapsed() < Duration::from_secs(5)
                    {
                        continue;
                    }
                    let covered = if asr_ctx.is_some() {
                        let c = cache.lock().await;
                        c.is_range_covered(seek_t, seek_t + 30.0)
                    } else {
                        true
                    };
                    if !covered && let Some((ffmpeg_path, asr)) = asr_ctx.as_ref() {
                        let start_from = {
                            let c = cache.lock().await;
                            c.next_uncovered_from(seek_t)
                        };
                        let new_gen = generation.fetch_add(1, Ordering::SeqCst) + 1;
                        let _ = gen_tx.send(new_gen);
                        complete_sweep_sent = false;
                        untranslated_retries.clear();
                        if let Some(h) = backfill_worker.take() {
                            h.abort();
                        }
                        if let Some(h) = active_worker.take() {
                            h.abort();
                        }
                        if start_from > seek_t + 0.25 {
                            let missing = {
                                let c = cache.lock().await;
                                c.untranslated_in_range(seek_t, start_from)
                            };
                            for (i, (id, start, text)) in missing.into_iter().enumerate() {
                                let _ = job_tx.send(TranslationJob {
                                    id,
                                    generation: new_gen,
                                    start,
                                    text,
                                    fast_start: i < 2,
                                });
                            }
                        }
                        let pre_roll = (start_from - 4.0).max(0.0);
                        tracing::info!("Seek settled at {seek_t:.2}s -> restart ASR gen={new_gen} from {pre_roll:.2}s");
                        fg_asr_busy.store(true, Ordering::SeqCst);
                        active_worker = Some(spawn_lookahead_worker(
                            ffmpeg_path.clone(),
                            opts.media_path.clone(),
                            asr.clone(),
                            cache.clone(),
                            live_profile.clone(),
                            job_tx.clone(),
                            pos_rx.clone(),
                            gen_rx.clone(),
                            fg_asr_busy.clone(),
                            new_gen,
                            pre_roll,
                            seek_t,
                            opts.lookahead_s,
                            opts.asr_window_s,
                            opts.asr_step_s,
                        ));
                    } else if has_translator {
                        let missing = {
                            let c = cache.lock().await;
                            c.untranslated_in_range(seek_t, seek_t + opts.lookahead_s)
                        };
                        if !missing.is_empty() {
                            let new_gen = generation.fetch_add(1, Ordering::SeqCst) + 1;
                            let _ = gen_tx.send(new_gen);
                            complete_sweep_sent = false;
                            untranslated_retries.clear();
                            if let Some(h) = backfill_worker.take() {
                                h.abort();
                            }
                            for (i, (id, start, text)) in missing.into_iter().enumerate() {
                                let _ = job_tx.send(TranslationJob {
                                    id,
                                    generation: new_gen,
                                    start,
                                    text,
                                    fast_start: i < 2,
                                });
                            }
                        }
                    }
                }
            }
            _ = backfill_tick.tick() => {
                if backfill_worker.as_ref().is_some_and(|h| h.is_finished()) {
                    backfill_worker = None;
                }
                let want_backfill = cur_backfill_enabled || complete_export_target.is_some();
                let mut gaps_empty = asr_ctx.is_none();
                if asr_ctx.is_some() {
                    if !want_backfill {
                        if let Some(h) = backfill_worker.take() {
                            h.abort();
                        }
                    } else if let Some(dur) = media_duration {
                        let gaps = {
                            let c = cache.lock().await;
                            c.uncovered_gaps(dur)
                        };
                        if !gaps.is_empty() {
                            complete_sweep_sent = false;
                            if backfill_worker.is_none()
                                && !fg_asr_busy.load(Ordering::SeqCst)
                                && pending_seek.is_none()
                                && let Some((ffmpeg_path, asr)) = asr_ctx.as_ref()
                            {
                                let (gap_start, gap_end) = gaps[0];
                                tracing::info!("Backfill starting gap {gap_start:.2}s..{gap_end:.2}s");
                                backfill_worker = Some(spawn_backfill_worker(
                                    ffmpeg_path.clone(),
                                    opts.media_path.clone(),
                                    asr.clone(),
                                    cache.clone(),
                                    live_profile.clone(),
                                    bg_job_tx.clone(),
                                    fg_asr_busy.clone(),
                                    backfill_allowed_rx.clone(),
                                    gap_start,
                                    gap_end,
                                    opts.asr_window_s,
                                    opts.asr_step_s,
                                ));
                            }
                        } else {
                            gaps_empty = true;
                        }
                    }
                }

                // Always sweep untranslated subtitles while the translator is idle (even if paused,
                // even while ASR gaps remain, and even when background backfill is disabled).
                if has_translator
                    && !tx_busy.load(Ordering::SeqCst)
                    && pending_seek.is_none()
                {
                    let mut missing: Vec<(u64, f64, String)> = {
                        let c = cache.lock().await;
                        c.all_untranslated()
                            .into_iter()
                            .filter(|(id, _, _)| untranslated_retries.get(id).copied().unwrap_or(0) < 2)
                            .collect()
                    };
                    if !missing.is_empty() {
                        let pivot = last_pos - 2.0;
                        missing.sort_by(|a, b| {
                            let a_after = a.1 >= pivot;
                            let b_after = b.1 >= pivot;
                            b_after
                                .cmp(&a_after)
                                .then_with(|| a.1.total_cmp(&b.1))
                        });
                        tx_busy.store(true, Ordering::SeqCst);
                        for (id, start, text) in missing.into_iter().take(30) {
                            *untranslated_retries.entry(id).or_insert(0) += 1;
                            let _ = bg_job_tx.send(TranslationJob {
                                id,
                                generation: 0,
                                start,
                                text,
                                fast_start: false,
                            });
                        }
                        complete_sweep_sent = false;
                    } else if gaps_empty {
                        complete_sweep_sent = true;
                    }
                } else if gaps_empty && !has_translator {
                    complete_sweep_sent = true;
                }

                if gaps_empty
                    && let Some(out_path) = complete_export_target.clone()
                {
                    let tr_done = !has_translator
                        || (complete_sweep_sent && !tx_busy.load(Ordering::SeqCst));
                    if tr_done {
                        let res = {
                            let c = cache.lock().await;
                            c.export_srt_pair(&out_path, use_translated_export, detected_lang.as_deref())
                        };
                        complete_export_target = None;
                        let _ = backfill_allowed_tx.send(cur_backfill_enabled);
                        match res {
                            Ok((count, companion)) => {
                                let comp_suffix = companion
                                    .as_ref()
                                    .and_then(|(p, _)| p.file_name().and_then(|n| n.to_str()))
                                    .map(|name| format!(" (+ 원문 {name})"))
                                    .unwrap_or_default();
                                let msg = format!("전체 SRT 저장 완료 ({count}줄){comp_suffix}: {}", out_path.display());
                                println!("{msg}");
                                last_notice = Some(msg);
                                let m = mpv.lock().await;
                                let _ = m.show_osd_text(&format!("전체 SRT 저장 완료 ({count}줄)"), 2500).await;
                            }
                            Err(err) => {
                                let msg = format!("전체 SRT 저장 실패: {err}");
                                tracing::warn!("{msg}");
                                last_notice = Some(msg);
                            }
                        }
                    }
                }
            }
            _ = snapshot_tick.tick() => {
                if let Some(tx) = &snapshot_tx {
                    let c = cache.lock().await;
                    let active_id = c.active_at(last_pos).map(|e| e.id);
                    let buffer_ahead_s = c.covered_ahead_of(last_pos);
                    let coverage_pct = media_duration.map_or(0.0, |d| c.coverage_ratio(d));
                    let untranslated_count = if has_translator {
                        c.untranslated_count()
                    } else {
                        0
                    };
                    let entries = c.entries().to_vec();
                    let backfill_active = backfill_worker.as_ref().is_some_and(|h| !h.is_finished())
                        && !fg_asr_busy.load(Ordering::SeqCst);
                    let last_retranslated_snap = last_retranslated.lock().await.clone();
                    let _ = tx.send(EngineSnapshot {
                        status: if is_paused {
                            "일시 정지".to_string()
                        } else {
                            "재생 중".to_string()
                        },
                        detected_lang: detected_lang.clone(),
                        asr_model: asr_model_label.clone(),
                        loaded_srt_label: loaded_srt_label.clone(),
                        has_translator: has_translator_flag.load(Ordering::SeqCst),
                        playback_pos: last_pos,
                        duration_s: media_duration,
                        buffer_ahead_s,
                        coverage_pct,
                        untranslated_count,
                        backfill_enabled: cur_backfill_enabled,
                        backfill_active,
                        complete_export_target: complete_export_target.clone(),
                        bilingual: cur_bilingual,
                        font_size: cur_font_size,
                        style: cur_style,
                        active_id,
                        entries,
                        running: true,
                        paused: is_paused,
                        last_retranslated: last_retranslated_snap,
                        last_notice: last_notice.clone(),
                    });
                }
            }
        }
    }

    // Teardown
    teardown_flag.store(true, Ordering::SeqCst);
    if let Some(h) = backfill_worker.take() {
        h.abort();
    }
    if let Some(h) = active_worker.take() {
        h.abort();
    }
    overlay_task.abort();
    drop(job_tx);
    drop(bg_job_tx);
    if let Some(t) = tx_task {
        t.abort();
    }

    if let Some(out_path) = &opts.save_srt {
        let c = cache.lock().await;
        let (count, companion) = c.export_srt_pair(&out_path, use_translated_export, detected_lang.as_deref())?;
        match companion {
            Some((orig_path, orig_n)) => println!(
                "Saved {count} subtitle(s) to {} (+ {orig_n} original line(s) to {})",
                out_path.display(),
                orig_path.display()
            ),
            None => println!("Saved {count} subtitle(s) to {}", out_path.display()),
        }
    }

    if let Some(tx) = &snapshot_tx {
        let c = cache.lock().await;
        let coverage_pct = media_duration.map_or(0.0, |d| c.coverage_ratio(d));
        let untranslated_count = if has_translator {
            c.untranslated_count()
        } else {
            0
        };
        let _ = tx.send(EngineSnapshot {
            status: "종료됨".to_string(),
            detected_lang,
            asr_model: asr_model_label,
            loaded_srt_label,
            has_translator: has_translator_flag.load(Ordering::SeqCst),
            playback_pos: last_pos,
            duration_s: media_duration,
            buffer_ahead_s: 0.0,
            coverage_pct,
            untranslated_count,
            backfill_enabled: cur_backfill_enabled,
            backfill_active: false,
            complete_export_target: None,
            bilingual: cur_bilingual,
            font_size: cur_font_size,
            style: cur_style,
            active_id: None,
            entries: c.entries().to_vec(),
            running: false,
            paused: false,
            last_retranslated: None,
            last_notice,
        });
    }

    {
        let mut m = mpv.lock().await;
        m.kill().await;
    }
    let server_opt = lazy_llama_server.lock().await.take();
    if let Some(server) = server_opt {
        server.shutdown().await;
    }

    println!(
        "Session stats: time-pos events={time_pos_events}, IPC ok={overlay_ok_count}, IPC err={overlay_err_count}"
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn spawn_lookahead_worker(
    ffmpeg_path: PathBuf,
    media_path: PathBuf,
    asr: TinyAsrEngine,
    cache: Arc<Mutex<TimelineCache>>,
    live_profile: Arc<std::sync::RwLock<TranslationProfile>>,
    job_tx: mpsc::UnboundedSender<TranslationJob>,
    pos_rx: watch::Receiver<f64>,
    gen_rx: watch::Receiver<u64>,
    fg_asr_busy: Arc<AtomicBool>,
    my_gen: u64,
    pre_roll_s: f64,
    target_pos_s: f64,
    lookahead_s: f64,
    asr_window_s: f64,
    asr_step_s: f64,
) -> tokio::task::JoinHandle<()> {
    if asr_window_s > 0.0 {
        return spawn_windowed_lookahead_worker(
            ffmpeg_path,
            media_path,
            asr,
            cache,
            live_profile,
            job_tx,
            pos_rx,
            gen_rx,
            fg_asr_busy,
            my_gen,
            pre_roll_s,
            target_pos_s,
            lookahead_s,
            asr_window_s,
            asr_step_s.max(0.5),
        );
    }

    tokio::spawn(async move {
        let _busy_guard = BusyGuard(fg_asr_busy.clone());
        fg_asr_busy.store(true, Ordering::SeqCst);

        let (pcm_tx, mut pcm_rx) = mpsc::channel::<Vec<f32>>(16);
        let (seg_tx, mut seg_rx) = mpsc::unbounded_channel::<(Vec<crate::asr::AsrSegment>, f64)>();

        let is_cjk = asr.is_cjk();
        let asr_thread = tokio::task::spawn_blocking(move || {
            let Ok(mut tr) = asr.new_transcription() else {
                return;
            };
            while let Some(chunk) = pcm_rx.blocking_recv() {
                let is_eof = chunk.is_empty();
                if is_eof {
                    tr.finish();
                } else {
                    tr.push(&chunk);
                }
                let mut ready = Vec::new();
                for words in &mut tr {
                    ready.extend(words_to_segments(&words, pre_roll_s, is_cjk));
                }
                let decoded_to = pre_roll_s + tr.position() as f64;
                if !ready.is_empty() || is_eof {
                    let _ = seg_tx.send((ready, decoded_to));
                }
                if is_eof {
                    break;
                }
            }
        });

        let mut pipe = match AudioPipe::spawn(&ffmpeg_path, &media_path, pre_roll_s) {
            Ok(p) => p,
            Err(err) => {
                tracing::error!("ffmpeg spawn failed: {err}");
                return;
            }
        };

        let mut sent_s = pre_roll_s;
        let mut fast_start_left = 2usize;
        let mut eof_sent = false;

        loop {
            if *gen_rx.borrow() != my_gen {
                pipe.kill().await;
                break;
            }

            // Drain any decoded segments immediately
            while let Ok((segs, decoded_to)) = seg_rx.try_recv() {
                let mut c = cache.lock().await;
                c.mark_covered(pre_roll_s, decoded_to);
                for seg in segs {
                    if seg.end < target_pos_s - 0.5 && target_pos_s > 0.5 {
                        continue;
                    }
                    let Some(filtered_text) = live_profile
                        .read()
                        .ok()
                        .and_then(|p| p.apply_to_asr_text(&seg.text))
                    else {
                        continue;
                    };
                    if let Some(id) = c.insert_segment(seg.start, seg.end, filtered_text.clone(), my_gen) {
                        let fast_start = fast_start_left > 0;
                        if fast_start_left > 0 {
                            fast_start_left -= 1;
                        }
                        let _ = job_tx.send(TranslationJob {
                            id,
                            generation: my_gen,
                            start: seg.start,
                            text: filtered_text,
                            fast_start,
                        });
                    }
                }
            }

            if eof_sent {
                tokio::time::sleep(Duration::from_millis(50)).await;
                if asr_thread.is_finished() {
                    while let Ok((segs, decoded_to)) = seg_rx.try_recv() {
                        let mut c = cache.lock().await;
                        c.mark_covered(pre_roll_s, decoded_to);
                        for seg in segs {
                            let Some(filtered_text) = live_profile
                                .read()
                                .ok()
                                .and_then(|p| p.apply_to_asr_text(&seg.text))
                            else {
                                continue;
                            };
                            if let Some(id) = c.insert_segment(seg.start, seg.end, filtered_text.clone(), my_gen) {
                                let _ = job_tx.send(TranslationJob {
                                    id,
                                    generation: my_gen,
                                    start: seg.start,
                                    text: filtered_text,
                                    fast_start: false,
                                });
                            }
                        }
                    }
                    break;
                }
                continue;
            }

            let cur_pos = *pos_rx.borrow();
            if sent_s > cur_pos + lookahead_s {
                fg_asr_busy.store(false, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
            fg_asr_busy.store(true, Ordering::SeqCst);

            match pipe.read_samples(SAMPLE_RATE as usize).await {
                Ok(samples) if samples.is_empty() => {
                    eof_sent = true;
                    let _ = pcm_tx.send(Vec::new()).await;
                }
                Ok(samples) => {
                    sent_s += samples.len() as f64 / SAMPLE_RATE as f64;
                    if pcm_tx.send(samples).await.is_err() {
                        break;
                    }
                }
                Err(err) => {
                    tracing::warn!("AudioPipe read error: {err}");
                    eof_sent = true;
                    let _ = pcm_tx.send(Vec::new()).await;
                }
            }
        }

        pipe.kill().await;
        drop(pcm_tx);
        let _ = asr_thread.await;
    })
}

#[allow(clippy::too_many_arguments)]
fn spawn_windowed_lookahead_worker(
    ffmpeg_path: PathBuf,
    media_path: PathBuf,
    asr: TinyAsrEngine,
    cache: Arc<Mutex<TimelineCache>>,
    live_profile: Arc<std::sync::RwLock<TranslationProfile>>,
    job_tx: mpsc::UnboundedSender<TranslationJob>,
    pos_rx: watch::Receiver<f64>,
    gen_rx: watch::Receiver<u64>,
    fg_asr_busy: Arc<AtomicBool>,
    my_gen: u64,
    pre_roll_s: f64,
    target_pos_s: f64,
    lookahead_s: f64,
    window_s: f64,
    step_s: f64,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let _busy_guard = BusyGuard(fg_asr_busy.clone());
        fg_asr_busy.store(true, Ordering::SeqCst);

        let mut pipe = match AudioPipe::spawn(&ffmpeg_path, &media_path, pre_roll_s) {
            Ok(p) => p,
            Err(err) => {
                tracing::error!("ffmpeg spawn failed: {err}");
                return;
            }
        };

        let window_samples = (window_s * SAMPLE_RATE as f64) as usize;
        let step_samples = (step_s * SAMPLE_RATE as f64) as usize;
        let mut pcm_buf: Vec<f32> = Vec::with_capacity(window_samples + SAMPLE_RATE as usize);
        let mut buf_start_s = pre_roll_s;
        let mut fast_start_left = 2usize;
        let mut eof = false;

        loop {
            if *gen_rx.borrow() != my_gen {
                break;
            }

            // Throttle reading/decoding once sufficiently ahead of playback.
            let cur_pos = *pos_rx.borrow();
            if buf_start_s > cur_pos + lookahead_s {
                fg_asr_busy.store(false, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
            fg_asr_busy.store(true, Ordering::SeqCst);

            while !eof && pcm_buf.len() < window_samples {
                if *gen_rx.borrow() != my_gen {
                    pipe.kill().await;
                    return;
                }
                match pipe.read_samples(SAMPLE_RATE as usize).await {
                    Ok(samples) if samples.is_empty() => {
                        eof = true;
                        break;
                    }
                    Ok(samples) => {
                        pcm_buf.extend_from_slice(&samples);
                    }
                    Err(err) => {
                        tracing::warn!("AudioPipe read error: {err}");
                        eof = true;
                        break;
                    }
                }
            }

            if pcm_buf.is_empty() || (eof && pcm_buf.len() < SAMPLE_RATE as usize / 2) {
                break;
            }

            let take_len = pcm_buf.len().min(window_samples);
            let win_pcm = pcm_buf[..take_len].to_vec();
            let offset_s = buf_start_s;
            let asr_clone = asr.clone();
            let decoded = tokio::task::spawn_blocking(move || asr_clone.transcribe_chunk(&win_pcm, offset_s)).await;

            if *gen_rx.borrow() != my_gen {
                break;
            }

            match decoded {
                Ok(Ok(segs)) => {
                    let covered_to = if eof && take_len == pcm_buf.len() {
                        offset_s + take_len as f64 / SAMPLE_RATE as f64
                    } else {
                        offset_s + step_s
                    };
                    let mut c = cache.lock().await;
                    c.mark_covered(pre_roll_s, covered_to);
                    for seg in segs {
                        if seg.end < target_pos_s - 0.5 && target_pos_s > 0.5 {
                            continue;
                        }
                        let Some(filtered_text) = live_profile
                            .read()
                            .ok()
                            .and_then(|p| p.apply_to_asr_text(&seg.text))
                        else {
                            continue;
                        };
                        if let Some(id) = c.insert_segment(seg.start, seg.end, filtered_text.clone(), my_gen) {
                            let fast_start = fast_start_left > 0;
                            if fast_start_left > 0 {
                                fast_start_left -= 1;
                            }
                            let _ = job_tx.send(TranslationJob {
                                id,
                                generation: my_gen,
                                start: seg.start,
                                text: filtered_text,
                                fast_start,
                            });
                        }
                    }
                }
                Ok(Err(err)) => tracing::warn!("Windowed ASR error at {offset_s:.2}s: {err}"),
                Err(err) => tracing::warn!("Windowed ASR join error at {offset_s:.2}s: {err}"),
            }

            if eof && take_len == pcm_buf.len() {
                break;
            }
            let drain = step_samples.min(pcm_buf.len());
            pcm_buf.drain(..drain);
            buf_start_s += drain as f64 / SAMPLE_RATE as f64;
        }

        pipe.kill().await;
    })
}

#[allow(clippy::too_many_arguments)]
fn spawn_backfill_worker(
    ffmpeg_path: PathBuf,
    media_path: PathBuf,
    asr: TinyAsrEngine,
    cache: Arc<Mutex<TimelineCache>>,
    live_profile: Arc<std::sync::RwLock<TranslationProfile>>,
    bg_job_tx: mpsc::UnboundedSender<TranslationJob>,
    fg_asr_busy: Arc<AtomicBool>,
    backfill_allowed: watch::Receiver<bool>,
    gap_start: f64,
    gap_end: f64,
    asr_window_s: f64,
    asr_step_s: f64,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let window_s = if asr_window_s > 0.0 { asr_window_s.max(4.0) } else { 4.0 };
        let step_s = if asr_window_s > 0.0 { asr_step_s.max(0.5) } else { 2.0 };
        let pre_roll_s = (gap_start - 2.0).max(0.0);

        let mut pipe = match AudioPipe::spawn(&ffmpeg_path, &media_path, pre_roll_s) {
            Ok(p) => p,
            Err(err) => {
                tracing::error!("Backfill ffmpeg spawn failed at {pre_roll_s:.2}s: {err}");
                let mut c = cache.lock().await;
                c.mark_covered(gap_start, gap_end);
                return;
            }
        };

        let window_samples = (window_s * SAMPLE_RATE as f64) as usize;
        let step_samples = (step_s * SAMPLE_RATE as f64) as usize;
        let mut pcm_buf: Vec<f32> = Vec::with_capacity(window_samples + SAMPLE_RATE as usize);
        let mut buf_start_s = pre_roll_s;
        let mut eof = false;
        let mut finished_gap = false;

        while buf_start_s < gap_end {
            if !*backfill_allowed.borrow() {
                break;
            }
            if fg_asr_busy.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }

            while !eof && pcm_buf.len() < window_samples {
                if !*backfill_allowed.borrow() {
                    pipe.kill().await;
                    return;
                }
                match pipe.read_samples(SAMPLE_RATE as usize).await {
                    Ok(samples) if samples.is_empty() => {
                        eof = true;
                        break;
                    }
                    Ok(samples) => {
                        pcm_buf.extend_from_slice(&samples);
                    }
                    Err(err) => {
                        tracing::warn!("Backfill AudioPipe read error at {buf_start_s:.2}s: {err}");
                        eof = true;
                        finished_gap = true;
                        break;
                    }
                }
            }

            if pcm_buf.is_empty() || (eof && pcm_buf.len() < SAMPLE_RATE as usize / 2) {
                finished_gap = true;
                break;
            }

            let take_len = pcm_buf.len().min(window_samples);
            let win_pcm = pcm_buf[..take_len].to_vec();
            let offset_s = buf_start_s;
            let asr_clone = asr.clone();
            let decoded = tokio::task::spawn_blocking(move || asr_clone.transcribe_chunk(&win_pcm, offset_s)).await;

            if !*backfill_allowed.borrow() {
                break;
            }

            match decoded {
                Ok(Ok(segs)) => {
                    let covered_to = if eof && take_len == pcm_buf.len() {
                        offset_s + take_len as f64 / SAMPLE_RATE as f64
                    } else {
                        offset_s + step_s
                    };
                    let mut c = cache.lock().await;
                    if covered_to > gap_start {
                        c.mark_covered(gap_start, covered_to.min(gap_end));
                    }
                    for seg in segs {
                        if seg.end < gap_start - 0.3 || seg.start > gap_end + 0.3 {
                            continue;
                        }
                        let Some(filtered_text) = live_profile
                            .read()
                            .ok()
                            .and_then(|p| p.apply_to_asr_text(&seg.text))
                        else {
                            continue;
                        };
                        if let Some(id) = c.insert_segment_backfill(seg.start, seg.end, filtered_text.clone()) {
                            let _ = bg_job_tx.send(TranslationJob {
                                id,
                                generation: 0,
                                start: seg.start,
                                text: filtered_text,
                                fast_start: false,
                            });
                        }
                    }
                }
                Ok(Err(err)) => tracing::warn!("Backfill ASR error at {offset_s:.2}s: {err}"),
                Err(err) => tracing::warn!("Backfill ASR join error at {offset_s:.2}s: {err}"),
            }

            if eof && take_len == pcm_buf.len() {
                finished_gap = true;
                break;
            }
            let drain = step_samples.min(pcm_buf.len());
            pcm_buf.drain(..drain);
            buf_start_s += drain as f64 / SAMPLE_RATE as f64;
        }

        if finished_gap || buf_start_s >= gap_end {
            let mut c = cache.lock().await;
            c.mark_covered(gap_start, gap_end);
        }
        pipe.kill().await;
    })
}

async fn run_translation_worker(
    translator: TranslatorClient,
    cache: Arc<Mutex<TimelineCache>>,
    mut fg_rx: mpsc::UnboundedReceiver<TranslationJob>,
    mut bg_rx: mpsc::UnboundedReceiver<TranslationJob>,
    mut gen_rx: watch::Receiver<u64>,
    tx_busy: Arc<AtomicBool>,
) {
    let mut fg_pending: Vec<TranslationJob> = Vec::new();
    let mut bg_pending: Vec<TranslationJob> = Vec::new();
    let mut recent_context: Vec<(String, String)> = Vec::new();
    let mut last_gen = *gen_rx.borrow_and_update();

    loop {
        let current_gen = *gen_rx.borrow_and_update();
        if current_gen != last_gen {
            recent_context.clear();
            last_gen = current_gen;
        }
        fg_pending.retain(|j| j.generation == current_gen);

        // Drain any immediately available foreground jobs first.
        while let Ok(job) = fg_rx.try_recv() {
            if job.generation == current_gen {
                fg_pending.push(job);
            } else if job.generation > current_gen {
                let new_gen = *gen_rx.borrow_and_update();
                if new_gen != last_gen {
                    recent_context.clear();
                    last_gen = new_gen;
                }
                fg_pending.retain(|j| j.generation == last_gen);
                if job.generation == last_gen {
                    fg_pending.push(job);
                }
            }
        }

        if fg_pending.is_empty() && bg_pending.is_empty() {
            tx_busy.store(false, Ordering::SeqCst);
            tokio::select! {
                biased;
                maybe_fg = fg_rx.recv() => {
                    match maybe_fg {
                        Some(job) => {
                            tx_busy.store(true, Ordering::SeqCst);
                            fg_pending.push(job);
                        }
                        None => break,
                    }
                }
                maybe_bg = bg_rx.recv() => {
                    match maybe_bg {
                        Some(job) => {
                            tx_busy.store(true, Ordering::SeqCst);
                            bg_pending.push(job);
                        }
                        None => {}
                    }
                }
            }
            continue;
        }

        tx_busy.store(true, Ordering::SeqCst);
        let current_gen = *gen_rx.borrow_and_update();
        if current_gen != last_gen {
            recent_context.clear();
            last_gen = current_gen;
        }
        fg_pending.retain(|j| j.generation == current_gen);

        if !fg_pending.is_empty() {
            // Foreground mini-batch (skip wait if fast-start).
            if !fg_pending[0].fast_start && fg_pending.len() < 6 {
                let deadline = tokio::time::sleep(Duration::from_millis(300));
                tokio::pin!(deadline);
                let mut generation_changed = false;
                while fg_pending.len() < 6 {
                    tokio::select! {
                        _ = &mut deadline => break,
                        _ = crate::translator::wait_until_gen_changes(&mut gen_rx, current_gen) => {
                            generation_changed = true;
                            break;
                        }
                        maybe_job = fg_rx.recv() => {
                            match maybe_job {
                                Some(j) if j.generation == current_gen => fg_pending.push(j),
                                Some(j) if j.generation > current_gen => {
                                    fg_pending.clear();
                                    fg_pending.push(j);
                                    generation_changed = true;
                                    break;
                                }
                                Some(_) => {}
                                None => break,
                            }
                        }
                    }
                }
                if generation_changed {
                    let new_gen = *gen_rx.borrow_and_update();
                    if new_gen != last_gen {
                        recent_context.clear();
                        last_gen = new_gen;
                    }
                    fg_pending.retain(|j| j.generation == last_gen);
                    continue;
                }
            }

            let batch: Vec<TranslationJob> = if fg_pending[0].fast_start {
                vec![fg_pending.remove(0)]
            } else {
                let n = fg_pending.len().min(6);
                fg_pending.drain(..n).collect()
            };

            let texts: Vec<String> = batch.iter().map(|j| j.text.clone()).collect();
            let _ = batch[0].start;
            match translator
                .translate_batch_cancelable(&texts, &recent_context, current_gen, gen_rx.clone())
                .await
            {
                Ok(Some(translations)) => {
                    let mut c = cache.lock().await;
                    for (job, tr) in batch.into_iter().zip(translations.into_iter()) {
                        if *gen_rx.borrow_and_update() == current_gen {
                            c.set_translation(job.id, tr.clone());
                            recent_context.push((job.text, tr));
                            if recent_context.len() > 4 {
                                recent_context.remove(0);
                            }
                        }
                    }
                }
                Ok(None) => {
                    let new_gen = *gen_rx.borrow_and_update();
                    if new_gen != last_gen {
                        recent_context.clear();
                        last_gen = new_gen;
                    }
                    fg_pending.retain(|j| j.generation == last_gen);
                }
                Err(err) => {
                    tracing::warn!("Translation batch failed: {err}");
                }
            }
            continue;
        }

        // Background backfill batch (lower priority, yields immediately to foreground or seek)
        if bg_pending.len() < 10 {
            let deadline = tokio::time::sleep(Duration::from_millis(150));
            tokio::pin!(deadline);
            let mut preempted = false;
            while bg_pending.len() < 10 {
                tokio::select! {
                    biased;
                    _ = crate::translator::wait_until_gen_changes(&mut gen_rx, current_gen) => {
                        preempted = true;
                        break;
                    }
                    maybe_fg = fg_rx.recv() => {
                        if let Some(job) = maybe_fg {
                            fg_pending.push(job);
                        }
                        preempted = true;
                        break;
                    }
                    _ = &mut deadline => break,
                    maybe_bg = bg_rx.recv() => {
                        match maybe_bg {
                            Some(job) => bg_pending.push(job),
                            None => break,
                        }
                    }
                }
            }
            if preempted {
                continue;
            }
        }

        let n = bg_pending.len().min(10);
        let raw_batch: Vec<TranslationJob> = bg_pending.drain(..n).collect();
        let (batch, ctx): (Vec<TranslationJob>, Vec<(String, String)>) = {
            let c = cache.lock().await;
            let entries = c.entries();
            let filtered: Vec<TranslationJob> = raw_batch
                .into_iter()
                .filter(|j| {
                    entries
                        .iter()
                        .any(|e| e.id == j.id && !e.edited && e.translated.is_none())
                })
                .collect();
            let ctx = filtered
                .first()
                .map(|j| c.recent_context_before(j.id, 3))
                .unwrap_or_default();
            (filtered, ctx)
        };
        if batch.is_empty() {
            continue;
        }

        let texts: Vec<String> = batch.iter().map(|j| j.text.clone()).collect();
        match translator
            .translate_batch_cancelable(&texts, &ctx, current_gen, gen_rx.clone())
            .await
        {
            Ok(Some(translations)) => {
                let mut c = cache.lock().await;
                for (job, tr) in batch.into_iter().zip(translations.into_iter()) {
                    c.set_translation(job.id, tr);
                }
            }
            Ok(None) => {
                // Cancelled due to seek; entries remain untranslated and will be swept later
                let new_gen = *gen_rx.borrow_and_update();
                if new_gen != last_gen {
                    recent_context.clear();
                    last_gen = new_gen;
                }
            }
            Err(err) => {
                tracing::warn!("Background translation batch failed: {err}");
            }
        }
    }
    tx_busy.store(false, Ordering::SeqCst);
}
