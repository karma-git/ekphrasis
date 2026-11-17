//! The built-in web server: start, stop, status (requirement R2, design §4.4).

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use photo_codex::app::App;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerStatus {
    Stopped,
    Starting,
    Running(SocketAddr),
    Failed(String),
}

impl ServerStatus {
    pub fn label(&self) -> String {
        match self {
            ServerStatus::Stopped => crate::i18n::tr("Сервер остановлен").into(),
            ServerStatus::Starting => crate::i18n::tr("Сервер запускается…").into(),
            ServerStatus::Running(addr) => crate::trf!(
                "Сервер работает на :{}",
                "Server running on :{}",
                addr.port()
            ),
            ServerStatus::Failed(e) => crate::trf!("Ошибка сервера: {e}", "Server error: {e}"),
        }
    }
    pub fn url(&self) -> Option<String> {
        match self {
            ServerStatus::Running(addr) => Some(format!("http://{addr}")),
            _ => None,
        }
    }
    pub fn is_running(&self) -> bool {
        matches!(self, ServerStatus::Running(_))
    }
}

#[derive(Default)]
struct Inner {
    status: Option<ServerStatus>,
    stop: Option<CancellationToken>,
    join: Option<JoinHandle<pc_core::Result<()>>>,
}

/// Shared handle; cheap to clone into tasks.
#[derive(Clone, Default)]
pub struct ServerCtl(Arc<Mutex<Inner>>, Arc<tokio::sync::Mutex<()>>);

impl std::fmt::Debug for ServerCtl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ServerCtl({:?})", self.status())
    }
}

impl ServerCtl {
    pub fn status(&self) -> ServerStatus {
        self.0
            .lock()
            .unwrap()
            .status
            .clone()
            .unwrap_or(ServerStatus::Stopped)
    }

    fn set(&self, status: ServerStatus) -> ServerStatus {
        self.0.lock().unwrap().status = Some(status.clone());
        status
    }

    /// Start on `127.0.0.1:port`; a running server is stopped first. Needs a tokio runtime.
    pub async fn start(&self, app: App, port: u16) -> ServerStatus {
        let _operation = self.1.lock().await;
        self.stop_inner().await;
        self.set(ServerStatus::Starting);
        let stop = CancellationToken::new();
        match photo_codex::web::serve_until(app, port, stop.clone()).await {
            Ok(handle) => {
                tracing::info!("server on http://{}", handle.addr);
                let mut inner = self.0.lock().unwrap();
                inner.stop = Some(stop);
                inner.join = Some(handle.join);
                inner.status = Some(ServerStatus::Running(handle.addr));
                ServerStatus::Running(handle.addr)
            }
            Err(e) => {
                tracing::error!("server on port {port}: {e}");
                let text = match &e {
                    pc_core::Error::Io(io) if io.kind() == std::io::ErrorKind::AddrInUse => {
                        crate::trf!("Порт {port} занят", "Port {port} is in use")
                    }
                    _ => e.to_string(),
                };
                self.set(ServerStatus::Failed(text))
            }
        }
    }

    /// Stop and wait up to 3 s. Jobs keep running: they do not belong to the server.
    pub async fn stop(&self) -> ServerStatus {
        let _operation = self.1.lock().await;
        self.stop_inner().await
    }

    async fn stop_inner(&self) -> ServerStatus {
        let (stop, join) = {
            let mut inner = self.0.lock().unwrap();
            (inner.stop.take(), inner.join.take())
        };
        if let Some(stop) = stop {
            stop.cancel();
        }
        if let Some(mut join) = join {
            if tokio::time::timeout(Duration::from_secs(3), &mut join)
                .await
                .is_err()
            {
                tracing::warn!("server did not stop in 3 s");
                join.abort();
                let _ = join.await;
            }
        }
        self.set(ServerStatus::Stopped)
    }
}

/// Whether a Photo Codex server answers on `127.0.0.1:port` (requirement R12.3).
pub async fn probe_photo_codex(port: u16) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let attempt = async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await?;
        let mut body = Vec::new();
        stream.take(256 * 1024).read_to_end(&mut body).await?;
        Ok::<_, std::io::Error>(String::from_utf8_lossy(&body).contains("Photo Codex"))
    };
    tokio::time::timeout(Duration::from_secs(2), attempt)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false)
}

/// Open `url` in the default browser.
pub fn open_in_browser(url: &str) {
    if let Err(e) = std::process::Command::new("open").arg(url).spawn() {
        tracing::error!("open {url}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::fake_app;

    #[tokio::test(flavor = "multi_thread")]
    async fn start_stop_and_busy_port() {
        let (_t, app) = fake_app();
        let ctl = ServerCtl::default();
        assert_eq!(ctl.status(), ServerStatus::Stopped);
        let ServerStatus::Running(addr) = ctl.start(app.clone(), 0).await else {
            panic!("{:?}", ctl.status());
        };
        assert!(addr.ip().is_loopback());
        assert!(probe_photo_codex(addr.port()).await);

        let other = ServerCtl::default();
        let status = other.start(app.clone(), addr.port()).await;
        assert_eq!(
            status,
            ServerStatus::Failed(format!("Порт {} занят", addr.port()))
        );
        assert!(status.label().contains("занят"));

        assert_eq!(ctl.stop().await, ServerStatus::Stopped);
        assert!(!probe_photo_codex(addr.port()).await);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn overlapping_starts_are_serialized() {
        let (_root, app) = fake_app();
        let port = {
            let socket = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            socket.local_addr().unwrap().port()
        };
        let ctl = ServerCtl::default();
        let (first, second) = tokio::join!(ctl.start(app.clone(), port), ctl.start(app, port));
        assert!(first.is_running() && second.is_running());
        assert!(probe_photo_codex(port).await);
        ctl.stop().await;
    }
}
