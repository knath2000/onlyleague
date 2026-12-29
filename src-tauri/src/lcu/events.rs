use crate::lcu::credentials::Credentials;
use crate::state;
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tauri::AppHandle;
use tokio_tungstenite::{
    Connector, connect_async_tls_with_config,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue},
};

const SESSION_EVENT: &str = "OnJsonApiEvent_lol-champ-select_v1_session";
const PHASE_EVENT: &str = "OnJsonApiEvent_lol-gameflow_v1_gameflow-phase";

/// Spawn a background listener that keeps the LCU WebSocket open and applies pushed events.
/// Polling in the supervisor remains the source of truth if this connection drops.
pub fn spawn(app: &AppHandle, credentials: Credentials) -> tauri::async_runtime::JoinHandle<()> {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let _ = run_once(&app, &credentials).await;
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
}

async fn run_once(app: &AppHandle, credentials: &Credentials) -> Result<(), String> {
    let mut request = credentials
        .ws_url()
        .as_str()
        .into_client_request()
        .map_err(|error| error.to_string())?;
    request.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Basic {}", credentials.basic_auth()))
            .map_err(|error| error.to_string())?,
    );

    let tls = native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|error| error.to_string())?;

    let (mut socket, _) =
        connect_async_tls_with_config(request, None, false, Some(Connector::NativeTls(tls)))
            .await
            .map_err(|error| error.to_string())?;

    for event in [SESSION_EVENT, PHASE_EVENT] {
        let payload = format!("[5, \"{event}\"]");
        socket
            .send(Message::Text(payload.into()))
            .await
            .map_err(|error| error.to_string())?;
    }

    while let Some(message) = socket.next().await {
        match message.map_err(|error| error.to_string())? {
            Message::Text(text) => handle_event(app, text.as_str()),
            Message::Ping(payload) => {
                socket
                    .send(Message::Pong(payload))
                    .await
                    .map_err(|error| error.to_string())?;
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    Ok(())
}

fn handle_event(app: &AppHandle, raw: &str) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    let Some(frame) = value.as_array() else {
        return;
    };
    if frame.first().and_then(serde_json::Value::as_u64) != Some(8) {
        return;
    }
    let Some(name) = frame.get(1).and_then(serde_json::Value::as_str) else {
        return;
    };
    let data = frame.get(2).and_then(|event| event.get("data"));

    if name.contains("champ-select_v1_session") {
        if let Some(data) = data {
            state::apply_session(app, data);
        } else {
            state::clear_session(app);
        }
    } else if name.contains("gameflow_v1_gameflow-phase")
        && let Some(phase) = data.and_then(serde_json::Value::as_str)
    {
        state::apply_phase(app, phase);
    }
}
