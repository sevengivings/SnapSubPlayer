use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow};
use eframe::egui::{self, Color32, RichText, Stroke};
use tokio::sync::{mpsc, watch};

use crate::config::{
    AppPaths, KoreanStyle, UserSettings, detect_hardware_memory_label, resolve_model_preset,
};
use crate::downloader::{ProgressCallback, ensure_all_setup};
use crate::engine::{EngineCommand, EngineSnapshot, SessionOptions, run_play_with_control};
use crate::languages::{all_supported_languages, language_display_name, pack_for_lang, tzf_filename};
use crate::profiles::{
    DEFAULT_PROFILE_NAME, SubtitleFilter, TextCorrection, TranslationProfile, TranslationTerm,
    find_profile, import_profiles_from, load_profiles, profiles_path, save_profiles,
};

// Modern slate dark palette
const BG_PANEL: Color32 = Color32::from_rgb(18, 22, 29);
const BG_CARD: Color32 = Color32::from_rgb(27, 33, 44);
const BG_CARD_ALT: Color32 = Color32::from_rgb(33, 41, 54);
const BG_INPUT: Color32 = Color32::from_rgb(14, 18, 24);
const BORDER: Color32 = Color32::from_rgb(45, 56, 74);
const ACCENT: Color32 = Color32::from_rgb(51, 120, 214);
const ACCENT_SOFT: Color32 = Color32::from_rgb(38, 66, 102);
const TEXT_MAIN: Color32 = Color32::from_rgb(236, 240, 246);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 161, 180);
const OK_GREEN: Color32 = Color32::from_rgb(92, 214, 142);
const WARN_AMBER: Color32 = Color32::from_rgb(245, 190, 96);
const ERR_RED: Color32 = Color32::from_rgb(255, 118, 118);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppTab {
    Player,
    Profiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuleSubTab {
    Terms,
    Corrections,
    Filters,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubtitleFilterTab {
    All,
    Untranslated,
    Edited,
}

#[derive(Debug, Clone)]
enum PendingGuardAction {
    CloseWindow,
    OpenMedia { path: PathBuf, auto_play: bool },
    StartPlayback,
}

#[derive(Debug, Clone)]
struct PendingBulkEdit {
    edited_id: u64,
    old_orig: String,
    old_tr: Option<String>,
    new_orig: String,
    new_tr: Option<String>,
    matches: Vec<(u64, f64, String, Option<String>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuickRuleKind {
    Term,
    Correction,
}

#[derive(Debug, Clone)]
struct QuickRuleDraft {
    kind: QuickRuleKind,
    profile_name: String,
    source: String,
    target: String,
    note: String,
    ref_old_orig: String,
    ref_new_orig: String,
    ref_new_tr: String,
    drag_orig: Option<String>,
    drag_tr: Option<String>,
}

#[derive(Debug, Clone)]
struct SetupProgress {
    running: bool,
    label: String,
    fraction: f32,
    error: Option<String>,
}

impl Default for SetupProgress {
    fn default() -> Self {
        Self {
            running: false,
            label: String::new(),
            fraction: 0.0,
            error: None,
        }
    }
}

pub fn run_gui(initial_media: Option<PathBuf>) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let paths = AppPaths::resolve();
    let settings = UserSettings::load(&paths);
    let profiles = load_profiles(&profiles_path(&paths));

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SnapSubPlayer")
            .with_inner_size([1100.0, 780.0])
            .with_min_inner_size([960.0, 600.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };

    eframe::run_native(
        "SnapSubPlayer",
        native_options,
        Box::new(move |cc| {
            configure_cjk_fonts(&cc.egui_ctx);
            configure_modern_theme(&cc.egui_ctx);
            Ok(Box::new(SnapSubApp::new(
                runtime,
                paths,
                settings,
                profiles,
                initial_media,
            )))
        }),
    )
    .map_err(|e| anyhow!("GUI error: {e}"))
}

fn configure_modern_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_CARD_ALT;
    visuals.override_text_color = Some(TEXT_MAIN);
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(38, 47, 62);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(56, 69, 92));
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(49, 61, 82);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(6);

    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(100, 165, 255));
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(6);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::proportional(19.0));
    style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
    style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(13.5));
    style.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.5));
    style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    style.spacing.interact_size.y = 28.0;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = egui::Margin::same(12);
    style.spacing.slider_width = 76.0;
    ctx.set_style(style);
}

fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(12))
}

fn configure_cjk_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    let candidates: &[(&str, &str)] = if cfg!(windows) {
        &[
            ("malgun", r"C:\Windows\Fonts\malgun.ttf"),
            ("yugothic", r"C:\Windows\Fonts\YuGothM.ttc"),
        ]
    } else if cfg!(target_os = "macos") {
        &[
            ("applesdgothic", "/System/Library/Fonts/AppleSDGothicNeo.ttc"),
            ("hiragino_jp", "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"),
            ("hiragino_gb", "/System/Library/Fonts/Hiragino Sans GB.ttc"),
        ]
    } else {
        &[("noto_cjk", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc")]
    };

    let mut loaded_names = Vec::new();
    for (name, path) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut data = egui::FontData::from_owned(bytes);
            if *name == "yugothic" {
                data.tweak = egui::FontTweak {
                    scale: 0.92_f32,
                    y_offset_factor: 0.06_f32,
                    ..Default::default()
                };
            }
            fonts.font_data.insert((*name).to_string(), Arc::new(data));
            loaded_names.push((*name).to_string());
        }
    }

    if !loaded_names.is_empty() {
        let prop = fonts.families.entry(egui::FontFamily::Proportional).or_default();
        for (idx, name) in loaded_names.iter().enumerate() {
            prop.insert(idx.min(prop.len()), name.clone());
        }
        let mono = fonts.families.entry(egui::FontFamily::Monospace).or_default();
        for name in &loaded_names {
            mono.push(name.clone());
        }
        ctx.set_fonts(fonts);
    }
}

struct SnapSubApp {
    runtime: tokio::runtime::Runtime,
    paths: AppPaths,
    settings: UserSettings,
    profiles: Vec<TranslationProfile>,
    active_tab: AppTab,
    rule_sub_tab: RuleSubTab,
    selected_profile_idx: usize,
    profile_notice: Option<(String, bool)>,
    new_profile_name: String,
    new_term_src: String,
    new_term_tgt: String,
    new_term_note: String,
    new_corr_src: String,
    new_corr_tgt: String,
    new_corr_note: String,
    new_filter_pattern: String,
    new_filter_match: String,
    new_filter_note: String,

    selected_media: Option<PathBuf>,
    cmd_tx: Option<mpsc::UnboundedSender<EngineCommand>>,
    snapshot_rx: Option<watch::Receiver<EngineSnapshot>>,
    last_snapshot: EngineSnapshot,
    play_task: Option<tokio::task::JoinHandle<()>>,
    last_error: Option<String>,
    setup_state: Arc<Mutex<SetupProgress>>,
    hw_mem_label: Option<String>,
    auto_started: bool,
    last_active_id: Option<u64>,
    editing_id: Option<u64>,
    edit_original: String,
    edit_translated: String,
    edit_before_original: String,
    edit_before_translated: Option<String>,
    selected_orig_slice: Option<String>,
    selected_tr_slice: Option<String>,
    quick_rule_draft: Option<QuickRuleDraft>,
    pending_bulk_edit: Option<PendingBulkEdit>,
    retranslating_id: Option<u64>,
    last_seen_retranslate_seq: u64,
    show_srt_choice_modal: bool,
    search_query: String,
    subtitle_filter: SubtitleFilterTab,
    api_test_state: Arc<Mutex<Option<(String, bool, Option<String>)>>>,
    api_testing: Arc<std::sync::atomic::AtomicBool>,
    api_test_notice: Option<(String, bool)>,
    show_api_key: bool,
    unsaved_edits: usize,
    pending_guard_action: Option<PendingGuardAction>,
    allow_close: bool,
}

impl SnapSubApp {
    fn new(
        runtime: tokio::runtime::Runtime,
        paths: AppPaths,
        settings: UserSettings,
        profiles: Vec<TranslationProfile>,
        initial_media: Option<PathBuf>,
    ) -> Self {
        let hw_mem_label = detect_hardware_memory_label();
        let selected_profile_idx = profiles
            .iter()
            .position(|p| p.name == settings.profile_name)
            .unwrap_or(0);
        Self {
            runtime,
            paths,
            settings,
            profiles,
            active_tab: AppTab::Player,
            rule_sub_tab: RuleSubTab::Terms,
            selected_profile_idx,
            profile_notice: None,
            new_profile_name: String::new(),
            new_term_src: String::new(),
            new_term_tgt: String::new(),
            new_term_note: String::new(),
            new_corr_src: String::new(),
            new_corr_tgt: String::new(),
            new_corr_note: String::new(),
            new_filter_pattern: String::new(),
            new_filter_match: "exact".to_string(),
            new_filter_note: String::new(),
            selected_media: initial_media,
            cmd_tx: None,
            snapshot_rx: None,
            last_snapshot: EngineSnapshot::default(),
            play_task: None,
            last_error: None,
            setup_state: Arc::new(Mutex::new(SetupProgress::default())),
            hw_mem_label,
            auto_started: false,
            last_active_id: None,
            editing_id: None,
            edit_original: String::new(),
            edit_translated: String::new(),
            edit_before_original: String::new(),
            edit_before_translated: None,
            selected_orig_slice: None,
            selected_tr_slice: None,
            quick_rule_draft: None,
            pending_bulk_edit: None,
            retranslating_id: None,
            last_seen_retranslate_seq: 0,
            show_srt_choice_modal: false,
            search_query: String::new(),
            subtitle_filter: SubtitleFilterTab::All,
            api_test_state: Arc::new(Mutex::new(None)),
            api_testing: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            api_test_notice: None,
            show_api_key: false,
            unsaved_edits: 0,
            pending_guard_action: None,
            allow_close: false,
        }
    }

    fn is_playing(&self) -> bool {
        self.play_task.as_ref().is_some_and(|h| !h.is_finished())
    }

    fn active_profile(&self) -> TranslationProfile {
        find_profile(&self.profiles, &self.settings.profile_name)
    }

    fn asr_model_display(&self) -> (String, String) {
        if let Some(label) = &self.last_snapshot.loaded_srt_label {
            return ("자막 파일 로드".to_string(), label.clone());
        }
        if let Some(tzf) = &self.last_snapshot.asr_model {
            let badge = format!("TinyASR · {tzf}");
            let tip = format!(
                "TelegramMessenger/TinyASR (CPU)\n로드된 모델: {tzf} + silero_vad.onnx\n슬라이딩 윈도우: {:.1}s / {:.1}s",
                self.settings.asr_window_s, self.settings.asr_step_s
            );
            (badge, tip)
        } else if self.settings.lang.eq_ignore_ascii_case("auto") {
            (
                "TinyASR · 자동 감지 (tinylid)".to_string(),
                "재생 시작 시 tinylid.bin으로 언어를 자동 감지하고 해당 TinyASR .tzf 모델을 로드합니다.".to_string(),
            )
        } else if let Some(pack) = pack_for_lang(&self.settings.lang) {
            let tzf = tzf_filename(pack);
            (
                format!("TinyASR · {tzf}"),
                format!("TelegramMessenger/TinyASR (CPU)\n선택된 모델: {tzf} + silero_vad.onnx"),
            )
        } else {
            (
                "TinyASR".to_string(),
                "TelegramMessenger/TinyASR (CPU)".to_string(),
            )
        }
    }

