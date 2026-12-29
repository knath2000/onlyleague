use std::path::PathBuf;
use std::process::Command;

/// Connection details for the local League Client (LCU) API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credentials {
    pub port: u16,
    pub password: String,
}

impl Credentials {
    pub fn base_url(&self) -> String {
        format!("https://127.0.0.1:{}", self.port)
    }

    pub fn ws_url(&self) -> String {
        format!("wss://127.0.0.1:{}/", self.port)
    }

    pub fn basic_auth(&self) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(format!("riot:{}", self.password))
    }
}

/// Resolve LCU credentials from the lockfile, then fall back to the process list.
pub fn resolve() -> Option<Credentials> {
    for path in candidate_lockfiles() {
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Some(creds) = parse_lockfile(&raw)
        {
            return Some(creds);
        }
    }
    discover_from_processes()
}

fn candidate_lockfiles() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(path) = std::env::var_os("ONLYLEAGUE_LOCKFILE") {
        paths.push(PathBuf::from(path));
    }
    paths.push(PathBuf::from(
        "/Applications/League of Legends.app/Contents/LoL/lockfile",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        paths.push(
            PathBuf::from(home).join("Applications/League of Legends.app/Contents/LoL/lockfile"),
        );
    }
    paths
}

fn parse_lockfile(raw: &str) -> Option<Credentials> {
    let raw = raw.trim();
    let fields: Vec<&str> = raw.split(':').collect();
    if fields.len() < 4 {
        return None;
    }
    let port: u16 = fields[2].parse().ok()?;
    let password = fields[3].trim();
    if password.is_empty() {
        return None;
    }
    Some(Credentials {
        port,
        password: password.to_string(),
    })
}

fn discover_from_processes() -> Option<Credentials> {
    let output = Command::new("ps")
        .args(["ax", "-o", "command"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().find_map(parse_process_line)
}

fn parse_process_line(line: &str) -> Option<Credentials> {
    if !line.contains("LeagueClientUx") {
        return None;
    }
    let port: u16 = arg_value(line, "--app-port=")?.parse().ok()?;
    let password = arg_value(line, "--remoting-auth-token=")?.to_string();
    if password.is_empty() {
        return None;
    }
    Some(Credentials { port, password })
}

fn arg_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let start = line.find(key)? + key.len();
    let rest = &line[start..];
    let end = rest.find([' ', '"', '\'']).unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    Some(&rest[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_lockfile() {
        let creds = parse_lockfile("LeagueClient:12345:54321:secret-token:https").unwrap();
        assert_eq!(creds.port, 54321);
        assert_eq!(creds.password, "secret-token");
        assert_eq!(creds.base_url(), "https://127.0.0.1:54321");
    }

    #[test]
    fn rejects_malformed_lockfile() {
        assert!(parse_lockfile("LeagueClient:12345").is_none());
        assert!(parse_lockfile("LeagueClient:12345:not-a-port:token:https").is_none());
        assert!(parse_lockfile("LeagueClient:12345:54321::https").is_none());
    }

    #[test]
    fn parses_process_line() {
        let line = "/Applications/League of Legends.app/Contents/MacOS/LeagueClientUx --app-port=60123 --remoting-auth-token=abc123 --other";
        let creds = parse_process_line(line).unwrap();
        assert_eq!(creds.port, 60123);
        assert_eq!(creds.password, "abc123");
    }

    #[test]
    fn ignores_unrelated_processes() {
        assert!(
            parse_process_line("/usr/bin/something --app-port=1 --remoting-auth-token=x").is_none()
        );
    }
}
