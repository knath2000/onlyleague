use crate::lcu::credentials::Credentials;
use crate::riot::{Account, Platform};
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

    /// The current or last game, from the gameflow session.
    pub async fn game(&self) -> Result<Option<Game>, String> {
        let response = self.get("/lol-gameflow/v1/session").await?;
        if !response.status().is_success() {
            return Ok(None);
        }
        let value: Value = response.json().await.map_err(|error| error.to_string())?;
        Ok(parse_game(&value))
    }

    /// Who is signed in. The client's own player ID is left out, because Riot's API uses another.
    pub async fn account(&self) -> Result<Option<Account>, String> {
        let summoner = self.get("/lol-summoner/v1/current-summoner").await?;
        let region = self.get("/riotclient/region-locale").await?;
        if !summoner.status().is_success() || !region.status().is_success() {
            return Ok(None);
        }
        let summoner: Value = summoner.json().await.map_err(|error| error.to_string())?;
        let region: Value = region.json().await.map_err(|error| error.to_string())?;
        Ok(parse_account(&summoner, &region))
    }
}

/// A game as the client knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Game {
    /// Missing until the client has created a game.
    pub number: Option<u64>,
    pub queue_id: i64,
}

fn parse_game(session: &Value) -> Option<Game> {
    let data = session.get("gameData")?;
    Some(Game {
        number: data
            .get("gameId")
            .and_then(Value::as_u64)
            .filter(|number| *number > 0),
        queue_id: data.get("queue")?.get("id")?.as_i64()?,
    })
}

fn parse_account(summoner: &Value, region: &Value) -> Option<Account> {
    let name = |key| {
        let value = summoner.get(key)?.as_str()?.trim();
        (!value.is_empty()).then(|| value.to_string())
    };
    Some(Account {
        game_name: name("gameName")?,
        tag_line: name("tagLine")?,
        platform: Platform::from_region(region.get("region")?.as_str()?)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_game_has_a_number_once_it_exists() {
        let session = |id| json!({ "gameData": { "gameId": id, "queue": { "id": 420 } } });
        let game = parse_game(&session(5_400_000_001u64)).unwrap();
        assert_eq!((game.number, game.queue_id), (Some(5_400_000_001), 420));
        assert_eq!(parse_game(&session(0)).unwrap().number, None);
        assert_eq!(parse_game(&json!({})), None);
    }

    #[test]
    fn an_account_needs_a_riot_id_and_a_known_region() {
        let summoner = json!({ "gameName": "Some One", "tagLine": "NA1", "puuid": "x" });
        let account = parse_account(&summoner, &json!({ "region": "NA" })).unwrap();
        assert_eq!(account.game_name, "Some One");
        assert_eq!(account.platform, Platform::Na1);
        assert_eq!(parse_account(&summoner, &json!({ "region": "PBE" })), None);
        let signed_out = json!({ "gameName": "", "tagLine": "" });
        assert_eq!(parse_account(&signed_out, &json!({ "region": "NA" })), None);
    }
}
