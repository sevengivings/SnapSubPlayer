use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, WriteHalf};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, mpsc};

#[derive(Debug, Clone)]
pub enum MpvEvent {
    TimePos(f64),
    Duration(f64),
    Pause(bool),
    Seek,
    PlaybackRestart,
    ClientMessage(Vec<String>),
    EndFile,
    IpcReply { error: String },
    Disconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayStyle {
    pub font_size: u32,
    pub bilingual: bool,
}

impl Default for OverlayStyle {
    fn default() -> Self {
        Self { font_size: 34, bilingual: false }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayContent {
    Clear,
    Single { text: String, pending: bool },
    Bilingual { original: String, translated: Option<String> },
}

#[cfg(windows)]
type IpcStream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type IpcStream = tokio::net::UnixStream;

pub struct MpvController {
    child: Child,
    writer: Mutex<WriteHalf<IpcStream>>,
    next_req_id: AtomicU64,
    #[allow(dead_code)]
    ipc_addr: String,
}

impl Drop for MpvController {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(&self.ipc_addr);
        }
    }
}

impl MpvController {
    pub async fn spawn(
        mpv_path: &Path,
        media_path: &Path,
        mpv_config_dir: Option<&Path>,
        extra_args: &[String],
    ) -> Result<(Self, mpsc::UnboundedReceiver<MpvEvent>)> {
        let ipc_addr = make_ipc_addr();

        let mut cmd = Command::new(mpv_path);
        cmd.arg(format!("--input-ipc-server={ipc_addr}"))
            .arg("--sid=no")
            .arg("--osd-level=1");
        if let Some(cfg_dir) = mpv_config_dir
            && cfg_dir.join("scripts").join("modernz.lua").is_file()
        {
            if !extra_args.iter().any(|a| a.starts_with("--config-dir")) {
                cmd.arg(format!("--config-dir={}", cfg_dir.display()));
            }
            if !extra_args.iter().any(|a| a.starts_with("--osc")) {
                cmd.arg("--osc=no");
            }
            if !extra_args.iter().any(|a| a.starts_with("--osd-bar")) {
                cmd.arg("--osd-bar=no");
            }
        }
        if !extra_args.iter().any(|a| a.starts_with("--cursor-autohide")) {
            cmd.arg("--cursor-autohide=1500");
        }
        if !extra_args.iter().any(|a| a.starts_with("--keep-open")) {
            cmd.arg("--keep-open=yes");
        }
        for arg in extra_args {
            cmd.arg(arg);
        }
        cmd.arg("--").arg(media_path);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn mpv at {}", mpv_path.display()))?;

        let stream = match connect_ipc_with_retry(&ipc_addr, &mut child).await {
            Ok(s) => s,
            Err(err) => {
                #[cfg(unix)]
                let _ = std::fs::remove_file(&ipc_addr);
                return Err(err);
            }
        };
        let (reader_half, writer_half) = tokio::io::split(stream);
        let (tx, rx) = mpsc::unbounded_channel();

        tokio::spawn(async move {
            let mut lines = BufReader::new(reader_half).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(val) = serde_json::from_str::<Value>(&line) {
                    if let Some(ev) = parse_mpv_message(&val) {
                        let _ = tx.send(ev);
                    }
                }
            }
            let _ = tx.send(MpvEvent::Disconnected);
        });

        let controller = Self {
            child,
            writer: Mutex::new(writer_half),
            next_req_id: AtomicU64::new(10),
            ipc_addr,
        };
        controller.send_raw(&json!({ "command": ["observe_property", 1, "time-pos"], "request_id": 1 })).await?;
        controller.send_raw(&json!({ "command": ["observe_property", 2, "pause"], "request_id": 2 })).await?;
        controller.send_raw(&json!({ "command": ["observe_property", 3, "duration"], "request_id": 8 })).await?;

        let hotkeys = [
            ("Alt+b", "script-message snapsub-toggle-bilingual"),
            ("Alt+s", "script-message snapsub-cycle-style"),
            ("Alt+=", "script-message snapsub-font-up"),
            ("Alt+-", "script-message snapsub-font-down"),
            ("Alt+e", "script-message snapsub-save-srt"),
        ];
        for (i, (key, cmd)) in hotkeys.iter().enumerate() {
            controller
                .send_raw(&json!({ "command": ["keybind", key, cmd], "request_id": 3 + i as u64 }))
                .await?;
        }

        Ok((controller, rx))
    }

    pub async fn send_raw(&self, payload: &Value) -> Result<()> {
        let mut line = serde_json::to_string(payload)?;
        line.push('\n');
        let mut w = self.writer.lock().await;
        w.write_all(line.as_bytes()).await.context("failed to write to mpv IPC")?;
        w.flush().await.context("failed to flush mpv IPC")?;
        Ok(())
    }