    fn persist_profiles_and_sync(&mut self, edited_name: Option<&str>) {
        let path = profiles_path(&self.paths);
        if let Err(err) = save_profiles(&self.profiles, &path) {
            self.profile_notice = Some((format!("프로필 저장 실패: {err}"), true));
            return;
        }
        if let Some(name) = edited_name
            && name == self.settings.profile_name
            && self.is_playing()
        {
            let active = self.active_profile();
            self.send_cmd(EngineCommand::SetProfile(active));
        }
    }

    fn apply_profile_to_player(&mut self, name: String) {
        self.settings.profile_name = name;
        let _ = self.settings.save(&self.paths);
        if self.is_playing() {
            let active = self.active_profile();
            self.send_cmd(EngineCommand::SetProfile(active));
        }
    }

    fn runtime_missing(&self) -> bool {
        let need_local_llm = self.settings.translate && !self.settings.use_external_api;
        let llm_ok = if !need_local_llm {
            true
        } else if let Some(preset) = resolve_model_preset(&self.settings.model_preset) {
            self.paths.llm_model_path(preset).is_file()
        } else {
            false
        };
        let asr_ok = if self.settings.lang.eq_ignore_ascii_case("auto") {
            self.paths.tinylid_path().is_file() && self.paths.vad_path().is_file()
        } else if let Some(pack) = pack_for_lang(&self.settings.lang) {
            self.paths.vad_path().is_file()
                && self.paths.tinyasr_dir().join(tzf_filename(pack)).is_file()
        } else {
            false
        };
        self.paths.find_mpv().is_none()
            || self.paths.find_ffmpeg().is_none()
            || (need_local_llm && self.paths.find_llama_server().is_none())
            || !asr_ok
            || !llm_ok
    }

    fn start_api_test(&mut self) {
        if self.api_testing.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let base_url = self.settings.api_url.trim().trim_end_matches('/').to_string();
        if base_url.is_empty() {
            self.api_test_notice = Some(("API URL을 입력해 주세요.".to_string(), true));
            return;
        }
        let api_key = {
            let trimmed = self.settings.api_key.trim();
            if !trimmed.is_empty() {
                Some(trimmed.to_string())
            } else {
                std::env::var("SNAPSUB_API_KEY")
                    .ok()
                    .map(|k| k.trim().to_string())
                    .filter(|k| !k.is_empty())
            }
        };
        self.api_testing.store(true, std::sync::atomic::Ordering::SeqCst);
        self.api_test_notice = Some(("연결 확인 중...".to_string(), false));
        let testing_flag = self.api_testing.clone();
        let state_slot = self.api_test_state.clone();

        self.runtime.spawn(async move {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .build();
            let result = match client {
                Err(err) => (format!("클라이언트 오류: {err}"), true, None),
                Ok(http) => {
                    let models_url = crate::translator::api_v1_endpoint(&base_url, "models");
                    let mut req = http.get(&models_url);
                    if let Some(key) = &api_key {
                        req = req.bearer_auth(key);
                    }
                    match req.send().await {
                        Ok(resp) if resp.status().is_success() => {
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
                            let msg = match &detected {
                                Some(id) => format!("연결 성공 ({id})"),
                                None => "연결 성공 (/v1/models 응답)".to_string(),
                            };
                            (msg, false, detected)
                        }
                        _ => {
                            let health_root = base_url.strip_suffix("/v1").unwrap_or(&base_url);
                            let health_url = format!("{health_root}/health");
                            let mut hreq = http.get(&health_url);
                            if let Some(key) = &api_key {
                                hreq = hreq.bearer_auth(key);
                            }
                            match hreq.send().await {
                                Ok(resp) if resp.status().is_success() => {
                                    ("연결 성공 (/health 정상)".to_string(), false, None)
                                }
                                Ok(resp) => (format!("서버 응답 오류 ({})", resp.status()), true, None),
                                Err(err) => (format!("연결 실패: {err}"), true, None),
                            }
                        }
                    }
                }
            };
            if let Ok(mut guard) = state_slot.lock() {
                *guard = Some(result);
            }
            testing_flag.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }

    fn default_srt_save_path(&self) -> Option<PathBuf> {
        let media = self.selected_media.as_ref()?;
        let path = if self.has_translated_export() {
            crate::cache::default_translated_srt_path(media)
        } else {
            let lang = self
                .last_snapshot
                .detected_lang
                .as_deref()
                .unwrap_or(self.settings.lang.as_str());
            if lang.eq_ignore_ascii_case("auto") || lang.is_empty() {
                crate::cache::default_translated_srt_path(media)
            } else {
                crate::cache::default_original_srt_path(media, lang)
            }
        };
        Some(path)
    }

    fn select_media_file(&mut self, path: PathBuf, auto_play: bool) {
        self.stop_playback();
        self.selected_media = Some(path);
        self.active_tab = AppTab::Player;
        self.editing_id = None;
        self.retranslating_id = None;
        self.selected_orig_slice = None;
        self.selected_tr_slice = None;
        self.search_query.clear();
        self.subtitle_filter = SubtitleFilterTab::All;
        self.last_error = None;
        self.unsaved_edits = 0;
        self.load_preview_subtitles();
        if auto_play && !self.runtime_missing() {
            self.start_playback();
        }
    }

    fn load_preview_subtitles(&mut self) {
        self.last_snapshot = EngineSnapshot {
            bilingual: self.settings.bilingual,
            font_size: self.settings.font_size,
            style: self.settings.style,
            backfill_enabled: self.settings.background_backfill,
            ..EngineSnapshot::default()
        };
        if !self.settings.use_existing_srt {
            return;
        }
        let Some(media) = self.selected_media.clone() else {
            return;
        };
        let sidecars = crate::cache::discover_sidecar_srts(&media, &self.settings.lang, &self.settings.target);
        let mut cache = crate::cache::TimelineCache::new();
        if let Some(tr_path) = sidecars.translated_srt {
            match crate::cache::parse_srt_file(&tr_path) {
                Ok(tr_cues) => {
                    let (orig_lang, orig_cues) = if let Some((code, op)) = sidecars.original_srt {
                        match crate::cache::parse_srt_file(&op) {
                            Ok(cues) if !cues.is_empty() => (Some(code), Some(cues)),
                            _ => (Some(code), None),
                        }
                    } else {
                        (None, None)
                    };
                    let n = cache.load_from_srts(Some(&tr_cues), orig_cues.as_deref());
                    let tr_name = tr_path.file_name().and_then(|s| s.to_str()).unwrap_or("subtitles.srt");
                    let label = match (&orig_lang, &orig_cues) {
                        (Some(code), Some(_)) => format!("자막 미리보기: {tr_name} + {code}.srt ({n}줄)"),
                        _ => format!("자막 미리보기: {tr_name} ({n}줄)"),
                    };
                    self.last_snapshot.status = "자막 미리보기".to_string();
                    self.last_snapshot.detected_lang = orig_lang;
                    self.last_snapshot.asr_model = Some("자막 파일 로드".to_string());
                    self.last_snapshot.loaded_srt_label = Some(label.clone());
                    self.last_snapshot.entries = cache.entries().to_vec();
                    self.last_snapshot.last_notice = Some(label);
                }
                Err(err) => {
                    self.last_error = Some(format!("기존 자막 읽기 실패: {err}"));
                }
            }
        } else if let Some((orig_lang, orig_path)) = sidecars.original_srt {
            match crate::cache::parse_srt_file(&orig_path) {
                Ok(orig_cues) => {
                    let n = cache.load_from_srts(None, Some(&orig_cues));
                    let orig_name = orig_path.file_name().and_then(|s| s.to_str()).unwrap_or("orig.srt");
                    let label = format!("원문 자막 미리보기: {orig_name} ({n}줄)");
                    self.last_snapshot.status = "자막 미리보기".to_string();
                    self.last_snapshot.detected_lang = Some(orig_lang);
                    self.last_snapshot.asr_model = Some(format!("원문 파일 ({orig_name})"));
                    self.last_snapshot.loaded_srt_label = Some(label.clone());
                    self.last_snapshot.entries = cache.entries().to_vec();
                    self.last_snapshot.last_notice = Some(label);
                }
                Err(err) => {
                    self.last_error = Some(format!("원문 자막 읽기 실패: {err}"));
                }
            }
        }
    }

    fn request_open_media(&mut self, path: PathBuf, auto_play: bool) {
        if self.unsaved_edits > 0 {
            self.pending_guard_action = Some(PendingGuardAction::OpenMedia { path, auto_play });
        } else {
            self.select_media_file(path, auto_play);
        }
    }

    fn start_playback(&mut self) {
        let Some(media) = self.selected_media.clone() else {
            self.last_error = Some("먼저 영상 파일을 선택하거나 창에 끌어다 놓아 주세요.".to_string());
            return;
        };
        if !media.is_file() {
            self.last_error = Some(format!("파일을 찾을 수 없습니다: {}", media.display()));
            return;
        }
        self.stop_playback();
        self.last_error = None;

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (snap_tx, snap_rx) = watch::channel(EngineSnapshot {
            status: "시작 중...".to_string(),
            bilingual: self.settings.bilingual,
            font_size: self.settings.font_size,
            style: self.settings.style,
            running: true,
            ..EngineSnapshot::default()
        });

        let context_terms = self
            .settings
            .context_terms
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();

        let (model_spec, api_url, api_key) = if self.settings.translate && self.settings.use_external_api {
            let url = self.settings.api_url.trim().to_string();
            if url.is_empty() {
                self.last_error = Some("외부 API URL을 입력해 주세요.".to_string());
                return;
            }
            let model_name = self.settings.api_model.trim();
            let spec = if model_name.is_empty() {
                Some("default".to_string())
            } else {
                Some(model_name.to_string())
            };
            let key = {
                let k = self.settings.api_key.trim();
                if !k.is_empty() {
                    Some(k.to_string())
                } else {
                    std::env::var("SNAPSUB_API_KEY").ok()
                }
            };
            (spec, Some(url), key)
        } else if self.settings.translate {
            (Some(self.settings.model_preset.clone()), None, None)
        } else {
            (None, None, None)
        };

        let opts = SessionOptions {
            media_path: media,
            lang: self.settings.lang.clone(),
            target: self.settings.target.clone(),
            style: self.settings.style,
            model_spec,
            profile: self.active_profile(),
            translate: self.settings.translate,
            bilingual: self.settings.bilingual,
            font_size: self.settings.font_size,
            api_url,
            api_key,
            lookahead_s: self.settings.lookahead_s,
            background_backfill: self.settings.background_backfill,
            use_existing_srt: self.settings.use_existing_srt,
            asr_window_s: self.settings.asr_window_s,
            asr_step_s: self.settings.asr_step_s,
            threads: None,
            context_terms,
            save_srt: None,
            show_original_while_translating: true,
            mpv_args: Vec::new(),
            headless_exit_on_eof: false,
        };

        let paths = self.paths.clone();
        let err_slot = snap_tx.clone();
        let handle = self.runtime.spawn(async move {
            if let Err(err) = run_play_with_control(&paths, opts, Some(cmd_rx), Some(snap_tx)).await {
                let _ = err_slot.send(EngineSnapshot {
                    status: format!("오류: {err}"),
                    running: false,
                    ..EngineSnapshot::default()
                });
            }
        });

        self.cmd_tx = Some(cmd_tx);
        self.snapshot_rx = Some(snap_rx);
        self.play_task = Some(handle);
        self.last_active_id = None;
        self.editing_id = None;
        self.retranslating_id = None;
        self.last_seen_retranslate_seq = 0;
        self.unsaved_edits = 0;
        let _ = self.settings.save(&self.paths);
    }

    fn stop_playback(&mut self) {
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(EngineCommand::Stop);
        }
        if let Some(handle) = self.play_task.take() {
            let rt = self.runtime.handle().clone();
            let _ = rt.block_on(async move {
                let _ = tokio::time::timeout(Duration::from_secs(3), handle).await;
            });
        }
        self.cmd_tx = None;
        self.last_snapshot.running = false;
    }

    fn start_setup(&mut self) {
        if let Ok(st) = self.setup_state.lock()
            && st.running
        {
            return;
        }
        if let Ok(mut st) = self.setup_state.lock() {
            st.running = true;
            st.label = "설치 준비 중...".to_string();
            st.fraction = 0.0;
            st.error = None;
        }

        let paths = self.paths.clone();
        let lang = self.settings.lang.clone();
        let model = self.settings.model_preset.clone();
        let skip_llm = !self.settings.translate;
        let state = self.setup_state.clone();
        let state_cb = state.clone();
        let cb: ProgressCallback = Arc::new(move |label, frac| {
            if let Ok(mut st) = state_cb.lock() {
                st.label = label.to_string();
                st.fraction = frac;
            }
        });

        self.runtime.spawn(async move {
            let res = ensure_all_setup(&paths, &lang, Some(&model), skip_llm, Some(cb)).await;
            if let Ok(mut st) = state.lock() {
                st.running = false;
                match res {
                    Ok(()) => {
                        st.label = "모든 런타임·모델 준비 완료!".to_string();
                        st.fraction = 1.0;
                        st.error = None;
                    }
                    Err(err) => {
                        st.error = Some(format!("{err:#}"));
                        st.label = "설치 실패".to_string();
                    }
                }
            }
        });
    }

    fn has_translated_export(&self) -> bool {
        self.settings.translate
            || self
                .last_snapshot
                .entries
                .iter()
                .any(|e| e.translated.is_some())
    }

    fn pick_srt_path(&self) -> Option<PathBuf> {
        let default_name = self
            .selected_media
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .map(|stem| {
                if self.has_translated_export() {
                    format!("{stem}.srt")
                } else {
                    let lang = self
                        .last_snapshot
                        .detected_lang
                        .as_deref()
                        .unwrap_or(self.settings.lang.as_str());
                    if lang.eq_ignore_ascii_case("auto") || lang.is_empty() {
                        format!("{stem}.srt")
                    } else {
                        format!("{stem}.{lang}.srt")
                    }
                }
            })
            .unwrap_or_else(|| "subtitles.srt".to_string());

        rfd::FileDialog::new()
            .add_filter("SRT Subtitle", &["srt"])
            .set_file_name(&default_name)
            .save_file()
    }

    fn is_incomplete(&self) -> bool {
        self.last_snapshot.duration_s.is_some()
            && (self.last_snapshot.coverage_pct < 0.999
                || (self.last_snapshot.has_translator && self.last_snapshot.untranslated_count > 0))
    }

    fn save_srt_dialog(&mut self) {
        if self.is_playing() && self.is_incomplete() {
            self.show_srt_choice_modal = true;
            return;
        }
        if let Some(path) = self.pick_srt_path() {
            self.save_srt_immediate(path);
        }
    }

    fn save_srt_immediate(&mut self, path: PathBuf) {
        if let Some(tx) = &self.cmd_tx
            && self.is_playing()
        {
            let _ = tx.send(EngineCommand::SaveSrt(Some(path)));
            self.unsaved_edits = 0;
        } else {
            let use_tr = self.has_translated_export();
            match crate::cache::export_entries_srt_pair(
                &self.last_snapshot.entries,
                &path,
                use_tr,
                self.last_snapshot.detected_lang.as_deref(),
            ) {
                Ok((n, companion)) => {
                    let comp_suffix = companion
                        .as_ref()
                        .and_then(|(p, _)| p.file_name().and_then(|s| s.to_str()))
                        .map(|name| format!(" (+ 원문 {name})"))
                        .unwrap_or_default();
                    self.last_snapshot.last_notice =
                        Some(format!("SRT 저장 완료 ({n}줄){comp_suffix}: {}", path.display()));
                    self.unsaved_edits = 0;
                }
                Err(err) => {
                    self.last_error = Some(format!("SRT 저장 실패: {err}"));
                }
            }
        }
    }

    fn send_cmd(&self, cmd: EngineCommand) {
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(cmd);
        }
    }

