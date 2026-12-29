use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use snapsub_player::config::{
    AppPaths, KoreanStyle, MODEL_PRESET_1_8B, MODEL_PRESET_7B, MODEL_PRESET_30B,
    detect_nvidia_vram_mib,
};
use snapsub_player::downloader::ensure_all_setup;
use snapsub_player::engine::{SessionOptions, run_play, run_transcribe};
use snapsub_player::languages::{all_supported_languages, tzf_filename};
use snapsub_player::profiles::{DEFAULT_PROFILE_NAME, find_profile, load_profiles, profiles_path};

#[derive(Parser)]
#[command(
    name = "snapsub",
    version,
    about = "SnapSubPlayer - Real-time lookahead ASR & embedded Hy-MT3 translation player"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Shorthand: video/audio file to play directly
    media: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Commands {
    /// Launch the graphical desktop launcher
    Gui {
        media: Option<PathBuf>,
    },
    /// Play a media file with real-time lookahead ASR and translated subtitles via mpv
    Play {
        media: PathBuf,
        #[arg(long, default_value = "auto")]
        lang: String,
        #[arg(long, default_value = "ko")]
        target: String,
        #[arg(long, value_enum, default_value_t = KoreanStyle::Polite)]
        style: KoreanStyle,
        #[arg(long)]
        model: Option<String>,
        /// Translation profile name from config/translation-profiles.json
        #[arg(long, default_value = DEFAULT_PROFILE_NAME)]
        profile: String,
        #[arg(long)]
        no_translate: bool,
        /// Show original text above translated subtitle
        #[arg(long)]
        bilingual: bool,
        /// Subtitle font size (20..=60)
        #[arg(long, default_value_t = 34)]
        font_size: u32,
        #[arg(long)]
        api_url: Option<String>,
        /// Optional Bearer API key for --api-url (defaults to SNAPSUB_API_KEY env var)
        #[arg(long)]
        api_key: Option<String>,
        #[arg(long, default_value_t = 90.0)]
        lookahead: f64,
        /// Disable background idle backfill for skipped sections
        #[arg(long)]
        no_backfill: bool,
        /// Ignore existing sidecar .srt / .<lang>.srt files and re-extract
        #[arg(long)]
        no_existing_srt: bool,
        /// Sliding ASR window length in seconds (0 disables windowing)
        #[arg(long, default_value_t = 4.0)]
        asr_window: f64,
        /// Sliding ASR step size in seconds
        #[arg(long, default_value_t = 2.0)]
        asr_step: f64,
        #[arg(long)]
        threads: Option<usize>,
        #[arg(long)]
        context: Option<String>,
        #[arg(long)]
        save_srt: Option<PathBuf>,
        #[arg(long)]
        no_show_original: bool,
        #[arg(long = "mpv-arg")]
        mpv_args: Vec<String>,
        #[arg(long, hide = true)]
        headless_exit_on_eof: bool,
    },
    /// Download runtimes (ffmpeg, mpv, llama-server CUDA on Windows) and models
    Setup {
        #[arg(long, default_value = "ja")]
        lang: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        skip_llm: bool,
    },
    /// Headless transcription & translation test without launching mpv
    Transcribe {
        media: PathBuf,
        #[arg(long, default_value = "auto")]
        lang: String,
        #[arg(long, default_value = "ko")]
        target: String,
        #[arg(long, value_enum, default_value_t = KoreanStyle::Polite)]
        style: KoreanStyle,
        #[arg(long)]
        model: Option<String>,
        /// Translation profile name from config/translation-profiles.json
        #[arg(long, default_value = DEFAULT_PROFILE_NAME)]
        profile: String,
        #[arg(long)]
        no_translate: bool,
        #[arg(long)]
        api_url: Option<String>,
        /// Optional Bearer API key for --api-url (defaults to SNAPSUB_API_KEY env var)
        #[arg(long)]
        api_key: Option<String>,
        /// Sliding ASR window length in seconds (0 disables windowing)
        #[arg(long, default_value_t = 4.0)]
        asr_window: f64,
        /// Sliding ASR step size in seconds
        #[arg(long, default_value_t = 2.0)]
        asr_step: f64,
        #[arg(long)]
        threads: Option<usize>,
        #[arg(long)]
        context: Option<String>,
        #[arg(long)]
        save_srt: Option<PathBuf>,
    },
    /// List supported languages and local runtime/model cache status
    Models,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .without_time()
        .init();

    let cli = Cli::parse();
    let paths = AppPaths::resolve();

    match cli.command {
        Some(Commands::Gui { media }) => snapsub_player::gui::run_gui(media),
        Some(Commands::Play {
            media,
            lang,
            target,
            style,
            model,
            profile,
            no_translate,
            bilingual,
            font_size,
            api_url,
            api_key,
            lookahead,
            no_backfill,
            no_existing_srt,
            asr_window,
            asr_step,
            threads,
            context,
            save_srt,
            no_show_original,
            mpv_args,
            headless_exit_on_eof,
        }) => {
            let profiles = load_profiles(&profiles_path(&paths));
            let active_profile = find_profile(&profiles, &profile);
            let opts = SessionOptions {
                media_path: media,
                lang,
                target,
                style,
                model_spec: model,
                profile: active_profile,
                translate: !no_translate,
                bilingual,
                font_size,
                api_url,
                api_key: api_key.or_else(|| std::env::var("SNAPSUB_API_KEY").ok()),
                lookahead_s: lookahead,
                background_backfill: !no_backfill,
                use_existing_srt: !no_existing_srt,
                asr_window_s: asr_window,
                asr_step_s: asr_step,
                threads,
                context_terms: parse_context(context.as_deref()),
                save_srt,
                show_original_while_translating: !no_show_original,
                mpv_args,
                headless_exit_on_eof,
            };
            run_play(&paths, opts).await
        }
        Some(Commands::Setup { lang, model, skip_llm }) => {
            println!("SnapSubPlayer home: {}", paths.home.display());
            ensure_all_setup(&paths, &lang, model.as_deref(), skip_llm, None).await?;
            if let Some(ffmpeg) = paths.find_ffmpeg() {
                println!("ffmpeg ready: {}", ffmpeg.display());
            } else {
                println!("WARNING: ffmpeg not found on PATH or runtime/ffmpeg/. Please install ffmpeg.");
            }
            println!("Setup complete.");
            Ok(())
        }
        Some(Commands::Transcribe {
            media,
            lang,
            target,
            style,
            model,
            profile,
            no_translate,
            api_url,
            api_key,
            asr_window,
            asr_step,
            threads,
            context,
            save_srt,
        }) => {
            let profiles = load_profiles(&profiles_path(&paths));
            let active_profile = find_profile(&profiles, &profile);
            let opts = SessionOptions {
                media_path: media,
                lang,
                target,
                style,
                model_spec: model,
                profile: active_profile,
                translate: !no_translate,
                bilingual: false,
                font_size: 34,
                api_url,
                api_key: api_key.or_else(|| std::env::var("SNAPSUB_API_KEY").ok()),
                lookahead_s: 90.0,
                background_backfill: false,
                use_existing_srt: false,
                asr_window_s: asr_window,
                asr_step_s: asr_step,
                threads,
                context_terms: parse_context(context.as_deref()),
                save_srt,
                show_original_while_translating: true,
                mpv_args: Vec::new(),
                headless_exit_on_eof: true,
            };
            run_transcribe(&paths, opts).await
        }
        Some(Commands::Models) => {
            show_models(&paths);
            Ok(())
        }
        None => {
            if let Some(media) = cli.media {
                let profiles = load_profiles(&profiles_path(&paths));
                let active_profile = find_profile(&profiles, DEFAULT_PROFILE_NAME);
                let opts = SessionOptions {
                    media_path: media,
                    lang: "auto".into(),
                    target: "ko".into(),
                    style: KoreanStyle::Polite,
                    model_spec: None,
                    profile: active_profile,
                    translate: true,
                    bilingual: false,
                    font_size: 34,
                    api_url: None,
                    api_key: None,
                    lookahead_s: 90.0,
                    background_backfill: true,
                    use_existing_srt: true,
                    asr_window_s: 4.0,
                    asr_step_s: 2.0,
                    threads: None,
                    context_terms: Vec::new(),
                    save_srt: None,
                    show_original_while_translating: true,
                    mpv_args: Vec::new(),
                    headless_exit_on_eof: false,
                };
                run_play(&paths, opts).await
            } else {
                println!("Usage: snapsub <MEDIA> | snapsub gui [MEDIA] | snapsub play <MEDIA> | snapsub setup | snapsub transcribe <MEDIA> | snapsub models");
                println!("Run 'snapsub --help' for full options.");
                Ok(())
            }
        }
    }
}

