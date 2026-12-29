use crate::lcu::credentials::Credentials;
use serde_json::Value;
use std::time::Duration;

pub struct LcuClient {
    http: reqwest::Client,
    base: String,
    auth: String,
}

impl LcuClient {
    pub fn new(credentials: &Credentials) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            // The LCU uses a self-signed certificate; this client only ever talks to localhost.
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|error| error.to_string())?;

        Ok(Self {
            http,
            base: credentials.base_url(),
            auth: format!("Basic {}", credentials.basic_auth()),
        })
    }

    async fn get(&self, path: &str) -> Result<reqwest::Response, String> {
        self.http
            .get(format!("{}{}", self.base, path))
            .header(reqwest::header::AUTHORIZATION, &self.auth)
            .send()
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn phase(&self) -> Result<String, String> {
        let response = self.get("/lol-gameflow/v1/gameflow-phase").await?;
        if !response.status().is_success() {
            return Err(format!("gameflow phase returned {}", response.status()));
        }
        response
            .json::<String>()
            .await
            .map_err(|error| error.to_string())
    }

    /// Returns `Ok(None)` when the client reports there is no active champ select.
    pub async fn session(&self) -> Result<Option<Value>, String> {
        let response = self.get("/lol-champ-select/v1/session").await?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(format!(
                "champ select session returned {}",
                response.status()
            ));
        }
        response
            .json::<Value>()
            .await
            .map(Some)
            .map_err(|error| error.to_string())
    }

    pub async fn champion_summary(&self) -> Result<Vec<Value>, String> {
        let response = self
            .get("/lol-game-data/assets/v1/champion-summary.json")
            .await?;
        if !response.status().is_success() {
            return Err(format!("champion summary returned {}", response.status()));
        }
        response
            .json::<Vec<Value>>()
            .await
            .map_err(|error| error.to_string())
    }

    /// Queue id from the gameflow session, used to pick an OP.GG game mode.
    pub async fn queue_id(&self) -> Result<Option<i64>, String> {
        let response = self.get("/lol-gameflow/v1/session").await?;
        if !response.status().is_success() {
            return Ok(None);
        }
        let value: Value = response.json().await.map_err(|error| error.to_string())?;
        Ok(value
            .get("gameData")
            .and_then(|game| game.get("queue"))
            .and_then(|queue| queue.get("id"))
            .and_then(Value::as_i64))
    }
}
