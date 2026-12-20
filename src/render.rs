//! Turns the exporter state into Prometheus metrics.
//!
//! Gauges come from the newest frame. A sub-frame that is absent (no vehicle, no player
//! character, no debug info) exports no series at all: an absent value is not a zero.
//!
//! Enumerations export the numeric value of the protobuf enum; each `HELP` text lists the codes.
//! Units follow Prometheus conventions (seconds, metres, bytes, ratios 0..1), except where the game
//! has a unit of its own (G, degrees Celsius, atmospheres, beats per minute).

use std::time::Instant;

use sc_telemetry_client::{ConnectionStatus, ContractLatch};
use sc_telemetry_proto::v1::{
    ActorFrame, Availability, GameFrame, Gauge, TelemetryStreamResponse, VehicleState, WeaponsFrame,
    countermeasures::CountermeasureType,
};

use crate::exposition::{Exposition, Kind};
use crate::stats::{Stats, vehicle_label};

/// Everything a scrape renders.
pub struct Snapshot<'a> {
    pub status: &'a ConnectionStatus,
    pub frame: Option<&'a TelemetryStreamResponse>,
    pub contract: &'a ContractLatch,
    pub stats: &'a Stats,
    pub addr: &'a str,
    pub now: Instant,
}

pub fn render(snapshot: &Snapshot<'_>) -> String {
    let mut exp = Exposition::new();
    exporter(&mut exp, snapshot);
    counters(&mut exp, snapshot.stats);
    if let Some(frame) = snapshot.frame {
        if let Some(header) = &frame.header {
            exp.gauge(
                "sc_frame_sequence",
                "Sequence number of the newest frame.",
                &[],
                header.sequence as f64,
            );
            exp.gauge(
                "sc_game_time_seconds",
                "Server-synced game clock of the newest frame, in seconds since the Unix epoch.",
                &[],
                header.game_time_unix_ms as f64 / 1000.0,
            );
        }
        if let Some(game) = &frame.game {
            game_frame(&mut exp, game);
        }
        if let Some(actor) = &frame.actor {
            actor_frame(&mut exp, actor);
        }
        if let Some(vehicle) = frame.vehicle.as_ref().and_then(|v| v.state.as_ref()) {
            vehicle_state(&mut exp, vehicle);
        }
        if let Some(weapons) = &frame.weapons {
            weapons_frame(&mut exp, weapons);
        }
        if let Some(turret) = &frame.turret {
            exp.flag(
                "sc_turret_light_amplification",
                "1 while night vision is on in the manned turret the player operates.",
                &[],
                turret.light_amplification,
            );
        }
    }
    contract(&mut exp, snapshot.contract);
    exp.render()
}

fn exporter(exp: &mut Exposition, snapshot: &Snapshot<'_>) {
    exp.gauge(
        "sc_analytics_build_info",
        "Build of the exporter; the value is always 1.",
        &[("version", env!("CARGO_PKG_VERSION")), ("sdk_tag", crate::SDK_TAG)],
        1.0,
    );
    let (code, connected) = match snapshot.status {
        ConnectionStatus::Disconnected { .. } => (0.0, false),
        ConnectionStatus::Connecting => (1.0, false),
        ConnectionStatus::Connected => (2.0, true),
        ConnectionStatus::Stale => (3.0, false),
        ConnectionStatus::Unauthenticated => (4.0, false),
    };
    exp.gauge(
        "sc_telemetry_connection_status",
        "Connection to the game telemetry service: 0 disconnected, 1 connecting, 2 connected, 3 stale, 4 passphrase refused.",
        &[("addr", snapshot.addr)],
        code,
    );
    exp.flag(
        "sc_telemetry_up",
        "1 while the exporter has a live telemetry stream from the game.",
        &[("addr", snapshot.addr)],
        connected && snapshot.frame.is_some(),
    );
    if let Some(at) = snapshot.stats.last_frame_at {
        exp.gauge(
            "sc_telemetry_last_frame_age_seconds",
            "Seconds since the exporter received the last new frame.",
            &[],
            snapshot.now.saturating_duration_since(at).as_secs_f64(),
        );
    }
    exp.gauge(
        "sc_analytics_uptime_seconds",
        "Seconds since the exporter started.",
        &[],
        snapshot.stats.uptime_seconds(),
    );
}