    fn poll_state(&mut self) {
        if let Ok(mut guard) = self.api_test_state.lock()
            && let Some((msg, is_err, detected_model)) = guard.take()
        {
            self.api_test_notice = Some((msg, is_err));
            if let Some(model_id) = detected_model
                && self.settings.api_model.trim().is_empty()
            {
                self.settings.api_model = model_id;
                let _ = self.settings.save(&self.paths);
            }
        }
        if let Some(rx) = &mut self.snapshot_rx
            && rx.has_changed().unwrap_or(false)
        {
            let snap = rx.borrow_and_update().clone();
            if snap.running {
                self.settings.bilingual = snap.bilingual;
                self.settings.font_size = snap.font_size;
                self.settings.style = snap.style;
                self.settings.background_backfill = snap.backfill_enabled;
            }
            if snap
                .last_notice
                .as_deref()
                .is_some_and(|n| n.starts_with("SRT 저장 완료") || n.starts_with("전체 SRT 저장 완료"))
            {
                self.unsaved_edits = 0;
            }
            if let Some((seq, entry_id, tr_opt)) = &snap.last_retranslated
                && *seq > self.last_seen_retranslate_seq
            {
                self.last_seen_retranslate_seq = *seq;
                if self.retranslating_id == Some(*entry_id) {
                    self.retranslating_id = None;
                    if self.editing_id == Some(*entry_id)
                        && let Some(new_tr) = tr_opt
                    {
                        self.edit_translated = new_tr.clone();
                        self.selected_tr_slice = None;
                    }
                }
            }
            self.last_snapshot = snap;
        }
        if self.play_task.as_ref().is_some_and(|h| h.is_finished()) {
            self.play_task = None;
            self.cmd_tx = None;
        }
    }

