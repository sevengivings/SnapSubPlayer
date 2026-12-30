use std::collections::VecDeque;
use std::net::TcpListener;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};

pub use snapsub_core::translator::*;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
