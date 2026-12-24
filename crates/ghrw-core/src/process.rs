//! Running a command to completion, but never waiting for it forever.

use std::io::{self, Read};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Like [`Command::output`], but gives up after `limit`: the command and
/// anything it started are killed and the error is `TimedOut`.
pub fn output_within(cmd: &mut Command, limit: Duration) -> io::Result<Output> {
    #[cfg(unix)]
    {
        // Its own group, so a wrapper script's children can be killed too.
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = read_all(child.stdout.take());
    let stderr = read_all(child.stderr.take());

    let deadline = Instant::now() + limit;
    let finished = (|| -> Option<io::Result<Output>> {
        let left = || deadline.saturating_duration_since(Instant::now());
        // The pipes close when the command is done, so wait on those first.
        let stdout = stdout.recv_timeout(left()).ok()?;
        let stderr = stderr.recv_timeout(left()).ok()?;
        let status = match wait_until(&mut child, deadline) {
            Ok(status) => status?,
            Err(e) => return Some(Err(e)),
        };
        Some(Ok(Output {
            status,
            stdout,
            stderr,
        }))
    })();
    finished.unwrap_or_else(|| {
        kill_group(&mut child);
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("no answer within {} seconds", limit.as_secs()),
        ))
    })
}

/// Read a pipe to its end on another thread. A thread whose pipe never
/// closes is left behind rather than waited for.
fn read_all(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });
    rx
}

fn wait_until(child: &mut Child, deadline: Instant) -> io::Result<Option<ExitStatus>> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn kill_group(child: &mut Child) {
    // SAFETY: plain system call. The child has not been waited for, so its
    // pid, which is also its group's id, cannot have been reused.
    #[cfg(unix)]
    unsafe {
        libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn returns_output_and_status() {
        let out = output_within(
            &mut sh("echo out; echo err >&2; exit 3"),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(out.stdout, b"out\n");
        assert_eq!(out.stderr, b"err\n");
        assert_eq!(out.status.code(), Some(3));
    }

    #[test]
    fn large_output_does_not_block() {
        let out = output_within(
            &mut sh("head -c 1000000 /dev/zero"),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(out.stdout.len(), 1_000_000);
    }

    /// A command that never answers, started through a wrapper that would
    /// keep the pipes open if only the wrapper were killed.
    #[test]
    fn gives_up_and_kills_the_whole_group() {
        let marker = std::env::temp_dir().join(format!("ghrw-hang-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let start = Instant::now();
        let err = output_within(
            &mut sh(&format!("(sleep 2; touch {}) & wait", marker.display())),
            Duration::from_millis(300),
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(2));
        // Were the inner shell alive, it would leave the marker by now.
        std::thread::sleep(Duration::from_millis(2500));
        assert!(!marker.exists(), "the inner command is still running");
    }
}