fn counters(exp: &mut Exposition, stats: &Stats) {
    exp.counter(
        "sc_telemetry_frames_total",
        "Telemetry frames received.",
        &[],
        stats.frames_total as f64,
    );
    exp.counter(
        "sc_telemetry_sessions_total",
        "Successful connections to the game telemetry service.",
        &[],
        stats.sessions_total as f64,
    );
    for (event, count) in &stats.events_total {
        exp.counter(
            "sc_game_events_total",
            "Game events by type.",
            &[("type", event)],
            *count as f64,
        );
    }
    for (state, seconds) in &stats.game_state_seconds {
        exp.counter(
            "sc_game_state_seconds_total",
            "Seconds of game time spent in each game state.",
            &[("state", state)],
            *seconds,
        );
    }
    for (state, seconds) in &stats.locomotion_seconds {
        exp.counter(
            "sc_actor_locomotion_seconds_total",
            "Seconds of game time the player character spent in each locomotion state.",
            &[("state", state)],
            *seconds,
        );
    }
    exp.declare(
        "sc_vehicle_control_seconds_total",
        "Seconds of game time at the controls of each vehicle.",
        Kind::Counter,
    );
    for (vehicle, seconds) in &stats.vehicle_seconds {
        exp.counter(
            "sc_vehicle_control_seconds_total",
            "Seconds of game time at the controls of each vehicle.",
            &[("vehicle", vehicle)],
            *seconds,
        );
    }
    exp.declare(
        "sc_vehicle_distance_meters_total",
        "Metres travelled at the controls of each vehicle, outside quantum travel.",
        Kind::Counter,
    );
    for (vehicle, metres) in &stats.vehicle_distance_m {
        exp.counter(
            "sc_vehicle_distance_meters_total",
            "Metres travelled at the controls of each vehicle, outside quantum travel.",
            &[("vehicle", vehicle)],
            *metres,
        );
    }
    exp.counter(
        "sc_quantum_travels_total",
        "Quantum travels started while the player was at the controls.",
        &[],
        stats.quantum_travels_total as f64,
    );
    exp.counter(
        "sc_quantum_distance_meters_total",
        "Planned length of the quantum travels started, in metres.",
        &[],
        stats.quantum_distance_m,
    );
}

fn game_frame(exp: &mut Exposition, game: &GameFrame) {
    exp.gauge(
        "sc_game_state",
        "Game session state: 0 unspecified, 1 front end (main menu), 2 loading, 3 in game.",
        &[],
        f64::from(game.state),
    );
    exp.flag(
        "sc_game_menu_open",
        "1 while the pause menu is open.",
        &[],
        game.menu_open,
    );
    exp.gauge(
        "sc_game_info",
        "Game mode of the session; the value is always 1.",
        &[("game_mode", &game.game_mode)],
        1.0,
    );

    let Some(debug) = &game.debug else { return };
    exp.gauge(
        "sc_client_fps",
        "Client frames per second, from the averaged frame time.",
        &[],
        f64::from(debug.fps),
    );
    exp.gauge(
        "sc_client_frame_time_seconds",
        "Client frame time, averaged over recent frames.",
        &[],
        ms(debug.frame_time_ms),
    );
    exp.gauge(
        "sc_client_thread_time_seconds",
        "Client thread time per frame, averaged since the last refresh (main excludes the GPU wait).",
        &[("thread", "main")],
        ms(debug.main_thread_ms),
    );
    exp.gauge(
        "sc_client_thread_time_seconds",
        "Client thread time per frame, averaged since the last refresh (main excludes the GPU wait).",
        &[("thread", "render")],
        ms(debug.render_thread_ms),
    );
    if let Some(gpu) = debug.gpu_ms {
        exp.gauge(
            "sc_client_gpu_time_seconds",
            "GPU frame time, averaged since the last refresh.",
            &[],
            ms(gpu),
        );
    }
    if let Some(vram) = &debug.vram {
        exp.gauge(
            "sc_client_vram_used_bytes",
            "Dedicated video memory in use, including memory demoted to system memory.",
            &[],
            mib(vram.used_mb),
        );
        exp.gauge(
            "sc_client_vram_budget_bytes",
            "Video memory budget reported by the driver.",
            &[],
            mib(vram.budget_mb),
        );
    }
    if let Some(net) = &debug.network {
        exp.gauge(
            "sc_network_ping_seconds",
            "Round-trip time of the last ping to the game server.",
            &[],
            ms(net.ping_ms),
        );
        exp.gauge(
            "sc_network_packet_loss_ratio",
            "Lost sent packets over the recent window (0..1).",
            &[],
            f64::from(net.packet_loss_percent) / 100.0,
        );
        exp.gauge(
            "sc_network_receive_bytes_per_second",
            "Data rate received from the game server.",
            &[],
            f64::from(net.bits_per_second_in) / 8.0,
        );
        exp.gauge(
            "sc_network_transmit_bytes_per_second",
            "Data rate sent to the game server.",
            &[],
            f64::from(net.bits_per_second_out) / 8.0,
        );
    }
    if let Some(server) = &debug.server {
        exp.gauge(
            "sc_server_fps",
            "Mean game server frames per second, as last reported.",
            &[],
            f64::from(server.fps),
        );
        exp.gauge(
            "sc_server_frame_time_seconds",
            "Shortest and longest game server frame time, as last reported.",
            &[("stat", "min")],
            ms(server.min_frame_time_ms),
        );
        exp.gauge(
            "sc_server_frame_time_seconds",
            "Shortest and longest game server frame time, as last reported.",
            &[("stat", "max")],
            ms(server.max_frame_time_ms),
        );
        exp.gauge(
            "sc_server_hitches",
            "Game server frames that took longer than the maximum time step, as last reported.",
            &[],
            f64::from(server.hitch_count),
        );
    }
    if debug.universe_time_unix_ms != 0 {
        exp.gauge(
            "sc_universe_time_seconds",
            "In-game universe clock, in seconds since the Unix epoch.",
            &[],
            debug.universe_time_unix_ms as f64 / 1000.0,
        );
    }
    if debug.shard_id.is_some() || debug.shard_name.is_some() {
        exp.gauge(
            "sc_shard_info",
            "Shard the client is connected to; the value is always 1.",
            &[
                ("shard_id", debug.shard_id.as_deref().unwrap_or("")),
                ("shard_name", debug.shard_name.as_deref().unwrap_or("")),
            ],
            1.0,
        );
    }
}

