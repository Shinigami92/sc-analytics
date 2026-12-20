//! End to end: the exporter against the SDK's mock telemetry server.

use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

use sc_analytics::exporter::{Config, PassphraseSource, run};
use sc_telemetry_mock::{MockServer, sample_frames};
use sc_telemetry_proto::v1::game_event::GameEventType;
use sc_telemetry_proto::v1::{EventsFrame, FrameHeader, GameEvent, TelemetryStreamResponse};

fn free_port() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap()
}

async fn scrape(addr: SocketAddr) -> Option<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.ok()?;
    stream
        .write_all(b"GET /metrics HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .ok()?;
    let mut body = String::new();
    stream.read_to_string(&mut body).await.ok()?;
    Some(body)
}

async fn scrape_until(addr: SocketAddr, needle: &str) -> String {
    let mut last = String::new();
    for _ in 0..100 {
        if let Some(text) = scrape(addr).await {
            if text.contains(needle) {
                return text;
            }
            last = text;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{needle:?} never appeared; last scrape:\n{last}");
}

#[tokio::test(flavor = "multi_thread")]
async fn exports_frames_from_the_game() {
    let mock = MockServer::builder()
        .frames(sample_frames(1_000))
        .passphrase("test-passphrase")
        .interval(Duration::from_millis(10))
        .start()
        .await;
    let listen = free_port();
    tokio::spawn(run(Config {
        telemetry_addr: mock.addr().to_string(),
        passphrase: PassphraseSource::Text("test-passphrase".to_owned()),
        listen,
    }));

    let text = scrape_until(listen, "sc_actor_heart_rate_bpm").await;
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(text.contains("content-type: text/plain; version=0.0.4"), "{text}");
    assert!(text.contains(&format!("sc_telemetry_connection_status{{addr=\"{}\"}} 2", mock.addr())));
    assert!(text.contains("sc_telemetry_sessions_total 1"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_a_refused_passphrase() {
    let mock = MockServer::builder()
        .frames(sample_frames(10))
        .passphrase("right")
        .start()
        .await;
    let listen = free_port();
    tokio::spawn(run(Config {
        telemetry_addr: mock.addr().to_string(),
        passphrase: PassphraseSource::Text("wrong".to_owned()),
        listen,
    }));

    let text = scrape_until(listen, "} 4\n").await;
    assert!(text.contains(&format!("sc_telemetry_connection_status{{addr=\"{}\"}} 4", mock.addr())));
    assert!(text.contains(&format!("sc_telemetry_up{{addr=\"{}\"}} 0", mock.addr())));
    assert!(!text.contains("sc_actor_heart_rate_bpm"));
}

#[tokio::test(flavor = "multi_thread")]
async fn picks_up_a_new_passphrase_from_the_file() {
    let mock = MockServer::builder()
        .frames(sample_frames(1_000))
        .passphrase("right")
        .interval(Duration::from_millis(10))
        .start()
        .await;
    let dir = std::env::temp_dir().join(format!("sc-analytics-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("passphrase.txt");
    std::fs::write(&file, "wrong\n").unwrap();

    let listen = free_port();
    tokio::spawn(run(Config {
        telemetry_addr: mock.addr().to_string(),
        passphrase: PassphraseSource::File(file.clone()),
        listen,
    }));
    scrape_until(listen, "} 4\n").await;

    std::fs::write(&file, "right\n").unwrap();
    let text = scrape_until(listen, "sc_actor_heart_rate_bpm").await;
    assert!(text.contains(&format!("sc_telemetry_connection_status{{addr=\"{}\"}} 2", mock.addr())));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn counts_the_events_of_every_frame_in_a_burst() {
    // At 1 ms the mock sends frames faster than a consumer of the newest frame alone would see
    // them. Each frame carries one event; after the last frame the mock repeats it, and a
    // repeated sequence number is not counted again.
    let frames = (1..=2_000).map(|sequence| TelemetryStreamResponse {
        header: Some(FrameHeader {
            sequence,
            game_time_unix_ms: 1_000_000 + 50 * i64::try_from(sequence).unwrap(),
        }),
        events: Some(EventsFrame {
            events: vec![GameEvent {
                r#type: GameEventType::ActorEnterSeat as i32,
            }],
        }),
        ..TelemetryStreamResponse::default()
    });
    let mock = MockServer::builder()
        .frames(frames)
        .passphrase("test-passphrase")
        .interval(Duration::from_millis(1))
        .start()
        .await;
    let listen = free_port();
    tokio::spawn(run(Config {
        telemetry_addr: mock.addr().to_string(),
        passphrase: PassphraseSource::Text("test-passphrase".to_owned()),
        listen,
    }));

    let text = scrape_until(listen, "sc_telemetry_frames_total 2000\n").await;
    assert!(
        text.contains("sc_game_events_total{type=\"actor_enter_seat\"} 2000\n"),
        "{text}"
    );
}
