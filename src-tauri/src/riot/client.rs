//! Riot's web API, limited to looking up one account and its ranked games.

use crate::riot::{Account, Platform};
use reqwest::StatusCode;
use reqwest::header::HeaderMap;
use serde_json::Value;
use std::fmt;
use std::time::Duration;

const USER_AGENT: &str = "OnlyLeague/0.1 (+https://onlyleague.app)";
const TRIES: u32 = 3;
/// Riot's longest window for a personal key is two minutes. Anything beyond that is given up on.
const LONGEST_WAIT: Duration = Duration::from_secs(130);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RiotError {
    /// Riot refused the key. Development keys stop working after 24 hours.
    Key,
    NotFound,
    /// Riot asked for a longer break than is worth waiting for.
    Busy(Duration),
    Other(String),
}

impl fmt::Display for RiotError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key => write!(
                out,
                "Riot refused the API key. A new key needs a minute or two to work. An old one may \
                 have expired: paste a new one in Settings."
            ),
            Self::NotFound => write!(out, "Riot has no data for this."),
            Self::Busy(wait) => write!(
                out,
                "Riot's API is busy. Try again in {} seconds.",
                wait.as_secs()
            ),
            Self::Other(message) => write!(out, "Riot's API could not be reached: {message}"),
        }
    }
}

pub struct RiotClient {
    http: reqwest::Client,
    key: String,
    /// Replaces `https://{host}.api.riotgames.com` in tests.
    base: Option<String>,
}

impl RiotClient {
    pub fn new(key: String) -> Result<Self, RiotError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(USER_AGENT)
            .build()
            .map_err(other)?;
        Ok(Self {
            http,
            key,
            base: None,
        })
    }

    /// The player's ID for this API key. It differs from the client's and changes with the key, so
    /// it is looked up every time and never stored.
    pub async fn player_id(&self, account: &Account) -> Result<String, RiotError> {
        let path = format!(
            "/riot/account/v1/accounts/by-riot-id/{}/{}",
            urlencoding::encode(&account.game_name),
            urlencoding::encode(&account.tag_line)
        );
        let value = self.get(account.platform.account_host(), &path).await?;
        value
            .get("puuid")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| RiotError::Other("the account has no ID".to_string()))
    }

    /// The newest ranked games, newest first.
    pub async fn ranked_ids(
        &self,
        platform: Platform,
        player_id: &str,
        count: usize,
    ) -> Result<Vec<String>, RiotError> {
        let path = format!(
            "/lol/match/v5/matches/by-puuid/{player_id}/ids?type=ranked&start=0&count={count}"
        );
        let value = self.get(platform.match_host(), &path).await?;
        serde_json::from_value(value).map_err(other)
    }

    pub async fn game(&self, platform: Platform, id: &str) -> Result<Value, RiotError> {
        self.get(
            platform.match_host(),
            &format!("/lol/match/v5/matches/{id}"),
        )
        .await
    }

    pub async fn timeline(&self, platform: Platform, id: &str) -> Result<Value, RiotError> {
        let path = format!("/lol/match/v5/matches/{id}/timeline");
        self.get(platform.match_host(), &path).await
    }

    async fn get(&self, host: &str, path: &str) -> Result<Value, RiotError> {
        let url = match &self.base {
            Some(base) => format!("{base}{path}"),
            None => format!("https://{host}.api.riotgames.com{path}"),
        };
        let mut attempt = 1;
        loop {
            let response = self
                .http
                .get(&url)
                .header("X-Riot-Token", &self.key)
                .send()
                .await
                // The address contains the Riot ID, so keep it out of messages and logs.
                .map_err(|error| other(error.without_url()))?;
            let status = response.status();
            if status.is_success() {
                // Slow down before the next request, not after Riot had to refuse one.
                let pause = pause_after(response.headers());
                let value = response
                    .json()
                    .await
                    .map_err(|error| other(error.without_url()))?;
                tokio::time::sleep(pause).await;
                return Ok(value);
            }
            let wait = match status {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(RiotError::Key),
                StatusCode::NOT_FOUND => return Err(RiotError::NotFound),
                StatusCode::TOO_MANY_REQUESTS => {
                    retry_after(response.headers()).unwrap_or(backoff(attempt))
                }
                _ if status.is_server_error() => backoff(attempt),
                _ => return Err(RiotError::Other(format!("it answered {status}"))),
            };
            if wait > LONGEST_WAIT || (attempt == TRIES && status.as_u16() == 429) {
                return Err(RiotError::Busy(wait));
            }
            if attempt == TRIES {
                return Err(RiotError::Other(format!("it answered {status}")));
            }
            eprintln!(
                "[onlyleague] Riot API answered {status}, waiting {}s",
                wait.as_secs()
            );
            tokio::time::sleep(wait).await;
            attempt += 1;
        }
    }
}