    fn render_header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgb(14, 18, 24))
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("SnapSubPlayer")
                            .size(18.0)
                            .strong()
                            .color(Color32::from_rgb(120, 195, 255)),
                    );
                    ui.add_space(12.0);
                    nav_tab(ui, &mut self.active_tab, AppTab::Player, "▶ 플레이어");
                    nav_tab(ui, &mut self.active_tab, AppTab::Profiles, "📚 프로필 & 용어집");

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(label) = &self.hw_mem_label {
                            ui.label(
                                RichText::new(label)
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                            ui.separator();
                        }
                        status_badge(ui, "VAD/LID", self.paths.vad_path().is_file() && self.paths.tinylid_path().is_file());
                        status_badge(ui, "llama", self.paths.find_llama_server().is_some());
                        status_badge(ui, "ffmpeg", self.paths.find_ffmpeg().is_some());
                        status_badge(ui, "mpv", self.paths.find_mpv().is_some());
                    });
                });
            });
    }

    fn render_player_tab(&mut self, ui: &mut egui::Ui, settings_changed: &mut bool) {
        let setup_snap = self.setup_state.lock().map(|s| s.clone()).unwrap_or_default();
        if setup_snap.running {
            card_frame().show(ui, |ui| {
                ui.label(RichText::new(format!("다운로드 중: {}", setup_snap.label)).strong());
                ui.add(egui::ProgressBar::new(setup_snap.fraction).show_percentage());
            });
            ui.add_space(8.0);
        } else if self.runtime_missing() {
            card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(WARN_AMBER, "필요한 런타임 또는 모델이 아직 설치되지 않았습니다.");
                    if ui.button("자동 설치 / 다운로드").clicked() {
                        self.start_setup();
                    }
                });
                if let Some(err) = &setup_snap.error {
                    ui.colored_label(ERR_RED, err);
                }
            });
            ui.add_space(8.0);
        } else if let Some(err) = &setup_snap.error {
            ui.colored_label(ERR_RED, err);
        }

        // Media & Primary Action Card
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("영상 열기").clicked()
                    && let Some(file) = rfd::FileDialog::new()
                        .add_filter(
                            "Media Files",
                            &["mp4", "mkv", "wmv", "mov", "avi", "webm", "ts", "m4v", "mp3", "wav", "ogg", "m4a", "flac"],
                        )
                        .pick_file()
                {
                    self.request_open_media(file, false);
                }

                let file_text = self
                    .selected_media
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "영상 파일을 이 창으로 끌어다 놓거나 [영상 열기]를 누르세요".to_string());
                let full_tip = self
                    .selected_media
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let resp = ui.label(
                    RichText::new(file_text)
                        .strong()
                        .color(if self.selected_media.is_some() { TEXT_MAIN } else { TEXT_MUTED }),
                );
                if !full_tip.is_empty() {
                    resp.on_hover_text(full_tip);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("💾 SRT 저장").clicked() {
                        self.save_srt_dialog();
                    }
                    let playing = self.is_playing();
                    if !playing {
                        let can_start = self.selected_media.is_some() && !setup_snap.running;
                        let play_btn = egui::Button::new(
                            RichText::new("  ▶ 재생 시작  ").strong().color(Color32::WHITE),
                        )
                        .fill(if can_start { ACCENT } else { Color32::from_rgb(55, 65, 81) });
                        if ui.add_enabled(can_start, play_btn).clicked() {
                            if self.unsaved_edits > 0 {
                                self.pending_guard_action = Some(PendingGuardAction::StartPlayback);
                            } else {
                                self.start_playback();
                            }
                        }
                    } else {
                        let stop_btn = egui::Button::new(
                            RichText::new("  ■ 정지  ").strong().color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(185, 62, 62));
                        if ui.add(stop_btn).clicked() {
                            self.stop_playback();
                        }
                    }
                });
            });

            if !self.is_playing()
                && let Some(media) = &self.selected_media
            {
                let sc = crate::cache::discover_sidecar_srts(media, &self.settings.lang, &self.settings.target);
                let mut found_names = Vec::new();
                if let Some(p) = &sc.translated_srt
                    && let Some(n) = p.file_name().and_then(|s| s.to_str())
                {
                    found_names.push(n.to_string());
                }
                if let Some((_, p)) = &sc.original_srt
                    && let Some(n) = p.file_name().and_then(|s| s.to_str())
                {
                    found_names.push(n.to_string());
                }
                if !found_names.is_empty() {
                    ui.add_space(4.0);
                    let joined = found_names.join(" + ");
                    let (msg, color) = if self.settings.use_existing_srt {
                        (format!("📄 기존 자막 발견: {joined} (재생 시 바로 불러옵니다)"), OK_GREEN)
                    } else {
                        (format!("📄 기존 자막 있음: {joined} — 무시하고 새로 추출합니다"), TEXT_MUTED)
                    };
                    ui.label(RichText::new(msg).small().color(color));
                }
            }
        });

        ui.add_space(8.0);

        // Quick Settings Card
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                field_label(ui, "원본", Some(34.0));
                egui::ComboBox::from_id_salt("src_lang")
                    .width(130.0)
                    .selected_text(if self.settings.lang.eq_ignore_ascii_case("auto") {
                        "Auto (자동)".to_string()
                    } else {
                        format!("{} ({})", self.settings.lang, language_display_name(&self.settings.lang))
                    })
                    .show_ui(ui, |ui| {
                        if ui.selectable_value(&mut self.settings.lang, "auto".to_string(), "Auto (자동 감지)").changed() {
                            *settings_changed = true;
                        }
                        for info in all_supported_languages() {
                            let label = format!("{} ({})", info.code, info.display_name);
                            if ui.selectable_value(&mut self.settings.lang, info.code.to_string(), label).changed() {
                                *settings_changed = true;
                            }
                        }
                    });

                field_label(ui, "목표", None);
                egui::ComboBox::from_id_salt("tgt_lang")
                    .width(86.0)
                    .selected_text(&self.settings.target)
                    .show_ui(ui, |ui| {
                        for (code, name) in [("ko", "ko (한국어)"), ("en", "en (English)"), ("ja", "ja (日本語)"), ("zh", "zh (中文)")] {
                            if ui.selectable_value(&mut self.settings.target, code.to_string(), name).changed() {
                                *settings_changed = true;
                            }
                        }
                    });

                ui.separator();
                field_label(ui, "음성인식", None);
                let (asr_badge, asr_tip) = self.asr_model_display();
                let asr_color = if self.last_snapshot.asr_model.is_some() {
                    Color32::from_rgb(145, 205, 255)
                } else {
                    TEXT_MAIN
                };
                egui::Frame::NONE
                    .fill(BG_CARD_ALT)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.set_min_height(20.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(asr_badge).small().color(asr_color));
                        });
                    })
                    .response
                    .on_hover_text(asr_tip);

                ui.separator();
                field_label(ui, "프로필", None);
                let cur_profile_name = self.settings.profile_name.clone();
                let profile_names: Vec<String> = self.profiles.iter().map(|p| p.name.clone()).collect();
                let mut switch_profile: Option<String> = None;
                egui::ComboBox::from_id_salt("active_profile_combo")
                    .width(120.0)
                    .selected_text(&cur_profile_name)
                    .show_ui(ui, |ui| {
                        for name in &profile_names {
                            if ui.selectable_label(*name == cur_profile_name, name).clicked() {
                                switch_profile = Some(name.clone());
                            }
                        }
                    });
                if let Some(name) = switch_profile {
                    self.apply_profile_to_player(name);
                    *settings_changed = true;
                }
                if ui.button("관리 ⚙").on_hover_text("프로필 & 용어집 편집 탭 열기").clicked() {
                    if let Some(pos) = self.profiles.iter().position(|p| p.name == self.settings.profile_name) {
                        self.selected_profile_idx = pos;
                    }
                    self.active_tab = AppTab::Profiles;
                }

                ui.separator();
                if ui
                    .checkbox(&mut self.settings.use_existing_srt, "기존 자막 사용")
                    .on_hover_text("영상과 같은 이름의 .srt / .<언어>.srt 파일이 있으면 자동 로드해 즉시 재생합니다.")
                    .changed()
                {
                    *settings_changed = true;
                    if !self.is_playing() && self.unsaved_edits == 0 {
                        self.load_preview_subtitles();
                    }
                }
            });

            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                field_label(ui, "번역", Some(34.0));
                combo_box_model(&mut self.settings, ui, settings_changed);

                ui.separator();
                field_label(ui, "말투", None);
                for style in [KoreanStyle::Polite, KoreanStyle::Banmal, KoreanStyle::StrictBanmal] {
                    if ui.selectable_value(&mut self.settings.style, style, style.display_ko()).changed() {
                        *settings_changed = true;
                        self.send_cmd(EngineCommand::SetStyle(style));
                    }
                }

                ui.separator();
                if ui.checkbox(&mut self.settings.bilingual, "원문 병기").changed() {
                    *settings_changed = true;
                    self.send_cmd(EngineCommand::SetBilingual(self.settings.bilingual));
                }

                field_label(ui, "크기", None);
                if ui
                    .add(egui::Slider::new(&mut self.settings.font_size, 20..=60).suffix("px"))
                    .changed()
                {
                    *settings_changed = true;
                    self.send_cmd(EngineCommand::SetFontSize(self.settings.font_size));
                }

                if ui
                    .checkbox(&mut self.settings.background_backfill, "전체 자동 채우기")
                    .on_hover_text("재생 버퍼가 여유 있을 때 건너뛴 빈 구간을 백그라운드로 자동 추출·번역합니다.")
                    .changed()
                {
                    *settings_changed = true;
                    self.send_cmd(EngineCommand::SetBackgroundBackfill(self.settings.background_backfill));
                }

                ui.checkbox(&mut self.settings.auto_scroll_log, "자동 스크롤");
            });

            if self.settings.translate && self.settings.use_external_api {
                ui.add_space(6.0);
                let testing = self.api_testing.load(std::sync::atomic::Ordering::SeqCst);
                let mut do_test = false;
                ui.horizontal(|ui| {
                    ui.set_min_height(30.0);
                    field_label(ui, "API", Some(34.0));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings.api_url)
                                .hint_text("http://127.0.0.1:8080")
                                .desired_width(205.0),
                        )
                        .changed()
                    {
                        *settings_changed = true;
                    }
                    field_label(ui, "모델명", None);
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings.api_model)
                                .hint_text("비워두면 자동")
                                .desired_width(135.0),
                        )
                        .changed()
                    {
                        *settings_changed = true;
                    }
                    field_label(ui, "API Key", None);
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings.api_key)
                                .password(!self.show_api_key)
                                .hint_text("선택 (Bearer)")
                                .desired_width(145.0),
                        )
                        .changed()
                    {
                        *settings_changed = true;
                    }
                    if ui
                        .small_button(if self.show_api_key { "숨김" } else { "보기" })
                        .on_hover_text("API Key 표시/숨김 전환 (비워두면 SNAPSUB_API_KEY 환경 변수 사용)")
                        .clicked()
                    {
                        self.show_api_key = !self.show_api_key;
                    }
                    if ui
                        .add_enabled(!testing, egui::Button::new(if testing { "확인 중..." } else { "연결 테스트" }))
                        .clicked()
                    {
                        do_test = true;
                    }
                    if let Some((msg, is_err)) = &self.api_test_notice {
                        ui.label(
                            RichText::new(msg)
                                .small()
                                .color(if *is_err { ERR_RED } else { OK_GREEN }),
                        );
                    }
                });
                if do_test {
                    self.start_api_test();
                }
            }
        });

        ui.add_space(6.0);

        // Compact Status & Hotkeys Strip
        let active_prof = self.active_profile();
        ui.horizontal(|ui| {
            ui.set_min_height(22.0);
            let pos = self.last_snapshot.playback_pos;
            let buf = self.last_snapshot.buffer_ahead_s;
            let pos_text = match self.last_snapshot.duration_s {
                Some(dur) => format!("{} / {}", format_mmss(pos), format_mmss(dur)),
                None => format_mmss(pos),
            };
            let lang_label = self
                .last_snapshot
                .detected_lang
                .as_deref()
                .map(|l| format!(" | {l}"))
                .unwrap_or_default();
            let buf_text = format_mmss(buf);
            ui.label(
                RichText::new(format!(
                    "{}  ·  재생 {pos_text}  ·  버퍼 +{buf_text}{lang_label}",
                    self.last_snapshot.status,
                ))
                .small()
                .color(TEXT_MAIN),
            );
            if self.last_snapshot.duration_s.is_some() {
                ui.separator();
                let pct = self.last_snapshot.coverage_pct;
                let unt = self.last_snapshot.untranslated_count;
                let is_complete = pct >= 0.999 && (!self.settings.translate || unt == 0);
                if is_complete {
                    ui.label(RichText::new("전체 100% ✓").small().strong().color(OK_GREEN));
                } else {
                    let mut text = format!("전체 {:.0}%", pct * 100.0);
                    if self.last_snapshot.backfill_active {
                        text.push_str(" (채우는 중)");
                    }
                    if self.settings.translate && unt > 0 {
                        text.push_str(&format!(" · 미번역 {unt}"));
                    }
                    ui.label(
                        RichText::new(text)
                            .small()
                            .color(if self.last_snapshot.backfill_active {
                                Color32::from_rgb(120, 195, 255)
                            } else {
                                WARN_AMBER
                            }),
                    );
                }
            }
            ui.separator();
            ui.label(
                RichText::new(format!(
                    "프로필 [{}] 용어 {} · 교정 {} · 필터 {}",
                    active_prof.name,
                    active_prof.terms.len(),
                    active_prof.corrections.len(),
                    active_prof.subtitle_filters.len()
                ))
                .small()
                .color(Color32::from_rgb(140, 195, 250)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new("Alt+B 병기 | Alt+S 말투 | Alt+=/- 크기 | Alt+E SRT")
                        .small()
                        .color(TEXT_MUTED),
                );
            });
        });

        if let Some(target_path) = self.last_snapshot.complete_export_target.clone() {
            let fname = target_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("output.srt");
            let pct = self.last_snapshot.coverage_pct;
            let unt = self.last_snapshot.untranslated_count;
            let mut cancel_export = false;
            card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "전체 SRT 생성 중... 추출 {:.0}% · 남은 번역 {unt}줄 -> {fname}",
                            pct * 100.0
                        ))
                        .strong()
                        .color(Color32::from_rgb(140, 195, 250)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("취소").clicked() {
                            cancel_export = true;
                        }
                    });
                });
                ui.add(egui::ProgressBar::new(pct).show_percentage());
            });
            if cancel_export {
                self.send_cmd(EngineCommand::CancelCompleteExport);
            }
            ui.add_space(4.0);
        }

        if let Some(err) = &self.last_error {
            ui.colored_label(ERR_RED, err);
        }
        if let Some(notice) = &self.last_snapshot.last_notice {
            ui.colored_label(OK_GREEN, notice);
        }

        ui.add_space(4.0);

        // Live Subtitle Log Card
        let active_id = self.last_snapshot.active_id;
        let query_lower = self.search_query.trim().to_ascii_lowercase();
        let filtering = self.subtitle_filter != SubtitleFilterTab::All || !query_lower.is_empty();
        let should_scroll = self.settings.auto_scroll_log
            && self.editing_id.is_none()
            && !filtering
            && active_id != self.last_active_id;
        self.last_active_id = active_id;
        let total_cnt = self.last_snapshot.entries.len();
        let unt_cnt = self
            .last_snapshot
            .entries
            .iter()
            .filter(|e| e.translated.is_none())
            .count();
        let edited_cnt = self.last_snapshot.entries.iter().filter(|e| e.edited).count();
        let mut seek_target: Option<f64> = None;
        let mut start_edit: Option<(u64, String, Option<String>)> = None;
        let mut commit_edit: Option<u64> = None;
        let mut retranslate_edit: Option<u64> = None;
        let mut delete_id: Option<u64> = None;
        let mut cancel_edit = false;
        let mut open_quick_rule = false;
        let mut quick_save_now = false;
        let can_retranslate = self.is_playing() && self.settings.translate;
        let retranslate_tip = if !self.settings.translate {
            "번역이 꺼져 있습니다. 상단 '번역'에서 모델을 선택해 주세요."
        } else {
            "재생(또는 일시 정지) 중에만 재번역할 수 있습니다."
        };
        let retranslate_ready_tip = if self.last_snapshot.has_translator {
            "수정된 원문으로 이 자막을 다시 번역합니다."
        } else {
            "첫 재번역 시 번역 서버를 자동으로 띄워 재번역합니다."
        };
        let can_edit = !self.is_playing() || self.last_snapshot.paused;

        card_frame().show(ui, |ui| {
            ui.set_min_height(ui.available_height());
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .hint_text("자막 검색 (원문·번역)...")
                        .desired_width(210.0),
                );
                if !self.search_query.is_empty() && ui.small_button("✕").clicked() {
                    self.search_query.clear();
                }
                ui.separator();
                filter_pill(ui, &mut self.subtitle_filter, SubtitleFilterTab::All, &format!("전체 {total_cnt}"));
                filter_pill(ui, &mut self.subtitle_filter, SubtitleFilterTab::Untranslated, &format!("미번역 {unt_cnt}"));
                filter_pill(ui, &mut self.subtitle_filter, SubtitleFilterTab::Edited, &format!("편집됨 {edited_cnt}"));

                if self.unsaved_edits > 0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("바로 저장").small().strong().color(Color32::WHITE),
                                )
                                .fill(ACCENT),
                            )
                            .clicked()
                        {
                            quick_save_now = true;
                        }
                        ui.label(
                            RichText::new(format!("● 미저장 수정 {}건", self.unsaved_edits))
                                .small()
                                .strong()
                                .color(WARN_AMBER),
                        );
                    });
                }
            });
            ui.add_space(4.0);

            let mut visible_count = 0usize;
            let mut reset_filter = false;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if self.last_snapshot.entries.is_empty() {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("추출된 자막이 여기에 실시간으로 표시됩니다.")
                                    .color(TEXT_MUTED),
                            );
                            ui.label(
                                RichText::new("항목 클릭: 시점 이동   ·   일시 정지/정지 시 더블클릭 / [편집]: 원문·번역 수정 및 재번역")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                        });
                    } else {
                        for entry in &self.last_snapshot.entries {
                            let is_editing = Some(entry.id) == self.editing_id;
                            if !is_editing {
                                let matches_tab = match self.subtitle_filter {
                                    SubtitleFilterTab::All => true,
                                    SubtitleFilterTab::Untranslated => entry.translated.is_none(),
                                    SubtitleFilterTab::Edited => entry.edited,
                                };
                                let matches_query = query_lower.is_empty()
                                    || entry.original.to_ascii_lowercase().contains(&query_lower)
                                    || entry
                                        .translated
                                        .as_deref()
                                        .is_some_and(|t| t.to_ascii_lowercase().contains(&query_lower));
                                if !matches_tab || !matches_query {
                                    continue;
                                }
                            }
                            visible_count += 1;
                            let is_active = Some(entry.id) == active_id;

                            if is_editing {
                                let edit_frame = egui::Frame::NONE
                                    .fill(Color32::from_rgb(31, 45, 64))
                                    .stroke(Stroke::new(1.0_f32, ACCENT))
                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                    .corner_radius(egui::CornerRadius::same(6));
                                edit_frame.show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        if ui
                                            .small_button(format!("[{}]", format_mmss(entry.start)))
                                            .on_hover_text("이 시점으로 이동")
                                            .clicked()
                                        {
                                            seek_target = Some(entry.start);
                                        }
                                        ui.label(
                                            RichText::new("자막 편집 (Enter 저장 / Esc 취소)")
                                                .small()
                                                .color(Color32::from_rgb(160, 200, 245)),
                                        );
                                    });
                                    let mut enter_pressed = false;
                                    let mut esc_pressed = false;
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("원문").small().color(TEXT_MUTED));
                                        let out = egui::TextEdit::singleline(&mut self.edit_original)
                                            .desired_width(f32::INFINITY)
                                            .show(ui);
                                        if let Some(range) = out.cursor_range
                                            && let Some(sel) = selected_substring(&self.edit_original, range)
                                        {
                                            self.selected_orig_slice = Some(sel);
                                        }
                                        if out.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                            enter_pressed = true;
                                        }
                                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                            esc_pressed = true;
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("번역").small().color(TEXT_MUTED));
                                        let out = egui::TextEdit::singleline(&mut self.edit_translated)
                                            .desired_width(f32::INFINITY)
                                            .show(ui);
                                        if let Some(range) = out.cursor_range
                                            && let Some(sel) = selected_substring(&self.edit_translated, range)
                                        {
                                            self.selected_tr_slice = Some(sel);
                                        }
                                        if out.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                            enter_pressed = true;
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        if ui.add(egui::Button::new(RichText::new("저장").strong().color(Color32::WHITE)).fill(ACCENT)).clicked() || enter_pressed {
                                            commit_edit = Some(entry.id);
                                        }
                                        let is_retranslating = self.retranslating_id == Some(entry.id);
                                        let retranslate_label = if is_retranslating {
                                            "재번역 중..."
                                        } else {
                                            "원문으로 재번역"
                                        };
                                        if ui
                                            .add_enabled(can_retranslate && !is_retranslating, egui::Button::new(retranslate_label))
                                            .on_hover_text(retranslate_ready_tip)
                                            .on_disabled_hover_text(retranslate_tip)
                                            .clicked()
                                        {
                                            retranslate_edit = Some(entry.id);
                                        }
                                        if ui
                                            .button("+ 규칙 등록")
                                            .on_hover_text("원문·번역에서 원하는 구절을 드래그하거나 수정한 뒤 누르면 프로필의 용어집/오인식 교정에 짧은 구절만 등록합니다.")
                                            .clicked()
                                        {
                                            open_quick_rule = true;
                                        }
                                        if ui.button(RichText::new("삭제").color(ERR_RED)).clicked() {
                                            delete_id = Some(entry.id);
                                        }
                                        if ui.button("취소").clicked() || esc_pressed {
                                            cancel_edit = true;
                                        }
                                    });
                                });
                                ui.add_space(4.0);
                                continue;
                            }

                            let bg = if is_active { ACCENT_SOFT } else { Color32::TRANSPARENT };
                            let row_frame = egui::Frame::NONE
                                .fill(bg)
                                .inner_margin(egui::Margin::symmetric(8, 5))
                                .corner_radius(egui::CornerRadius::same(6));
                            let mut edit_clicked = false;
                            let mut text_clicked = false;
                            let mut text_double_clicked = false;
                            let row_resp = row_frame
                                .show(ui, |ui| {
                                    let total_w = ui.available_width();
                                    ui.set_width(total_w);
                                    let text_w = (total_w - 58.0).max(120.0);
                                    ui.horizontal(|ui| {
                                        let text_resp = ui
                                            .allocate_ui_with_layout(
                                                egui::vec2(text_w, 0.0),
                                                egui::Layout::top_down(egui::Align::Min),
                                                |ui| {
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.label(
                                                            RichText::new(format!("[{}]", format_mmss(entry.start)))
                                                                .monospace()
                                                                .size(12.5)
                                                                .color(Color32::from_rgb(145, 180, 220)),
                                                        );
                                                        if entry.edited {
                                                            ui.label(RichText::new("✎").small().color(WARN_AMBER));
                                                        }
                                                        if let Some(tr) = &entry.translated {
                                                            ui.label(RichText::new(tr).size(15.5).strong().color(TEXT_MAIN));
                                                        } else {
                                                            ui.label(RichText::new(&entry.original).size(15.0).color(Color32::from_rgb(205, 212, 222)));
                                                        }
                                                    });
                                                    if let Some(tr) = &entry.translated
                                                        && tr.trim() != entry.original.trim()
                                                    {
                                                        ui.label(
                                                            RichText::new(&entry.original)
                                                                .size(13.0)
                                                                .color(TEXT_MUTED),
                                                        );
                                                    }
                                                },
                                            )
                                            .response
                                            .interact(egui::Sense::click());
                                        text_clicked = text_resp.clicked();
                                        text_double_clicked = text_resp.double_clicked();

                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            let edit_btn = ui
                                                .add_enabled(can_edit, egui::Button::new("편집").small())
                                                .on_disabled_hover_text("영상을 일시 정지하거나 정지한 상태에서 편집할 수 있습니다.");
                                            if edit_btn.clicked() {
                                                edit_clicked = true;
                                            }
                                        });
                                    });
                                })
                                .response;
                            if should_scroll && is_active {
                                row_resp.scroll_to_me(Some(egui::Align::Center));
                            }
                            if can_edit && (edit_clicked || text_double_clicked) {
                                start_edit = Some((
                                    entry.id,
                                    entry.original.clone(),
                                    entry.translated.clone(),
                                ));
                            } else if text_clicked {
                                seek_target = Some(entry.start);
                            }
                        }
                        if visible_count == 0 {
                            ui.add_space(24.0);
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new("조건에 맞는 자막이 없습니다.").color(TEXT_MUTED));
                                if ui.button("필터 초기화").clicked() {
                                    reset_filter = true;
                                }
                            });
                        }
                    }
                });
            if reset_filter {
                self.search_query.clear();
                self.subtitle_filter = SubtitleFilterTab::All;
            }
        });

        if quick_save_now {
            if let Some(path) = self.default_srt_save_path().or_else(|| self.pick_srt_path()) {
                self.save_srt_immediate(path);
            }
        }

        if let Some(t) = seek_target {
            self.send_cmd(EngineCommand::SeekTo(t));
        }
        if let Some((id, orig, tr_opt)) = start_edit {
            self.editing_id = Some(id);
            self.edit_before_original = orig.clone();
            self.edit_before_translated = tr_opt
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            self.edit_original = orig;
            self.edit_translated = tr_opt.unwrap_or_default();
            self.selected_orig_slice = None;
            self.selected_tr_slice = None;
            self.retranslating_id = None;
        }
        if open_quick_rule {
            let drag_orig = self.selected_orig_slice.clone();
            let drag_tr = self.selected_tr_slice.clone();
            let ref_old_orig = self.edit_before_original.trim().to_string();
            let ref_new_orig = self.edit_original.trim().to_string();
            let ref_new_tr = self.edit_translated.trim().to_string();
            let (kind, source, target) = if let (Some(o), Some(t)) = (&drag_orig, &drag_tr) {
                (QuickRuleKind::Term, o.clone(), t.clone())
            } else if let Some((b, a)) = crate::profiles::extract_changed_span(&ref_old_orig, &ref_new_orig) {
                (QuickRuleKind::Correction, b, a)
            } else {
                (
                    QuickRuleKind::Term,
                    drag_orig.clone().unwrap_or_else(|| ref_new_orig.clone()),
                    drag_tr.clone().unwrap_or_else(|| ref_new_tr.clone()),
                )
            };
            self.quick_rule_draft = Some(QuickRuleDraft {
                kind,
                profile_name: self.settings.profile_name.clone(),
                source,
                target,
                note: String::new(),
                ref_old_orig,
                ref_new_orig,
                ref_new_tr,
                drag_orig,
                drag_tr,
            });
        }
        if let Some(id) = commit_edit {
            let orig = self.edit_original.trim().to_string();
            let tr_opt = {
                let t = self.edit_translated.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            };
            let matches = crate::cache::find_bulk_edit_updates(
                &self.last_snapshot.entries,
                id,
                &self.edit_before_original,
                self.edit_before_translated.as_deref(),
                &orig,
                tr_opt.as_deref(),
            );
            if matches.is_empty() {
                self.apply_single_edit(id, orig, tr_opt);
            } else {
                self.pending_bulk_edit = Some(PendingBulkEdit {
                    edited_id: id,
                    old_orig: self.edit_before_original.clone(),
                    old_tr: self.edit_before_translated.clone(),
                    new_orig: orig,
                    new_tr: tr_opt,
                    matches,
                });
            }
        }
        if let Some(id) = retranslate_edit {
            let orig = self.edit_original.trim().to_string();
            if self.is_playing() {
                self.send_cmd(EngineCommand::RetranslateEntry {
                    id,
                    original: orig,
                });
                self.retranslating_id = Some(id);
                self.last_snapshot.last_notice = Some("원문으로 재번역 중...".to_string());
            }
        }
        if let Some(id) = delete_id {
            if self.is_playing() {
                self.send_cmd(EngineCommand::DeleteEntry(id));
            }
            self.last_snapshot.entries.retain(|e| e.id != id);
            self.last_snapshot.last_notice = Some("자막을 삭제했습니다.".to_string());
            self.unsaved_edits += 1;
            self.editing_id = None;
            self.retranslating_id = None;
        }
        if cancel_edit {
            self.editing_id = None;
            self.selected_orig_slice = None;
            self.selected_tr_slice = None;
            self.retranslating_id = None;
        }
    }

    fn render_profiles_tab(&mut self, ui: &mut egui::Ui) {
        if self.selected_profile_idx >= self.profiles.len() {
            self.selected_profile_idx = 0;
        }

        let mut modified_profile_name: Option<String> = None;
        let mut apply_name: Option<String> = None;
        let mut do_import = false;
        let mut do_export = false;
        let mut duplicate_idx: Option<usize> = None;
        let mut delete_idx: Option<usize> = None;
        let mut create_name: Option<String> = None;

        ui.horizontal_top(|ui| {
            // Left Sidebar: Profile list & Kotoba-compatible import/export
            ui.allocate_ui_with_layout(
                egui::vec2(250.0, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    card_frame().show(ui, |ui| {
                        ui.set_min_height((ui.available_height() - 4.0).max(200.0));
                        ui.label(RichText::new("프로필 목록").strong());
                        ui.add_space(4.0);

                        egui::ScrollArea::vertical()
                            .id_salt("profile_sidebar_scroll")
                            .max_height(300.0)
                            .show(ui, |ui| {
                                for (idx, p) in self.profiles.iter().enumerate() {
                                    let is_selected = idx == self.selected_profile_idx;
                                    let is_active = p.name == self.settings.profile_name;
                                    let bg = if is_selected { ACCENT_SOFT } else { Color32::TRANSPARENT };
                                    let stroke = if is_selected {
                                        Stroke::new(1.0_f32, ACCENT)
                                    } else {
                                        Stroke::NONE
                                    };
                                    let frame = egui::Frame::NONE
                                        .fill(bg)
                                        .stroke(stroke)
                                        .corner_radius(egui::CornerRadius::same(6))
                                        .inner_margin(egui::Margin::symmetric(8, 6));
                                    let resp = frame
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                let marker = if is_active { "● " } else { "" };
                                                ui.label(
                                                    RichText::new(format!("{marker}{}", p.name))
                                                        .strong()
                                                        .color(if is_active { OK_GREEN } else { TEXT_MAIN }),
                                                );
                                            });
                                            ui.label(
                                                RichText::new(format!(
                                                    "용어 {} · 교정 {} · 필터 {}",
                                                    p.terms.len(),
                                                    p.corrections.len(),
                                                    p.subtitle_filters.len()
                                                ))
                                                .small()
                                                .color(TEXT_MUTED),
                                            );
                                        })
                                        .response
                                        .interact(egui::Sense::click());
                                    if resp.clicked() {
                                        self.selected_profile_idx = idx;
                                    }
                                    ui.add_space(2.0);
                                }
                            });

                        ui.separator();
                        ui.label(RichText::new("새 프로필").small().color(TEXT_MUTED));
                        ui.horizontal(|ui| {
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut self.new_profile_name)
                                    .hint_text("이름 입력")
                                    .desired_width(145.0),
                            );
                            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if (ui.small_button("추가").clicked() || enter)
                                && !self.new_profile_name.trim().is_empty()
                            {
                                create_name = Some(self.new_profile_name.trim().to_string());
                            }
                        });

                        ui.horizontal(|ui| {
                            if ui.small_button("복제").clicked() {
                                duplicate_idx = Some(self.selected_profile_idx);
                            }
                            let is_default = self.profiles[self.selected_profile_idx].name == DEFAULT_PROFILE_NAME;
                            if ui
                                .add_enabled(!is_default, egui::Button::new(RichText::new("삭제").small().color(ERR_RED)))
                                .clicked()
                            {
                                delete_idx = Some(self.selected_profile_idx);
                            }
                        });

                        ui.separator();
                        ui.label(RichText::new("Kotoba-Whisper 호환").small().strong().color(TEXT_MUTED));
                        ui.horizontal(|ui| {
                            if ui.button("📂 가져오기").on_hover_text("translation-profiles.json 파일 가져오기").clicked() {
                                do_import = true;
                            }
                            if ui.button("📤 내보내기").on_hover_text("현재 모든 프로필을 JSON으로 저장").clicked() {
                                do_export = true;
                            }
                        });
                        ui.label(
                            RichText::new("config/translation-profiles.json")
                                .small()
                                .monospace()
                                .color(TEXT_MUTED),
                        )
                        .on_hover_text(profiles_path(&self.paths).display().to_string());
                    });
                },
            );

            // Right Detail Pane: Instruction + Terms / Corrections / Filters
            ui.vertical(|ui| {
                if let Some((msg, is_err)) = &self.profile_notice {
                    ui.colored_label(if *is_err { ERR_RED } else { OK_GREEN }, msg);
                    ui.add_space(4.0);
                }

                card_frame().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let p_name = self.profiles[self.selected_profile_idx].name.clone();
                    let is_active = p_name == self.settings.profile_name;

                    ui.horizontal(|ui| {
                        ui.heading(RichText::new(&p_name).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if is_active {
                                ui.label(RichText::new("● 플레이어에 적용 중").strong().color(OK_GREEN));
                            } else if ui
                                .add(egui::Button::new(RichText::new("플레이어에 적용").color(Color32::WHITE)).fill(ACCENT))
                                .clicked()
                            {
                                apply_name = Some(p_name.clone());
                            }
                        });
                    });

                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("번역 지침 (스타일·톤·고유명사 유지 규칙을 자유롭게 입력)")
                            .small()
                            .color(TEXT_MUTED),
                    );
                    let instr_resp = ui.add(
                        egui::TextEdit::multiline(&mut self.profiles[self.selected_profile_idx].instruction)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .hint_text("예: 캐릭터의 개성과 말투를 살려 번역하고 고유명사를 일관되게 유지한다."),
                    );
                    if instr_resp.changed() {
                        modified_profile_name = Some(p_name.clone());
                    }

                    ui.add_space(8.0);
                    let (n_terms, n_corr, n_filt) = {
                        let p = &self.profiles[self.selected_profile_idx];
                        (p.terms.len(), p.corrections.len(), p.subtitle_filters.len())
                    };
                    ui.horizontal(|ui| {
                        sub_tab(ui, &mut self.rule_sub_tab, RuleSubTab::Terms, &format!("용어집 ({n_terms})"));
                        sub_tab(ui, &mut self.rule_sub_tab, RuleSubTab::Corrections, &format!("오인식 교정 ({n_corr})"));
                        sub_tab(ui, &mut self.rule_sub_tab, RuleSubTab::Filters, &format!("자막 필터 ({n_filt})"));
                    });
                    ui.separator();

                    match self.rule_sub_tab {
                        RuleSubTab::Terms => {
                            ui.label(
                                RichText::new("원문에 등장하면 지정한 번역어를 참고하고, TinyASR 음성 인식에도 우선 반영합니다.")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.new_term_src).hint_text("원문 (예: 先輩)").desired_width(140.0));
                                ui.label("→");
                                ui.add(egui::TextEdit::singleline(&mut self.new_term_tgt).hint_text("번역어 (예: 선배)").desired_width(140.0));
                                ui.add(egui::TextEdit::singleline(&mut self.new_term_note).hint_text("메모 (선택)").desired_width(130.0));
                                if ui.button("+ 추가").clicked() {
                                    let s = self.new_term_src.trim().to_string();
                                    let t = self.new_term_tgt.trim().to_string();
                                    let n = self.new_term_note.trim().to_string();
                                    if !s.is_empty() && !t.is_empty() {
                                        self.profiles[self.selected_profile_idx].terms.push(TranslationTerm {
                                            source: s,
                                            target: t,
                                            note: n,
                                        });
                                        self.new_term_src.clear();
                                        self.new_term_tgt.clear();
                                        self.new_term_note.clear();
                                        modified_profile_name = Some(p_name.clone());
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            let mut rm_idx: Option<usize> = None;
                            egui::ScrollArea::vertical()
                                .id_salt("terms_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let terms = &self.profiles[self.selected_profile_idx].terms;
                                    if terms.is_empty() {
                                        ui.label(RichText::new("등록된 용어가 없습니다.").small().color(TEXT_MUTED));
                                    }
                                    for (i, item) in terms.iter().enumerate() {
                                        rule_row(
                                            ui,
                                            &format!("{}  →  {}", item.source, item.target),
                                            &item.note,
                                            || rm_idx = Some(i),
                                        );
                                    }
                                });
                            if let Some(i) = rm_idx {
                                self.profiles[self.selected_profile_idx].terms.remove(i);
                                modified_profile_name = Some(p_name.clone());
                            }
                        }
                        RuleSubTab::Corrections => {
                            ui.label(
                                RichText::new("음성 인식 오인식을 번역 전 원문 단계에서 자동 치환합니다. (예: 同点 → 童貞)")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.new_corr_src).hint_text("오인식 원문").desired_width(140.0));
                                ui.label("→");
                                ui.add(egui::TextEdit::singleline(&mut self.new_corr_tgt).hint_text("올바른 원문").desired_width(140.0));
                                ui.add(egui::TextEdit::singleline(&mut self.new_corr_note).hint_text("메모 (선택)").desired_width(130.0));
                                if ui.button("+ 추가").clicked() {
                                    let s = self.new_corr_src.trim().to_string();
                                    let t = self.new_corr_tgt.trim().to_string();
                                    let n = self.new_corr_note.trim().to_string();
                                    if !s.is_empty() && !t.is_empty() {
                                        self.profiles[self.selected_profile_idx].corrections.push(TextCorrection {
                                            source: s,
                                            target: t,
                                            note: n,
                                        });
                                        self.new_corr_src.clear();
                                        self.new_corr_tgt.clear();
                                        self.new_corr_note.clear();
                                        modified_profile_name = Some(p_name.clone());
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            let mut rm_idx: Option<usize> = None;
                            egui::ScrollArea::vertical()
                                .id_salt("corr_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let items = &self.profiles[self.selected_profile_idx].corrections;
                                    if items.is_empty() {
                                        ui.label(RichText::new("등록된 오인식 교정 규칙이 없습니다.").small().color(TEXT_MUTED));
                                    }
                                    for (i, item) in items.iter().enumerate() {
                                        rule_row(
                                            ui,
                                            &format!("{}  →  {}", item.source, item.target),
                                            &item.note,
                                            || rm_idx = Some(i),
                                        );
                                    }
                                });
                            if let Some(i) = rm_idx {
                                self.profiles[self.selected_profile_idx].corrections.remove(i);
                                modified_profile_name = Some(p_name.clone());
                            }
                        }
                        RuleSubTab::Filters => {
                            ui.label(
                                RichText::new("불필요한 문구·환각 자막을 표시와 번역에서 자동 제외합니다.")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.new_filter_pattern).hint_text("제외 패턴").desired_width(170.0));
                                egui::ComboBox::from_id_salt("filter_match_mode")
                                    .width(105.0)
                                    .selected_text(if self.new_filter_match == "contains" {
                                        "포함"
                                    } else {
                                        "정확히 일치"
                                    })
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut self.new_filter_match, "exact".to_string(), "정확히 일치");
                                        ui.selectable_value(&mut self.new_filter_match, "contains".to_string(), "포함");
                                    });
                                ui.add(egui::TextEdit::singleline(&mut self.new_filter_note).hint_text("메모 (선택)").desired_width(120.0));
                                if ui.button("+ 추가").clicked() {
                                    let pat = self.new_filter_pattern.trim().to_string();
                                    let n = self.new_filter_note.trim().to_string();
                                    if !pat.is_empty() {
                                        self.profiles[self.selected_profile_idx].subtitle_filters.push(SubtitleFilter {
                                            pattern: pat,
                                            match_mode: self.new_filter_match.clone(),
                                            note: n,
                                        });
                                        self.new_filter_pattern.clear();
                                        self.new_filter_note.clear();
                                        modified_profile_name = Some(p_name.clone());
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            let mut rm_idx: Option<usize> = None;
                            egui::ScrollArea::vertical()
                                .id_salt("filter_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let items = &self.profiles[self.selected_profile_idx].subtitle_filters;
                                    if items.is_empty() {
                                        ui.label(RichText::new("등록된 자막 필터 규칙이 없습니다.").small().color(TEXT_MUTED));
                                    }
                                    for (i, item) in items.iter().enumerate() {
                                        let tag = if item.match_mode == "contains" { "포함" } else { "일치" };
                                        rule_row(
                                            ui,
                                            &format!("[{tag}]  {}", item.pattern),
                                            &item.note,
                                            || rm_idx = Some(i),
                                        );
                                    }
                                });
                            if let Some(i) = rm_idx {
                                self.profiles[self.selected_profile_idx].subtitle_filters.remove(i);
                                modified_profile_name = Some(p_name);
                            }
                        }
                    }
                });
            });
        });

        // Apply deferred mutations cleanly
        if let Some(name) = create_name {
            if self.profiles.iter().any(|p| p.name == name) {
                self.profile_notice = Some((format!("'{name}' 프로필이 이미 존재합니다."), true));
            } else {
                self.profiles.push(TranslationProfile {
                    name: name.clone(),
                    ..Default::default()
                });
                self.selected_profile_idx = self.profiles.len() - 1;
                self.new_profile_name.clear();
                self.persist_profiles_and_sync(None);
                self.profile_notice = Some((format!("'{name}' 프로필을 추가했습니다."), false));
            }
        }
        if let Some(idx) = duplicate_idx {
            let mut copy = self.profiles[idx].clone();
            let base = format!("{} 복사본", copy.name);
            let mut candidate = base.clone();
            let mut n = 2;
            while self.profiles.iter().any(|p| p.name == candidate) {
                candidate = format!("{base} {n}");
                n += 1;
            }
            copy.name = candidate.clone();
            self.profiles.push(copy);
            self.selected_profile_idx = self.profiles.len() - 1;
            self.persist_profiles_and_sync(None);
            self.profile_notice = Some((format!("'{candidate}'(으)로 복제했습니다."), false));
        }
        if let Some(idx) = delete_idx {
            let removed = self.profiles.remove(idx);
            if self.settings.profile_name == removed.name {
                self.apply_profile_to_player(DEFAULT_PROFILE_NAME.to_string());
            }
            self.selected_profile_idx = self.selected_profile_idx.min(self.profiles.len().saturating_sub(1));
            self.persist_profiles_and_sync(None);
            self.profile_notice = Some((format!("'{}' 프로필을 삭제했습니다.", removed.name), false));
        }
        if let Some(name) = modified_profile_name {
            self.persist_profiles_and_sync(Some(&name));
        }
        if let Some(name) = apply_name {
            self.apply_profile_to_player(name.clone());
            self.profile_notice = Some((format!("'{name}' 프로필을 플레이어에 적용했습니다."), false));
        }
        if do_import {
            if let Some(src) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .pick_file()
            {
                match import_profiles_from(&src, &mut self.profiles) {
                    Ok(count) => {
                        self.persist_profiles_and_sync(Some(&self.settings.profile_name.clone()));
                        self.profile_notice = Some((format!("{count}개 프로필을 가져왔습니다."), false));
                    }
                    Err(err) => {
                        self.profile_notice = Some((format!("가져오기 실패: {err}"), true));
                    }
                }
            }
        }
        if do_export {
            if let Some(dst) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .set_file_name("translation-profiles.json")
                .save_file()
            {
                match save_profiles(&self.profiles, &dst) {
                    Ok(()) => {
                        self.profile_notice = Some((format!("내보내기 완료: {}", dst.display()), false));
                    }
                    Err(err) => {
                        self.profile_notice = Some((format!("내보내기 실패: {err}"), true));
                    }
                }
            }
        }
    }

    fn render_srt_choice_modal(&mut self, ctx: &egui::Context) {
        if !self.show_srt_choice_modal {
            return;
        }
        let mut action: Option<u8> = None;
        let pct = self.last_snapshot.coverage_pct * 100.0;
        let unt = self.last_snapshot.untranslated_count;

        egui::Window::new("SRT 저장 방식 선택")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_min_width(380.0);
                ui.label(
                    RichText::new(format!(
                        "아직 처리되지 않은 구간이 남아 있습니다 (전체 추출 {pct:.0}% · 미번역 {unt}줄)."
                    ))
                    .color(TEXT_MAIN),
                );
                ui.label(
                    RichText::new("빈 구간을 마저 채워 온전한 전체 자막을 만들거나, 현재까지 추출된 구간만 저장할 수 있습니다.")
                        .small()
                        .color(TEXT_MUTED),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let complete_btn = egui::Button::new(
                        RichText::new("✨ 빈 구간 마저 채우고 전체 저장")
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(ACCENT);
                    if ui.add(complete_btn).clicked() {
                        action = Some(1);
                    }
                    if ui.button("현재 추출된 구간만 바로 저장").clicked() {
                        action = Some(2);
                    }
                    if ui.button("취소").clicked() {
                        action = Some(0);
                    }
                });
            });

        match action {
            Some(1) => {
                self.show_srt_choice_modal = false;
                if let Some(path) = self.pick_srt_path() {
                    self.send_cmd(EngineCommand::CompleteAndSaveSrt(path));
                    self.unsaved_edits = 0;
                }
            }
            Some(2) => {
                self.show_srt_choice_modal = false;
                if let Some(path) = self.pick_srt_path() {
                    self.save_srt_immediate(path);
                }
            }
            Some(0) => {
                self.show_srt_choice_modal = false;
            }
            _ => {}
        }
    }

    fn render_unsaved_guard_modal(&mut self, ctx: &egui::Context) {
        let Some(action_pending) = self.pending_guard_action.clone() else {
            return;
        };
        let mut choice: Option<u8> = None;
        let desc = match &action_pending {
            PendingGuardAction::CloseWindow => "창을 닫기 전에 저장할까요?",
            PendingGuardAction::OpenMedia { .. } => "새 영상을 열기 전에 저장할까요?",
            PendingGuardAction::StartPlayback => "재생을 시작하기 전에 저장할까요?",
        };
        egui::Window::new("저장되지 않은 자막 수정")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_min_width(360.0);
                ui.label(
                    RichText::new(format!(
                        "저장하지 않은 자막 수정이 {}건 있습니다. {desc}",
                        self.unsaved_edits
                    ))
                    .color(TEXT_MAIN),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let save_btn = egui::Button::new(
                        RichText::new("💾 바로 저장 후 계속")
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(ACCENT);
                    if ui.add(save_btn).clicked() {
                        choice = Some(1);
                    }
                    if ui.button("저장 안 하고 계속").clicked() {
                        choice = Some(2);
                    }
                    if ui.button("취소").clicked() {
                        choice = Some(0);
                    }
                });
            });

        match choice {
            Some(1) => {
                if let Some(path) = self.default_srt_save_path().or_else(|| self.pick_srt_path()) {
                    self.save_srt_immediate(path);
                } else {
                    return;
                }
                self.pending_guard_action = None;
                self.execute_guard_action(ctx, action_pending);
            }
            Some(2) => {
                self.unsaved_edits = 0;
                self.pending_guard_action = None;
                self.execute_guard_action(ctx, action_pending);
            }
            Some(0) => {
                self.pending_guard_action = None;
            }
            _ => {}
        }
    }

    fn apply_single_edit(&mut self, id: u64, orig: String, tr_opt: Option<String>) {
        if self.is_playing() {
            self.send_cmd(EngineCommand::UpdateEntry {
                id,
                original: orig.clone(),
                translated: tr_opt.clone(),
            });
        }
        if let Some(e) = self.last_snapshot.entries.iter_mut().find(|e| e.id == id) {
            e.original = orig;
            e.translated = tr_opt;
            e.edited = true;
        }
        self.last_snapshot.last_notice = Some("자막을 수정했습니다.".to_string());
        self.unsaved_edits += 1;
        self.editing_id = None;
        self.selected_orig_slice = None;
        self.selected_tr_slice = None;
        self.retranslating_id = None;
    }

    fn apply_bulk_edit(&mut self, bulk: PendingBulkEdit) {
        let mut all_updates = Vec::with_capacity(bulk.matches.len() + 1);
        all_updates.push((bulk.edited_id, bulk.new_orig, bulk.new_tr));
        for (id, _, orig, tr) in bulk.matches {
            all_updates.push((id, orig, tr));
        }
        let total = all_updates.len();
        if self.is_playing() {
            self.send_cmd(EngineCommand::BatchUpdateEntries(all_updates.clone()));
        }
        for (id, orig, tr) in all_updates {
            if let Some(e) = self.last_snapshot.entries.iter_mut().find(|e| e.id == id) {
                e.original = orig;
                e.translated = tr;
                e.edited = true;
            }
        }
        self.last_snapshot.last_notice = Some(format!("자막 {total}건을 함께 수정했습니다."));
        self.unsaved_edits += total;
        self.editing_id = None;
        self.selected_orig_slice = None;
        self.selected_tr_slice = None;
        self.retranslating_id = None;
    }

    fn render_quick_rule_modal(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.quick_rule_draft.clone() else {
            return;
        };
        let profile_names: Vec<String> = self.profiles.iter().map(|p| p.name.clone()).collect();
        let mut action: Option<u8> = None;
        let prev_kind = draft.kind;

        egui::Window::new("프로필 규칙으로 등록")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_min_width(430.0);
                ui.label(
                    RichText::new(format!("참고 원문: {}", draft.ref_new_orig))
                        .small()
                        .color(TEXT_MUTED),
                );
                if !draft.ref_new_tr.is_empty() {
                    ui.label(
                        RichText::new(format!("참고 번역: {}", draft.ref_new_tr))
                            .small()
                            .color(TEXT_MUTED),
                    );
                }
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    field_label(ui, "프로필", Some(48.0));
                    egui::ComboBox::from_id_salt("quick_rule_profile")
                        .width(150.0)
                        .selected_text(&draft.profile_name)
                        .show_ui(ui, |ui| {
                            for name in &profile_names {
                                ui.selectable_value(&mut draft.profile_name, name.clone(), name);
                            }
                        });
                    if draft.profile_name == DEFAULT_PROFILE_NAME {
                        ui.label(
                            RichText::new("('없음'이 아닌 프로필 권장)")
                                .small()
                                .color(WARN_AMBER),
                        );
                    }
                });

                ui.horizontal(|ui| {
                    field_label(ui, "유형", Some(48.0));
                    ui.selectable_value(&mut draft.kind, QuickRuleKind::Term, "용어집 (원문 → 번역)");
                    ui.selectable_value(&mut draft.kind, QuickRuleKind::Correction, "오인식 교정 (오인식 → 교정)");
                });

                if draft.kind != prev_kind {
                    match draft.kind {
                        QuickRuleKind::Correction => {
                            if let Some((b, a)) = crate::profiles::extract_changed_span(&draft.ref_old_orig, &draft.ref_new_orig) {
                                draft.source = b;
                                draft.target = a;
                            } else {
                                draft.source = draft.drag_orig.clone().unwrap_or_else(|| draft.ref_old_orig.clone());
                                draft.target = draft.ref_new_orig.clone();
                            }
                        }
                        QuickRuleKind::Term => {
                            draft.source = draft.drag_orig.clone().unwrap_or_else(|| draft.ref_new_orig.clone());
                            draft.target = draft.drag_tr.clone().unwrap_or_else(|| draft.ref_new_tr.clone());
                        }
                    }
                }

                let (src_lbl, tgt_lbl) = match draft.kind {
                    QuickRuleKind::Term => ("원문 구절", "번역어"),
                    QuickRuleKind::Correction => ("오인식", "교정어"),
                };
                ui.horizontal(|ui| {
                    field_label(ui, src_lbl, Some(56.0));
                    ui.add(egui::TextEdit::singleline(&mut draft.source).desired_width(f32::INFINITY));
                });
                ui.horizontal(|ui| {
                    field_label(ui, tgt_lbl, Some(56.0));
                    ui.add(egui::TextEdit::singleline(&mut draft.target).desired_width(f32::INFINITY));
                });
                ui.horizontal(|ui| {
                    field_label(ui, "메모", Some(56.0));
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.note)
                            .hint_text("선택")
                            .desired_width(f32::INFINITY),
                    );
                });

                ui.add_space(8.0);
                let valid = !draft.source.trim().is_empty() && !draft.target.trim().is_empty();
                ui.horizontal(|ui| {
                    let save_btn = egui::Button::new(
                        RichText::new("프로필에 등록")
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(if valid { ACCENT } else { Color32::from_rgb(55, 65, 81) });
                    if ui.add_enabled(valid, save_btn).clicked() {
                        action = Some(1);
                    }
                    if ui.button("취소").clicked() {
                        action = Some(0);
                    }
                });
            });

        match action {
            Some(1) => {
                if let Some(prof) = self.profiles.iter_mut().find(|p| p.name == draft.profile_name) {
                    let (kind_label, verb) = match draft.kind {
                        QuickRuleKind::Term => {
                            let added = prof.upsert_term(
                                draft.source.clone(),
                                draft.target.clone(),
                                draft.note.clone(),
                            );
                            ("용어집", if added { "추가" } else { "갱신" })
                        }
                        QuickRuleKind::Correction => {
                            let added = prof.upsert_correction(
                                draft.source.clone(),
                                draft.target.clone(),
                                draft.note.clone(),
                            );
                            ("오인식 교정", if added { "추가" } else { "갱신" })
                        }
                    };
                    let pname = draft.profile_name.clone();
                    let msg = format!(
                        "[{pname}] {kind_label} {verb}: {} → {}",
                        draft.source.trim(),
                        draft.target.trim()
                    );
                    self.persist_profiles_and_sync(Some(&pname));
                    self.last_snapshot.last_notice = Some(msg);
                }
                self.quick_rule_draft = None;
            }
            Some(0) => {
                self.quick_rule_draft = None;
            }
            _ => {
                self.quick_rule_draft = Some(draft);
            }
        }
    }

    fn render_bulk_edit_modal(&mut self, ctx: &egui::Context) {
        let Some(bulk) = self.pending_bulk_edit.clone() else {
            return;
        };
        let mut action: Option<u8> = None;
        let match_count = bulk.matches.len();
        let orig_changed = !bulk.old_orig.trim().is_empty() && bulk.old_orig.trim() != bulk.new_orig.trim();
        let tr_changed = bulk.old_tr.is_some() && bulk.old_tr.as_deref() != bulk.new_tr.as_deref();
        let ts_preview = {
            let mut items: Vec<String> = bulk
                .matches
                .iter()
                .take(4)
                .map(|(_, start, _, _)| format!("[{}]", format_mmss(*start)))
                .collect();
            if match_count > 4 {
                items.push(format!("외 {}건", match_count - 4));
            }
            items.join(", ")
        };

        egui::Window::new("같은 자막 일괄 수정")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_min_width(390.0);
                ui.label(
                    RichText::new(format!(
                        "수정 전과 같은 내용을 가진 다른 자막 {match_count}건이 더 있습니다."
                    ))
                    .strong()
                    .color(TEXT_MAIN),
                );
                if orig_changed {
                    ui.label(
                        RichText::new(format!("원문: \"{}\"  →  \"{}\"", bulk.old_orig.trim(), bulk.new_orig.trim()))
                            .small()
                            .color(Color32::from_rgb(160, 200, 245)),
                    );
                }
                if tr_changed {
                    let old_t = bulk.old_tr.as_deref().unwrap_or("");
                    let new_t = bulk.new_tr.as_deref().unwrap_or("(비움)");
                    ui.label(
                        RichText::new(format!("번역: \"{old_t}\"  →  \"{new_t}\""))
                            .small()
                            .color(Color32::from_rgb(160, 200, 245)),
                    );
                }
                ui.label(
                    RichText::new(format!("대상 시점: {ts_preview}"))
                        .small()
                        .color(TEXT_MUTED),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let all_btn = egui::Button::new(
                        RichText::new(format!("모두 함께 저장 (총 {}건)", match_count + 1))
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(ACCENT);
                    if ui.add(all_btn).clicked() {
                        action = Some(1);
                    }
                    if ui.button("이 자막만 저장").clicked() {
                        action = Some(2);
                    }
                    if ui.button("취소").clicked() {
                        action = Some(0);
                    }
                });
            });

        match action {
            Some(1) => {
                self.pending_bulk_edit = None;
                self.apply_bulk_edit(bulk);
            }
            Some(2) => {
                self.pending_bulk_edit = None;
                self.apply_single_edit(bulk.edited_id, bulk.new_orig, bulk.new_tr);
            }
            Some(0) => {
                self.pending_bulk_edit = None;
            }
            _ => {}
        }
    }

    fn execute_guard_action(&mut self, ctx: &egui::Context, action: PendingGuardAction) {
        match action {
            PendingGuardAction::CloseWindow => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            PendingGuardAction::OpenMedia { path, auto_play } => {
                self.select_media_file(path, auto_play);
            }
            PendingGuardAction::StartPlayback => {
                self.start_playback();
            }
        }
    }
}

