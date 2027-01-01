mod runtime;

use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;

use tokio::signal::unix::{SignalKind, signal};

use darkroom::{AppState, StartupError};
use time::OffsetDateTime;

/// What the process was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    /// Serve the site.
    Serve,
    /// Print the legacy content model for offline comparisons, then exit.
    ContentJs,
    /// Resolve the configuration, report it, and exit non-zero if it is unusable.
    Check,
}

fn main() -> ExitCode {
    // Logs go to stderr so that `content-js` can put the model, and nothing else, on stdout.
    // `docker logs` shows both streams, so the container's output is unchanged.
    tracing_subscriber::fmt()
        .with_target(false)
        .with_writer(std::io::stderr)
        // A disconnected log reader can break stderr. Reporting that failure
        // back to stderr with eprintln! would panic inside the photo watcher.
        .log_internal_errors(false)
        .init();

    let mut args = std::env::args_os().skip(1);
    let mut command = args.next();
    let app_root = if command.as_deref().is_some_and(|arg| arg == "--app-root") {
        let Some(path) = args.next().filter(|path| !path.is_empty()) else {
            tracing::error!("--app-root requires a directory path");
            return ExitCode::FAILURE;
        };
        command = args.next();
        PathBuf::from(path)
    } else {
        PathBuf::from(".")
    };

    let preflight = command
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
        .filter(|arg| matches!(*arg, "check-metadata" | "check-quality"));
    let publication = command
        .as_deref()
        .is_some_and(|arg| arg == "check-publication");
    let unraid = command.as_deref().is_some_and(|arg| arg == "check-unraid");
    if let Err(error) = runtime::drop_privileges() {
        if publication || unraid {
            tracing::error!("Cannot start the check. Verify PUID and PGID.");
            return ExitCode::from(2);
        }
        tracing::error!("cannot set process credentials: {error}");
        return ExitCode::from(if preflight.is_some() { 2 } else { 1 });
    }

    if unraid {
        if args.next().is_some() {
            tracing::error!("usage: darkroom check-unraid (supply saved XML on standard input)");
            return ExitCode::from(2);
        }
        let Ok(status) = darkroom::check_unraid(std::io::stdin().lock(), std::io::stdout().lock())
        else {
            tracing::error!("Cannot read the template or write the report.");
            return ExitCode::from(2);
        };
        return ExitCode::from(status);
    }

    if publication {
        let out = std::io::stdout().lock();
        let result = match args.next() {
            None => darkroom::check_publication(&app_root, out),
            Some(flag) if flag == "--html" && args.next().is_none() => {
                darkroom::check_publication_html(&app_root, out)
            }
            Some(flag) if flag == "--duplicates" && args.next().is_none() => {
                darkroom::check_publication_with_duplicates(&app_root, out)
            }
            _ => {
                tracing::error!(
                    "usage: darkroom check-publication [--html | --duplicates] (uses PHOTOS_DIR)"
                );
                return ExitCode::from(2);
            }
        };
        let Ok(status) = result else {
            tracing::error!("Incomplete publication check. Cannot write the report.");
            return ExitCode::from(2);
        };
        return ExitCode::from(status);
    }

    // Staged originals are independent of the site, including its .env and secrets.
    if let Some(command) = preflight {
        let Some(root) = args
            .next()
            .filter(|s| !s.is_empty() && args.next().is_none())
        else {
            tracing::error!("usage: darkroom {command} DIRECTORY");
            return ExitCode::from(2);
        };
        let out = std::io::stdout().lock();
        let (kind, result) = if command == "check-quality" {
            (
                "quality",
                darkroom::photos::check_quality(root.as_ref(), out).map(|report| report.status()),
            )
        } else {
            (
                "metadata",
                darkroom::photos::check_metadata(root.as_ref(), out),
            )
        };
        let Ok(status) = result else {
            tracing::error!("incomplete {kind} check: cannot read directory or write report");
            return ExitCode::from(2);
        };
        return ExitCode::from(status);
    }

    run(&app_root, command.as_deref())
}

