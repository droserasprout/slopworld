//! Daemon startup, background services, HTTP authentication, and shutdown.

mod activity;
mod agent_templates;
mod api;
mod application;
mod audio;
mod benchmark;
mod checks;
mod cli;
#[path = "shared/cli_styles.rs"]
mod cli_styles;
mod clock;
mod config;
mod credentials;
mod desktop;
mod doctor;
mod emu;
mod endpoint;
mod fatal;
mod files;
mod flows;
mod fonts;
mod git;
mod host_avatar;
mod jukebox;
mod jukebox_likes;
mod latency;
mod music;
mod paths;
mod perf;
mod presets;
mod process;
mod profiles;
mod prompt;
mod request_timing;
mod runtime;
mod sandbox;
mod session;
#[expect(
    dead_code,
    reason = "the daemon shares path query helpers with the CLIs"
)]
mod shared;
mod shells;
mod storage;
mod storage_id;
mod tasks;
#[cfg(test)]
mod test_allocations;
#[cfg(test)]
mod test_http;
#[cfg(test)]
mod test_support;
mod tmux;
mod usage;
#[cfg(test)]
mod version;
mod worktrees;

use std::sync::Arc;

use anyhow::{Context, Result};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};

use crate::config::Config;
use clap::Parser;

/// After SIGTERM, how long open requests and connections may finish before the daemon exits
/// without them. Clients reconnect to the next daemon; tmux sessions keep running.
const DRAIN: std::time::Duration = std::time::Duration::from_secs(5);
/// How long blocking work (file reads, child waits) may hold the exit after serving ends.
const RUNTIME_SHUTDOWN: std::time::Duration = std::time::Duration::from_secs(2);

fn main() -> Result<()> {
    // `slopd flows-eval` evaluates flow text for the daemon in a limited child process
    // (`flows::engine::isolate`). Hidden from the CLI, and dispatched before any runtime
    // thread starts: its memory limit covers the whole process.
    if std::env::args_os().nth(1).as_deref() == Some(flows::engine::isolate::SUBCOMMAND.as_ref()) {
        return flows::engine::isolate::serve();
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(run());
    // Dropping a runtime waits for every blocking task without limit; a stuck one must not
    // keep a stopping daemon alive until systemd kills it.
    runtime.shutdown_timeout(RUNTIME_SHUTDOWN);
    result
}

/// Colour only a terminal: the journal and `docker logs` would store the escapes in every
/// entry. `NO_COLOR` still wins.
fn init_logging() {
    use std::io::IsTerminal;
    let colors = std::io::stdout().is_terminal()
        && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("SLOPD_LOG")
                .unwrap_or_else(|_| "slopd=info".into()),
        )
        .with_ansi(colors)
        .init();
}

async fn run() -> Result<()> {
    // Local CLI exits and benchmarks must precede configuration and service startup.
    let args = cli::Args::parse();
    if args.perf_bench {
        return benchmark::run();
    }

    init_logging();
    let faults = fatal::install();

    // Reject a misconfigured environment before journal recovery can write to stores.
    runtime::validate_runtime_name()?;

    // Load and validate configuration before starting services.
    let cfg_path = Config::path_in_use();
    let binding = storage::target::StorageBinding::resolved(&cfg_path)?;
    let reservations = storage::startup::reserve(&binding).await?;
    let loaded = storage::layout::load(&binding).await?;
    let cfg = &loaded.config;
    tracing::info!("config: {}", cfg_path.display());
    tracing::info!(
        "runtime: {}",
        if runtime::is_sidecar() {
            runtime::SIDECAR
        } else {
            "native"
        }
    );

    let table = presets::table();
    tracing::info!(
        "presets: {} sandbox, {} command, user files from {}",
        table.sandbox.len(),
        table.commands.len(),
        presets::Table::dir().display()
    );
    drop(table);

    let jukebox = jukebox::catalog();
    tracing::info!(
        "jukebox: {} stations, user files from {}",
        jukebox.stations.len(),
        jukebox::Catalog::dir().display()
    );
    drop(jukebox);

    let git_dirs = cfg
        .projects
        .iter()
        .filter(|project| !project.dir.is_empty())
        .map(|project| std::path::PathBuf::from(crate::config::expand(&project.dir)))
        .collect();
    let bind = cfg.daemon.bind.clone();
    let listener = storage::startup::serving_listener(reservations, &bind).await?;
    let tmux = tmux::Tmux::new(tmux::tmux_socket());
    let services =
        application::Services::load(&loaded.binding.data, &loaded.binding.config, tmux.clone())
            .await?;
    services.browser_sessions.restore(&cfg.daemon.token);
    let (config, storage) = loaded.into_parts();
    let config_authority = Arc::new(application::ConfigAuthority::new(
        config,
        credentials::CredentialStore::load_data(&storage.binding.data).with_context(|| {
            format!(
                "loading grant store for {}",
                storage.binding.settings.display()
            )
        })?,
    ));
    // Listen before sessions start: a signal must not end a start halfway.
    let stop = Arc::new(Stop::new(faults, ShutdownSignals::install()));
    let m = crate::application::startup::start_sessions(
        storage,
        services.clone(),
        tmux,
        config_authority.clone(),
    )
    .await?;
    // Player recovery needs adopted host terminals, before polling or serving requests.
    services
        .music
        .recover(&application::MusicOperations::new(&m))
        .await;

    // Warm Git caches beside startup: writing them can wait long for a busy disk.
    tokio::spawn(git::warm_projects(git_dirs));

    let loops = spawn_loops(&services, &m);

    // Publish discovery information only after the listener is bound.
    // Timing is outermost so authentication and error normalization count toward the total.
    let app = api::router(m.clone())
        .layer(middleware::from_fn_with_state(m.clone(), auth))
        .layer(middleware::from_fn(api::protobuf::normalize_errors))
        .layer(middleware::from_fn(request_timing::track))
        .merge(api::browser_auth::public_routes(m.clone()))
        .merge(api::web_bundle::router());

    tracing::info!("listening on http://{bind}");
    endpoint::write(&bind, &m.config_authority.snapshot().await.daemon.token).await?;

    let served = serve(listener, app, services.clone(), stop.clone()).await;

    // Withdraw even on failure: the descriptor holds the root token and advertises the daemon.
    endpoint::remove();

    // Steps in flight get a short drain; a call cut off resumes at the next start.
    if let Some(engine) = services.flow_engine.get() {
        engine.shutdown().await;
    }
    for running in loops {
        running.abort();
    }
    let saved =
        tokio::task::spawn_blocking(move || services.notifications.flush(RUNTIME_SHUTDOWN)).await;
    if !saved.unwrap_or(false) {
        tracing::warn!("exiting before the notifications were saved");
    }
    served?;
    stop.outcome()
}

