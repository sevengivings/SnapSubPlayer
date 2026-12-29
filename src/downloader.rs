use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use serde::Deserialize;

use crate::config::{AppPaths, ModelPreset, detect_recommended_preset, resolve_model_preset};
use crate::languages::{normalize_lang_code, pack_for_lang, tzf_filename};

pub type ProgressCallback = Arc<dyn Fn(&str, f32) + Send + Sync>;

const TINYASR_HF_BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models";
const MODERNZ_LUA_URL: &str = "https://github.com/Samillion/ModernZ/releases/download/v0.3.3/modernz.lua";
const MODERNZ_FONT_URL: &str = "https://github.com/Samillion/ModernZ/releases/download/v0.3.3/modernz-icons.ttf";
const DEFAULT_MPV_CONF: &str = "watch-later-options-remove=sub-pos\n";
const DEFAULT_MODERNZ_CONF: &str = "\
icon_theme=fluent
visibility=auto
hidetimeout=1500
fadeduration=200
deadzonesize=0.55
deadzone_hide=timeout
keep_with_cursor=yes
osc_on_seek=yes
osc_on_start=both
window_top_bar=auto
show_title=yes
show_window_title=no
timems=no
seekbarfg_color=#3378D6
seekbarbg_color=#5A6578
seekbar_cache_color=#8AA6C8
hover_effect_color=#5AA0FF
seekbar_height=medium
";

fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("SnapSubPlayer/0.1")
        .connect_timeout(std::time::Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .context("failed to construct HTTP client")
}

pub async fn download_file_atomic(url: &str, dest: &Path, label: &str) -> Result<()> {
    download_file_atomic_with_progress(url, dest, label, None).await
}

