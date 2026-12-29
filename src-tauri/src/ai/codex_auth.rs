//! The ChatGPT login that the official Codex CLI keeps in `~/.codex/auth.json`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";

fn auth_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex/auth.json"))
}

pub fn exists() -> bool {
    auth_path().is_some_and(|path| path.exists())
}

pub struct AuthFile {
    path: PathBuf,
    value: Value,
}

pub fn read_auth() -> Result<AuthFile, String> {
    let path = auth_path().ok_or_else(|| "HOME is not set.".to_string())?;
    let raw = std::fs::read_to_string(&path).map_err(|_| {
        "No ~/.codex/auth.json found. Install Codex and run `codex login` first.".to_string()
    })?;
    let value: Value = serde_json::from_str(&raw)
        .map_err(|error| format!("Could not parse ~/.codex/auth.json: {error}"))?;
    Ok(AuthFile { path, value })
}

fn token(value: &Value, key: &str) -> Option<String> {
    value
        .get("tokens")
        .and_then(|tokens| tokens.get(key))
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
}

pub fn resolve_account_id(auth: &AuthFile, access: &str) -> Option<String> {
    token(&auth.value, "account_id")
        .or_else(|| {
            token(&auth.value, "id_token")
                .as_deref()
                .and_then(account_id_from_id_token)
        })
        .or_else(|| account_id_from_id_token(access))
}

fn account_id_from_id_token(id_token: &str) -> Option<String> {
    let payload = jwt_payload(id_token)?;
    payload
        .get("https://api.openai.com/auth")
        .and_then(|auth| auth.get("chatgpt_account_id"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn token_expiry(token: &str) -> Option<i64> {
    jwt_payload(token)?.get("exp").and_then(Value::as_i64)
}

pub async fn ensure_fresh_access(auth: &mut AuthFile) -> Result<String, String> {
    let access = token(&auth.value, "access_token")
        .ok_or_else(|| "~/.codex/auth.json has no access token. Run `codex login`.".to_string())?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    if token_expiry(&access).is_some_and(|expiry| expiry > now + 120) {
        return Ok(access);
    }
    refresh_access(auth).await
}

pub async fn refresh_access(auth: &mut AuthFile) -> Result<String, String> {
    let refresh = token(&auth.value, "refresh_token")
        .ok_or_else(|| "Codex login has expired. Run `codex login` again.".to_string())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .post(TOKEN_URL)
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
            ("client_id", CLIENT_ID),
        ])
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let raw = response.text().await.unwrap_or_default();
        return Err(format!(
            "Could not refresh the Codex login (HTTP {status}). Run `codex login` again. {}",
            raw.chars().take(400).collect::<String>()
        ));
    }
    let tokens: Value = response.json().await.map_err(|error| error.to_string())?;
    let access = tokens
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| "Codex refresh returned no access token.".to_string())?
        .to_string();

    if !auth.value.get("tokens").is_some_and(Value::is_object) {
        auth.value["tokens"] = json!({});
    }
    auth.value["tokens"]["access_token"] = json!(access);
    if let Some(refresh) = tokens.get("refresh_token").and_then(Value::as_str) {
        auth.value["tokens"]["refresh_token"] = json!(refresh);
    }
    if let Some(id_token) = tokens.get("id_token").and_then(Value::as_str) {
        auth.value["tokens"]["id_token"] = json!(id_token);
    }
    let raw = serde_json::to_string_pretty(&auth.value).map_err(|error| error.to_string())?;
    replace_private_file(&auth.path, &raw)
        .map_err(|error| format!("Could not save refreshed Codex login: {error}"))?;
    eprintln!("[onlyleague] codex: refreshed ChatGPT access token");
    Ok(access)
}

/// Replace a secret file in one step, so an interrupted write cannot leave it half-written.
fn replace_private_file(path: &Path, contents: &str) -> std::io::Result<()> {
    // Follow a symlinked auth.json instead of replacing the link.
    let path = std::fs::canonicalize(path)?;
    let temporary = path.with_extension(format!("onlyleague-{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&temporary);
    let result = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(contents.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, &path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_file_is_replaced_whole_and_stays_private() {
        use std::os::unix::fs::PermissionsExt;
        let directory =
            std::env::temp_dir().join(format!("onlyleague-auth-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let real = directory.join("real.json");
        let link = directory.join("auth.json");
        std::fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        replace_private_file(&link, "new").unwrap();

        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(real.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn decodes_jwt_payload() {
        // {"exp": 123, "https://api.openai.com/auth":{"chatgpt_account_id":"abc"}}
        let payload = URL_SAFE_NO_PAD
            .encode(br#"{"exp":123,"https://api.openai.com/auth":{"chatgpt_account_id":"abc"}}"#);
        let token = format!("header.{payload}.signature");
        assert_eq!(token_expiry(&token), Some(123));
        assert_eq!(account_id_from_id_token(&token).as_deref(), Some("abc"));
    }
}
