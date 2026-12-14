use std::net::{Ipv4Addr, SocketAddr};

use tokio::signal::unix::{SignalKind, signal};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    tracing_subscriber::fmt().with_target(false).init();

    // The Node server listens on every interface and takes only `PORT`; the container contract is unchanged.
    let port = darkroom::parse_port(std::env::var("PORT").ok().as_deref());
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("listening on http://{}", listener.local_addr()?);

    axum::serve(listener, darkroom::router())
        .with_graceful_shutdown(shutdown())
        .await
}

/// Resolves on SIGTERM (what `docker stop` sends) or SIGINT.
async fn shutdown() {
    let Ok(mut term) = signal(SignalKind::terminate()) else {
        tracing::error!(
            "cannot install the SIGTERM handler; only SIGINT will stop the server cleanly"
        );
        let _ = tokio::signal::ctrl_c().await;
        return;
    };
    tokio::select! {
        _ = term.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    tracing::info!("shutting down");
}
