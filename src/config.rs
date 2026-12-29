use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use clap::ValueEnum;
use directories::BaseDirs;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KoreanStyle {
    Polite,
    Banmal,
    StrictBanmal,
}

impl KoreanStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            KoreanStyle::Polite => "polite",
            KoreanStyle::Banmal => "banmal",
            KoreanStyle::StrictBanmal => "strict-banmal",
        }
    }

    pub fn display_ko(self) -> &'static str {
        match self {
            KoreanStyle::Polite => "존댓말",
            KoreanStyle::Banmal => "반말",
            KoreanStyle::StrictBanmal => "완전 반말",
        }
    }

    pub fn next(self) -> Self {
        match self {
            KoreanStyle::Polite => KoreanStyle::Banmal,
            KoreanStyle::Banmal => KoreanStyle::StrictBanmal,
            KoreanStyle::StrictBanmal => KoreanStyle::Polite,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UserSettings {
    pub lang: String,
    pub target: String,
    pub style: KoreanStyle,
    pub profile_name: String,
    pub model_preset: String,
    pub translate: bool,
    pub use_external_api: bool,
    pub api_url: String,
    pub api_model: String,
    pub api_key: String,
    pub bilingual: bool,
    pub font_size: u32,
    pub context_terms: String,
    pub asr_window_s: f64,
    pub asr_step_s: f64,
    pub lookahead_s: f64,
    pub background_backfill: bool,
    pub use_existing_srt: bool,
    pub auto_scroll_log: bool,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            lang: "auto".to_string(),
            target: "ko".to_string(),
            style: KoreanStyle::Polite,
            profile_name: "없음".to_string(),
            model_preset: detect_recommended_preset().key.to_string(),
            translate: true,
            use_external_api: false,
            api_url: "http://127.0.0.1:8080".to_string(),
            api_model: String::new(),
            api_key: String::new(),
            bilingual: false,
            font_size: 34,
            context_terms: String::new(),
            asr_window_s: 4.0,
            asr_step_s: 2.0,
            lookahead_s: 90.0,
            background_backfill: true,
            use_existing_srt: true,
            auto_scroll_log: true,
        }
    }
}

impl UserSettings {
    pub fn path(paths: &AppPaths) -> PathBuf {
        paths.home.join("settings.json")
    }

