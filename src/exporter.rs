//! Wiring: the game session, the passphrase file and the HTTP endpoint.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use axum::Router;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use sc_telemetry_client::{ConnectionStatus, Passphrase, Receivers, stream};

use crate::session::{self, Dial};

use crate::exposition::CONTENT_TYPE;
use crate::render::{Snapshot, render};
use crate::stats::Stats;

/// How often the passphrase file is checked for a new passphrase.
const PASSPHRASE_POLL: Duration = Duration::from_secs(5);

/// Where the passphrase comes from.
#[derive(Clone, Debug)]
pub enum PassphraseSource {
    /// Fixed text, for example from an environment variable.
    Text(String),
    /// A file holding the passphrase. It is read again when it changes, so a regenerated
    /// passphrase only needs to be pasted into the file.
    File(PathBuf),
}

impl PassphraseSource {
    /// Reads the raw text. A missing file reads as empty.
    async fn read(&self) -> anyhow::Result<String> {
        match self {
            Self::Text(text) => Ok(text.clone()),
            Self::File(path) => match tokio::fs::read_to_string(path).await {
                Ok(text) => Ok(text),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
                Err(err) => Err(err).with_context(|| format!("cannot read passphrase file {}", path.display())),
            },
        }
    }
}

/// Exporter configuration.
#[derive(Clone, Debug)]
pub struct Config {
    /// Address of the game telemetry service.
    pub telemetry_addr: String,
    pub passphrase: PassphraseSource,
    /// Address of the HTTP endpoint for Prometheus.
    pub listen: SocketAddr,
}

/// State shared between the game supervisor and the HTTP handler.
#[derive(Clone)]
pub struct Shared {
    receivers: Arc<RwLock<Receivers>>,
    stats: Arc<Mutex<Stats>>,
    addr: Arc<str>,
}

impl Shared {
    fn new(addr: &str, receivers: Receivers) -> Self {
        Self {
            receivers: Arc::new(RwLock::new(receivers)),
            stats: Arc::new(Mutex::new(Stats::new())),
            addr: Arc::from(addr),
        }
    }

    /// Renders the metrics text for one scrape.
    pub fn scrape(&self) -> String {
        let receivers = self.receivers.read().expect("receivers lock").clone();
        let status = receivers.status.borrow().clone();
        let contract = receivers.contract.borrow().clone();
        let frame = receivers.frames.borrow();
        let stats = self.stats.lock().expect("stats lock");
        render(&Snapshot {
            status: &status,
            frame: frame.as_ref(),
            contract: &contract,
            stats: &stats,
            addr: &self.addr,
            now: Instant::now(),
        })
    }
}

/// Runs the exporter until Ctrl+C.
pub async fn run(config: Config) -> anyhow::Result<()> {
    let (_, placeholder) = stream::channels();
    let shared = Shared::new(&config.telemetry_addr, placeholder);

    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.listen))?;
    tracing::info!(listen = %config.listen, telemetry = %config.telemetry_addr, "serving metrics at /metrics");

    let supervisor = tokio::spawn(supervise(config.clone(), shared.clone()));

    let app = Router::new()
        .route("/metrics", get(metrics))
        .route("/", get(index))
        .with_state(shared);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("shutting down");
        })
        .await
        .context("HTTP server failed")?;

    supervisor.abort();
    Ok(())
}

async fn metrics(State(shared): State<Shared>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, CONTENT_TYPE)], shared.scrape())
}

async fn index() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        "<!DOCTYPE html><title>sc-analytics</title><h1>sc-analytics</h1>\
         <p>Unofficial Prometheus exporter for Star Citizen game telemetry.</p>\
         <p><a href=\"/metrics\">/metrics</a></p>",
    )
}

/// Keeps one game session loop running, and starts a new one when the passphrase changes.
pub async fn supervise(config: Config, shared: Shared) {
    let mut after_rejection = false;
    loop {
        let raw = match config.passphrase.read().await {
            Ok(raw) => raw,
            Err(err) => {
                tracing::error!("{err:#}");
                tokio::time::sleep(PASSPHRASE_POLL).await;
                continue;
            }
        };
        let passphrase = match Passphrase::parse(&raw) {
            Ok(Some(passphrase)) => passphrase,
            Ok(None) => {
                tracing::warn!(
                    "no telemetry passphrase yet; copy it from Options > Comms, FOIP, VR & Head Tracking > Game Telemetry Passphrase"
                );
                wait_for_change(&config.passphrase, &raw).await;
                continue;
            }
            Err(err) => {
                tracing::error!(%err, "the telemetry passphrase is not valid");
                wait_for_change(&config.passphrase, &raw).await;
                continue;
            }
        };

        let (senders, receivers) = stream::channels();
        *shared.receivers.write().expect("receivers lock") = receivers.clone();
        let task = tokio::spawn(session::run(
            Dial {
                addr: config.telemetry_addr.clone(),
                passphrase,
                after_rejection,
            },
            senders,
            Arc::clone(&shared.stats),
        ));

        wait_for_change(&config.passphrase, &raw).await;
        tracing::info!("the telemetry passphrase changed; reconnecting");
        after_rejection = *receivers.status.borrow() == ConnectionStatus::Unauthenticated;
        task.abort();
        shared.stats.lock().expect("stats lock").break_continuity();
    }
}

/// Returns once the passphrase source holds text other than `current`. Never returns for fixed text.
async fn wait_for_change(source: &PassphraseSource, current: &str) {
    if matches!(source, PassphraseSource::Text(_)) {
        std::future::pending::<()>().await;
    }
    loop {
        tokio::time::sleep(PASSPHRASE_POLL).await;
        match source.read().await {
            Ok(text) if text.trim() != current.trim() => return,
            Ok(_) => {}
            Err(err) => tracing::warn!("{err:#}"),
        }
    }
}
