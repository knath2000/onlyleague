use crate::ai::{OpenRouterStatus, mask_key};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};
use tauri::AppHandle;

const AUTH_URL: &str = "https://openrouter.ai/auth";
const KEY_URL: &str = "https://openrouter.ai/api/v1/auth/keys";

/// Run the OpenRouter PKCE flow with a loopback callback and store the returned key in the
/// macOS Keychain. The browser is opened by the app; the user only approves the request.
pub async fn openrouter(app: AppHandle) -> Result<OpenRouterStatus, String> {
    let verifier = random_token(32)?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = random_token(24)?;

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("Could not start the local OAuth callback: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let callback = format!("http://127.0.0.1:{port}/callback");
    let auth_url = format!(
        "{AUTH_URL}?callback_url={}&code_challenge={}&code_challenge_method=S256&state={}&key_label=OnlyLeague",
        urlencoding::encode(&callback),
        urlencoding::encode(&challenge),
        urlencoding::encode(&state)
    );

    eprintln!("[onlyleague] openrouter oauth: waiting on {callback}");
    open_browser(&auth_url)?;

    let expected_state = state.clone();
    let code = tauri::async_runtime::spawn_blocking(move || {
        wait_for_code(listener, &expected_state, Duration::from_secs(300))
    })
    .await
    .map_err(|error| error.to_string())??;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .post(KEY_URL)
        .json(&json!({
            "code": code,
            "code_verifier": verifier,
            "code_challenge_method": "S256"
        }))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let raw = response.text().await.unwrap_or_default();
        return Err(format!(
            "OpenRouter OAuth exchange failed (HTTP {status}): {raw}"
        ));
    }
    let value: Value = response.json().await.map_err(|error| error.to_string())?;
    let key = value
        .get("key")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| "OpenRouter OAuth returned no API key.".to_string())?
        .to_string();

    crate::keychain::save(&key)?;
    crate::state::cache_openrouter_key(&app, &key);
    eprintln!("[onlyleague] openrouter oauth: connected");
    Ok(OpenRouterStatus {
        connected: true,
        hint: mask_key(&key),
    })
}

fn random_token(bytes: usize) -> Result<String, String> {
    let mut buffer = vec![0u8; bytes];
    let mut file = std::fs::File::open("/dev/urandom")
        .map_err(|error| format!("Could not read random bytes: {error}"))?;
    file.read_exact(&mut buffer)
        .map_err(|error| format!("Could not read random bytes: {error}"))?;
    Ok(URL_SAFE_NO_PAD.encode(buffer))
}

fn open_browser(url: &str) -> Result<(), String> {
    std::process::Command::new("open")
        .arg(url)
        .status()
        .map(|_| ())
        .map_err(|error| {
            format!("Could not open the browser: {error}. Open this URL manually: {url}")
        })
}

fn wait_for_code(
    listener: TcpListener,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, String> {
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let start = Instant::now();
    loop {
        if start.elapsed() > timeout {
            return Err("OpenRouter sign-in timed out. Try again.".to_string());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let request = read_request(&mut stream);
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("");
                if !path.starts_with("/callback") {
                    let response = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\
                                    Connection: close\r\n\r\n";
                    let _ = stream.write_all(response.as_bytes());
                    continue;
                }
                let query = path.split_once('?').map(|(_, query)| query).unwrap_or("");
                let params = parse_query(query);

                let body = if params.contains_key("code") {
                    "<!doctype html><meta charset=\"utf-8\"><title>OnlyLeague</title>\
                     <body style=\"font-family:-apple-system,sans-serif;background:#0e1016;\
                     color:#eceff7;display:grid;place-items:center;height:100vh;margin:0\">\
                     <div style=\"text-align:center\"><h2>OnlyLeague is connected</h2>\
                     <p>You can close this window and return to the app.</p></div></body>"
                } else {
                    "<!doctype html><meta charset=\"utf-8\"><title>OnlyLeague</title>\
                     <body style=\"font-family:-apple-system,sans-serif;background:#0e1016;\
                     color:#eceff7;display:grid;place-items:center;height:100vh;margin:0\">\
                     <div style=\"text-align:center\"><h2>Sign-in was cancelled</h2>\
                     <p>Return to the app and try again.</p></div></body>"
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();

                if let Some(error) = params.get("error") {
                    return Err(format!("OpenRouter sign-in was cancelled: {error}"));
                }
                if params.get("state").map(String::as_str) != Some(expected_state) {
                    return Err("OpenRouter sign-in state did not match. Try again.".to_string());
                }
                if let Some(code) = params.get("code").filter(|code| !code.is_empty()) {
                    return Ok(code.clone());
                }
                return Err("OpenRouter sign-in returned no code. Try again.".to_string());
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(format!("OAuth callback failed: {error}")),
        }
    }
}

fn read_request(stream: &mut TcpStream) -> String {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buffer = [0u8; 8192];
    let mut request = String::new();
    if let Ok(size) = stream.read(&mut buffer) {
        request.push_str(&String::from_utf8_lossy(&buffer[..size]));
    }
    request
}

fn parse_query(query: &str) -> std::collections::HashMap<String, String> {
    let mut params = std::collections::HashMap::new();
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        params.insert(percent_decode(key), percent_decode(value));
    }
    params
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&value[index + 1..index + 3], 16)
        {
            out.push(byte);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_decodes_callback_query() {
        let params = parse_query("code=abc%2Fdef&state=xyz");
        assert_eq!(params.get("code").map(String::as_str), Some("abc/def"));
        assert_eq!(params.get("state").map(String::as_str), Some("xyz"));
    }
}