    pub fn load(paths: &AppPaths) -> Self {
        let p = Self::path(paths);
        let Ok(raw) = std::fs::read_to_string(&p) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, paths: &AppPaths) -> Result<()> {
        let p = Self::path(paths);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = p.with_extension("json.part");
        let data = serde_json::to_string_pretty(self)?;
        std::fs::write(&tmp, data).with_context(|| format!("failed to write {}", tmp.display()))?;
        std::fs::rename(&tmp, &p).with_context(|| format!("failed to save {}", p.display()))?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelPreset {
    pub key: &'static str,
    pub hf_repo: &'static str,
    pub filename: &'static str,
    pub label: &'static str,
    pub approx_size: &'static str,
}

pub const MODEL_PRESET_1_8B: ModelPreset = ModelPreset {
    key: "1.8b",
    hf_repo: "tencent/Hy-MT3-1.8B-GGUF",
    filename: "Hy-MT3-1.8B-Q4_K_M.gguf",
    label: "Hy-MT3-1.8B Q4_K_M (lightweight / low VRAM)",
    approx_size: "~1.2 GB",
};

pub const MODEL_PRESET_7B: ModelPreset = ModelPreset {
    key: "7b",
    hf_repo: "tencent/Hy-MT3-7B-GGUF",
    filename: "Hy-MT3-7B-Q4_K_M.gguf",
    label: "Hy-MT3-7B Q4_K_M (balanced, recommended)",
    approx_size: "~4.5 GB",
};

pub const MODEL_PRESET_30B: ModelPreset = ModelPreset {
    key: "30b",
    hf_repo: "tencent/Hy-MT3-30B-A3B-GGUF",
    filename: "Hy-MT3-30B-A3B-Q4_K_M.gguf",
    label: "Hy-MT3-30B-A3B Q4_K_M (MoE high quality, 24GB+ VRAM / 32GB+ Mac)",
    approx_size: "~18 GB",
};

pub fn resolve_model_preset(spec: &str) -> Option<ModelPreset> {
    match spec.trim().to_ascii_lowercase().as_str() {
        "1.8b" | "hy-mt3-1.8b" => Some(MODEL_PRESET_1_8B),
        "7b" | "hy-mt3-7b" => Some(MODEL_PRESET_7B),
        "30b" | "30b-a3b" | "hy-mt3-30b" | "hy-mt3-30b-a3b" => Some(MODEL_PRESET_30B),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub home: PathBuf,
    pub runtime_dir: PathBuf,
    pub models_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        let home = if let Ok(env_home) = std::env::var("SNAPSUB_HOME") {
            let p = PathBuf::from(env_home);
            if !p.as_os_str().is_empty() {
                p
            } else {
                default_home()
            }
        } else {
            default_home()
        };

        let runtime_dir = home.join("runtime");
        let models_dir = home.join("models");
        Self { home, runtime_dir, models_dir }
    }

    pub fn tinyasr_dir(&self) -> PathBuf {
        self.models_dir.join("tinyasr")
    }

    pub fn llm_dir(&self) -> PathBuf {
        self.models_dir.join("llm")
    }

    pub fn vad_path(&self) -> PathBuf {
        self.tinyasr_dir().join("silero_vad.onnx")
    }

    pub fn tinylid_path(&self) -> PathBuf {
        self.tinyasr_dir().join("tinylid.bin")
    }

    #[allow(dead_code)]
    pub fn tzf_path(&self, pack_gz: &str) -> PathBuf {
        self.tinyasr_dir().join(crate::languages::tzf_filename(pack_gz))
    }

    pub fn llm_model_path(&self, preset: ModelPreset) -> PathBuf {
        self.llm_dir().join(preset.filename)
    }

    pub fn find_ffmpeg(&self) -> Option<PathBuf> {
        let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        let candidates = [
            self.runtime_dir.join("ffmpeg").join("bin").join(exe),
            self.runtime_dir.join("ffmpeg").join(exe),
        ];
        find_first_existing(&candidates)
            .or_else(|| find_recursive(&self.runtime_dir.join("ffmpeg"), exe, 3))
            .or_else(|| find_in_path(exe))
    }

    pub fn find_mpv(&self) -> Option<PathBuf> {
        let exe = if cfg!(windows) { "mpv.exe" } else { "mpv" };
        let candidates = [
            self.runtime_dir.join("mpv").join(exe),
            self.runtime_dir.join("mpv").join("mpv").join(exe),
        ];
        find_first_existing(&candidates)
            .or_else(|| find_recursive(&self.runtime_dir.join("mpv"), exe, 3))
            .or_else(|| find_in_path(exe))
    }

    pub fn find_llama_server(&self) -> Option<PathBuf> {
        let exe = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };
        let candidates = [
            self.runtime_dir.join("llama").join(exe),
            self.runtime_dir.join("llama").join("bin").join(exe),
        ];
        find_first_existing(&candidates)
            .or_else(|| find_recursive(&self.runtime_dir.join("llama"), exe, 3))
            .or_else(|| find_in_path(exe))
    }

    pub fn mpv_config_dir(&self) -> PathBuf {
        self.runtime_dir.join("mpv-config")
    }

    pub fn modernz_script_path(&self) -> PathBuf {
        self.mpv_config_dir().join("scripts").join("modernz.lua")
    }

    pub fn modernz_font_path(&self) -> PathBuf {
        self.mpv_config_dir().join("fonts").join("modernz-icons.ttf")
    }

    pub fn modernz_conf_path(&self) -> PathBuf {
        self.mpv_config_dir().join("script-opts").join("modernz.conf")
    }

    pub fn mpv_conf_path(&self) -> PathBuf {
        self.mpv_config_dir().join("mpv.conf")
    }
}

fn default_home() -> PathBuf {
    // 1. Portable mode next to executable if runtime/ or models/ already exists.
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        if dir.join(".portable").exists() || dir.join("runtime").exists() || dir.join("models").exists() {
            return dir.to_path_buf();
        }
        // macOS .app bundle: check next to SnapSubPlayer.app for .portable / runtime / models.
        if let Some(bundle_parent) = resolve_app_bundle_parent(dir)
            && (bundle_parent.join(".portable").exists()
                || bundle_parent.join("runtime").exists()
                || bundle_parent.join("models").exists())
        {
            return bundle_parent;
        }
        // Check repo/workspace root when running from target/release or target/debug.
        if let Some(target_dir) = dir.parent()
            && target_dir.file_name().is_some_and(|n| n == "target")
            && let Some(repo_root) = target_dir.parent()
        {
            return repo_root.to_path_buf();
        }
    }

    // 2. Current working directory if it looks like the project root.
    if let Ok(cwd) = std::env::current_dir()
        && (cwd.join("Cargo.toml").exists() || cwd.join("runtime").exists() || cwd.join("models").exists())
    {
        return cwd;
    }

    // 3. OS local data directory fallback.
    BaseDirs::new()
        .map(|b| b.data_local_dir().join("SnapSubPlayer"))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn find_first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_file()).cloned()
}

fn find_recursive(root: &Path, filename: &str, max_depth: usize) -> Option<PathBuf> {
    if max_depth == 0 || !root.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(root).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path.file_name().is_some_and(|n| n.eq_ignore_ascii_case(filename))
        {
            return Some(path);
        }
        if path.is_dir() {
            subdirs.push(path);
        }
    }
    for subdir in subdirs {
        if let Some(found) = find_recursive(&subdir, filename, max_depth - 1) {
            return Some(found);
        }
    }
    None
}