fn actor_frame(exp: &mut Exposition, actor: &ActorFrame) {
    if let Some(vitals) = &actor.vitals {
        gauge_pair(
            exp,
            "sc_actor_health",
            "sc_actor_health_max",
            "Health of the player character.",
            vitals.health.as_ref(),
        );
        gauge_pair(
            exp,
            "sc_actor_oxygen",
            "sc_actor_oxygen_max",
            "Blood oxygen saturation.",
            vitals.oxygen.as_ref(),
        );
        gauge_pair(
            exp,
            "sc_actor_hunger",
            "sc_actor_hunger_max",
            "Hunger level (falls over time, eating fills it).",
            vitals.hunger.as_ref(),
        );
        gauge_pair(
            exp,
            "sc_actor_thirst",
            "sc_actor_thirst_max",
            "Hydration level (falls over time, drinking fills it).",
            vitals.thirst.as_ref(),
        );
        gauge_pair(
            exp,
            "sc_actor_body_temperature_celsius",
            "sc_actor_body_temperature_max_celsius",
            "Core body temperature, in degrees Celsius.",
            vitals.body_temperature.as_ref(),
        );
        exp.gauge(
            "sc_actor_heart_rate_bpm",
            "Heart rate, in beats per minute.",
            &[],
            f64::from(vitals.heart_rate),
        );
        exp.gauge(
            "sc_actor_gravity_g",
            "Local gravity, in G (1 = Earth standard).",
            &[],
            f64::from(vitals.gravity),
        );
        exp.gauge(
            "sc_actor_pressure_atm",
            "Atmospheric pressure around the player, in atmospheres.",
            &[],
            f64::from(vitals.pressure),
        );
        exp.gauge(
            "sc_actor_intoxication_level",
            "Drug intoxication: 0 sober, 1 mildly intoxicated, 2 intoxicated, 3 overdosed.",
            &[],
            f64::from(vitals.intoxication_level),
        );
    }
    if let Some(env) = &actor.environment {
        exp.gauge(
            "sc_actor_external_temperature_celsius",
            "Apparent temperature outside the suit, in degrees Celsius.",
            &[],
            f64::from(env.external_temperature),
        );
        exp.gauge(
            "sc_actor_radiation_rate",
            "Environmental radiation exposure rate at the player's position.",
            &[],
            f64::from(env.ambient_radiation_rate),
        );
        exp.flag(
            "sc_actor_breathable_atmosphere",
            "1 while the atmosphere around the player is safe to breathe without a helmet.",
            &[],
            env.breathable_atmosphere,
        );
    }
    let Some(state) = &actor.state else { return };
    exp.gauge(
        "sc_actor_locomotion_state",
        "Movement mode: 0 unspecified, 1 on foot, 2 EVA, 3 seated.",
        &[],
        f64::from(state.locomotion),
    );
    exp.gauge(
        "sc_actor_uec_balance",
        "United Earth Credits balance.",
        &[],
        state.uec_balance as f64,
    );
    exp.gauge(
        "sc_actor_crime_stat",
        "CrimeStat rating in the current jurisdiction (0 when none).",
        &[],
        f64::from(state.crime_stat),
    );
    if !state.seat_name.is_empty() {
        exp.gauge(
            "sc_actor_crew_role",
            "Crew role while seated: 0 unspecified, 1 pilot, 2 gunner, 3 other crew.",
            &[],
            f64::from(state.crew_role),
        );
        exp.gauge(
            "sc_actor_seat_info",
            "Seat the player occupies; the value is always 1.",
            &[("seat", seat_name(&state.seat_name))],
            1.0,
        );
    }
    if let Some(mode) = state.operator_mode {
        exp.gauge(
            "sc_actor_operator_mode",
            "Operator mode of the seat: 0 unspecified, 1 inactive, 2 flight, 3 combat, 4 turret, 5 missile, 6 scanning, 7 mining, 8 quantum navigation, 9 refuel, 11 salvage.",
            &[],
            f64::from(mode),
        );
    }
    if let Some(location) = &state.location {
        let names: Vec<&str> = location.hierarchy.iter().map(|l| l.display_name.as_str()).collect();
        let path = names.join(" > ");
        let jurisdiction = location.jurisdiction.as_ref().map_or("", |j| j.display_name.as_str());
        exp.gauge(
            "sc_actor_location_info",
            "Location of the player in the star map hierarchy; the value is always 1.",
            &[
                ("system", names.first().copied().unwrap_or("")),
                ("location", names.last().copied().unwrap_or("")),
                ("path", &path),
                ("jurisdiction", jurisdiction),
            ],
            1.0,
        );
        exp.flag(
            "sc_actor_armistice_zone",
            "1 while the player is inside an armistice zone.",
            &[],
            location.armistice_zone,
        );
    }
}

