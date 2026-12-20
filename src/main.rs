use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Context as _;
use clap::Parser;
use sc_analytics::exporter::{self, Config, PassphraseSource};
use tracing_subscriber::EnvFilter;

/// Unofficial Prometheus exporter for the local game telemetry service of Star Citizen.
///
/// Turn on Options > Comms, FOIP, VR & Head Tracking > Game Telemetry in the game, copy the
/// Game Telemetry Passphrase into a file, and point --passphrase-file at it.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    /// Address of the game telemetry service.
    #[arg(long, env = "SC_TELEMETRY_ADDR", default_value = "127.0.0.1:2942")]
    telemetry_addr: String,

    /// File that holds the telemetry passphrase. Read again when it changes.
    #[arg(long, env = "SC_TELEMETRY_PASSPHRASE_FILE", conflicts_with = "passphrase")]
    passphrase_file: Option<PathBuf>,

    /// The telemetry passphrase. Prefer --passphrase-file: other programs can read command lines.
    #[arg(long, env = "SC_TELEMETRY_PASSPHRASE", hide_env_values = true)]
    passphrase: Option<String>,

    /// Address for the Prometheus endpoint. The default only accepts connections from this
    /// computer; use 0.0.0.0:9942 to let a Prometheus server on another computer scrape it.
    #[arg(long, env = "SC_ANALYTICS_LISTEN", default_value = "127.0.0.1:9942")]
    listen: SocketAddr,

    /// Append logs to this file instead of writing them to the console. Useful when the exporter
    /// runs in the background, for example as a scheduled task.
    #[arg(long, env = "SC_ANALYTICS_LOG_FILE")]
    log_file: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sc_telemetry_client=error"));
    if let Some(path) = &args.log_file {
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .with_context(|| format!("cannot open log file {}", path.display()))?;
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .init();
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            // No colour codes when the output is redirected.
            .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
            .init();
    }
    let passphrase = match (args.passphrase_file, args.passphrase) {
        (Some(path), _) => PassphraseSource::File(path),
        (None, Some(text)) => PassphraseSource::Text(text),
        (None, None) => anyhow::bail!(
            "give the telemetry passphrase with --passphrase-file <path> (or SC_TELEMETRY_PASSPHRASE_FILE)"
        ),
    };

    exporter::run(Config {
        telemetry_addr: args.telemetry_addr,
        passphrase,
        listen: args.listen,
    })
    .await
}