fn resolve_app_bundle_parent(exe_dir: &Path) -> Option<PathBuf> {
    if exe_dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("MacOS"))
        && let Some(contents) = exe_dir.parent()
        && contents
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("Contents"))
        && let Some(app_dir) = contents.parent()
        && app_dir
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("app"))
    {
        return app_dir.parent().map(Path::to_path_buf);
    }
    None
}

fn find_in_path(exe_name: &str) -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"] {
            let candidate = Path::new(dir).join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn default_asr_threads() -> usize {
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    (cpus / 2).clamp(2, 6)
}

/// Detect recommended Hy-MT3 model preset based on GPU VRAM (Windows/Linux) or Unified Memory (macOS).
pub fn detect_recommended_preset() -> ModelPreset {
    if let Some(vram_mib) = detect_nvidia_vram_mib() {
        return if vram_mib >= 20_000 {
            MODEL_PRESET_7B
        } else if vram_mib >= 7_000 {
            MODEL_PRESET_7B
        } else {
            MODEL_PRESET_1_8B
        };
    }

    #[cfg(target_os = "macos")]
    if let Some(ram_mib) = detect_macos_ram_mib() {
        return if ram_mib >= 14_000 {
            MODEL_PRESET_7B
        } else {
            MODEL_PRESET_1_8B
        };
    }

    MODEL_PRESET_1_8B
}

pub fn detect_nvidia_vram_mib() -> Option<u64> {
    let output = Command::new("nvidia-smi")
        .args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .next()?
        .trim()
        .parse::<u64>()
        .ok()
}

pub fn detect_hardware_memory_label() -> Option<String> {
    if let Some(vram) = detect_nvidia_vram_mib() {
        return Some(format!("VRAM {vram} MiB"));
    }
    #[cfg(target_os = "macos")]
    if let Some(ram_mib) = detect_macos_ram_mib() {
        let gib = (ram_mib as f64 / 1024.0).round() as u64;
        return Some(format!("RAM {gib} GiB · Metal"));
    }
    None
}

#[cfg(target_os = "macos")]
pub fn detect_macos_ram_mib() -> Option<u64> {
    let output = Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let bytes = String::from_utf8_lossy(&output.stdout).trim().parse::<u64>().ok()?;
    Some(bytes / (1024 * 1024))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_json_roundtrip_and_style_cycle() {
        let mut s = UserSettings::default();
        s.lang = "ja".into();
        s.bilingual = true;
        s.font_size = 42;
        s.style = KoreanStyle::Polite.next();
        assert_eq!(s.style, KoreanStyle::Banmal);
        assert_eq!(s.style.next(), KoreanStyle::StrictBanmal);
        assert_eq!(s.style.next().next(), KoreanStyle::Polite);

        let json = serde_json::to_string(&s).unwrap();
        let back: UserSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.lang, "ja");
        assert!(back.bilingual);
        assert_eq!(back.font_size, 42);
        assert_eq!(back.style, KoreanStyle::Banmal);
        assert!(!back.use_external_api);
        assert_eq!(back.api_url, "http://127.0.0.1:8080");

        // Legacy settings JSON without new fields still deserializes cleanly
        let legacy: UserSettings = serde_json::from_str(r#"{"lang":"ja","target":"ko"}"#).unwrap();
        assert!(!legacy.use_external_api);
        assert_eq!(legacy.api_url, "http://127.0.0.1:8080");
        assert!(legacy.api_model.is_empty());
        assert!(legacy.api_key.is_empty());
    }

    #[test]
    fn find_ffmpeg_finds_nested_archive_binary() {
        let unique = format!(
            "snapsub_ffmpeg_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        let nested_bin = root
            .join("runtime")
            .join("ffmpeg")
            .join("ffmpeg-9.1-essentials_build")
            .join("bin");
        std::fs::create_dir_all(&nested_bin).unwrap();
        let expected = nested_bin.join(exe);
        std::fs::write(&expected, b"stub").unwrap();

        let paths = AppPaths {
            home: root.clone(),
            runtime_dir: root.join("runtime"),
            models_dir: root.join("models"),
        };
        let found = paths.find_ffmpeg();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn resolves_macos_app_bundle_parent_directory() {
        let bundle_macos = Path::new("/Applications/Tools/SnapSubPlayer.app/Contents/MacOS");
        assert_eq!(
            resolve_app_bundle_parent(bundle_macos),
            Some(PathBuf::from("/Applications/Tools"))
        );

        let normal_dir = Path::new("/opt/SnapSubPlayer/bin");
        assert_eq!(resolve_app_bundle_parent(normal_dir), None);
    }
}