fn vehicle_state(exp: &mut Exposition, vehicle: &VehicleState) {
    let name = vehicle_label(vehicle);
    exp.gauge(
        "sc_vehicle_info",
        "Vehicle at the player's controls; the value is the vehicle type: 0 unspecified, 1 spaceship, 2 ground, 3 gravlev, 4 boat.",
        &[
            ("vehicle", &name),
            ("class_name", &vehicle.class_name),
            ("manufacturer", &vehicle.manufacturer),
        ],
        f64::from(vehicle.r#type),
    );
    exp.flag(
        "sc_vehicle_lights",
        "1 while the external lights are on.",
        &[],
        vehicle.lights_enabled,
    );
    if let Some(health) = vehicle.health {
        exp.gauge(
            "sc_vehicle_health_ratio",
            "Overall vehicle health (1 = undamaged).",
            &[],
            f64::from(health),
        );
    }
    if let Some(doors) = &vehicle.doors {
        exp.gauge(
            "sc_vehicle_doors_open_state",
            "Doors: 0 unspecified, 1 opened, 2 closed.",
            &[],
            f64::from(doors.open_state),
        );
        exp.gauge(
            "sc_vehicle_doors_lock_state",
            "Doors: 0 unspecified, 1 unlocked, 2 locked.",
            &[],
            f64::from(doors.lock_state),
        );
    }
    if let Some(a) = &vehicle.annunciators {
        for (system, state) in [
            ("pwr", a.pwr),
            ("wpn", a.wpn),
            ("thr", a.thr),
            ("shld", a.shld),
            ("cool", a.cool),
            ("qdrv", a.qdrv),
            ("radr", a.radr),
            ("prox", a.prox),
            ("hit", a.hit),
            ("misl", a.misl),
        ] {
            exp.gauge(
                "sc_vehicle_annunciator_state",
                "Warning panel indicator: 0 unspecified, 1 nominal, 2 off, 3 minor flashing, 4 minor on, 5 major flashing, 6 major on.",
                &[("system", system)],
                f64::from(state),
            );
        }
    }
    if let Some(power) = &vehicle.power {
        for (group, on) in [
            ("powerplants", power.powerplants),
            ("engines", power.engines),
            ("weapons", power.weapons),
            ("coolers", power.coolers),
            ("life_support", power.life_support),
            ("gravity_generators", power.gravity_generators),
            ("sensors", power.sensors),
            ("shield_generators", power.shield_generators),
            ("shield_emitters", power.shield_emitters),
        ] {
            exp.flag(
                "sc_vehicle_power",
                "1 while the system group is powered.",
                &[("group", group)],
                on,
            );
        }
    }
    if let Some(shields) = &vehicle.shields {
        exp.gauge(
            "sc_vehicle_shield_ratio",
            "Overall shield level (0..1).",
            &[],
            f64::from(shields.level),
        );
        let names: &[&str] = match shields.faces.len() {
            1 => &["bubble"],
            2 => &["front", "back"],
            _ => &["front", "back", "left", "right"],
        };
        for (index, level) in shields.faces.iter().enumerate() {
            let face = names
                .get(index)
                .copied()
                .map_or_else(|| index.to_string(), str::to_owned);
            exp.gauge(
                "sc_vehicle_shield_face_ratio",
                "Health of each shield face relative to the maximum with all generators on (0..1).",
                &[("face", &face)],
                f64::from(*level),
            );
        }
    }
    if let Some(mm) = &vehicle.master_mode {
        exp.gauge(
            "sc_vehicle_master_mode",
            "Master mode: 0 unspecified, 1 NAV, 2 SCM, 3 stealth.",
            &[],
            f64::from(mm.mode),
        );
        exp.flag(
            "sc_vehicle_master_mode_spooled",
            "1 once the ship has spooled into its master mode.",
            &[],
            mm.spooled,
        );
    }
    if let Some(qt) = &vehicle.quantum_travel {
        exp.gauge(
            "sc_vehicle_quantum_state",
            "Quantum drive: 0 unspecified, 1 off, 2 idle, 3 aligning, 4 traveling, 5 cooldown.",
            &[],
            f64::from(qt.state),
        );
        exp.gauge(
            "sc_vehicle_quantum_spool_ratio",
            "Quantum drive spool progress (0..1).",
            &[],
            f64::from(qt.spool_ratio),
        );
        exp.gauge(
            "sc_vehicle_quantum_calibration_ratio",
            "Quantum drive calibration progress toward the target (0..1).",
            &[],
            f64::from(qt.calibration_ratio),
        );
        if let Some(eta) = qt.eta_seconds {
            exp.gauge(
                "sc_vehicle_quantum_eta_seconds",
                "Seconds until the planned quantum arrival.",
                &[],
                f64::from(eta),
            );
        }
        if let Some(remaining) = qt.remaining_distance_m {
            exp.gauge(
                "sc_vehicle_quantum_remaining_meters",
                "Distance left to the planned quantum arrival, in metres.",
                &[],
                remaining,
            );
        }
        if let Some(dest) = &qt.destination {
            exp.gauge(
                "sc_vehicle_quantum_destination_info",
                "Quantum travel target; the value is always 1.",
                &[("destination", &dest.display_name)],
                1.0,
            );
        }
    }
    let Some(flight) = &vehicle.flight else { return };
    if let Some(state) = &flight.state {
        exp.flag(
            "sc_vehicle_landed",
            "1 while the vehicle rests on a surface.",
            &[],
            state.is_landed,
        );
        for (component, value) in [
            ("gear", state.gear),
            ("vtol", state.vtol),
            ("transformation", state.transformation),
        ] {
            if let Some(value) = value {
                exp.gauge(
                    "sc_vehicle_deployment_state",
                    "Mechanical component: 0 unspecified, 1 retracted, 2 deploying, 3 deployed, 4 retracting.",
                    &[("component", component)],
                    f64::from(value),
                );
            }
        }
    }
    if let Some(s) = &flight.settings {
        for (setting, availability) in [
            ("coupled", s.ifcs_coupled.as_ref()),
            ("esp", s.ifcs_esp.as_ref()),
            ("gravity_compensation", s.ifcs_gravity_compensation.as_ref()),
            ("g_safe", s.ifcs_g_safe.as_ref()),
            ("cruise_mode", s.ifcs_cruise_mode.as_ref()),
            ("speed_limiter", s.ifcs_speed_limiter.as_ref()),
            ("proximity_assist", s.ifcs_proximity_assist.as_ref()),
            ("proximity_assist_landing", s.ifcs_proximity_assist_landing.as_ref()),
            ("stability", s.ifcs_stability.as_ref()),
            ("core", s.ifcs_core.as_ref()),
            ("wind_compensation", s.ifcs_wind_compensation.as_ref()),
            ("command_behaviour", s.ifcs_command_behaviour.as_ref()),
        ] {
            availability_pair(exp, setting, availability);
        }
    }
    let Some(i) = &flight.instruments else { return };
    exp.gauge(
        "sc_vehicle_speed_meters_per_second",
        "Vehicle speed.",
        &[],
        f64::from(i.speed),
    );
    exp.gauge(
        "sc_vehicle_fuel_ratio",
        "Fuel level (0 empty, 1 full).",
        &[("fuel", "hydrogen")],
        f64::from(i.hydrogen_fuel),
    );
    if let Some(quantum) = i.quantum_fuel {
        exp.gauge(
            "sc_vehicle_fuel_ratio",
            "Fuel level (0 empty, 1 full).",
            &[("fuel", "quantum")],
            f64::from(quantum),
        );
    }
    if let Some(g) = &i.g_meter {
        exp.gauge(
            "sc_vehicle_g_force",
            "Current G-force on the vehicle.",
            &[],
            f64::from(g.current),
        );
        exp.gauge(
            "sc_vehicle_g_force_peak",
            "Peak G-force endured since the G-meter was last reset.",
            &[],
            f64::from(g.max),
        );
    }
    if let Some(boost) = &i.boost {
        exp.flag(
            "sc_vehicle_boost_engaged",
            "1 while the pilot engages the afterburner.",
            &[],
            boost.engaged,
        );
        exp.gauge(
            "sc_vehicle_boost_output_ratio",
            "Afterburner thrust output (0..1).",
            &[],
            f64::from(boost.output),
        );
        exp.gauge(
            "sc_vehicle_boost_reserves_ratio",
            "Afterburner reserves (0..1).",
            &[],
            f64::from(boost.reserves),
        );
        exp.flag(
            "sc_vehicle_boost_critical",
            "1 while afterburner reserves are critical.",
            &[],
            boost.critical,
        );
    }
    if let Some(altitude) = i.altitude {
        exp.gauge(
            "sc_vehicle_altitude_meters",
            "Altitude above sea level (only near a planet).",
            &[],
            f64::from(altitude),
        );
    }
    // With no terrain in range (in space, near a station) the game reports f32::MAX.
    if i.radar_altitude.is_finite() && i.radar_altitude < f32::MAX {
        exp.gauge(
            "sc_vehicle_radar_altitude_meters",
            "Altitude above the terrain below; absent with no terrain in range.",
            &[],
            f64::from(i.radar_altitude),
        );
    }
    exp.gauge(
        "sc_vehicle_vertical_speed_meters_per_second",
        "Rate of climb (positive) or descent (negative).",
        &[],
        f64::from(i.vertical_speed_indicator),
    );
    exp.gauge(
        "sc_vehicle_atmospheric_density_kg_per_cubic_meter",
        "Atmospheric density at the vehicle's position.",
        &[],
        f64::from(i.atmospheric_density),
    );
    exp.gauge(
        "sc_vehicle_heading_degrees",
        "Compass heading (0..360).",
        &[],
        f64::from(i.heading),
    );
}

fn weapons_frame(exp: &mut Exposition, weapons: &WeaponsFrame) {
    exp.gauge(
        "sc_weapons_preset_info",
        "Active weapon preset group; the value is its 0-based index.",
        &[("preset", &weapons.preset_name)],
        f64::from(weapons.preset_index),
    );
    let count = |pred: fn(&sc_telemetry_proto::v1::WeaponState) -> bool| {
        weapons.weapons.iter().filter(|w| pred(w)).count() as f64
    };
    let help = "Weapons by condition: total, powered, ready to fire, in the active preset.";
    exp.gauge(
        "sc_weapons_count",
        help,
        &[("condition", "total")],
        weapons.weapons.len() as f64,
    );
    exp.gauge(
        "sc_weapons_count",
        help,
        &[("condition", "powered")],
        count(|w| w.is_powered),
    );
    exp.gauge(
        "sc_weapons_count",
        help,
        &[("condition", "ready")],
        count(|w| w.ready_to_fire),
    );
    exp.gauge(
        "sc_weapons_count",
        help,
        &[("condition", "in_preset")],
        count(|w| w.contained_in_preset),
    );
    for cm in &weapons.countermeasures {
        let kind = match CountermeasureType::try_from(cm.r#type) {
            Ok(CountermeasureType::Decoy) => "decoy",
            Ok(CountermeasureType::Noise) => "noise",
            _ => "unspecified",
        };
        exp.gauge(
            "sc_weapons_countermeasures",
            "Countermeasure charges remaining, by pod type.",
            &[("type", kind)],
            f64::from(cm.amount),
        );
    }
    if let Some(s) = &weapons.settings {
        exp.flag(
            "sc_weapons_gimbals_locked",
            "1 while weapon gimbals are locked forward.",
            &[],
            s.gimbals_locked,
        );
        exp.flag(
            "sc_weapons_staggered_fire",
            "1 while staggered fire is on.",
            &[],
            s.staggered_fire,
        );
    }
}

fn contract(exp: &mut Exposition, latch: &ContractLatch) {
    let Some(contract) = latch.current() else { return };
    let Some(details) = contract.details.as_deref() else {
        return;
    };
    let objective = details.current_objective.as_ref().map_or("", |o| o.text.as_str());
    exp.gauge(
        "sc_contract_info",
        "Tracked contract; the value is always 1.",
        &[
            ("title", &details.title),
            ("giver", &details.giver_name),
            ("objective", objective),
        ],
        1.0,
    );
    exp.gauge(
        "sc_contract_objectives",
        "Visible objectives of the tracked contract: completed, and active or completed (total).",
        &[("state", "completed")],
        f64::from(details.objectives_completed),
    );
    exp.gauge(
        "sc_contract_objectives",
        "Visible objectives of the tracked contract: completed, and active or completed (total).",
        &[("state", "total")],
        f64::from(details.objectives_total),
    );
    if let Some(ends) = details.ends_at_unix_ms {
        exp.gauge(
            "sc_contract_end_time_seconds",
            "When the tracked contract times out, in seconds since the Unix epoch.",
            &[],
            ends as f64 / 1000.0,
        );
    }
}

fn gauge_pair(
    exp: &mut Exposition,
    name: &'static str,
    max_name: &'static str,
    help: &'static str,
    gauge: Option<&Gauge>,
) {
    let Some(gauge) = gauge else { return };
    exp.gauge(name, help, &[], f64::from(gauge.current));
    exp.gauge(max_name, help, &[], f64::from(gauge.max));
}

fn availability_pair(exp: &mut Exposition, setting: &str, availability: Option<&Availability>) {
    let Some(a) = availability else { return };
    exp.flag(
        "sc_vehicle_ifcs_available",
        "1 when the flight control setting is installed and the pilot can toggle it.",
        &[("setting", setting)],
        a.enabled,
    );
    exp.flag(
        "sc_vehicle_ifcs_active",
        "1 while the flight control setting is in effect.",
        &[("setting", setting)],
        a.active,
    );
}

/// Drops the entity id the game appends to seat names (`MISC_Hull_C_SCItem_Pilot_Seat_1006368672378`),
/// so the label stays the same each time the ship is spawned.
fn seat_name(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((base, id)) if !base.is_empty() && id.len() >= 6 && id.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => name,
    }
}

