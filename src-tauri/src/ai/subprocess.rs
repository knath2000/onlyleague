use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(100);
const TIMEOUT: Duration = Duration::from_secs(180);

/// A provider's command-line program.
pub struct Cli {
    /// How the program is named in error messages.
    pub name: &'static str,
    pub binary: &'static str,
    /// Environment variable that overrides the location.
    pub override_env: &'static str,
    /// Usual install folders inside the home folder, checked first.
    pub home_folders: &'static [&'static str],
    pub login_hint: &'static str,
}

/// How a program ended.
pub struct CliExit {
    pub status: ExitStatus,
    pub stderr: String,
}

impl Cli {
    pub fn detect(&self) -> Option<PathBuf> {
        let mut candidates: Vec<PathBuf> = std::env::var_os(self.override_env)
            .map(PathBuf::from)
            .into_iter()
            .collect();
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            for folder in self.home_folders {
                candidates.push(home.join(folder).join(self.binary));
            }
        }
        candidates.push(Path::new("/opt/homebrew/bin").join(self.binary));
        candidates.push(Path::new("/usr/local/bin").join(self.binary));
        candidates.push(PathBuf::from(self.binary));
        candidates.into_iter().find(|path| is_executable(path))
    }

    /// Run `command` and pass each JSON line it prints to `on_event`. An error from `on_event`
    /// ends the program.
    pub fn run(
        &self,
        command: &mut Command,
        cancel: Arc<AtomicBool>,
        mut on_event: impl FnMut(&Value) -> Result<(), String>,
    ) -> Result<CliExit, String> {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut process = CliProcess::spawn(command, cancel.clone(), TIMEOUT).map_err(|error| {
            format!(
                "Could not start {}: {error}. {}",
                self.name, self.login_hint
            )
        })?;
        let stdout = process
            .child
            .stdout
            .take()
            .ok_or_else(|| format!("{} produced no output.", self.name))?;
        // Read stderr on the side, so a chatty program cannot block on a full pipe.
        let stderr = process.child.stderr.take().map(|stderr| {
            std::thread::spawn(move || {
                let mut buffer = String::new();
                let _ = BufReader::new(stderr).read_to_string(&mut buffer);
                buffer
            })
        });

        for line in BufReader::new(stdout).lines() {
            if cancel.load(Ordering::Relaxed) {
                return Err("Stopped.".to_string());
            }
            if let Ok(line) = line
                && let Ok(event) = serde_json::from_str(line.trim())
            {
                on_event(&event)?;
            }
        }

        let status = process.wait().map_err(|error| error.to_string())?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Stopped.".to_string());
        }
        let stderr = stderr
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        Ok(CliExit {
            status,
            stderr: stderr.trim().to_string(),
        })
    }
}

fn is_executable(path: &Path) -> bool {
    if path.is_absolute() {
        return path.is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(path).is_file()))
}

/// A provider CLI running in its own process group. The whole group is killed as soon as the
/// request is cancelled, when the timeout passes, or when this is dropped before the process
/// finished. Killing the group matters because the CLIs can start helpers that would otherwise
/// keep running and hold the output pipe open.
struct CliProcess {
    child: Child,
    done: Arc<AtomicBool>,
    watcher: Option<std::thread::JoinHandle<()>>,
    reaped: bool,
}

impl CliProcess {
    fn spawn(
        command: &mut Command,
        cancel: Arc<AtomicBool>,
        timeout: Duration,
    ) -> std::io::Result<Self> {
        let child = command.process_group(0).spawn()?;
        let pid = child.id();
        let done = Arc::new(AtomicBool::new(false));
        let done_thread = done.clone();
        let watcher = std::thread::spawn(move || {
            let start = Instant::now();
            while !done_thread.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    kill_group(pid);
                    return;
                }
                if start.elapsed() >= timeout {
                    eprintln!("[onlyleague] CLI timeout: killing process group {pid}");
                    kill_group(pid);
                    return;
                }
                std::thread::sleep(POLL);
            }
        });
        Ok(Self {
            child,
            done,
            watcher: Some(watcher),
            reaped: false,
        })
    }

    fn wait(&mut self) -> std::io::Result<ExitStatus> {
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }
}

impl Drop for CliProcess {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
        if !self.reaped {
            kill_group(self.child.id());
            let _ = self.child.wait();
        }
    }
}

fn kill_group(pid: u32) {
    let _ = Command::new("/bin/kill")
        .args(["-9", "--", &format!("-{pid}")])
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shell that starts a helper, prints the helper's pid, then stays silent.
    fn silent_cli(cancel: Arc<AtomicBool>, timeout: Duration) -> (CliProcess, String) {
        let mut process = CliProcess::spawn(
            Command::new("/bin/sh")
                .args(["-c", "sleep 30 & echo $!; wait"])
                .stdout(Stdio::piped()),
            cancel,
            timeout,
        )
        .unwrap();
        let mut stdout = BufReader::new(process.child.stdout.take().unwrap());
        let mut helper = String::new();
        stdout.read_line(&mut helper).unwrap();
        process.child.stdout = Some(stdout.into_inner());
        (process, helper.trim().to_string())
    }

    fn is_alive(pid: &str) -> bool {
        Command::new("/bin/kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    fn assert_dies(pid: &str) {
        let start = Instant::now();
        while is_alive(pid) {
            assert!(start.elapsed() < Duration::from_secs(5), "helper survived");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    const SHELL: Cli = Cli {
        name: "the shell",
        binary: "sh",
        override_env: "ONLYLEAGUE_TEST_SHELL",
        home_folders: &[],
        login_hint: "",
    };

    fn run(
        script: &str,
        on_event: impl FnMut(&Value) -> Result<(), String>,
    ) -> Result<CliExit, String> {
        SHELL.run(
            Command::new("/bin/sh").args(["-c", script]),
            Arc::new(AtomicBool::new(false)),
            on_event,
        )
    }

    #[test]
    fn json_lines_exit_code_and_stderr_are_reported() {
        let mut seen = Vec::new();
        let exit = run(
            "echo '{\"n\":1}'; echo noise; echo; echo '{\"n\":2}'; echo oops >&2; exit 3",
            |event| {
                seen.push(event["n"].as_i64().unwrap());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(seen, [1, 2]);
        assert_eq!(exit.status.code(), Some(3));
        assert_eq!(exit.stderr, "oops");
    }

    #[test]
    fn an_error_event_ends_the_program_early() {
        let start = Instant::now();
        let result = run("echo '{}'; sleep 30", |_| Err("bad".to_string()));
        assert_eq!(result.err().as_deref(), Some("bad"));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn cancelling_stops_a_silent_cli_and_its_helpers() {
        let cancel = Arc::new(AtomicBool::new(false));
        let (mut process, helper) = silent_cli(cancel.clone(), Duration::from_secs(20));
        assert!(is_alive(&helper));

        let start = Instant::now();
        cancel.store(true, Ordering::SeqCst);
        // Reaches end of file only once every process holding the pipe is gone.
        let mut rest = String::new();
        let mut stdout = process.child.stdout.take().unwrap();
        stdout.read_to_string(&mut rest).unwrap();
        assert!(!process.wait().unwrap().success());
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_dies(&helper);
    }

    #[test]
    fn timeout_and_early_drop_also_stop_the_group() {
        let never = Arc::new(AtomicBool::new(false));
        let (mut process, helper) = silent_cli(never.clone(), Duration::from_millis(200));
        assert!(!process.wait().unwrap().success());
        assert_dies(&helper);

        let (process, helper) = silent_cli(never, Duration::from_secs(20));
        drop(process);
        assert_dies(&helper);
    }
}
