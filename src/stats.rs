//! Counters derived from the frame stream.
//!
//! Gauges come straight from the newest frame when Prometheus scrapes. Counters need every frame
//! (events, time spent, distance travelled), so a task feeds each frame into [`Stats::absorb`].

use std::collections::BTreeMap;
use std::time::Instant;

use sc_telemetry_proto::v1::{
    ActorLocomotionState, GameState, QuantumTravelState, TelemetryStreamResponse, game_event::GameEventType,
};

/// Longest gap between two frames that still counts as continuous time. A longer gap (a hitch,
/// an alt-tab with a frozen stream, a reconnect) is not integrated.
const MAX_STEP_MS: i64 = 2_000;

/// Event types the exporter knows, as label values. Every one is exported from the start at 0,
/// so `increase()` also sees the first event.
pub const EVENT_TYPES: [(GameEventType, &str); 6] = [
    (GameEventType::ActorSpawn, "actor_spawn"),
    (GameEventType::ActorDead, "actor_dead"),
    (GameEventType::ActorEnterSeat, "actor_enter_seat"),
    (GameEventType::ActorLeaveSeat, "actor_leave_seat"),
    (GameEventType::ActorRespawn, "actor_respawn"),
    (GameEventType::ActorDowned, "actor_downed"),
];

pub fn locomotion_label(state: ActorLocomotionState) -> &'static str {
    match state {
        ActorLocomotionState::Unspecified => "unspecified",
        ActorLocomotionState::OnFoot => "on_foot",
        ActorLocomotionState::Eva => "eva",
        ActorLocomotionState::Seated => "seated",
    }
}

pub fn game_state_label(state: GameState) -> &'static str {
    match state {
        GameState::Unspecified => "unspecified",
        GameState::FrontEnd => "front_end",
        GameState::Loading => "loading",
        GameState::InGame => "in_game",
    }
}

#[derive(Debug)]
pub struct Stats {
    started: Instant,
    /// When the last new frame arrived, in local time.
    pub last_frame_at: Option<Instant>,
    last_sequence: Option<u64>,
    last_game_time_ms: Option<i64>,

    /// Distinct frames processed.
    pub frames_total: u64,
    /// Telemetry sessions (successful connections).
    pub sessions_total: u64,

    /// Game events by label from [`EVENT_TYPES`], plus "unknown".
    pub events_total: BTreeMap<&'static str, u64>,

    /// Seconds in each game state.
    pub game_state_seconds: BTreeMap<&'static str, f64>,
    /// Seconds in each locomotion state, while the player character exists.
    pub locomotion_seconds: BTreeMap<&'static str, f64>,
    /// Seconds at the controls of each vehicle, by display name.
    pub vehicle_seconds: BTreeMap<String, f64>,
    /// Metres travelled at the controls of each vehicle outside quantum travel, by display name.
    pub vehicle_distance_m: BTreeMap<String, f64>,

    /// Quantum travels started (entries into the traveling state).
    pub quantum_travels_total: u64,
    /// Planned length of the quantum travels started, in metres.
    pub quantum_distance_m: f64,
    in_quantum_travel: bool,
    quantum_distance_recorded: bool,
}

impl Default for Stats {
    fn default() -> Self {
        Self::new()
    }
}

impl Stats {
    pub fn new() -> Self {
        let mut events_total = BTreeMap::new();
        for (_, label) in EVENT_TYPES {
            events_total.insert(label, 0);
        }
        let mut locomotion_seconds = BTreeMap::new();
        for state in [
            ActorLocomotionState::OnFoot,
            ActorLocomotionState::Eva,
            ActorLocomotionState::Seated,
        ] {
            locomotion_seconds.insert(locomotion_label(state), 0.0);
        }
        let mut game_state_seconds = BTreeMap::new();
        for state in [GameState::FrontEnd, GameState::Loading, GameState::InGame] {
            game_state_seconds.insert(game_state_label(state), 0.0);
        }
        Self {
            started: Instant::now(),
            last_frame_at: None,
            last_sequence: None,
            last_game_time_ms: None,
            frames_total: 0,
            sessions_total: 0,
            events_total,
            game_state_seconds,
            locomotion_seconds,
            vehicle_seconds: BTreeMap::new(),
            vehicle_distance_m: BTreeMap::new(),
            quantum_travels_total: 0,
            quantum_distance_m: 0.0,
            in_quantum_travel: false,
            quantum_distance_recorded: false,
        }
    }

