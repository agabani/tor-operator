use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Instant,
};

use axum::{Router, extract::State, http::StatusCode, routing::get};
use socket2::{Domain, Socket, Type};
use tokio::net::TcpListener;

use crate::{commands::shutdown_signal::shutdown_signal, kubernetes::Health};

/// Connections waiting to be accepted, as many as tokio allows by default.
const BACKLOG: i32 = 1024;

/// # Errors
///
/// Returns an error if the TCP listener fails to bind or the server encounters an I/O error.
pub(super) async fn run(port: u16, health: Health) -> std::io::Result<()> {
    let app = Router::new()
        .route("/livez", get(livez))
        .route("/readyz", get(readyz))
        .with_state(health);

    let listener = bind(port)?;

    tracing::info!(
        name: "tor_operator.server.started",
        "server started on {}",
        listener.local_addr()?
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!(name: "tor_operator.server.stopped", "server stopped");

    Ok(())
}

/// Listens on `port` of every address: IPv4 and IPv6 on one socket, or IPv4 only where the kernel
/// has no IPv6.
fn bind(port: u16) -> std::io::Result<TcpListener> {
    let (socket, ip) = match Socket::new(Domain::IPV6, Type::STREAM, None) {
        Ok(socket) => {
            socket.set_only_v6(false)?;
            (socket, IpAddr::from(Ipv6Addr::UNSPECIFIED))
        }
        Err(_) => (
            Socket::new(Domain::IPV4, Type::STREAM, None)?,
            Ipv4Addr::UNSPECIFIED.into(),
        ),
    };
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::new(ip, port).into())?;
    socket.listen(BACKLOG)?;
    TcpListener::from_std(socket.into())
}

async fn livez() {}

/// Ready once every controller has seen its resources, and while none keeps failing to watch them.
async fn readyz(State(health): State<Health>) -> StatusCode {
    if health.is_ready(Instant::now()) {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use tokio::net::TcpStream;

    use super::*;

    #[tokio::test]
    async fn bind_ipv4_connection_returns_accepted() {
        // Arrange
        let listener = bind(0).unwrap();
        let port = listener.local_addr().unwrap().port();

        // Act
        let actual = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await;

        // Assert
        assert!(actual.is_ok());
    }

    #[tokio::test]
    async fn readyz_synced_controllers_returns_ok() {
        // Arrange
        let health = Health::default();
        health.register().synced();

        // Act
        let actual = readyz(State(health)).await;

        // Assert
        assert_eq!(actual, StatusCode::OK);
    }

    #[tokio::test]
    async fn readyz_unsynced_controller_returns_unavailable() {
        // Arrange
        let health = Health::default();
        health.register();

        // Act
        let actual = readyz(State(health)).await;

        // Assert
        assert_eq!(actual, StatusCode::SERVICE_UNAVAILABLE);
    }
}