pub async fn download_file_atomic_with_progress(
    url: &str,
    dest: &Path,
    label: &str,
    progress: Option<&ProgressCallback>,
) -> Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }

    let part_path = dest.with_extension(format!(
        "{}.part",
        dest.extension().and_then(|e| e.to_str()).unwrap_or("bin")
    ));

    const MAX_ATTEMPTS: usize = 3;
    let client = http_client()?;
    println!("Downloading {label}...");
    if let Some(cb) = progress {
        cb(&format!("{label} 다운로드 시작..."), 0.0);
    }

    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 1..=MAX_ATTEMPTS {
        let _ = std::fs::remove_file(&part_path);
        let attempt_res: Result<()> = async {
            let resp = client
                .get(url)
                .send()
                .await
                .with_context(|| format!("failed to request {url}"))?;
            if !resp.status().is_success() {
                bail!("download failed ({}) for {url}", resp.status());
            }

            let total = resp.content_length();
            let mut file = std::fs::File::create(&part_path)
                .with_context(|| format!("failed to create temp file {}", part_path.display()))?;
            let mut stream = resp.bytes_stream();
            let mut downloaded: u64 = 0;
            let mut last_print = Instant::now();

            while let Some(chunk) = stream.next().await {
                let bytes = chunk.with_context(|| format!("error reading stream for {url}"))?;
                file.write_all(&bytes)
                    .with_context(|| format!("failed to write {}", part_path.display()))?;
                downloaded += bytes.len() as u64;

                if last_print.elapsed().as_millis() >= 250 {
                    print_progress(label, downloaded, total);
                    if let Some(cb) = progress {
                        let frac = total
                            .filter(|&t| t > 0)
                            .map_or(0.0, |t| (downloaded as f32 / t as f32).clamp(0.0, 1.0));
                        let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
                        if let Some(t) = total {
                            let t_mb = t as f64 / (1024.0 * 1024.0);
                            cb(&format!("{label}: {dl_mb:.1} / {t_mb:.1} MiB"), frac);
                        } else {
                            cb(&format!("{label}: {dl_mb:.1} MiB"), 0.0);
                        }
                    }
                    last_print = Instant::now();
                }
            }
            file.flush()?;
            drop(file);
            print_progress(label, downloaded, total);
            println!();
            Ok(())
        }
        .await;

        match attempt_res {
            Ok(()) => {
                if let Some(cb) = progress {
                    cb(&format!("{label} 완료"), 1.0);
                }
                std::fs::rename(&part_path, dest)
                    .with_context(|| format!("failed to finalize {}", dest.display()))?;
                return Ok(());
            }
            Err(err) => {
                let _ = std::fs::remove_file(&part_path);
                if attempt < MAX_ATTEMPTS {
                    eprintln!(
                        "Download attempt {attempt}/{MAX_ATTEMPTS} failed for {label}: {err:#}; retrying..."
                    );
                    if let Some(cb) = progress {
                        cb(
                            &format!("{label} 재시도 중 ({}/{MAX_ATTEMPTS})...", attempt + 1),
                            0.0,
                        );
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(attempt as u64)).await;
                }
                last_err = Some(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("download failed for {url}")))
}

fn print_progress(label: &str, downloaded: u64, total: Option<u64>) {
    let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
    if let Some(t) = total {
        let t_mb = t as f64 / (1024.0 * 1024.0);
        let pct = if t > 0 { downloaded as f64 * 100.0 / t as f64 } else { 0.0 };
        print!("\r  {label}: {dl_mb:.1} / {t_mb:.1} MiB ({pct:.0}%)   ");
    } else {
        print!("\r  {label}: {dl_mb:.1} MiB   ");
    }
    let _ = io::stdout().flush();
}

async fn ensure_gzipped_model(
    dest: &Path,
    gz_name: &str,
    label: &str,
    progress: Option<&ProgressCallback>,
) -> Result<PathBuf> {
    if dest.is_file() {
        return Ok(dest.to_path_buf());
    }
    let url = format!("{TINYASR_HF_BASE}/{gz_name}");
    let gz_path = dest.with_file_name(gz_name);
    download_file_atomic_with_progress(&url, &gz_path, label, progress).await?;

    let part_out = dest.with_extension("tzf.part");
    let gz_file = std::fs::File::open(&gz_path)
        .with_context(|| format!("failed to open {}", gz_path.display()))?;
    let mut decoder = GzDecoder::new(gz_file);
    let mut out_file = std::fs::File::create(&part_out)
        .with_context(|| format!("failed to create {}", part_out.display()))?;
    io::copy(&mut decoder, &mut out_file)
        .with_context(|| format!("failed to decompress {}", gz_path.display()))?;
    out_file.flush()?;
    drop(out_file);

    std::fs::rename(&part_out, dest)
        .with_context(|| format!("failed to move {} to {}", part_out.display(), dest.display()))?;
    let _ = std::fs::remove_file(&gz_path);
    Ok(dest.to_path_buf())
}

pub async fn ensure_silero_vad(paths: &AppPaths) -> Result<PathBuf> {
    ensure_silero_vad_with_progress(paths, None).await
}

pub async fn ensure_silero_vad_with_progress(paths: &AppPaths, progress: Option<&ProgressCallback>) -> Result<PathBuf> {
    let dest = paths.vad_path();
    ensure_gzipped_model(&dest, "silero_vad.onnx.gz", "Silero VAD", progress).await
}

pub async fn ensure_tinylid(paths: &AppPaths) -> Result<PathBuf> {
    ensure_tinylid_with_progress(paths, None).await
}

pub async fn ensure_tinylid_with_progress(paths: &AppPaths, progress: Option<&ProgressCallback>) -> Result<PathBuf> {
    let dest = paths.tinylid_path();
    ensure_gzipped_model(&dest, "tinylid.bin.gz", "tinylid (78-lang LID)", progress).await
}

pub async fn ensure_tinyasr_pack(paths: &AppPaths, pack_gz: &str) -> Result<PathBuf> {
    ensure_tinyasr_pack_with_progress(paths, pack_gz, None).await
}

pub async fn ensure_tinyasr_pack_with_progress(
    paths: &AppPaths,
    pack_gz: &str,
    progress: Option<&ProgressCallback>,
) -> Result<PathBuf> {
    let dest = paths.tinyasr_dir().join(tzf_filename(pack_gz));
    ensure_gzipped_model(&dest, pack_gz, pack_gz, progress).await
}

pub async fn ensure_translation_model(paths: &AppPaths, preset: ModelPreset) -> Result<PathBuf> {
    ensure_translation_model_with_progress(paths, preset, None).await
}

pub async fn ensure_translation_model_with_progress(
    paths: &AppPaths,
    preset: ModelPreset,
    progress: Option<&ProgressCallback>,
) -> Result<PathBuf> {
    let dest = paths.llm_model_path(preset);
    if dest.is_file() {
        return Ok(dest);
    }
    let url = format!("https://huggingface.co/{}/resolve/main/{}", preset.hf_repo, preset.filename);
    download_file_atomic_with_progress(&url, &dest, preset.filename, progress).await?;
    Ok(dest)
}

pub async fn ensure_modernz_osc(paths: &AppPaths) -> Result<PathBuf> {
    ensure_modernz_osc_with_progress(paths, None).await
}

pub async fn ensure_modernz_osc_with_progress(
    paths: &AppPaths,
    progress: Option<&ProgressCallback>,
) -> Result<PathBuf> {
    let script_path = paths.modernz_script_path();
    if !script_path.is_file() {
        download_file_atomic_with_progress(MODERNZ_LUA_URL, &script_path, "ModernZ OSC (modernz.lua)", progress).await?;
    }

    let font_path = paths.modernz_font_path();
    if !font_path.is_file() {
        download_file_atomic_with_progress(MODERNZ_FONT_URL, &font_path, "ModernZ Icons (modernz-icons.ttf)", progress).await?;
    }

    let conf_path = paths.modernz_conf_path();
    if !conf_path.is_file() {
        if let Some(parent) = conf_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
        std::fs::write(&conf_path, DEFAULT_MODERNZ_CONF)
            .with_context(|| format!("failed to write {}", conf_path.display()))?;
    }

    let mpv_conf_path = paths.mpv_conf_path();
    if !mpv_conf_path.is_file() {
        if let Some(parent) = mpv_conf_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
        std::fs::write(&mpv_conf_path, DEFAULT_MPV_CONF)
            .with_context(|| format!("failed to write {}", mpv_conf_path.display()))?;
    }

    Ok(paths.mpv_config_dir())
}

pub async fn ensure_all_setup(
    paths: &AppPaths,
    lang: &str,
    model_spec: Option<&str>,
    skip_llm: bool,
    progress: Option<ProgressCallback>,
) -> Result<()> {
    let p_ref = progress.as_ref();
    ensure_platform_runtimes_with_progress(paths, p_ref).await?;
    if let Err(err) = ensure_modernz_osc_with_progress(paths, p_ref).await {
        eprintln!("WARNING: ModernZ OSC download failed (falling back to default mpv OSC): {err:#}");
    }

    ensure_silero_vad_with_progress(paths, p_ref).await?;
    ensure_tinylid_with_progress(paths, p_ref).await?;

    if !lang.eq_ignore_ascii_case("auto") {
        let norm_lang = normalize_lang_code(lang)
            .with_context(|| format!("unsupported language code '{lang}'"))?;
        let pack_gz = pack_for_lang(norm_lang).context("missing pack mapping")?;
        ensure_tinyasr_pack_with_progress(paths, pack_gz, p_ref).await?;
    } else {
        ensure_tinyasr_pack_with_progress(paths, "ja.tzf.gz", p_ref).await?;
    }

    if !skip_llm {
        let preset = match model_spec {
            Some(s) => resolve_model_preset(s)
                .with_context(|| format!("unknown preset '{s}' (use 1.8b, 7b, or 30b)"))?,
            None => detect_recommended_preset(),
        };
        ensure_translation_model_with_progress(paths, preset, p_ref).await?;
    }

    if let Some(cb) = p_ref {
        cb("설치 완료", 1.0);
    }
    Ok(())
}

#[allow(dead_code)]
#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[allow(dead_code)]
#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

#[allow(dead_code)]
fn select_ffmpeg_assets(assets: &[GhAsset]) -> (Option<&GhAsset>, Option<&GhAsset>) {
    let asset_7z = assets
        .iter()
        .find(|a| a.name.contains("essentials_build") && a.name.ends_with(".7z"));
    let asset_zip = assets
        .iter()
        .find(|a| a.name.contains("essentials_build") && a.name.ends_with(".zip"));
    (asset_7z, asset_zip)
}

#[allow(dead_code)]
fn select_llama_macos_asset<'a>(
    releases: &'a [GhRelease],
    arch: &str,
) -> Option<(&'a GhRelease, &'a GhAsset)> {
    let needle = format!("bin-macos-{arch}");
    for rel in releases {
        if let Some(asset) = rel.assets.iter().find(|a| {
            a.name.contains(&needle) && (a.name.ends_with(".tar.gz") || a.name.ends_with(".zip"))
        }) {
            return Some((rel, asset));
        }
    }
    None
}

