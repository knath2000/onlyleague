use crate::lcu::credentials::Credentials;
use crate::lcu::game::GameEvent;
use crate::state;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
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

#[derive(Debug, PartialEq)]
enum LcuEvent {
    Session(Value),
    SessionEnded,
    Phase(String),
}

fn handle_event(app: &AppHandle, raw: &str) {
    match parse_event(raw) {
        Some(LcuEvent::Session(data)) => state::apply(app, GameEvent::Session(&data)),
        Some(LcuEvent::SessionEnded) => state::apply(app, GameEvent::SessionEnded),
        Some(LcuEvent::Phase(phase)) => state::apply(app, GameEvent::Phase(&phase)),
        None => {}
    }
}

fn parse_event(raw: &str) -> Option<LcuEvent> {
    let value = serde_json::from_str::<Value>(raw).ok()?;
    let frame = value.as_array()?;
    if frame.first().and_then(Value::as_u64) != Some(8) {
        return None;
    }
    let name = frame.get(1).and_then(Value::as_str)?;
    let event = frame.get(2);
    // A deleted resource is sent as `"eventType": "Delete"` with `"data": null`.
    let deleted = event
        .and_then(|event| event.get("eventType"))
        .and_then(Value::as_str)
        == Some("Delete");
    let data = event
        .and_then(|event| event.get("data"))
        .filter(|data| !deleted && !data.is_null());

    if name.contains("champ-select_v1_session") {
        Some(match data {
            Some(data) => LcuEvent::Session(data.clone()),
            None => LcuEvent::SessionEnded,
        })
    } else if name.contains("gameflow_v1_gameflow-phase") {
        data.and_then(Value::as_str)
            .map(|phase| LcuEvent::Phase(phase.to_string()))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_session_is_not_mistaken_for_an_update() {
        let raw = format!(
            r#"[8, "{SESSION_EVENT}", {{"data": null, "eventType": "Delete", "uri": "/x"}}]"#
        );
        assert_eq!(parse_event(&raw), Some(LcuEvent::SessionEnded));
    }

    #[test]
    fn session_and_phase_updates_are_recognized() {
        let raw = format!(
            r#"[8, "{SESSION_EVENT}", {{"data": {{"localPlayerCellId": 2}}, "eventType": "Update"}}]"#
        );
        assert!(matches!(parse_event(&raw), Some(LcuEvent::Session(_))));

        let raw =
            format!(r#"[8, "{PHASE_EVENT}", {{"data": "GameStart", "eventType": "Update"}}]"#);
        assert_eq!(
            parse_event(&raw),
            Some(LcuEvent::Phase("GameStart".to_string()))
        );
    }
}
