//! One window per user: a second start tells the first one what to do. That
//! is also how a desktop shortcut opens and closes the window.

use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Show,
    Toggle,
    /// Only make sure that it runs.
    Nothing,
}

impl Request {
    fn word(self) -> &'static str {
        match self {
            Request::Show => "show",
            Request::Toggle => "toggle",
            Request::Nothing => "nothing",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        [Request::Show, Request::Toggle, Request::Nothing]
            .into_iter()
            .find(|r| r.word() == word)
    }
}

/// The socket, until [`requests`] takes it.
static LISTENER: Mutex<Option<UnixListener>> = Mutex::new(None);

/// Become the one that runs (`true`), or pass `request` to the one that does.
pub fn claim(path: &Path, request: Request) -> Result<bool, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let listener = match UnixListener::bind(path) {
        Ok(l) => l,
        Err(e) if e.kind() == ErrorKind::AddrInUse => {
            if let Ok(mut running) = UnixStream::connect(path) {
                running
                    .write_all(format!("{}\n", request.word()).as_bytes())
                    .map_err(fail)?;
                return Ok(false);
            }
            // Left over from one that was killed.
            std::fs::remove_file(path).map_err(fail)?;
            UnixListener::bind(path).map_err(fail)?
        }
        Err(e) => return Err(fail(e)),
    };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(fail)?;
    listener.set_nonblocking(true).map_err(fail)?;
    *LISTENER.lock().unwrap() = Some(listener);
    Ok(true)
}

/// What later starts ask for.
pub fn requests() -> impl Stream<Item = Request> {
    iced::stream::channel(10, async |mut out: Sender<Request>| {
        let listener = LISTENER.lock().unwrap().take();
        let Some(Ok(listener)) = listener.map(tokio::net::UnixListener::from_std) else {
            return;
        };
        while let Ok((stream, _)) = listener.accept().await {
            let mut line = String::new();
            let _ = BufReader::new(stream.take(64)).read_line(&mut line).await;
            if let Some(request) = Request::from_word(line.trim()) {
                if out.send(request).await.is_err() {
                    return;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::StreamExt;

    #[tokio::test]
    async fn the_second_start_talks_to_the_first() {
        let dir = std::env::temp_dir().join(format!("ghrw-gui-control-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gui.sock");
        let _ = std::fs::remove_file(&path);
        // A socket file nobody listens on does not keep it from starting.
        drop(UnixListener::bind(&path).unwrap());
        assert_eq!(claim(&path, Request::Show), Ok(true));
        let mut requests = Box::pin(requests());
        assert_eq!(claim(&path, Request::Toggle), Ok(false));
        assert_eq!(requests.next().await, Some(Request::Toggle));
        assert_eq!(claim(&path, Request::Show), Ok(false));
        assert_eq!(requests.next().await, Some(Request::Show));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