async fn ensure_platform_runtimes_with_progress(
    paths: &AppPaths,
    progress: Option<&ProgressCallback>,
) -> Result<()> {
    #[cfg(windows)]
    {
        ensure_windows_runtimes_with_progress(paths, progress).await
    }
    #[cfg(target_os = "macos")]
    {
        ensure_macos_runtimes_with_progress(paths, progress).await
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (paths, progress);
        Ok(())
    }
}

#[cfg(windows)]
pub async fn ensure_windows_runtimes(paths: &AppPaths) -> Result<()> {
    ensure_windows_runtimes_with_progress(paths, None).await
}

#[cfg(windows)]
pub async fn ensure_windows_runtimes_with_progress(
    paths: &AppPaths,
    progress: Option<&ProgressCallback>,
) -> Result<()> {
    let client = http_client()?;

    // 1. llama.cpp CUDA 12.4 + cudart
    if paths.find_llama_server().is_none() {
        println!("Resolving latest llama.cpp CUDA 12.4 Windows release...");
        if let Some(cb) = progress {
            cb("llama.cpp CUDA 릴리스 확인 중...", 0.0);
        }
        let releases: Vec<GhRelease> = client
            .get("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10")
            .send()
            .await
            .context("failed to query llama.cpp releases")?
            .error_for_status()
            .context("GitHub API error for llama.cpp releases")?
            .json()
            .await
            .context("failed to parse llama.cpp releases JSON")?;

        let mut selected: Option<(&GhRelease, &GhAsset, &GhAsset)> = None;
        for rel in &releases {
            let llama_asset = rel
                .assets
                .iter()
                .find(|a| a.name.contains("bin-win-cuda-12.4-x64.zip") && !a.name.starts_with("cudart-"));
            let cudart_asset = rel
                .assets
                .iter()
                .find(|a| a.name.contains("cudart-llama-bin-win-cuda-12.4-x64.zip"));
            if let (Some(l), Some(c)) = (llama_asset, cudart_asset) {
                selected = Some((rel, l, c));
                break;
            }
        }

        let (rel, llama_asset, cudart_asset) = selected
            .context("could not find llama.cpp win-cuda-12.4-x64.zip and cudart assets in recent releases")?;
        println!("Selected llama.cpp release: {}", rel.tag_name);

        let llama_dir = paths.runtime_dir.join("llama");
        std::fs::create_dir_all(&llama_dir)?;

        let llama_zip = llama_dir.join(&llama_asset.name);
        let cudart_zip = llama_dir.join(&cudart_asset.name);

        download_file_atomic_with_progress(&llama_asset.browser_download_url, &llama_zip, &llama_asset.name, progress).await?;
        extract_archive(&llama_zip, &llama_dir)?;
        let _ = std::fs::remove_file(&llama_zip);

        download_file_atomic_with_progress(&cudart_asset.browser_download_url, &cudart_zip, &cudart_asset.name, progress).await?;
        extract_archive(&cudart_zip, &llama_dir)?;
        let _ = std::fs::remove_file(&cudart_zip);
    } else {
        println!("llama-server already available: {}", paths.find_llama_server().unwrap().display());
    }

    // 2. mpv Windows build
    if paths.find_mpv().is_none() {
        println!("Resolving latest mpv Windows release...");
        if let Some(cb) = progress {
            cb("mpv 릴리스 확인 중...", 0.0);
        }
        let rel: GhRelease = client
            .get("https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest")
            .send()
            .await
            .context("failed to query mpv-winbuild-cmake latest release")?
            .error_for_status()
            .context("GitHub API error for mpv releases")?
            .json()
            .await
            .context("failed to parse mpv release JSON")?;

        let asset = rel
            .assets
            .iter()
            .find(|a| a.name.starts_with("mpv-x86_64-v3-") && a.name.ends_with(".7z"))
            .or_else(|| {
                rel.assets
                    .iter()
                    .find(|a| a.name.starts_with("mpv-x86_64-") && a.name.ends_with(".7z"))
            })
            .context("could not find mpv-x86_64 .7z asset in latest release")?;

        println!("Selected mpv release: {} ({})", rel.tag_name, asset.name);
        let mpv_dir = paths.runtime_dir.join("mpv");
        std::fs::create_dir_all(&mpv_dir)?;

        let archive = mpv_dir.join(&asset.name);
        download_file_atomic_with_progress(&asset.browser_download_url, &archive, &asset.name, progress).await?;
        extract_archive(&archive, &mpv_dir)?;
        let _ = std::fs::remove_file(&archive);
    } else {
        println!("mpv already available: {}", paths.find_mpv().unwrap().display());
    }

    // 3. ffmpeg Windows build (GyanD/codexffmpeg essentials)
    if paths.find_ffmpeg().is_none() {
        println!("Resolving latest ffmpeg Windows release...");
        if let Some(cb) = progress {
            cb("ffmpeg 릴리스 확인 중...", 0.0);
        }
        let rel: GhRelease = client
            .get("https://api.github.com/repos/GyanD/codexffmpeg/releases/latest")
            .send()
            .await
            .context("failed to query GyanD/codexffmpeg latest release")?
            .error_for_status()
            .context("GitHub API error for ffmpeg releases")?
            .json()
            .await
            .context("failed to parse ffmpeg release JSON")?;

        let (asset_7z, asset_zip) = select_ffmpeg_assets(&rel.assets);
        if asset_7z.is_none() && asset_zip.is_none() {
            bail!("could not find ffmpeg essentials_build .7z or .zip asset in latest GyanD/codexffmpeg release");
        }

        let ffmpeg_dir = paths.runtime_dir.join("ffmpeg");
        std::fs::create_dir_all(&ffmpeg_dir)?;

        if let Some(a7z) = asset_7z {
            println!("Selected ffmpeg release: {} ({})", rel.tag_name, a7z.name);
            let archive_7z = ffmpeg_dir.join(&a7z.name);
            download_file_atomic_with_progress(&a7z.browser_download_url, &archive_7z, &a7z.name, progress).await?;
            let extract_res = extract_archive(&archive_7z, &ffmpeg_dir);
            let _ = std::fs::remove_file(&archive_7z);
            if let Err(err) = extract_res {
                if let Some(azip) = asset_zip {
                    eprintln!("7z extraction failed ({err}); falling back to {}...", azip.name);
                    if let Some(cb) = progress {
                        cb("ffmpeg ZIP으로 대체 다운로드 중...", 0.0);
                    }
                    let archive_zip = ffmpeg_dir.join(&azip.name);
                    download_file_atomic_with_progress(&azip.browser_download_url, &archive_zip, &azip.name, progress).await?;
                    extract_archive(&archive_zip, &ffmpeg_dir)?;
                    let _ = std::fs::remove_file(&archive_zip);
                } else {
                    return Err(err);
                }
            }
        } else if let Some(azip) = asset_zip {
            println!("Selected ffmpeg release: {} ({})", rel.tag_name, azip.name);
            let archive_zip = ffmpeg_dir.join(&azip.name);
            download_file_atomic_with_progress(&azip.browser_download_url, &archive_zip, &azip.name, progress).await?;
            extract_archive(&archive_zip, &ffmpeg_dir)?;
            let _ = std::fs::remove_file(&archive_zip);
        }

        let resolved = paths
            .find_ffmpeg()
            .context("ffmpeg.exe not found after extracting GyanD/codexffmpeg archive")?;
        println!("ffmpeg installed: {}", resolved.display());
    } else {
        println!("ffmpeg already available: {}", paths.find_ffmpeg().unwrap().display());
    }

    Ok(())
}

