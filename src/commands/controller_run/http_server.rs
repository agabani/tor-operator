use std::net::SocketAddr;

use axum::{Router, routing::get};
use tokio::net::TcpListener;

use crate::commands::shutdown_signal::shutdown_signal;

/// # Errors
///
/// Returns an error if the TCP listener fails to bind or the server encounters an I/O error.
pub(super) async fn run(addr: SocketAddr) -> std::io::Result<()> {
    let app = Router::new()
        .route("/livez", get(handler))
        .route("/readyz", get(handler));

    let listener = TcpListener::bind(&addr).await?;

    tracing::info!(name: "tor_operator.server.started", "server started on {addr}");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!(name: "tor_operator.server.stopped", "server stopped");

    Ok(())
}

async fn handler() {}
