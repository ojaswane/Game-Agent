use anyhow::{Context, Result, anyhow};
use std::{env, process::Stdio};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::oneshot,
    time::{Duration, timeout},
};

use crate::gamedata::GameData;

pub async fn ingest(game: GameData, mut stop: oneshot::Receiver<()>) -> Result<()> {
    let default_input = format!("title={}", game.window_title);
    let video_input = env::var("GAME_CAPTURE_INPUT").unwrap_or(default_input);

    let game_directory = game
        .executable_path
        .parent()
        .context("Configured game executable has no parent directory")?;
    let mut game_process = Command::new(&game.executable_path)
        .current_dir(game_directory)
        .kill_on_drop(true)
        .spawn()
        .with_context(|| {
            format!(
                "Could not launch {} at {}",
                game.name,
                game.executable_path.display()
            )
        })?;

    println!(
        "Launched {} ({}) for session capture.",
        game.name,
        game.executable_path.display()
    );

    let ffmpeg_result = Command::new("ffmpeg")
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
        .spawn();
    let mut child = match ffmpeg_result {
        Ok(child) => child,
        Err(error) => {
            let error = anyhow::Error::new(error)
                .context("Could not start FFmpeg. Make sure ffmpeg.exe is installed and on PATH.");
            eprintln!(
                "Video capture is unavailable, but {} will stay open until the session is stopped: {error:#}",
                game.name
            );
            let _ = stop.await;
            stop_game(&mut game_process).await;
            return Err(error);
        }
    };

    let mut stdout = child
        .stdout
        .take()
        .context("Could not access FFmpeg output")?;

    println!(
        "Capturing game '{}' (id: {}) from window input '{}'.",
        game.name, game.id, video_input
    );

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
        println!(
            "Stopping capture for '{}' after reading {bytes_read} encoded bytes.",
            game.name
        );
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
            Ok(Ok(status)) if status.success() => {
                stop_game(&mut game_process).await;
                Ok(())
            }
            Ok(Ok(status)) => {
                stop_game(&mut game_process).await;
                Err(anyhow!("FFmpeg exited with status {status}"))
            }
            Ok(Err(error)) => {
                stop_game(&mut game_process).await;
                Err(error).context("Failed while waiting for FFmpeg to stop")
            }
            Err(_) => {
                child.kill().await.context("Failed to terminate FFmpeg")?;
                let _ = child.wait().await;
                stop_game(&mut game_process).await;
                Err(anyhow!("FFmpeg did not stop within 10 seconds"))
            }
        }
    } else {
        let status = child
            .wait()
            .await
            .context("Failed while waiting for FFmpeg")?;
        stop_game(&mut game_process).await;
        if status.success() {
            Ok(())
        } else {
            Err(anyhow!(
                "FFmpeg exited with status {status} after reading {bytes_read} encoded bytes"
            ))
        }
    }
}

async fn stop_game(game_process: &mut tokio::process::Child) {
    if game_process.try_wait().ok().flatten().is_none() {
        if let Err(error) = game_process.kill().await {
            eprintln!("Could not stop launched game process: {error}");
        }
    }
}
