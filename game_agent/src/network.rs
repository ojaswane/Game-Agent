use anyhow::{Result, anyhow};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use tokio::{
    sync::oneshot,
    task::JoinHandle,
    time::{Duration, interval, sleep, timeout},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};
use url::Url;

use crate::config::AgentConfig;

#[derive(Debug, Serialize)]
struct RegisterWorkerRequest {
    id: String,
    max_sessions: usize,
}

#[derive(Debug, Serialize)]
struct HeartbeatRequest {
    active_sessions: usize,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ControlMessage {
    #[serde(alias = "REGISTERED")]
    Registered,
    #[serde(alias = "START_SESSION")]
    StartSession {
        session_id: String,
        #[serde(default)]
        game_id: Option<String>,
        #[serde(default)]
        game_name: Option<String>,
        #[serde(default)]
        client_request: Option<Value>,
        #[serde(default)]
        request: Option<Value>,
    },
    #[serde(alias = "STOP_SESSION")]
    StopSession { session_id: String },
    #[serde(alias = "ERROR")]
    Error { message: String },
}

#[derive(Debug, Deserialize)]
struct SessionRequest {
    id: String,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    client_ip: Option<String>,
    #[serde(default)]
    game_name: Option<String>,
    #[serde(default)]
    worker_id: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    stream_url: Option<Value>,
    #[serde(default)]
    created_at: Option<Value>,
    #[serde(default)]
    updated_at: Option<Value>,
    #[serde(default)]
    failure_reason: Option<Value>,
}

enum SessionAction {
    Start {
        session_id: String,
        game_name: String,
    },
    Stop {
        session_id: String,
    },
}

fn log_control_message(raw: &str) -> Option<SessionAction> {
    let value: Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("Control message is not valid JSON ({error}); payload={raw}");
            return None;
        }
    };

    if value.get("type").is_none() {
        match serde_json::from_value::<SessionRequest>(value) {
            Ok(session) => {
                let session_id = session.id;
                let game_name = session.game_name;
                let client_ip = session.client_ip;
                let status = session.status;

                println!(
                    "Client session request received: session_id={}, client_id={}, \
                     client_ip={}, game_name={}, worker_id={}, status={}, stream_url={}, \
                     created_at={}, updated_at={}, failure_reason={}",
                    session_id,
                    session.client_id.as_deref().unwrap_or("not provided"),
                    client_ip.as_deref().unwrap_or("not provided"),
                    game_name.as_deref().unwrap_or("not provided"),
                    session.worker_id.as_deref().unwrap_or("not provided"),
                    status.as_deref().unwrap_or("not provided"),
                    session
                        .stream_url
                        .as_ref()
                        .map(Value::to_string)
                        .as_deref()
                        .unwrap_or("null"),
                    session
                        .created_at
                        .as_ref()
                        .map(Value::to_string)
                        .as_deref()
                        .unwrap_or("not provided"),
                    session
                        .updated_at
                        .as_ref()
                        .map(Value::to_string)
                        .as_deref()
                        .unwrap_or("not provided"),
                    session
                        .failure_reason
                        .as_ref()
                        .map(Value::to_string)
                        .as_deref()
                        .unwrap_or("null"),
                );

                if status.as_deref() == Some("starting") {
                    if let Some(game_name) = game_name.filter(|name| !name.trim().is_empty()) {
                        return Some(SessionAction::Start {
                            session_id,
                            game_name,
                        });
                    }

                    eprintln!(
                        "Session {session_id} is starting but has no game_name; capture not started."
                    );
                }
            }
            Err(error) => {
                eprintln!("Could not parse session request ({error}); payload={raw}");
            }
        }
        return None;
    }

    match serde_json::from_value::<ControlMessage>(value) {
        Ok(ControlMessage::Registered) => {
            println!("Control plane confirmed worker registration.");
            None
        }
        Ok(ControlMessage::StartSession {
            session_id,
            game_id,
            game_name,
            client_request,
            request,
        }) => {
            let game_name = game_name.or(game_id);
            println!(
                "START_SESSION received: session_id={session_id}, game_name={}, client_request={}",
                game_name.as_deref().unwrap_or("not provided"),
                client_request
                    .as_ref()
                    .or(request.as_ref())
                    .map(Value::to_string)
                    .as_deref()
                    .unwrap_or("not provided")
            );
            match game_name.filter(|name| !name.trim().is_empty()) {
                Some(game_name) => Some(SessionAction::Start {
                    session_id,
                    game_name,
                }),
                None => {
                    eprintln!(
                        "START_SESSION {session_id} did not include a game name; capture not started."
                    );
                    None
                }
            }
        }
        Ok(ControlMessage::StopSession { session_id }) => {
            println!("STOP_SESSION received: session_id={session_id}");
            Some(SessionAction::Stop { session_id })
        }
        Ok(ControlMessage::Error { message }) => {
            eprintln!("Control plane error: {message}");
            None
        }
        Err(error) => {
            eprintln!("Could not parse control message ({error}); payload={raw}");
            None
        }
    }
}

