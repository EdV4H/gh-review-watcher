//! The connection to the daemon's socket, as a stream that reconnects.

use ghrw_proto::{self as proto, ClientMsg, ServerMsg};
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

const RETRY: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub enum Event {
    /// Connected; requests go into the sender.
    Up(mpsc::UnboundedSender<ClientMsg>),
    Msg(Box<ServerMsg>),
    /// Nobody there, or the connection was cut. Tried again by itself.
    Down,
}

/// Which connection this is; a new `attempt` drops the old one and connects
/// right away.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    pub path: PathBuf,
    pub attempt: u64,
}

pub fn connect(target: &Target) -> impl Stream<Item = Event> {
    let path = target.path.clone();
    iced::stream::channel(100, async move |mut out: Sender<Event>| loop {
        if let Ok(stream) = UnixStream::connect(&path).await {
            talk(stream, &mut out).await;
        }
        if out.send(Event::Down).await.is_err() {
            return;
        }
        tokio::time::sleep(RETRY).await;
    })
}

/// Until either side goes away.
async fn talk(stream: UnixStream, out: &mut Sender<Event>) {
    let (tx, mut requests) = mpsc::unbounded_channel();
    if out.send(Event::Up(tx)).await.is_err() {
        return;
    }
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { return };
                // A line this client cannot read is skipped, not fatal.
                if let Ok(msg) = proto::decode::<ServerMsg>(&line) {
                    if out.send(Event::Msg(Box::new(msg))).await.is_err() {
                        return;
                    }
                }
            }
            request = requests.recv() => {
                let Some(request) = request else { return };
                if write.write_all(proto::encode(&request).as_bytes()).await.is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::StreamExt;
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn receives_sends_and_reconnects() {
        let dir = std::env::temp_dir().join(format!("ghrw-gui-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.sock");
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let mut events = Box::pin(connect(&Target {
            path: path.clone(),
            attempt: 0,
        }));

        let daemon = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let hello = proto::encode(&ServerMsg::Hello { version: 1, pid: 7 });
            write.write_all(b"{\"type\":\"future\"}\n").await.unwrap();
            write.write_all(hello.as_bytes()).await.unwrap();
            let line = BufReader::new(read).lines().next_line().await.unwrap();
            (listener, line.unwrap())
        });

        let Some(Event::Up(tx)) = events.next().await else {
            panic!("not connected")
        };
        let Some(Event::Msg(msg)) = events.next().await else {
            panic!("no message")
        };
        assert_eq!(*msg, ServerMsg::Hello { version: 1, pid: 7 });
        tx.send(ClientMsg::Refresh).unwrap();
        // The request is written while the stream is polled, and the daemon
        // hangs up after reading it.
        assert!(matches!(events.next().await, Some(Event::Down)));
        let (_listener, line) = daemon.await.unwrap();
        assert_eq!(line, r#"{"type":"refresh"}"#);
        assert!(matches!(events.next().await, Some(Event::Up(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