#[cfg(target_os = "macos")]
pub async fn ensure_macos_runtimes_with_progress(
    paths: &AppPaths,
    progress: Option<&ProgressCallback>,
) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let client = http_client()?;

    // 1. llama.cpp macOS (Metal) prebuilt binary
    if paths.find_llama_server().is_none() {
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        println!("Resolving latest llama.cpp macOS {arch} (Metal) release...");
        if let Some(cb) = progress {
            cb(&format!("llama.cpp macOS ({arch} Metal) 릴리스 확인 중..."), 0.0);
        }
        let releases: Vec<GhRelease> = client
            .get("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10")
            .send()
            .await
            .context("failed to query llama.cpp releases")?
            .error_for_status()
            .context("GitHub API error for llama.cpp releases")?
            .json()
            .await
            .context("failed to parse llama.cpp releases JSON")?;

        let (rel, asset) = select_llama_macos_asset(&releases, arch)
            .with_context(|| format!("could not find llama.cpp bin-macos-{arch} asset in recent releases"))?;
        println!("Selected llama.cpp release: {} ({})", rel.tag_name, asset.name);

        let llama_dir = paths.runtime_dir.join("llama");
        std::fs::create_dir_all(&llama_dir)?;
        let archive = llama_dir.join(&asset.name);
        download_file_atomic_with_progress(&asset.browser_download_url, &archive, &asset.name, progress).await?;
        extract_archive(&archive, &llama_dir)?;
        let _ = std::fs::remove_file(&archive);

        let resolved = paths
            .find_llama_server()
            .context("llama-server not found after extracting llama.cpp archive")?;
        if let Ok(meta) = std::fs::metadata(&resolved) {
            let mut perms = meta.permissions();
            perms.set_mode(perms.mode() | 0o111);
            let _ = std::fs::set_permissions(&resolved, perms);
        }
        println!("llama-server installed: {}", resolved.display());
    } else {
        println!("llama-server already available: {}", paths.find_llama_server().unwrap().display());
    }

    // 2. mpv / ffmpeg via Homebrew when available
    let mut missing: Vec<&str> = Vec::new();
    if paths.find_mpv().is_none() {
        missing.push("mpv");
    }
    if paths.find_ffmpeg().is_none() {
        missing.push("ffmpeg");
    }
    if !missing.is_empty() {
        let joined = missing.join(" ");
        let brew = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
            .or_else(|| {
                std::env::var_os("PATH").and_then(|pv| {
                    std::env::split_paths(&pv)
                        .map(|d| d.join("brew"))
                        .find(|p| p.is_file())
                })
            });

        if let Some(brew_path) = brew {
            println!("Installing {joined} via Homebrew ({})...", brew_path.display());
            if let Some(cb) = progress {
                cb(&format!("Homebrew로 {joined} 설치 중..."), 0.0);
            }
            let status = std::process::Command::new(&brew_path)
                .arg("install")
                .args(&missing)
                .status()
                .with_context(|| format!("failed to invoke brew at {}", brew_path.display()))?;
            if !status.success() || paths.find_mpv().is_none() || paths.find_ffmpeg().is_none() {
                bail!("Homebrew 설치에 실패했습니다. 터미널에서 'brew install {joined}' 실행 후 다시 시도해 주세요.");
            }
        } else {
            bail!("macOS에서 {joined}가 필요합니다. Homebrew 설치 후 'brew install {joined}'를 실행하고 다시 시도해 주세요.");
        }
    } else {
        println!("mpv already available: {}", paths.find_mpv().unwrap().display());
        println!("ffmpeg already available: {}", paths.find_ffmpeg().unwrap().display());
    }

    Ok(())
}

