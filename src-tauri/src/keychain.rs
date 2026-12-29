use std::path::PathBuf;
use std::process::Command;

const SERVICE: &str = "onlyleague";
const OPENROUTER_ACCOUNT: &str = "openrouter";
const SEARCH_ACCOUNT: &str = "search";

fn save_account(account: &str, key: &str) -> Result<(), String> {
    let status = Command::new("security")
        .args([
            "add-generic-password",
            "-a",
            account,
            "-s",
            SERVICE,
            "-w",
            key,
            "-U",
        ])
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Could not save the key to the Keychain".to_string())
    }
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

/// Store the OpenRouter key in the macOS login Keychain.
pub fn save(key: &str) -> Result<(), String> {
    save_account(OPENROUTER_ACCOUNT, key)
}

pub fn load() -> Option<String> {
    load_account(OPENROUTER_ACCOUNT)
}

/// Store a direct web-search API key (Exa/Parallel/Firecrawl).
pub fn save_search(key: &str) -> Result<(), String> {
    save_account(SEARCH_ACCOUNT, key)
}

pub fn load_search() -> Option<String> {
    load_account(SEARCH_ACCOUNT)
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
