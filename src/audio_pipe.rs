use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Result};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout, Command};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const SAMPLE_RATE: u32 = 16_000;

pub struct AudioPipe {
    child: Child,
    stdout: ChildStdout,
    carry: Vec<u8>,
}

impl AudioPipe {
    /// Spawn ffmpeg decoding audio starting at `start_s` as 16 kHz mono f32le PCM on stdout.
    /// Uses hybrid seek for positions > 10s so seeking is both fast and sample-accurate.
    pub fn spawn(ffmpeg_path: &Path, media_path: &Path, start_s: f64) -> Result<Self> {
        let mut cmd = Command::new(ffmpeg_path);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if start_s > 10.0 {
            let coarse = (start_s - 6.0).max(0.0);
            cmd.arg("-ss")
                .arg(format!("{coarse:.3}"))
                .arg("-i")
                .arg(media_path)
                .arg("-ss")
                .arg("6.000");
        } else {
            cmd.arg("-i").arg(media_path);
            if start_s > 0.01 {
                cmd.arg("-ss").arg(format!("{start_s:.3}"));
            }
        }
        cmd.args(["-vn", "-ac", "1", "-ar", "16000", "-f", "f32le", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .kill_on_drop(true);

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn ffmpeg at {}", ffmpeg_path.display()))?;
        let stdout = child.stdout.take().context("ffmpeg stdout not piped")?;
        Ok(Self { child, stdout, carry: Vec::with_capacity(4) })
    }

    /// Read up to `max_samples` mono f32 samples. Returns an empty Vec on EOF.
    pub async fn read_samples(&mut self, max_samples: usize) -> Result<Vec<f32>> {
        let byte_len = max_samples * 4;
        let mut buf = vec![0u8; byte_len];
        let mut filled = self.carry.len().min(byte_len);
        if filled > 0 {
            buf[..filled].copy_from_slice(&self.carry[..filled]);
            self.carry.drain(..filled);
        }

        while filled < byte_len {
            let n = self
                .stdout
                .read(&mut buf[filled..])
                .await
                .context("failed to read PCM from ffmpeg pipe")?;
            if n == 0 {
                break;
            }
            filled += n;
        }

        let aligned = filled - (filled % 4);
        if filled > aligned {
            self.carry.extend_from_slice(&buf[aligned..filled]);
        }

        let mut samples = Vec::with_capacity(aligned / 4);
        for chunk in buf[..aligned].chunks_exact(4) {
            samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        Ok(samples)
    }

    pub async fn kill(&mut self) {
        let _ = self.child.kill().await;
    }
}

/// Extract a short PCM window for spoken language detection (`tinylid`).
pub async fn extract_sample_pcm(
    ffmpeg_path: &Path,
    media_path: &Path,
    start_s: f64,
    duration_s: f64,
) -> Result<Vec<f32>> {
    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if start_s > 0.01 {
        cmd.arg("-ss").arg(format!("{start_s:.3}"));
    }
    cmd.arg("-i")
        .arg(media_path)
        .arg("-t")
        .arg(format!("{duration_s:.3}"))
        .args(["-vn", "-ac", "1", "-ar", "16000", "-f", "f32le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .kill_on_drop(true);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .await
        .with_context(|| format!("failed to extract sample PCM via {}", ffmpeg_path.display()))?;

    let aligned = output.stdout.len() - (output.stdout.len() % 4);
    let mut samples = Vec::with_capacity(aligned / 4);
    for chunk in output.stdout[..aligned].chunks_exact(4) {
        samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(samples)
}