    /// Seconds since the exporter started.
    pub fn uptime_seconds(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// Forgets the frame continuity, for example when a session ends. Counters keep their values.
    pub fn break_continuity(&mut self) {
        self.last_sequence = None;
        self.last_game_time_ms = None;
        self.in_quantum_travel = false;
        self.quantum_distance_recorded = false;
    }

    /// Folds one frame into the counters. Returns `false` for a frame that was already seen.
    pub fn absorb(&mut self, frame: &TelemetryStreamResponse, now: Instant) -> bool {
        let header = frame.header.unwrap_or_default();

        // Sequence: skip repeats, and treat a lower number as a new game run. The sequence counts
        // the frames the game renders (about 60 a second), not the frames it sends (about 20), so a
        // gap is normal and not a lost frame.
        if let Some(last) = self.last_sequence {
            if header.sequence == last {
                return false;
            }
            if header.sequence < last {
                self.last_game_time_ms = None;
            }
        }
        self.last_sequence = Some(header.sequence);
        self.frames_total += 1;
        self.last_frame_at = Some(now);

        // Time since the previous frame, from the game clock.
        let step_s = match self.last_game_time_ms {
            Some(last) if header.game_time_unix_ms > last && header.game_time_unix_ms - last <= MAX_STEP_MS => {
                (header.game_time_unix_ms - last) as f64 / 1000.0
            }
            _ => 0.0,
        };
        if header.game_time_unix_ms > 0 {
            self.last_game_time_ms = Some(header.game_time_unix_ms);
        }

        if let Some(events) = &frame.events {
            for event in &events.events {
                let label = GameEventType::try_from(event.r#type)
                    .ok()
                    .and_then(|kind| EVENT_TYPES.iter().find(|(k, _)| *k == kind).map(|(_, l)| *l))
                    .unwrap_or("unknown");
                *self.events_total.entry(label).or_default() += 1;
            }
        }

        if let Some(game) = &frame.game {
            *self
                .game_state_seconds
                .entry(game_state_label(game.state()))
                .or_default() += step_s;
        }

        if let Some(state) = frame.actor.as_ref().and_then(|actor| actor.state.as_ref()) {
            *self
                .locomotion_seconds
                .entry(locomotion_label(state.locomotion()))
                .or_default() += step_s;
        }

        let vehicle = frame.vehicle.as_ref().and_then(|v| v.state.as_ref());
        let quantum = vehicle.and_then(|v| v.quantum_travel.as_ref());
        let traveling = quantum.is_some_and(|qt| qt.state() == QuantumTravelState::Traveling);

        if traveling && !self.in_quantum_travel {
            self.quantum_travels_total += 1;
            self.quantum_distance_recorded = false;
        }
        if traveling
            && !self.quantum_distance_recorded
            && let Some(distance) = quantum.and_then(|qt| qt.remaining_distance_m)
        {
            self.quantum_distance_m += distance.max(0.0);
            self.quantum_distance_recorded = true;
        }
        self.in_quantum_travel = traveling;

        if let Some(vehicle) = vehicle {
            let name = vehicle_label(vehicle);
            *self.vehicle_seconds.entry(name.clone()).or_default() += step_s;
            let speed = vehicle
                .flight
                .as_ref()
                .and_then(|flight| flight.instruments.as_ref())
                .map_or(0.0, |instruments| f64::from(instruments.speed));
            let distance = self.vehicle_distance_m.entry(name).or_default();
            if !traveling && speed.is_finite() && speed > 0.0 {
                *distance += speed * step_s;
            }
        }

        true
    }
}

/// The label of a vehicle: its display name, or its class name when the game sends no name.
pub fn vehicle_label(vehicle: &sc_telemetry_proto::v1::VehicleState) -> String {
    if !vehicle.name.is_empty() {
        vehicle.name.clone()
    } else if !vehicle.class_name.is_empty() {
        vehicle.class_name.clone()
    } else {
        "unknown".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_telemetry_proto::v1::{
        ActorFrame, ActorState, EventsFrame, FrameHeader, GameEvent, GameFrame, VehicleFlight,
        VehicleFlightInstruments, VehicleFrame, VehicleQuantumTravel, VehicleState,
    };

    fn frame(sequence: u64, time_ms: i64) -> TelemetryStreamResponse {
        TelemetryStreamResponse {
            header: Some(FrameHeader {
                sequence,
                game_time_unix_ms: time_ms,
            }),
            game: Some(GameFrame {
                state: GameState::InGame as i32,
                ..GameFrame::default()
            }),
            ..TelemetryStreamResponse::default()
        }
    }

    fn flying(
        sequence: u64,
        time_ms: i64,
        speed: f32,
        qt: Option<(QuantumTravelState, Option<f64>)>,
    ) -> TelemetryStreamResponse {
        let mut f = frame(sequence, time_ms);
        f.vehicle = Some(VehicleFrame {
            state: Some(VehicleState {
                name: "Drake Cutlass Black".to_owned(),
                flight: Some(VehicleFlight {
                    instruments: Some(VehicleFlightInstruments {
                        speed,
                        ..VehicleFlightInstruments::default()
                    }),
                    ..VehicleFlight::default()
                }),
                quantum_travel: qt.map(|(state, remaining)| VehicleQuantumTravel {
                    state: state as i32,
                    remaining_distance_m: remaining,
                    ..VehicleQuantumTravel::default()
                }),
                ..VehicleState::default()
            }),
        });
        f
    }

    #[test]
    fn counts_frames_and_skips_repeats() {
        let mut stats = Stats::new();
        let now = Instant::now();
        assert!(stats.absorb(&frame(10, 1_000), now));
        assert!(!stats.absorb(&frame(10, 1_000), now));
        assert!(stats.absorb(&frame(13, 1_150), now));
        assert_eq!(stats.frames_total, 2);
        assert!((stats.game_state_seconds["in_game"] - 0.15).abs() < 1e-9);
    }

    #[test]
    fn does_not_integrate_long_gaps_or_new_runs() {
        let mut stats = Stats::new();
        let now = Instant::now();
        stats.absorb(&frame(1, 1_000), now);
        stats.absorb(&frame(2, 10_000), now); // 9 s gap: ignored
        stats.absorb(&frame(1, 10_050), now); // game restarted: sequence went down
        stats.absorb(&frame(2, 10_100), now);
        assert!((stats.game_state_seconds["in_game"] - 0.05).abs() < 1e-9);
    }

    #[test]
    fn counts_events_by_type() {
        let mut stats = Stats::new();
        let mut f = frame(1, 1_000);
        f.events = Some(EventsFrame {
            events: vec![
                GameEvent {
                    r#type: GameEventType::ActorDead as i32,
                },
                GameEvent {
                    r#type: GameEventType::ActorRespawn as i32,
                },
                GameEvent { r#type: 99 },
            ],
        });
        stats.absorb(&f, Instant::now());
        assert_eq!(stats.events_total["actor_dead"], 1);
        assert_eq!(stats.events_total["actor_respawn"], 1);
        assert_eq!(stats.events_total["actor_spawn"], 0);
        assert_eq!(stats.events_total["unknown"], 1);
    }

    #[test]
    fn integrates_locomotion_vehicle_time_and_distance() {
        let mut stats = Stats::new();
        let now = Instant::now();
        let mut on_foot = frame(1, 1_000);
        on_foot.actor = Some(ActorFrame {
            state: Some(ActorState {
                locomotion: ActorLocomotionState::OnFoot as i32,
                ..ActorState::default()
            }),
            ..ActorFrame::default()
        });
        stats.absorb(&on_foot, now);
        on_foot.header = Some(FrameHeader {
            sequence: 2,
            game_time_unix_ms: 1_500,
        });
        stats.absorb(&on_foot, now);
        assert!((stats.locomotion_seconds["on_foot"] - 0.5).abs() < 1e-9);

        stats.absorb(&flying(3, 2_000, 100.0, None), now);
        stats.absorb(&flying(4, 3_000, 100.0, None), now);
        assert!((stats.vehicle_seconds["Drake Cutlass Black"] - 1.5).abs() < 1e-9);
        assert!((stats.vehicle_distance_m["Drake Cutlass Black"] - 150.0).abs() < 1e-6);
    }

    #[test]
    fn counts_quantum_travels_once_with_their_distance() {
        let mut stats = Stats::new();
        let now = Instant::now();
        stats.absorb(&flying(1, 1_000, 0.0, Some((QuantumTravelState::Aligning, None))), now);
        // Distance arrives one frame after the state changes.
        stats.absorb(&flying(2, 1_050, 1e8, Some((QuantumTravelState::Traveling, None))), now);
        stats.absorb(
            &flying(3, 1_100, 1e8, Some((QuantumTravelState::Traveling, Some(5e9)))),
            now,
        );
        stats.absorb(
            &flying(4, 1_150, 1e8, Some((QuantumTravelState::Traveling, Some(4e9)))),
            now,
        );
        stats.absorb(&flying(5, 1_200, 0.0, Some((QuantumTravelState::Cooldown, None))), now);
        stats.absorb(
            &flying(6, 1_250, 0.0, Some((QuantumTravelState::Traveling, Some(1e6)))),
            now,
        );

        assert_eq!(stats.quantum_travels_total, 2);
        assert!((stats.quantum_distance_m - (5e9 + 1e6)).abs() < 1.0);
        // Speed during quantum travel does not count as distance flown.
        assert!(stats.vehicle_distance_m["Drake Cutlass Black"] < 1.0);
    }
}
