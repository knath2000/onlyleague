use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(100);

/// A provider CLI running in its own process group. The whole group is killed as soon as the
/// request is cancelled, when the timeout passes, or when this is dropped before the process
/// finished. Killing the group matters because the CLIs can start helpers that would otherwise
/// keep running and hold the output pipe open.
pub struct CliProcess {
    pub child: Child,
    done: Arc<AtomicBool>,
    watcher: Option<std::thread::JoinHandle<()>>,
    reaped: bool,
}

impl CliProcess {
    pub fn spawn(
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

    pub fn wait(&mut self) -> std::io::Result<ExitStatus> {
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
    use std::io::{BufRead, BufReader, Read};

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