fn other(error: impl fmt::Display) -> RiotError {
    RiotError::Other(error.to_string())
}

fn backoff(attempt: u32) -> Duration {
    Duration::from_secs(1 << attempt)
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds = headers.get("retry-after")?.to_str().ok()?.parse().ok()?;
    Some(Duration::from_secs(seconds))
}

/// How long to wait before the next request so that no limit is exceeded.
fn pause_after(headers: &HeaderMap) -> Duration {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    ["x-app-rate-limit", "x-method-rate-limit"]
        .iter()
        .filter_map(|name| Some((header(name)?, header(&format!("{name}-count"))?)))
        .map(|(limits, counts)| full_window(limits, counts))
        .max()
        .unwrap_or_default()
}

/// Both lists look like `20:1,100:120`: requests, then seconds. Returns the longest used-up window.
fn full_window(limits: &str, counts: &str) -> Duration {
    let parse = |list: &str| -> Vec<(u64, u64)> {
        list.split(',')
            .filter_map(|entry| {
                let (requests, seconds) = entry.trim().split_once(':')?;
                Some((requests.parse().ok()?, seconds.parse().ok()?))
            })
            .collect()
    };
    let counts = parse(counts);
    let seconds = parse(limits)
        .into_iter()
        .filter(|(limit, window)| {
            counts
                .iter()
                .any(|(used, known)| known == window && used >= limit)
        })
        .map(|(_, window)| window)
        .max()
        .unwrap_or(0);
    Duration::from_secs(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread::JoinHandle;

    /// Answer one request with each reply, and return what was asked.
    fn serve(replies: Vec<String>) -> (RiotClient, JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            replies
                .into_iter()
                .map(|reply| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut buffer = [0; 4096];
                    let length = stream.read(&mut buffer).unwrap();
                    stream.write_all(reply.as_bytes()).unwrap();
                    String::from_utf8_lossy(&buffer[..length]).to_string()
                })
                .collect()
        });
        let mut client = RiotClient::new("RGAPI-test".to_string()).unwrap();
        client.base = Some(base);
        (client, server)
    }

    fn reply(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    fn account() -> Account {
        Account {
            game_name: "Some Öne".to_string(),
            tag_line: "NA1".to_string(),
            platform: Platform::Na1,
        }
    }

    #[test]
    fn a_rate_limited_request_waits_and_is_sent_again() {
        let (client, server) = serve(vec![
            reply("429 Too Many Requests", "Retry-After: 1\r\n", "{}"),
            reply("200 OK", "", r#"{"puuid": "abc"}"#),
        ]);
        let started = std::time::Instant::now();
        let id = tauri::async_runtime::block_on(client.player_id(&account())).unwrap();
        assert_eq!(id, "abc");
        assert!(started.elapsed() >= Duration::from_secs(1));

        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains("/by-riot-id/Some%20%C3%96ne/NA1 "));
        assert!(
            requests[0]
                .to_lowercase()
                .contains("x-riot-token: rgapi-test")
        );
    }

    #[test]
    fn a_very_long_wait_and_a_refused_key_are_reported_at_once() {
        for (answer, expected) in [
            (
                reply("429 Too Many Requests", "Retry-After: 900\r\n", "{}"),
                RiotError::Busy(Duration::from_secs(900)),
            ),
            (reply("403 Forbidden", "", "{}"), RiotError::Key),
            (reply("401 Unauthorized", "", "{}"), RiotError::Key),
            (reply("404 Not Found", "", "{}"), RiotError::NotFound),
        ] {
            let (client, server) = serve(vec![answer]);
            let result = tauri::async_runtime::block_on(client.game(Platform::Na1, "NA1_1"));
            assert_eq!(result.unwrap_err(), expected);
            server.join().unwrap();
        }
    }

    #[test]
    fn requests_pause_when_a_window_is_used_up() {
        let pause = |limits, counts| full_window(limits, counts).as_secs();
        assert_eq!(pause("20:1,100:120", "3:1,40:120"), 0);
        assert_eq!(pause("20:1,100:120", "20:1,40:120"), 1);
        assert_eq!(pause("20:1,100:120", "20:1,100:120"), 120);
        assert_eq!(pause("nonsense", ""), 0);
        assert_eq!(pause_after(&HeaderMap::new()), Duration::ZERO);
    }
}