#[cfg(not(windows))]
pub async fn ensure_windows_runtimes(_paths: &AppPaths) -> Result<()> {
    Ok(())
}

#[cfg(not(windows))]
pub async fn ensure_windows_runtimes_with_progress(
    _paths: &AppPaths,
    _progress: Option<&ProgressCallback>,
) -> Result<()> {
    Ok(())
}

fn extract_archive(archive: &Path, dest_dir: &Path) -> Result<()> {
    println!("Extracting {} -> {}...", archive.display(), dest_dir.display());
    let mut cmd = std::process::Command::new("tar");
    cmd.arg("-xf").arg(archive).arg("-C").arg(dest_dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let status = cmd
        .status()
        .with_context(|| format!("failed to invoke tar for {}", archive.display()))?;
    if !status.success() {
        bail!("tar failed ({status}) extracting {}", archive.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_asset(name: &str) -> GhAsset {
        GhAsset {
            name: name.to_string(),
            browser_download_url: format!("https://example.invalid/{name}"),
        }
    }

    #[test]
    fn select_ffmpeg_assets_prefers_essentials_and_ignores_full_builds() {
        let assets = vec![
            mk_asset("ffmpeg-9.1-full_build.7z"),
            mk_asset("ffmpeg-9.1-full_build.zip"),
            mk_asset("ffmpeg-9.1-full_build-shared.7z"),
            mk_asset("ffmpeg-9.1-essentials_build.7z"),
            mk_asset("ffmpeg-9.1-essentials_build.zip"),
        ];
        let (a7z, azip) = select_ffmpeg_assets(&assets);
        assert_eq!(a7z.map(|a| a.name.as_str()), Some("ffmpeg-9.1-essentials_build.7z"));
        assert_eq!(azip.map(|a| a.name.as_str()), Some("ffmpeg-9.1-essentials_build.zip"));

        let zip_only = vec![
            mk_asset("ffmpeg-9.1-full_build.7z"),
            mk_asset("ffmpeg-9.1-essentials_build.zip"),
        ];
        let (a7z, azip) = select_ffmpeg_assets(&zip_only);
        assert!(a7z.is_none());
        assert_eq!(azip.map(|a| a.name.as_str()), Some("ffmpeg-9.1-essentials_build.zip"));
    }

    #[test]
    fn select_llama_macos_asset_matches_arm64_and_x64() {
        let releases = vec![
            GhRelease {
                tag_name: "b13792".to_string(),
                assets: vec![
                    mk_asset("llama-b13792-bin-win-cuda-12.4-x64.zip"),
                    mk_asset("llama-b13792-bin-macos-arm64.tar.gz"),
                    mk_asset("llama-b13792-bin-macos-x64.tar.gz"),
                ],
            },
        ];
        let (rel, arm) = select_llama_macos_asset(&releases, "arm64").unwrap();
        assert_eq!(rel.tag_name, "b13792");
        assert_eq!(arm.name, "llama-b13792-bin-macos-arm64.tar.gz");

        let (_, x64) = select_llama_macos_asset(&releases, "x64").unwrap();
        assert_eq!(x64.name, "llama-b13792-bin-macos-x64.tar.gz");

        assert!(select_llama_macos_asset(&releases, "riscv64").is_none());
    }
}
