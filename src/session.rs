//! The connection to the game: one telemetry stream at a time, with reconnects.
//!
//! The SDK's `stream::spawn` publishes frames through a watch channel, which keeps only the
//! newest frame. When frames arrive in a burst (the game hitches while a ship loads, for
//! example) they replace each other before a consumer sees them, and the events in them are
//! lost. This loop counts every frame before it publishes it. Otherwise it behaves like the SDK
//! task: the same channels, statuses and reconnect delays.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use sc_telemetry_client::stream::AUTH_RETRY_GAP;
use sc_telemetry_client::{
    BACKOFF_MIN, ClientError, ConnectionStatus, ContractLatch, Passphrase, Senders, connect, retry_delay,
    service_client, with_rpc_timeout,
};
use sc_telemetry_proto::v1::TelemetryStreamRequest;

use crate::stats::Stats;

/// What one game connection needs.
pub struct Dial {
    /// Address of the game telemetry service.
    pub addr: String,
    pub passphrase: Passphrase,
    /// Waits [`AUTH_RETRY_GAP`] before the first call, after the game refused a passphrase.
    pub after_rejection: bool,
}

/// Connects to the game and reconnects after each failure, until the game refuses the passphrase.
/// Then it waits forever: only a new passphrase helps, and the caller starts a new loop for it.
pub async fn run(dial: Dial, senders: Senders, stats: Arc<Mutex<Stats>>) {
    if dial.after_rejection {
        tokio::time::sleep(AUTH_RETRY_GAP).await;
    }
    let mut attempt: u32 = 0;
    loop {
        senders.status.send_replace(ConnectionStatus::Connecting);
        let started = Instant::now();
        let outcome = session(&dial, &senders, &stats).await;
        end_session(&senders, &stats);

        match outcome {
            Err(ClientError::Unauthenticated) => {
                senders.status.send_replace(ConnectionStatus::Unauthenticated);
                tracing::error!(
                    "the game refused the passphrase; copy the current one from Options > Comms, FOIP, VR & Head Tracking > Game Telemetry Passphrase"
                );
                std::future::pending::<()>().await;
            }
            Ok(()) => {
                tracing::info!("the game ended the telemetry stream");
                senders.status.send_replace(ConnectionStatus::disconnected());
            }
            Err(error) => {
                tracing::debug!(%error, "not connected to the game");
                senders.status.send_replace(ConnectionStatus::Disconnected {
                    last_error: Some(error.to_string()),
                });
            }
        }

        if started.elapsed() >= BACKOFF_MIN {
            attempt = 0;
        }
        let delay = retry_delay(attempt, tokio::time::Instant::now(), None);
        attempt = attempt.saturating_add(1);
        tokio::time::sleep(delay).await;
    }
}

/// One telemetry stream, from connecting until it ends.
async fn session(dial: &Dial, senders: &Senders, stats: &Mutex<Stats>) -> Result<(), ClientError> {
    let link = connect(&dial.addr, Some(&dial.passphrase)).await?;
    let mut client = service_client(&link);
    let mut stream = with_rpc_timeout(client.telemetry_stream(TelemetryStreamRequest {}))
        .await?
        .into_inner();

    stats.lock().expect("stats lock").sessions_total += 1;
    senders.status.send_replace(ConnectionStatus::Connected);
    tracing::info!("connected to the game telemetry service");

    while let Some(frame) = stream.message().await? {
        stats.lock().expect("stats lock").absorb(&frame, Instant::now());
        senders.contract.send_if_modified(|contract| contract.absorb(&frame));
        senders.frames.send_replace(Some(frame));
    }
    Ok(())
}

/// Clears what only holds during a session, so nothing stale is exported between sessions.
fn end_session(senders: &Senders, stats: &Mutex<Stats>) {
    senders.frames.send_if_modified(|frame| frame.take().is_some());
    senders.contract.send_if_modified(ContractLatch::clear);
    stats.lock().expect("stats lock").break_continuity();
}
