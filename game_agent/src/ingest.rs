use anyhow::{Context, Result, anyhow};
use std::{env, process::Stdio};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::oneshot,
    time::{Duration, timeout},
};

pub async fn ingest(game_name: &str, mut stop: oneshot::Receiver<()>) -> Result<()> {
    let default_input = if game_name.eq_ignore_ascii_case("desktop") {
        "desktop".to_string()
    } else {
        format!("title={game_name}")
    };
    let video_input = env::var("GAME_CAPTURE_INPUT").unwrap_or(default_input);

    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "warning",
            "-f",
            "gdigrab",
            "-framerate",
            "60",
            "-i",
            &video_input,
            "-vf",
            "scale=1280:720",
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "60",
            "-bf",
            "0",
            "-f",
            "h264",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .context("Could not start FFmpeg. Make sure ffmpeg.exe is installed and on PATH.")?;

    let mut stdout = child
        .stdout
        .take()
        .context("Could not access FFmpeg output")?;

    println!("Starting capture for game '{game_name}' from input '{video_input}'.");

    let mut buffer = [0u8; 16 * 1024];
    let mut bytes_read = 0u64;
    let mut stopping = false;

    loop {
        tokio::select! {
        _ = &mut stop => {
            stopping = true;
            break;
        }
        read_result = stdout.read(&mut buffer) => {
            match read_result {
                Ok(0) => break,
                Ok(count) => {
                    bytes_read += count as u64;
                }
                Err(error) => return Err(error).context("Failed reading encoded video from FFmpeg"),
                }
            }
        }
    }

    if stopping {
        println!("Stopping capture for '{game_name}' after reading {bytes_read} encoded bytes.");
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(b"q\n")
                .await
                .context("Failed to stop FFmpeg gracefully")?;
        }

        let wait_result = timeout(Duration::from_secs(10), async {
            loop {
                match stdout.read(&mut buffer).await {
                    Ok(0) => break,
                    Ok(count) => bytes_read += count as u64,
                    Err(error) => return Err(error),
                }
            }

            child.wait().await
        })
        .await;

        match wait_result {
            Ok(Ok(status)) if status.success() => Ok(()),
            Ok(Ok(status)) => Err(anyhow!("FFmpeg exited with status {status}")),
            Ok(Err(error)) => Err(error).context("Failed while waiting for FFmpeg to stop"),
            Err(_) => {
                child.kill().await.context("Failed to terminate FFmpeg")?;
                let _ = child.wait().await;
                Err(anyhow!("FFmpeg did not stop within 10 seconds"))
            }
        }
    } else {
        let status = child
            .wait()
            .await
            .context("Failed while waiting for FFmpeg")?;
        if status.success() {
            Ok(())
        } else {
            Err(anyhow!(
                "FFmpeg exited with status {status} after reading {bytes_read} encoded bytes"
            ))
        }
    }
}