    pub async fn set_overlay(&self, content: &OverlayContent, style: OverlayStyle) -> Result<u64> {
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        let payload = build_overlay_command(content, style, req_id);
        self.send_raw(&payload).await?;
        Ok(req_id)
    }

    pub async fn show_osd_text(&self, msg: &str, duration_ms: u32) -> Result<u64> {
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        self.send_raw(&json!({
            "command": ["show-text", msg, duration_ms],
            "request_id": req_id
        }))
        .await?;
        Ok(req_id)
    }

    pub async fn seek_absolute(&self, seconds: f64) -> Result<u64> {
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        self.send_raw(&json!({
            "command": ["seek", seconds.max(0.0), "absolute"],
            "request_id": req_id
        }))
        .await?;
        Ok(req_id)
    }

    #[allow(dead_code)]
    pub async fn wait(&mut self) -> Result<()> {
        let _ = self.child.wait().await;
        Ok(())
    }

    pub async fn kill(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }

    #[allow(dead_code)]
    pub fn try_exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }
}

fn make_ipc_addr() -> String {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\snapsub-{pid}-{nanos}")
    }
    #[cfg(unix)]
    {
        format!("/tmp/snapsub-{pid}-{nanos}.sock")
    }
}

async fn connect_ipc_with_retry(addr: &str, child: &mut Child) -> Result<IpcStream> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(status) = child.try_wait()? {
            bail!("mpv exited before IPC pipe was ready ({status})");
        }

        match try_connect_ipc(addr).await {
            Ok(stream) => return Ok(stream),
            Err(err) => {
                if Instant::now() >= deadline {
                    bail!("timed out connecting to mpv IPC at {addr}: {err}");
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
        }
    }
}

#[cfg(windows)]
async fn try_connect_ipc(addr: &str) -> std::io::Result<IpcStream> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(addr)
}

#[cfg(unix)]
async fn try_connect_ipc(addr: &str) -> std::io::Result<IpcStream> {
    tokio::net::UnixStream::connect(addr).await
}

fn parse_mpv_message(val: &Value) -> Option<MpvEvent> {
    if let Some(event) = val.get("event").and_then(Value::as_str) {
        return match event {
            "property-change" => {
                let name = val.get("name").and_then(Value::as_str)?;
                match name {
                    "time-pos" => val.get("data").and_then(Value::as_f64).map(MpvEvent::TimePos),
                    "duration" => val
                        .get("data")
                        .and_then(Value::as_f64)
                        .filter(|d| *d > 0.0)
                        .map(MpvEvent::Duration),
                    "pause" => val.get("data").and_then(Value::as_bool).map(MpvEvent::Pause),
                    _ => None,
                }
            }
            "seek" => Some(MpvEvent::Seek),
            "playback-restart" => Some(MpvEvent::PlaybackRestart),
            "client-message" => {
                let args = val
                    .get("args")
                    .and_then(Value::as_array)?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect();
                Some(MpvEvent::ClientMessage(args))
            }
            "end-file" => Some(MpvEvent::EndFile),
            _ => None,
        };
    }

    if let Some(error) = val.get("error").and_then(Value::as_str)
        && val.get("request_id").is_some()
    {
        return Some(MpvEvent::IpcReply {
            error: error.to_string(),
        });
    }
    None
}

pub fn build_overlay_command(content: &OverlayContent, style: OverlayStyle, request_id: u64) -> Value {
    match format_ass_overlay(content, style) {
        Some(ass) => json!({
            "command": {
                "name": "osd-overlay",
                "id": 1,
                "format": "ass-events",
                "data": ass,
                "res_x": 1280,
                "res_y": 720
            },
            "request_id": request_id
        }),
        None => json!({
            "command": {
                "name": "osd-overlay",
                "id": 1,
                "format": "none",
                "data": ""
            },
            "request_id": request_id
        }),
    }
}