fn worker_endpoint(server_url: &str, path: &[&str]) -> Result<String> {
    let mut endpoint = Url::parse(server_url)?;
    match endpoint.scheme() {
        "http" | "https" => {}
        "ws" => endpoint
            .set_scheme("http")
            .map_err(|_| anyhow!("Invalid worker server URL"))?,
        "wss" => endpoint
            .set_scheme("https")
            .map_err(|_| anyhow!("Invalid worker server URL"))?,
        scheme => return Err(anyhow!("Unsupported server URL scheme: {scheme}")),
    }

    endpoint.set_query(None);
    endpoint.set_fragment(None);
    endpoint
        .path_segments_mut()
        .map_err(|_| anyhow!("Worker server URL cannot contain path segments"))?
        .pop_if_empty()
        .extend(path.iter().copied());

    Ok(endpoint.into())
}

fn worker_websocket_endpoint(server_url: &str, worker_id: &str) -> Result<String> {
    let mut endpoint = Url::parse(server_url)?;
    match endpoint.scheme() {
        "http" => endpoint
            .set_scheme("ws")
            .map_err(|_| anyhow!("Invalid worker server URL"))?,
        "https" => endpoint
            .set_scheme("wss")
            .map_err(|_| anyhow!("Invalid worker server URL"))?,
        "ws" | "wss" => {}
        scheme => return Err(anyhow!("Unsupported server URL scheme: {scheme}")),
    }

    endpoint.set_query(None);
    endpoint.set_fragment(None);
    endpoint
        .path_segments_mut()
        .map_err(|_| anyhow!("Worker server URL cannot contain path segments"))?
        .pop_if_empty()
        .extend(["ws", "workers", worker_id]);

    Ok(endpoint.into())
}

async fn listen_for_control_messages(ws_url: String) {
    let mut captures: HashMap<String, oneshot::Sender<()>> = HashMap::new();

    loop {
        println!("Connecting to worker control WebSocket at {ws_url}...");

        match connect_async(&ws_url).await {
            Ok((socket, _)) => {
                println!("Control WebSocket connected; listening for session requests.");
                let (_, mut read) = socket.split();

                while let Some(message) = read.next().await {
                    match message {
                        Ok(Message::Text(text)) => {
                            let raw = text.to_string();
                            captures.retain(|_, stop| !stop.is_closed());
                            match log_control_message(&raw) {
                                Some(SessionAction::Start {
                                    session_id,
                                    game_name,
                                }) => {
                                    if captures.contains_key(&session_id) {
                                        println!(
                                            "Capture already running for session {session_id}; ignoring duplicate assignment."
                                        );
                                        continue;
                                    }

                                    println!(
                                        "Looking up configured executable for session {session_id}, game '{game_name}'."
                                    );
                                    let game = match crate::gamedata::resolve_game(&game_name) {
                                        Ok(game) => game,
                                        Err(error) => {
                                            eprintln!(
                                                "Cannot start session {session_id}: {error:#}"
                                            );
                                            continue;
                                        }
                                    };
                                    println!(
                                        "Resolved '{}' to executable {}.",
                                        game.name,
                                        game.executable_path.display()
                                    );
                                    let (stop_tx, stop_rx) = oneshot::channel();
                                    captures.insert(session_id.clone(), stop_tx);
                                    tokio::spawn(async move {
                                        if let Err(error) =
                                            crate::ingest::ingest(game, stop_rx).await
                                        {
                                            eprintln!(
                                                "Ingest failed for session {session_id} (game '{game_name}'): {error:#}"
                                            );
                                        }
                                    });
                                }
                                Some(SessionAction::Stop { session_id }) => {
                                    if let Some(stop) = captures.remove(&session_id) {
                                        let _ = stop.send(());
                                        println!(
                                            "Requested ingest shutdown for session {session_id}."
                                        );
                                    } else {
                                        println!(
                                            "No active ingest found for stopped session {session_id}."
                                        );
                                    }
                                }
                                None => {}
                            }
                        }
                        Ok(Message::Close(frame)) => {
                            println!("Control WebSocket closed by server: {frame:?}");
                            break;
                        }
                        Ok(Message::Ping(_)) | Ok(Message::Pong(_)) => {}
                        Ok(_) => {}
                        Err(error) => {
                            eprintln!("Control WebSocket error: {error}");
                            break;
                        }
                    }
                }

                println!("Control WebSocket disconnected.");
            }
            Err(error) => {
                eprintln!("Could not connect to control WebSocket: {error}");
            }
        }

        println!("Retrying control WebSocket in 5 seconds...");
        sleep(Duration::from_secs(5)).await;
    }
}