impl eframe::App for SnapSubApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_state();

        if ctx.input(|i| i.viewport().close_requested())
            && self.unsaved_edits > 0
            && !self.allow_close
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending_guard_action = Some(PendingGuardAction::CloseWindow);
        }

        if !self.auto_started {
            self.auto_started = true;
            if self.selected_media.is_some() {
                if !self.runtime_missing() {
                    self.start_playback();
                } else {
                    self.load_preview_subtitles();
                }
            }
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(first) = dropped.into_iter().next() {
            self.request_open_media(first, true);
        }

        let setup_running = self.setup_state.lock().map(|s| s.running).unwrap_or(false);
        let api_testing = self.api_testing.load(std::sync::atomic::Ordering::SeqCst);
        if self.is_playing() || setup_running || api_testing {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        let mut settings_changed = false;
        self.render_header(ctx);

        egui::CentralPanel::default().show(ctx, |ui| match self.active_tab {
            AppTab::Player => self.render_player_tab(ui, &mut settings_changed),
            AppTab::Profiles => self.render_profiles_tab(ui),
        });

        self.render_srt_choice_modal(ctx);
        self.render_quick_rule_modal(ctx);
        self.render_bulk_edit_modal(ctx);
        self.render_unsaved_guard_modal(ctx);

        if settings_changed {
            let _ = self.settings.save(&self.paths);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop_playback();
        let _ = self.settings.save(&self.paths);
    }
}

fn selected_substring(text: &str, range: egui::text_selection::CursorRange) -> Option<String> {
    let c1 = range.primary.ccursor.index;
    let c2 = range.secondary.ccursor.index;
    let (start, end) = (c1.min(c2), c1.max(c2));
    if start >= end {
        return None;
    }
    let slice: String = text.chars().skip(start).take(end - start).collect();
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn field_label(ui: &mut egui::Ui, text: &str, min_width: Option<f32>) {
    let rt = RichText::new(text).small().color(TEXT_MUTED);
    if let Some(w) = min_width {
        ui.allocate_ui_with_layout(
            egui::vec2(w, 28.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(rt);
            },
        );
    } else {
        ui.label(rt);
    }
}

fn nav_tab(ui: &mut egui::Ui, current: &mut AppTab, target: AppTab, label: &str) {
    let selected = *current == target;
    let btn = egui::Button::new(
        RichText::new(label)
            .strong()
            .color(if selected { Color32::WHITE } else { TEXT_MUTED }),
    )
    .fill(if selected { ACCENT } else { Color32::TRANSPARENT })
    .stroke(if selected { Stroke::NONE } else { Stroke::new(1.0_f32, BORDER) })
    .corner_radius(egui::CornerRadius::same(14));
    if ui.add(btn).clicked() {
        *current = target;
    }
}

fn sub_tab(ui: &mut egui::Ui, current: &mut RuleSubTab, target: RuleSubTab, label: &str) {
    let selected = *current == target;
    let btn = egui::Button::new(
        RichText::new(label).color(if selected { Color32::WHITE } else { TEXT_MUTED }),
    )
    .fill(if selected { ACCENT_SOFT } else { Color32::TRANSPARENT })
    .stroke(if selected { Stroke::new(1.0_f32, ACCENT) } else { Stroke::new(1.0_f32, BORDER) });
    if ui.add(btn).clicked() {
        *current = target;
    }
}

fn rule_row(ui: &mut egui::Ui, main_text: &str, note: &str, on_delete: impl FnOnce()) {
    egui::Frame::NONE
        .fill(BG_CARD_ALT)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(main_text).strong().color(TEXT_MAIN));
                if !note.trim().is_empty() {
                    ui.label(RichText::new(format!("· {note}")).small().color(TEXT_MUTED));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(RichText::new("삭제").color(ERR_RED)).clicked() {
                        on_delete();
                    }
                });
            });
        });
    ui.add_space(3.0);
}

