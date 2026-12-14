use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::Arc;

use tokio::signal::unix::{SignalKind, signal};

use darkroom::{AppState, content::Content};

/// What the process was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    /// Serve the site.
    Serve,
    /// Print the content model as `/content.js` serves it, then exit. `ci/content-diff.sh` uses
    /// this to compare the model without a listener, and the startup checks in `tests/` use it to
    /// see a configuration accepted or refused.
    ContentJs,
    /// Resolve the configuration, report it, and exit non-zero if it is unusable.
    Check,
}

#[tokio::main]
async fn main() -> ExitCode {
    // Logs go to stderr so that `content-js` can put the model, and nothing else, on stdout.
    // `docker logs` shows both streams, so the container's output is unchanged.
    tracing_subscriber::fmt()
        .with_target(false)
        .with_writer(std::io::stderr)
        .init();

    let command = match std::env::args().nth(1).as_deref() {
        None => Command::Serve,
        Some("content-js") => Command::ContentJs,
        Some("check") => Command::Check,
        Some(other) => {
            tracing::error!("unknown command {other:?}; expected `content-js`, `check` or nothing");
            return ExitCode::FAILURE;
        }
    };

    let env = darkroom::environment();
    let (cfg, content) = match darkroom::startup(&env) {
        Ok(ready) => ready,
        Err(e) => {
            // Design §5.1: a broken override is a loud startup failure, not a quietly different site.
            tracing::error!("{e}");
            return ExitCode::FAILURE;
        }
    };
    for diagnostic in &content.diagnostics {
        if diagnostic.is_warning() {
            tracing::warn!("{diagnostic}");
        } else {
            tracing::info!("{diagnostic}");
        }
    }

    match command {
        Command::ContentJs => {
            if let Err(e) = std::io::stdout().write_all(content.to_content_js().as_bytes()) {
                tracing::error!("cannot write the model: {e}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Command::Check => {
            tracing::info!(
                "configuration is usable: {} galler{} and {} social link(s)",
                cfg.galleries.ids().len(),
                if cfg.galleries.ids().len() == 1 {
                    "y"
                } else {
                    "ies"
                },
                content.model["socials"].as_array().map_or(0, Vec::len),
            );
            ExitCode::SUCCESS
        }
        Command::Serve => match serve(cfg.port, content).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                tracing::error!("{e}");
                ExitCode::FAILURE
            }
        },
    }
}

async fn serve(port: u16, content: Content) -> std::io::Result<()> {
    // The Node server listens on every interface and takes only `PORT`; the container contract is unchanged.
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("listening on http://{}", listener.local_addr()?);

    let state = AppState {
        content: Arc::new(content),
    };
    axum::serve(listener, darkroom::router_with(state))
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