fn run(app_root: &std::path::Path, command: Option<&std::ffi::OsStr>) -> ExitCode {
    if command.is_none() {
        let build = option_env!("DARKROOM_BUILD_INFO")
            .filter(|info| !info.is_empty())
            .unwrap_or("version=local revision=unknown build-date=unknown");
        tracing::info!("Darkroom {build}");
        tracing::info!(
            "Supports gallery layouts, photo captions, watermarks and publication checks"
        );
    }
    let env = match darkroom::environment_at(app_root) {
        Ok(env) => env,
        Err(error) => {
            tracing::error!(
                "cannot read .env: {error}. Give the app user read access to .env and access to its parent folder."
            );
            return ExitCode::FAILURE;
        }
    };
    let command = match command {
        None => Command::Serve,
        Some(arg) if arg == "content-js" => Command::ContentJs,
        Some(arg) if arg == "check" => Command::Check,
        Some(arg) if arg == "--healthcheck" => {
            return match runtime::healthcheck(darkroom::parse_port(env.raw("PORT"))) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    tracing::error!("healthcheck failed: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some(_) => {
            tracing::error!(
                "unknown command. Use `content-js`, `check`, `check-unraid`, `check-publication`, `check-metadata`, `check-quality`, `--healthcheck` or no command"
            );
            return ExitCode::FAILURE;
        }
    };
    let (cfg, content) = match darkroom::startup_at(&env, app_root) {
        Ok(ready) => ready,
        Err(e) => {
            if let StartupError::Content {
                legacy_warning: Some(warning),
                ..
            } = &e
            {
                tracing::warn!("{warning}");
            }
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
            darkroom::check_favicon(&cfg);
            let galleries = content.model["categories"].as_array().map_or(0, Vec::len);
            tracing::info!(
                "configuration is usable: {} galler{} and {} social link(s)",
                galleries,
                if galleries == 1 { "y" } else { "ies" },
                content.model["socials"].as_array().map_or(0, Vec::len),
            );
            ExitCode::SUCCESS
        }
        Command::Serve => match serve(cfg, content) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                tracing::error!("{e}");
                ExitCode::FAILURE
            }
        },
    }
}

#[tokio::main]
async fn serve(
    mut cfg: darkroom::config::Config,
    content: darkroom::content::Content,
) -> std::io::Result<()> {
    runtime::check_readable(&cfg.photos_dir, "PHOTOS_DIR", "Path 01: Photos → /photos");
    runtime::check_readable(&cfg.config_dir, "CONFIG_DIR", "Path 03: Config → /config");
    let fallback = runtime::cache_fallback(&cfg.cache_dir);
    if let Some(temp) = &fallback {
        cfg.cache_dir = temp.path().to_owned();
    }
    tracing::info!(
        "serving site (uid={} gid={})",
        rustix::process::geteuid().as_raw(),
        rustix::process::getegid().as_raw()
    );
    let port = cfg.port;
    let early_hints = cfg.http.early_hints;
    rayon::ThreadPoolBuilder::new()
        .num_threads(cfg.encode_concurrency)
        .thread_name(|n| format!("photo-{n}"))
        .start_handler(|_| {
            // Linux derives best-effort I/O priority 7 from nice 19.
            if let Err(error) = rustix::process::setpriority_process(None, 19) {
                tracing::warn!("cannot lower encoder priority: {error}");
            }
        })
        .build_global()
        .map_err(std::io::Error::other)?;
    let state = AppState::new(&cfg, content, OffsetDateTime::now_utc().year())?;
    let watch = state.clone().watch(cfg)?;
    // The Node server listens on every interface and takes only `PORT`; the container contract is unchanged.
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("listening on http://{}", listener.local_addr()?);

    let app =
        darkroom::router_with(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let watcher = tokio::spawn(watch);
    let result = if early_hints {
        // TapIo provides Axum’s ConnectInfo implementation for custom listeners.
        use axum::serve::ListenerExt as _;
        let listener = state.hint_listener(listener);
        axum::serve(listener.tap_io(|_| {}), app)
            .with_graceful_shutdown(shutdown())
            .await
    } else {
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown())
            .await
    };
    watcher.abort();
    result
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