fn filter_pill(ui: &mut egui::Ui, current: &mut SubtitleFilterTab, target: SubtitleFilterTab, label: &str) {
    let selected = *current == target;
    let btn = egui::Button::new(
        RichText::new(label)
            .small()
            .color(if selected { Color32::WHITE } else { TEXT_MUTED }),
    )
    .fill(if selected { ACCENT_SOFT } else { Color32::TRANSPARENT })
    .stroke(if selected { Stroke::new(1.0_f32, ACCENT) } else { Stroke::new(1.0_f32, BORDER) })
    .corner_radius(egui::CornerRadius::same(12));
    if ui.add(btn).clicked() {
        *current = target;
    }
}

fn combo_box_model(settings: &mut UserSettings, ui: &mut egui::Ui, changed: &mut bool) {
    let selected_label = if !settings.translate {
        "번역 끄기".to_string()
    } else if settings.use_external_api {
        "외부 API".to_string()
    } else {
        match settings.model_preset.as_str() {
            "1.8b" => "Hy-MT3 1.8B".to_string(),
            "30b" => "Hy-MT3 30B-A3B".to_string(),
            _ => "Hy-MT3 7B".to_string(),
        }
    };

    egui::ComboBox::from_id_salt("llm_model")
        .width(130.0)
        .selected_text(selected_label)
        .show_ui(ui, |ui| {
            if ui.selectable_label(settings.translate && !settings.use_external_api && settings.model_preset == "7b", "Hy-MT3 7B (추천, ~4.5GB)").clicked() {
                settings.translate = true;
                settings.use_external_api = false;
                settings.model_preset = "7b".to_string();
                *changed = true;
            }
            if ui.selectable_label(settings.translate && !settings.use_external_api && settings.model_preset == "1.8b", "Hy-MT3 1.8B (경량, ~1.2GB)").clicked() {
                settings.translate = true;
                settings.use_external_api = false;
                settings.model_preset = "1.8b".to_string();
                *changed = true;
            }
            if ui.selectable_label(settings.translate && !settings.use_external_api && settings.model_preset == "30b", "Hy-MT3 30B-A3B (24GB+, ~18GB)").clicked() {
                settings.translate = true;
                settings.use_external_api = false;
                settings.model_preset = "30b".to_string();
                *changed = true;
            }
            ui.separator();
            if ui.selectable_label(settings.translate && settings.use_external_api, "외부 API (OpenAI 호환)").clicked() {
                settings.translate = true;
                settings.use_external_api = true;
                *changed = true;
            }
            if ui.selectable_label(!settings.translate, "번역 끄기 (원문만)").clicked() {
                settings.translate = false;
                *changed = true;
            }
        });
}

fn status_badge(ui: &mut egui::Ui, name: &str, ok: bool) {
    let color = if ok { OK_GREEN } else { WARN_AMBER };
    let mark = if ok { "●" } else { "○" };
    ui.label(RichText::new(format!("{mark} {name}")).small().color(color));
}

fn format_mmss(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}