fn parse_context(raw: Option<&str>) -> Vec<String> {
    raw.map(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(ToString::to_string)
            .collect()
    })
    .unwrap_or_default()
}

fn show_models(paths: &AppPaths) {
    println!("Home: {}", paths.home.display());
    if let Some(vram) = detect_nvidia_vram_mib() {
        println!("Detected NVIDIA GPU VRAM: {vram} MiB");
    }
    println!(
        "ffmpeg: {}",
        paths.find_ffmpeg().map_or("(missing)".into(), |p| p.display().to_string())
    );
    println!(
        "mpv: {}",
        paths.find_mpv().map_or("(missing)".into(), |p| p.display().to_string())
    );
    println!(
        "llama-server: {}",
        paths.find_llama_server().map_or("(missing)".into(), |p| p.display().to_string())
    );
    println!(
        "silero_vad.onnx: {}",
        if paths.vad_path().is_file() { "installed" } else { "missing" }
    );
    println!(
        "tinylid.bin: {}",
        if paths.tinylid_path().is_file() { "installed" } else { "missing" }
    );
    println!("\nLLM presets:");
    for preset in [MODEL_PRESET_1_8B, MODEL_PRESET_7B, MODEL_PRESET_30B] {
        let state = if paths.llm_model_path(preset).is_file() { "installed" } else { "missing" };
        println!("  {:4} [{state:9}] {} ({})", preset.key, preset.label, preset.approx_size);
    }
    println!("\nSupported ASR languages ({}):", all_supported_languages().len());
    for info in all_supported_languages() {
        let installed = paths.tinyasr_dir().join(tzf_filename(info.pack_gz)).is_file();
        let mark = if installed { "*" } else { " " };
        println!("  [{mark}] {:4} {:14} -> {}", info.code, info.display_name, info.pack_gz);
    }
}