pub async fn run(config: AgentConfig) -> Result<()> {
    let http_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()?;
    let registration_url = worker_endpoint(&config.server_url, &["workers", "register"])?;
    let websocket_url = worker_websocket_endpoint(&config.server_url, &config.worker_id)?;
    let heartbeat_url = worker_endpoint(
        &config.server_url,
        &["workers", &config.worker_id, "heartbeat"],
    )?;

    let registration = RegisterWorkerRequest {
        id: config.worker_id.clone(),
        max_sessions: config.max_sessions,
    };

    loop {
        println!("Registering worker at {registration_url}...");
        match timeout(
            Duration::from_secs(4),
            http_client
                .post(&registration_url)
                .json(&registration)
                .send(),
        )
        .await
        {
            Ok(Ok(response)) => match response.error_for_status() {
                Ok(_) => {
                    println!("Worker registered successfully.");
                    break;
                }
                Err(error) => eprintln!("Worker registration failed: {error}"),
            },
            Ok(Err(error)) => eprintln!("Worker registration failed: {error}"),
            Err(_) => eprintln!("Worker registration timed out"),
        }

        println!("Retrying registration in 5 seconds...");
        sleep(Duration::from_secs(5)).await;
    }

    let mut listener: JoinHandle<()> = tokio::spawn(listen_for_control_messages(websocket_url));
    let heartbeat = HeartbeatRequest { active_sessions: 0 };
    let mut heartbeat_interval = interval(Duration::from_secs(10));
    heartbeat_interval.tick().await;

    loop {
        tokio::select! {
            _ = heartbeat_interval.tick() => {
                match timeout(
                    Duration::from_secs(4),
                    http_client.post(&heartbeat_url).json(&heartbeat).send(),
                )
                .await
                {
                    Ok(Ok(response)) => match response.error_for_status() {
                        Ok(_) => println!("HTTP heartbeat sent."),
                        Err(error) => eprintln!("HTTP heartbeat failed: {error}"),
                    },
                    Ok(Err(error)) => eprintln!("HTTP heartbeat failed: {error}"),
                    Err(_) => eprintln!("HTTP heartbeat timed out"),
                }
            }
            result = &mut listener => {
                return match result {
                    Ok(()) => Err(anyhow!("Control WebSocket listener stopped unexpectedly")),
                    Err(error) => Err(anyhow!("Control WebSocket listener task failed: {error}")),
                };
            }
        }

        #[cfg(test)]
        mod tests {
            use super::{SessionAction, log_control_message};

            #[test]
            fn starting_session_record_produces_capture_action() {
                let action = log_control_message(
                    r#"{"id":"session-123","client_ip":"192.168.1.4","game_name":"RDR2","status":"starting"}"#,
                );

                match action {
                    Some(SessionAction::Start {
                        session_id,
                        game_name,
                    }) => {
                        assert_eq!(session_id, "session-123");
                        assert_eq!(game_name, "RDR2");
                    }
                    _ => panic!("expected a capture start action"),
                }
            }

            #[test]
            fn non_starting_session_record_does_not_start_capture() {
                let action = log_control_message(
                    r#"{"id":"session-123","game_name":"RDR2","status":"running"}"#,
                );
                assert!(action.is_none());
            }
        }
    }
}