pub fn format_ass_overlay(content: &OverlayContent, style: OverlayStyle) -> Option<String> {
    let fs = style.font_size.clamp(20, 60);
    match content {
        OverlayContent::Clear => None,
        OverlayContent::Single { text, pending } => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            let wrapped = wrap_subtitle_lines(trimmed, max_chars_for_font(fs));
            let escaped = escape_ass_text(&wrapped);
            let color = if *pending { "&H00C8D8E8" } else { "&H00FFFFFF" };
            let alpha = if *pending { "&H40" } else { "&H00" };
            Some(format!(
                "{{\\an2\\pos(640,680)\\fs{fs}\\b1\\1c{color}\\1a{alpha}\\3c&H00000000\\bord3\\shad1}}{escaped}"
            ))
        }
        OverlayContent::Bilingual { original, translated } => {
            let orig = original.trim();
            let tr = translated.as_deref().map(str::trim).unwrap_or("");
            if orig.is_empty() && tr.is_empty() {
                return None;
            }
            if tr.is_empty() {
                // Pending translation: show original in muted style
                let wrapped = wrap_subtitle_lines(orig, max_chars_for_font(fs));
                let escaped = escape_ass_text(&wrapped);
                return Some(format!(
                    "{{\\an2\\pos(640,680)\\fs{fs}\\b1\\1c&H00C8D8E8\\1a&H40\\3c&H00000000\\bord3\\shad1}}{escaped}"
                ));
            }
            let orig_fs = (fs * 72 / 100).max(16);
            let orig_esc = escape_ass_text(&wrap_subtitle_lines(orig, max_chars_for_font(orig_fs)));
            let tr_esc = escape_ass_text(&wrap_subtitle_lines(tr, max_chars_for_font(fs)));
            Some(format!(
                "{{\\an2\\pos(640,680)\\fs{orig_fs}\\b0\\1c&H00D8DCE0\\1a&H20\\3c&H00000000\\bord2\\shad1}}{orig_esc}\\N{{\\fs{fs}\\b1\\1c&H00FFFFFF\\1a&H00\\3c&H00000000\\bord3\\shad1}}{tr_esc}"
            ))
        }
    }
}

fn max_chars_for_font(font_size: u32) -> usize {
    if font_size >= 44 {
        26
    } else if font_size <= 26 {
        44
    } else {
        34
    }
}

pub fn escape_ass_text(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace('\r', "")
        .replace('\n', "\\N")
}

pub fn wrap_subtitle_lines(text: &str, max_chars: usize) -> String {
    let clean = text.trim();
    if clean.chars().count() <= max_chars || clean.contains('\n') {
        return clean.to_string();
    }
    // Prefer splitting near midpoint at a space or punctuation.
    let chars: Vec<char> = clean.chars().collect();
    let mid = chars.len() / 2;
    let search_start = mid.saturating_sub(12);
    let search_end = (mid + 12).min(chars.len());
    let mut best: Option<usize> = None;
    let mut best_dist = usize::MAX;
    for (i, &ch) in chars[search_start..search_end].iter().enumerate() {
        let idx = search_start + i;
        if matches!(ch, ' ' | ',' | '、' | '。' | '!' | '?' | '！' | '？') {
            let dist = idx.abs_diff(mid);
            if dist < best_dist {
                best_dist = dist;
                best = Some(idx);
            }
        }
    }
    let split = best.unwrap_or(mid);
    let left: String = chars[..split].iter().collect();
    let skip_space = usize::from(chars.get(split) == Some(&' '));
    let right: String = chars[split + skip_space..].iter().collect();
    format!("{}\n{}", left.trim_end(), right.trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_ass_and_builds_overlay_json() {
        assert_eq!(escape_ass_text("a{b}\\c\nd"), "a\\{b\\}\\\\c\\Nd");

        let style = OverlayStyle { font_size: 38, bilingual: false };
        let cmd = build_overlay_command(
            &OverlayContent::Single { text: "안녕하세요".into(), pending: false },
            style,
            42,
        );
        assert_eq!(cmd["command"]["name"], "osd-overlay");
        assert_eq!(cmd["command"]["format"], "ass-events");
        assert_eq!(cmd["request_id"], 42);
        let data = cmd["command"]["data"].as_str().unwrap();
        assert!(data.contains("\\fs38"));
        assert!(data.contains("안녕하세요"));

        let clear = build_overlay_command(&OverlayContent::Clear, style, 43);
        assert_eq!(clear["command"]["format"], "none");
    }

    #[test]
    fn builds_bilingual_overlay_and_parses_client_message() {
        let style = OverlayStyle { font_size: 40, bilingual: true };
        let ass = format_ass_overlay(
            &OverlayContent::Bilingual {
                original: "こんにちは".into(),
                translated: Some("안녕하세요".into()),
            },
            style,
        )
        .unwrap();
        assert!(ass.contains("\\fs28"));
        assert!(ass.contains("\\fs40"));
        assert!(ass.contains("\\N"));
        assert!(ass.contains("こんにちは"));
        assert!(ass.contains("안녕하세요"));

        let msg = json!({"event": "client-message", "args": ["snapsub-toggle-bilingual"]});
        match parse_mpv_message(&msg) {
            Some(MpvEvent::ClientMessage(args)) => assert_eq!(args, vec!["snapsub-toggle-bilingual"]),
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn wraps_long_subtitle_near_middle() {
        let s = "이것은 상당히 긴 한국어 자막 문장이며 화면 폭에 맞게 두 줄로 나뉘어야 합니다.";
        let wrapped = wrap_subtitle_lines(s, 30);
        assert!(wrapped.contains('\n'));
    }
}
