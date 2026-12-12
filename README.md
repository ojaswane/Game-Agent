# Game-Agent

This repository is moving toward direct WebRTC game streaming.

## Target media path

```text
Gaming agent ─── WebRTC video/audio over UDP ───► Browser
      │                                               │
      └──── signaling through the control server ────┘
```

The control server should coordinate WebRTC setup messages for a session. It should not carry the video. The agent currently supports worker registration, heartbeats, and `START_SESSION` / `STOP_SESSION` control messages. Direct WebRTC capture, signaling, and browser playback are not implemented yet.

## Worker registration and heartbeat protocol

The agent registers over HTTP with `POST /workers/register` using this JSON body:

```json
{"id":"gaming-pc-01","max_sessions":1}
```

After registration, every 10 seconds it sends an HTTP `POST` to `/workers/{worker_id}/heartbeat` with this JSON body:

```json
{"active_sessions":0}
```

The worker ID is part of the URL, so it is not repeated in the body. The current count is `0` until WebRTC sessions are implemented. Confirm the request body and any authentication requirements against the control server's API.

The previous MediaMTX, RTMP publishing, and test-server setup has been removed. The next implementation step is to agree on the signaling messages that the control server can relay between the worker and the browser (offer, answer, and ICE candidates).

After registration, the agent connects to the persistent `GET /ws/workers/{worker_id}` WebSocket and logs incoming session commands while continuing to send HTTP heartbeats. For example, worker `gaming-pc-01` connects to `/ws/workers/gaming-pc-01`. It accepts typed messages (`start_session`, `stop_session`, `registered`, or `error`) and the flat session record sent by the control plane:

```json
{"id":"session-123","client_id":"client-123","client_ip":"192.168.1.25","game_name":"RDR2","worker_id":"gaming-pc-01","status":"starting","stream_url":null,"created_at":0,"updated_at":0,"failure_reason":null}
```

For flat records it logs the session ID, client ID/IP, game name, worker, status, stream URL, timestamps, and failure reason. This route is separate from the session-specific signaling routes. The control server implementation is not included in this repository, so it must support this WebSocket contract for the listener to connect.

## Local Windows capture prototype

Install FFmpeg with the `gdigrab` input and `libx264` encoder available on `PATH`. A received `starting` session now starts the ingest task with the session's `game_name`; FFmpeg uses it as a `gdigrab` window title (`title=<game_name>`). `GAME_CAPTURE_INPUT` can override that input when the server's game name differs from the actual window title.

```powershell
$env:GAME_CAPTURE_INPUT = "title=Red Dead Redemption 2"
cargo run
```

To test capture without a control-plane session, set `GAME_CAPTURE_GAME` and run the standalone mode. Ctrl+C stops it:

```powershell
cargo run -- --capture
```

The ingest task currently reads encoded H.264 bytes from FFmpeg and logs capture start/stop; it does not yet save a file, capture audio, or send the video over WebRTC.

## Windows GNU Rust toolchain

The Cargo configuration pins the MSYS2 UCRT64 compiler and archiver for build scripts and the matching `dlltool` for Windows import libraries, while leaving Rust's default linker selection intact. The VS Code workspace prepends `D:\MSYS2\ucrt64\bin` to integrated-terminal `PATH`. Close existing integrated terminals and open a new one after changing the workspace settings.
