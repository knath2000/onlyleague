use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Kill a child process by pid if it outlives the timeout. Dropping the guard marks the
/// process as finished, so a normally completed or cancelled run is never killed later.
pub struct Watchdog {
    done: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Watchdog {
    pub fn start(pid: u32, timeout: Duration) -> Self {
        let done = Arc::new(AtomicBool::new(false));
        let done_thread = done.clone();
        let handle = std::thread::spawn(move || {
            let start = Instant::now();
            while start.elapsed() < timeout {
                if done_thread.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            if !done_thread.load(Ordering::Relaxed) {
                eprintln!("[onlyleague] CLI timeout: killing pid {pid}");
                let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
            }
        });
        Self {
            done,
            handle: Some(handle),
        }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
