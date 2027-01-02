use serde::Serialize;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;

const SERVICE: &str = "onlyleague";

fn save_account(account: &str, key: &str) -> Result<(), String> {
    let command = save_command(account, key)?;
    // Send the command over stdin: arguments are visible to other local processes.
    let mut child = Command::new("security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    let written = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(command.as_bytes()).is_ok());
    let status = child.wait().map_err(|error| error.to_string())?;
    // `security -i` exits with 0 even when its command failed, so read the key back.
    if written && status.success() && load_account(account).as_deref() == Some(key) {
        Ok(())
    } else {
        Err("Could not save the key to the Keychain".to_string())
    }
}

fn save_command(account: &str, key: &str) -> Result<String, String> {
    // Quotes, backslashes and newlines would change the command. No provider uses them in keys.
    if !key
        .chars()
        .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '\\'))
    {
        return Err("The key contains characters that are not valid in an API key".to_string());
    }
    Ok(format!(
        "add-generic-password -a \"{account}\" -s \"{SERVICE}\" -w \"{key}\" -U\n"
    ))
}

fn load_account(account: &str) -> Option<String> {
    let output = Command::new("security")
        .args(["find-generic-password", "-a", account, "-s", SERVICE, "-w"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let key = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if key.is_empty() { None } else { Some(key) }
}

/// The key for OpenRouter.
pub static OPENROUTER: StoredKey = StoredKey::new("openrouter", "OpenRouter key");
/// The key for direct web search (Exa, Parallel or Firecrawl).
pub static SEARCH: StoredKey = StoredKey::new("search", "Search key");

/// The key for Riot's official API, used by the post-game review.
pub static RIOT: StoredKey = StoredKey::new("riot", "Riot API key");

/// An API key in the macOS login Keychain, kept in memory after it was first needed.
pub struct StoredKey {
    account: &'static str,
    name: &'static str,
    cached: Mutex<Option<String>>,
}

/// What the panel may know about a key.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyStatus {
    pub connected: bool,
    pub hint: String,
}

impl StoredKey {
    const fn new(account: &'static str, name: &'static str) -> Self {
        Self {
            account,
            name,
            cached: Mutex::new(None),
        }
    }

    pub fn get(&self) -> Option<String> {
        let mut cached = self.cached.lock().expect("key lock");
        if cached.is_none() {
            *cached = load_account(self.account);
            if cached.is_some() {
                eprintln!("[onlyleague] keychain: {} loaded", self.name);
            }
        }
        cached.clone()
    }

    pub fn save(&self, key: &str) -> Result<KeyStatus, String> {
        let key = key.trim();
        if key.is_empty() {
            return Err(format!("{} is empty", self.name));
        }
        save_account(self.account, key)?;
        *self.cached.lock().expect("key lock") = Some(key.to_string());
        Ok(status_of(Some(key)))
    }

    pub fn status(&self) -> KeyStatus {
        status_of(self.get().as_deref())
    }
}

fn status_of(key: Option<&str>) -> KeyStatus {
    KeyStatus {
        connected: key.is_some(),
        hint: key.map(mask_key).unwrap_or_default(),
    }
}

fn mask_key(key: &str) -> String {
    let length = key.chars().count();
    if length <= 10 {
        return "connected".to_string();
    }
    let prefix: String = key.chars().take(7).collect();
    let suffix: String = key.chars().skip(length - 4).collect();
    format!("{prefix}…{suffix}")
}

/// Import the OpenRouter key already configured for OpenCode via `opencode auth export`.
pub fn import_from_opencode() -> Result<String, String> {
    let mut last_error = None;
    for candidate in opencode_candidates() {
        let output = match Command::new(&candidate).args(["auth", "export"]).output() {
            Ok(output) => output,
            Err(error) => {
                last_error = Some(format!("{}: {error}", candidate.display()));
                continue;
            }
        };
        if !output.status.success() {
            last_error = Some(format!(
                "{} auth export exited with {}",
                candidate.display(),
                output.status
            ));
            continue;
        }
        let value: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("Could not parse opencode auth export: {error}"))?;
        let Some(entries) = value.as_array() else {
            return Err("Unexpected opencode auth export shape".to_string());
        };
        let key = entries
            .iter()
            .filter(|entry| {
                entry.get("integrationID").and_then(|v| v.as_str()) == Some("openrouter")
                    && entry
                        .get("value")
                        .and_then(|v| v.get("type"))
                        .and_then(|v| v.as_str())
                        == Some("key")
            })
            .min_by_key(|entry| {
                // Prefer the active credential when there are several.
                if entry.get("active").and_then(|v| v.as_bool()) == Some(true) {
                    0
                } else {
                    1
                }
            })
            .and_then(|entry| {
                entry
                    .get("value")
                    .and_then(|v| v.get("key"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            });
        if let Some(key) = key {
            return Ok(key);
        }
        last_error = Some("No OpenRouter key found in OpenCode".to_string());
    }
    Err(last_error.unwrap_or_else(|| {
        "OpenCode CLI not found. Paste your OpenRouter key manually.".to_string()
    }))
}

fn opencode_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("OPENCODE_BIN") {
        candidates.push(PathBuf::from(path));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(home.join(".opencode/bin/opencode"));
        candidates.push(home.join(".local/bin/opencode"));
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/opencode"));
    candidates.push(PathBuf::from("/usr/local/bin/opencode"));
    candidates.push(PathBuf::from("opencode"));
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_only_sees_a_masked_key() {
        let status = status_of(Some("sk-or-v1-abcdefgh1234"));
        assert!(status.connected);
        assert_eq!(status.hint, "sk-or-v…1234");
        assert_eq!(status_of(Some("short")).hint, "connected");
        assert!(!status_of(None).connected);
    }

    #[test]
    fn save_command_rejects_keys_that_could_change_the_command() {
        assert_eq!(
            save_command("openrouter", "sk-or-v1-abc_DEF.123").unwrap(),
            "add-generic-password -a \"openrouter\" -s \"onlyleague\" -w \"sk-or-v1-abc_DEF.123\" -U\n"
        );
        for key in ["a\"b", "a b", "a\nb", "a\\b", "a'b", "é"] {
            assert!(save_command("openrouter", key).is_err(), "{key:?}");
        }
    }
}
