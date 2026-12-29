use crate::baseline_service;
use crate::ddragon::Ddragon;
use crate::lcu::{
    client::LcuClient,
    credentials::{self, Credentials},
    events,
    game::{ConnectionStatus, GameEvent, is_game_phase},
};
use crate::liveclient::LiveClient;
use crate::state::{self, AppState};
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// Starts the background loop that discovers the League client, polls its state, keeps the
/// WebSocket listener alive, and follows the game through the Live Client Data API.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { run(app).await });
}

async fn run(app: AppHandle) {
    let mut current: Option<(Credentials, LcuClient)> = None;
    let mut websocket: Option<tauri::async_runtime::JoinHandle<()>> = None;
    let live = LiveClient::new().ok();
    let mut was_mock = false;

    loop {
        let mock_mode = app
            .state::<AppState>()
            .settings
            .lock()
            .expect("settings lock")
            .mock_mode;

        if mock_mode {
            if let Some(handle) = websocket.take() {
                handle.abort();
            }
            current = None;
            was_mock = true;
            crate::mock::apply(&app);
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        if was_mock {
            was_mock = false;
            state::apply(&app, GameEvent::MockEnded);
        }

        let Some(credentials) = credentials::resolve() else {
            if let Some(handle) = websocket.take() {
                handle.abort();
            }
            current = None;
            state::apply(
                &app,
                GameEvent::Connection(ConnectionStatus::WaitingForClient),
            );
            state::apply(&app, GameEvent::ClientLost);
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        };

        let changed = current
            .as_ref()
            .map(|(known, _)| {
                known.port != credentials.port || known.password != credentials.password
            })
            .unwrap_or(true);

        if changed {
            if let Some(handle) = websocket.take() {
                handle.abort();
            }
            state::apply(&app, GameEvent::Connection(ConnectionStatus::Connecting));

            match LcuClient::new(&credentials) {
                Ok(client) => match client.phase().await {
                    Ok(_) => {
                        if let Ok(Some(queue_id)) = client.queue_id().await {
                            state::apply(&app, GameEvent::Queue(queue_id));
                        }
                        if let Ok(ddragon) = Ddragon::new()
                            && let Ok(version) = ddragon.latest_version().await
                        {
                            let _ = ddragon.ensure_patch(&app, &version).await;
                            state::apply(&app, GameEvent::Patch(&version));
                        }
                        if let Ok(summary) = client.champion_summary().await {
                            state::apply(&app, GameEvent::Champions(&summary));
                        }
                        current = Some((credentials.clone(), client));
                        state::apply(&app, GameEvent::Connection(ConnectionStatus::Connected));
                        websocket = Some(events::spawn(&app, credentials));
                    }
                    Err(_) => {
                        current = None;
                        state::apply(
                            &app,
                            GameEvent::Connection(ConnectionStatus::WaitingForClient),
                        );
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        continue;
                    }
                },
                Err(_) => {
                    state::apply(
                        &app,
                        GameEvent::Connection(ConnectionStatus::WaitingForClient),
                    );
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    continue;
                }
            }
        }

        let healthy = match current.as_ref() {
            Some((_, client)) => poll(&app, client, live.as_ref()).await,
            None => true,
        };

        if !healthy {
            if let Some(handle) = websocket.take() {
                handle.abort();
            }
            current = None;
            state::apply(&app, GameEvent::Connection(ConnectionStatus::Disconnected));
            state::apply(&app, GameEvent::LiveDataCleared);
            state::apply(&app, GameEvent::ClientLost);
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        }

        baseline_service::maybe_fetch(&app);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn poll(app: &AppHandle, client: &LcuClient, live: Option<&LiveClient>) -> bool {
    let Ok(phase) = client.phase().await else {
        return false;
    };

    state::apply(app, GameEvent::Phase(&phase));
    state::apply(app, GameEvent::Connection(ConnectionStatus::Connected));

    if phase == "InProgress" {
        // The champ-select session is gone; archive the draft and follow the live game.
        if let Some(live) = live
            && let Ok(value) = live.all_game_data().await
        {
            state::apply(app, GameEvent::LiveData(&value));
        }
    } else if !is_game_phase(&phase) {
        // The queue can change between games without the client restarting. Read it before
        // the baseline fetch picks a game mode.
        if phase == "ChampSelect"
            && let Ok(Some(queue_id)) = client.queue_id().await
        {
            state::apply(app, GameEvent::Queue(queue_id));
        }
        state::apply(app, GameEvent::LiveDataCleared);
        match client.session().await {
            Ok(Some(value)) => state::apply(app, GameEvent::Session(&value)),
            Ok(None) => state::apply(app, GameEvent::SessionEnded),
            Err(_) => {}
        }
    }

    true
}
