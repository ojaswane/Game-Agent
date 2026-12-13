mod config;
mod gamedata;
mod ingest;
mod network;
mod worker;

use config::AgentConfig;
use worker::Worker;

async fn run_capture_cli() -> anyhow::Result<()> {
    let game_name = std::env::var("GAME_CAPTURE_GAME")
        .unwrap_or_else(|_| "RDR2".to_string());
    let game = gamedata::resolve_game(&game_name)?;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let mut capture = tokio::spawn(async move { ingest::ingest(game, stop_rx).await });

    tokio::select! {
        result = &mut capture => {
            result??;
            Ok(())
        }
        signal = tokio::signal::ctrl_c() => {
            signal?;
            let _ = stop_tx.send(());
            capture.await??;
            Ok(())
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    config::AgentConfig::load_local_env()?;

    if std::env::args().nth(1).as_deref() == Some("--capture") {
        return run_capture_cli().await;
    }

    let config = AgentConfig::from_env();

    let worker = Worker::new(config.worker_id.clone(), config.max_sessions);

    println!("CloudRig Agent starting...");
    println!("Worker ID: {}", worker.id);
    println!("Server URL: {}", config.server_url);
    println!("Maximum sessions: {}", worker.max_sessions);

    network::run(config).await?;
    Ok(())
}