/// What ends serving: a signal, or a fault reported through [`fatal::stop`].
struct Stop {
    faults: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<&'static str>>,
    signals: tokio::sync::Mutex<ShutdownSignals>,
    fault: std::sync::OnceLock<&'static str>,
}

impl Stop {
    fn new(
        faults: tokio::sync::mpsc::UnboundedReceiver<&'static str>,
        signals: ShutdownSignals,
    ) -> Self {
        Self {
            faults: tokio::sync::Mutex::new(faults),
            signals: tokio::sync::Mutex::new(signals),
            fault: std::sync::OnceLock::new(),
        }
    }

    async fn requested(&self) {
        let mut faults = self.faults.lock().await;
        let mut signals = self.signals.lock().await;
        tokio::select! {
            () = signals.received() => {}
            Some(reason) = faults.recv() => {
                self.fault.get_or_init(|| reason);
            }
        }
    }

    /// See `fatal`: a non-zero exit lets the service manager restart the daemon.
    fn outcome(&self) -> Result<()> {
        match self.fault.get() {
            Some(reason) => anyhow::bail!("{reason}; exiting so the daemon restarts"),
            None => Ok(()),
        }
    }
}

/// Serve until SIGTERM or Ctrl+C, then let open requests finish for at most [`DRAIN`].
async fn serve(
    listener: tokio::net::TcpListener,
    app: axum::Router,
    services: Arc<application::Services>,
    stop: Arc<Stop>,
) -> std::io::Result<()> {
    // Peer addresses let remote-only work (reply compression) skip loopback clients.
    let (stopping, stopped) = tokio::sync::oneshot::channel();
    let serving = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        stop.requested().await;
        services.radio_listeners.shutdown();
        tracing::info!("shutting down (tmux sessions keep running)");
        if stopping.send(()).is_err() {
            tracing::debug!("serving ended before its drain deadline could start");
        }
    });
    drained(
        std::future::IntoFuture::into_future(serving),
        stopped,
        DRAIN,
    )
    .await
}

/// Usage polling runs even when disabled, so enabling it needs no restart.
fn spawn_loops(
    services: &Arc<application::Services>,
    m: &application::Application,
) -> [tokio::task::AbortHandle; 4] {
    [
        (
            "maintenance",
            services.spawn_maintenance(m.sessions.clone(), m.clone()),
        ),
        (
            "usage polling",
            services.spawn_usage_poll(m.config_authority.daemon_settings()),
        ),
        ("music polling", services.spawn_music_poll()),
        (
            "flow engine",
            flows::engine::daemon::spawn(
                m,
                std::sync::Arc::new(application::flows::StoreCatalog::new(m)),
            ),
        ),
    ]
    .map(|(name, handle)| watch_loop(name, handle, fatal::stop))
}