fn ms(value: f32) -> f64 {
    f64::from(value) / 1000.0
}

fn mib(value: u32) -> f64 {
    f64::from(value) * 1024.0 * 1024.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_telemetry_proto::v1::{
        ActorLocation, ActorState, ActorVitals, FrameHeader, GameDebugInfo, LocationName, VehicleFlight,
        VehicleFlightInstruments, VehicleFrame, VehicleShields,
    };

    fn render_frame(frame: &TelemetryStreamResponse) -> String {
        let stats = Stats::new();
        render(&Snapshot {
            status: &ConnectionStatus::Connected,
            frame: Some(frame),
            contract: &ContractLatch::default(),
            stats: &stats,
            addr: "127.0.0.1:2942",
            now: Instant::now(),
        })
    }

    #[test]
    fn renders_without_frame() {
        let stats = Stats::new();
        let text = render(&Snapshot {
            status: &ConnectionStatus::Unauthenticated,
            frame: None,
            contract: &ContractLatch::default(),
            stats: &stats,
            addr: "127.0.0.1:2942",
            now: Instant::now(),
        });
        assert!(text.contains("sc_telemetry_connection_status{addr=\"127.0.0.1:2942\"} 4\n"));
        assert!(text.contains("sc_telemetry_up{addr=\"127.0.0.1:2942\"} 0\n"));
        assert!(text.contains("sc_game_events_total{type=\"actor_dead\"} 0\n"));
        assert!(!text.contains("sc_actor_health"));
        assert!(!text.contains("sc_vehicle_speed"));
    }

    #[test]
    fn renders_actor_vehicle_and_debug() {
        let frame = TelemetryStreamResponse {
            header: Some(FrameHeader {
                sequence: 7,
                game_time_unix_ms: 1_500,
            }),
            game: Some(GameFrame {
                state: 3,
                debug: Some(GameDebugInfo {
                    fps: 60.0,
                    frame_time_ms: 16.5,
                    ..GameDebugInfo::default()
                }),
                ..GameFrame::default()
            }),
            actor: Some(ActorFrame {
                vitals: Some(ActorVitals {
                    health: Some(Gauge {
                        current: 80.0,
                        max: 100.0,
                    }),
                    heart_rate: 72.0,
                    ..ActorVitals::default()
                }),
                state: Some(ActorState {
                    uec_balance: 123_456,
                    location: Some(ActorLocation {
                        hierarchy: vec![
                            LocationName {
                                id: "s".into(),
                                display_name: "Stanton".into(),
                            },
                            LocationName {
                                id: "a".into(),
                                display_name: "ArcCorp".into(),
                            },
                            LocationName {
                                id: "c".into(),
                                display_name: "Area18".into(),
                            },
                        ],
                        jurisdiction: None,
                        armistice_zone: true,
                    }),
                    ..ActorState::default()
                }),
                ..ActorFrame::default()
            }),
            vehicle: Some(VehicleFrame {
                state: Some(VehicleState {
                    name: "Drake Cutlass Black".into(),
                    r#type: 1,
                    shields: Some(VehicleShields {
                        level: 0.5,
                        faces: vec![0.4, 0.6],
                    }),
                    flight: Some(VehicleFlight {
                        instruments: Some(VehicleFlightInstruments {
                            speed: 212.5,
                            hydrogen_fuel: 0.75,
                            ..VehicleFlightInstruments::default()
                        }),
                        ..VehicleFlight::default()
                    }),
                    ..VehicleState::default()
                }),
            }),
            ..TelemetryStreamResponse::default()
        };
        let text = render_frame(&frame);
        for expected in [
            "sc_telemetry_up{addr=\"127.0.0.1:2942\"} 1\n",
            "sc_frame_sequence 7\n",
            "sc_game_time_seconds 1.5\n",
            "sc_game_state 3\n",
            "sc_client_fps 60\n",
            "sc_client_frame_time_seconds 0.0165\n",
            "sc_actor_health 80\n",
            "sc_actor_health_max 100\n",
            "sc_actor_heart_rate_bpm 72\n",
            "sc_actor_uec_balance 123456\n",
            "sc_actor_location_info{system=\"Stanton\",location=\"Area18\",path=\"Stanton > ArcCorp > Area18\",jurisdiction=\"\"} 1\n",
            "sc_actor_armistice_zone 1\n",
            "sc_vehicle_info{vehicle=\"Drake Cutlass Black\",class_name=\"\",manufacturer=\"\"} 1\n",
            "sc_vehicle_shield_face_ratio{face=\"front\"} 0.4",
            "sc_vehicle_shield_face_ratio{face=\"back\"} 0.6",
            "sc_vehicle_speed_meters_per_second 212.5\n",
            "sc_vehicle_fuel_ratio{fuel=\"hydrogen\"} 0.75\n",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
        assert!(
            !text.contains("sc_network_ping_seconds"),
            "absent network stats must not export"
        );
        assert!(
            !text.contains("sc_vehicle_altitude_meters"),
            "altitude is only set near a planet"
        );
    }

    #[test]
    fn seat_names_lose_the_entity_id() {
        assert_eq!(
            seat_name("MISC_Hull_C_SCItem_Pilot_Seat_1006368672378"),
            "MISC_Hull_C_SCItem_Pilot_Seat"
        );
        assert_eq!(seat_name("Seat_Pilot_2"), "Seat_Pilot_2");
        assert_eq!(seat_name("Pilot"), "Pilot");
        assert_eq!(seat_name("_1234567"), "_1234567");
    }
}