/// Report a background loop that ends early: these never return, so that is a panic. Nothing
/// restarts a loop in place, so its end is fatal (see [`fatal`]).
fn watch_loop(
    name: &'static str,
    handle: tokio::task::JoinHandle<()>,
    stop: impl FnOnce(&'static str) + Send + 'static,
) -> tokio::task::AbortHandle {
    let abort = handle.abort_handle();
    tokio::spawn(async move {
        match handle.await {
            Err(error) if error.is_cancelled() => return,
            Err(error) => tracing::error!("{name} loop panicked and stopped: {error}"),
            Ok(()) => tracing::error!("{name} loop stopped"),
        }
        stop(name);
    });
    abort
}

/// Serve until `serving` ends, or until `drain` has passed since `stopped` fired: graceful
/// shutdown waits for every open request and connection without limit. If `stopped` is
/// dropped without firing, only `serving` ends it.
async fn drained<F>(
    serving: F,
    stopped: tokio::sync::oneshot::Receiver<()>,
    drain: std::time::Duration,
) -> std::io::Result<()>
where
    F: std::future::Future<Output = std::io::Result<()>>,
{
    let deadline = async move {
        if stopped.await.is_err() {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(drain).await;
    };
    tokio::select! {
        biased;
        served = serving => served,
        () = deadline => {
            tracing::warn!(
                in_flight = ?request_timing::in_flight(),
                "connections still open {:.1}s after shutdown began; exiting without them",
                drain.as_secs_f64()
            );
            Ok(())
        }
    }
}

/// Wait for Ctrl+C or SIGTERM to begin graceful HTTP shutdown.
/// SIGINT and SIGTERM listeners. Once registered, a signal no longer ends the process at
/// once: it is kept until serving watches for it. Registered before sessions start, so a
/// stop during startup lets the sessions finish starting instead of leaving a start halfway
/// (with its placeholder pane), and serving then ends as soon as it begins.
struct ShutdownSignals {
    interrupt: Option<tokio::signal::unix::Signal>,
    terminate: Option<tokio::signal::unix::Signal>,
}

impl ShutdownSignals {
    fn install() -> Self {
        use tokio::signal::unix::{SignalKind, signal};
        let interrupt = signal(SignalKind::interrupt())
            .map_err(|error| {
                tracing::error!("cannot listen for SIGINT: {error:#}");
            })
            .ok();
        let terminate = signal(SignalKind::terminate())
            .map_err(|error| {
                tracing::error!("cannot listen for SIGTERM: {error:#}");
            })
            .ok();
        Self {
            interrupt,
            terminate,
        }
    }

    async fn received(&mut self) {
        // A failed registration disables only that listener. It is never a shutdown event.
        tokio::select! {
            () = receive_signal(&mut self.interrupt) => {}
            () = receive_signal(&mut self.terminate) => {}
        }
    }
}

async fn receive_signal(signal: &mut Option<tokio::signal::unix::Signal>) {
    if let Some(signal) = signal {
        if signal.recv().await.is_some() {
            return;
        }
        tracing::error!("shutdown signal listener closed");
    }
    std::future::pending::<()>().await;
}

/// Attach the token’s capability for handlers, or reject unauthorized requests.
async fn auth(
    State(app): State<application::Application>,
    mut req: Request,
    next: Next,
) -> Response {
    let root_generation = app.config_authority.root_generation();
    let presented = api::presented_token(req.headers());
    // A renewed browser lease sends its cookie back with whatever the handler answers.
    let mut renewal = None;
    // A browser's 401 says why, so the client can tell the user (see `browser_auth::refusal`).
    let mut browser_refused = None;
    let token_request = req.headers().contains_key(api::TOKEN_HEADER);
    let cap = if token_request {
        app.config_authority.resolve_cap(presented.as_deref()).await
    } else {
        match api::browser_auth::cookie_lease(
            &app,
            root_generation,
            req.headers(),
            req.method(),
            req.uri().path(),
        ) {
            Ok(admission) => {
                renewal = admission.renewal;
                Some(credentials::Cap::Browser(admission.lease))
            }
            Err(refused) => {
                browser_refused = Some(refused);
                None
            }
        }
    };
    let Some(cap) = cap.filter(credentials::Cap::is_valid) else {
        if token_request {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        // A lease can also end between admission and this check.
        return api::browser_auth::refusal(
            browser_refused.unwrap_or(application::browser_sessions::AdmitRefused::NoSession),
        );
    };
    if cap.may_create() {
        if root_generation != app.config_authority.root_generation() {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        req.extensions_mut()
            .insert(api::RootGeneration(root_generation));
    }
    req.extensions_mut().insert(cap);
    let mut response = next.run(req).await;
    if let Some(cookie) = renewal {
        response
            .headers_mut()
            .append(axum::http::header::SET_COOKIE, cookie);
    }
    response
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
