// Generates grafana/sc-analytics.json from code, so panels stay consistent.
// Run: node grafana/build-dashboard.ts   (Node 23.6+ runs TypeScript directly)

import { writeFileSync } from 'node:fs';

type Mapping = { value: number; text: string; color: string };
type Target = { expr: string; legend?: string; instant?: boolean };
type Panel = Record<string, unknown>;

const DS = { type: 'prometheus', uid: '${datasource}' };
const I = 'instance=~"$instance"';

let nextId = 1;
let cursorX = 0;
let cursorY = 0;
let rowHeight = 0;

/** Places a panel left to right, wrapping at 24 columns. */
function place(w: number, h: number): { x: number; y: number; w: number; h: number } {
  if (cursorX + w > 24) {
    cursorX = 0;
    cursorY += rowHeight;
    rowHeight = 0;
  }
  const pos = { x: cursorX, y: cursorY, w, h };
  cursorX += w;
  rowHeight = Math.max(rowHeight, h);
  return pos;
}

function row(title: string, collapsed = false): Panel {
  if (cursorX > 0) {
    cursorY += rowHeight;
  }
  cursorX = 0;
  rowHeight = 0;
  const panel = { id: nextId++, type: 'row', title, collapsed, gridPos: { x: 0, y: cursorY, w: 24, h: 1 }, panels: [] };
  cursorY += 1;
  return panel;
}

function targets(list: Target[]): Panel[] {
  return list.map((t, i) => ({
    datasource: DS,
    refId: String.fromCharCode(65 + i),
    expr: t.expr,
    legendFormat: t.legend ?? '__auto',
    range: !t.instant,
    instant: Boolean(t.instant),
  }));
}

function valueMappings(mappings: Mapping[]): Panel[] {
  return [
    {
      type: 'value',
      options: Object.fromEntries(
        mappings.map((m, index) => [String(m.value), { text: m.text, color: m.color, index }]),
      ),
    },
  ];
}

interface Common {
  title: string;
  description?: string;
  w: number;
  h: number;
  unit?: string;
  min?: number;
  max?: number;
  decimals?: number;
  mappings?: Mapping[];
  thresholds?: { value: number | null; color: string }[];
  color?: string;
  noValue?: string;
  softMax?: number;
  overrides?: Panel[];
}

function fieldConfig(c: Common, custom: Panel = {}): Panel {
  return {
    defaults: {
      unit: c.unit,
      min: c.min,
      max: c.max,
      decimals: c.decimals,
      noValue: c.noValue,
      mappings: c.mappings ? valueMappings(c.mappings) : [],
      thresholds: {
        mode: 'absolute',
        steps: c.thresholds ?? [{ value: null, color: c.color ?? 'text' }],
      },
      color: c.color
        ? { mode: 'fixed', fixedColor: c.color }
        : c.thresholds || c.mappings
          ? { mode: 'thresholds' }
          : { mode: 'palette-classic' },
      custom,
    },
    overrides: c.overrides ?? [],
  };
}

function stat(c: Common & { targets: Target[]; textMode?: string; graph?: boolean }): Panel {
  return {
    id: nextId++,
    type: 'stat',
    title: c.title,
    description: c.description,
    datasource: DS,
    gridPos: place(c.w, c.h),
    targets: targets(c.targets),
    fieldConfig: fieldConfig(c),
    options: {
      reduceOptions: { calcs: ['lastNotNull'], fields: '', values: false },
      colorMode: c.thresholds || c.mappings ? 'value' : 'none',
      graphMode: c.graph ? 'area' : 'none',
      textMode: c.textMode ?? 'auto',
      justifyMode: 'auto',
      orientation: 'auto',
      wideLayout: true,
      showPercentChange: false,
    },
  };
}

function timeseries(
  c: Common & { targets: Target[]; stack?: boolean; fill?: number; legend?: 'list' | 'table'; draw?: string },
): Panel {
  return {
    id: nextId++,
    type: 'timeseries',
    title: c.title,
    description: c.description,
    datasource: DS,
    gridPos: place(c.w, c.h),
    targets: targets(c.targets),
    fieldConfig: fieldConfig(c, {
      drawStyle: c.draw ?? 'line',
      lineWidth: 2,
      fillOpacity: c.fill ?? 10,
      gradientMode: 'none',
      showPoints: 'never',
      spanNulls: false,
      insertNulls: false,
      lineInterpolation: 'linear',
      stacking: { mode: c.stack ? 'normal' : 'none', group: 'A' },
      axisPlacement: 'auto',
      axisSoftMax: c.softMax,
      thresholdsStyle: { mode: 'off' },
    }),
    options: {
      tooltip: { mode: 'multi', sort: 'desc' },
      legend: { showLegend: true, displayMode: c.legend ?? 'list', placement: 'bottom', calcs: c.legend === 'table' ? ['lastNotNull', 'max'] : [] },
    },
  };
}

function stateTimeline(c: Common & { targets: Target[] }): Panel {
  // With colour mode "thresholds" and merged values, Grafana shows threshold buckets ("-∞+")
  // in place of the value mappings. A fixed colour keeps the mappings and their colours.
  const config = fieldConfig(c, { lineWidth: 0, fillOpacity: 80 }) as { defaults: Panel };
  config.defaults.color = { mode: 'fixed', fixedColor: c.color ?? GREY };
  return {
    id: nextId++,
    type: 'state-timeline',
    title: c.title,
    description: c.description,
    datasource: DS,
    gridPos: place(c.w, c.h),
    targets: targets(c.targets),
    fieldConfig: config,
    options: {
      mergeValues: true,
      showValue: 'auto',
      alignValue: 'left',
      rowHeight: 0.85,
      legend: { showLegend: false },
      tooltip: { mode: 'single' },
    },
  };
}

function barGauge(c: Common & { targets: Target[]; text?: { titleSize: number; valueSize: number } }): Panel {
  return {
    id: nextId++,
    type: 'bargauge',
    title: c.title,
    description: c.description,
    datasource: DS,
    gridPos: place(c.w, c.h),
    targets: targets(c.targets),
    fieldConfig: fieldConfig(c),
    options: {
      reduceOptions: { calcs: ['lastNotNull'], fields: '', values: false },
      orientation: 'horizontal',
      displayMode: 'basic',
      valueMode: 'text',
      showUnfilled: true,
      namePlacement: 'left',
      text: c.text ?? {},
      sizing: 'auto',
      minVizHeight: 16,
      maxVizHeight: 24,
    },
  };
}

// ---------------------------------------------------------------------------------------------
// Value mappings (protobuf enum codes, see the HELP text of each metric)

const GREEN = 'green';
const YELLOW = 'yellow';
const ORANGE = 'orange';
const RED = 'red';
const BLUE = 'blue';
const GREY = 'text';

const connectionStatus: Mapping[] = [
  { value: 0, text: 'Not connected', color: GREY },
  { value: 1, text: 'Waiting for game', color: YELLOW },
  { value: 2, text: 'Connected', color: GREEN },
  { value: 3, text: 'Stale', color: ORANGE },
  { value: 4, text: 'Passphrase refused', color: RED },
];
const gameState: Mapping[] = [
  { value: 0, text: 'Unknown', color: GREY },
  { value: 1, text: 'Main menu', color: BLUE },
  { value: 2, text: 'Loading', color: YELLOW },
  { value: 3, text: 'In game', color: GREEN },
];
const locomotion: Mapping[] = [
  { value: 0, text: 'Unknown', color: GREY },
  { value: 1, text: 'On foot', color: 'green' },
  { value: 2, text: 'EVA', color: 'purple' },
  { value: 3, text: 'Seated', color: 'blue' },
];
const quantumState: Mapping[] = [
  { value: 0, text: 'Unknown', color: GREY },
  { value: 1, text: 'Off', color: 'dark-blue' },
  { value: 2, text: 'Idle', color: 'blue' },
  { value: 3, text: 'Aligning', color: YELLOW },
  { value: 4, text: 'Traveling', color: 'purple' },
  { value: 5, text: 'Cooldown', color: ORANGE },
];
const masterMode: Mapping[] = [
  { value: 0, text: 'Unknown', color: GREY },
  { value: 1, text: 'NAV', color: 'blue' },
  { value: 2, text: 'SCM', color: ORANGE },
  { value: 3, text: 'Stealth', color: 'purple' },
];
const annunciator: Mapping[] = [
  { value: 0, text: '—', color: 'transparent' },
  { value: 1, text: 'OK', color: GREEN },
  { value: 2, text: 'Off', color: 'dark-blue' },
  { value: 3, text: 'Minor', color: YELLOW },
  { value: 4, text: 'Minor', color: YELLOW },
  { value: 5, text: 'Major', color: RED },
  { value: 6, text: 'Major', color: RED },
];
const operatorMode: Mapping[] = [
  { value: 0, text: 'Unknown', color: GREY },
  { value: 1, text: 'Inactive', color: GREY },
  { value: 2, text: 'Flight', color: 'blue' },
  { value: 3, text: 'Combat', color: RED },
  { value: 4, text: 'Turret', color: ORANGE },
  { value: 5, text: 'Missile', color: 'dark-red' },
  { value: 6, text: 'Scanning', color: 'light-blue' },
  { value: 7, text: 'Mining', color: YELLOW },
  { value: 8, text: 'Quantum nav', color: 'purple' },
  { value: 9, text: 'Refuel', color: GREEN },
  { value: 11, text: 'Salvage', color: 'dark-orange' },
];
const onOff: Mapping[] = [
  { value: 0, text: 'No', color: GREY },
  { value: 1, text: 'Yes', color: GREEN },
];

/** Overrides that give series (named by a label value) a readable display name. */
function displayNames(names: Record<string, string>): Panel[] {
  return Object.entries(names).map(([name, displayName]) => ({
    matcher: { id: 'byName', options: name },
    properties: [{ id: 'displayName', value: displayName }],
  }));
}

// ---------------------------------------------------------------------------------------------
// Panels

const panels: Panel[] = [];

// The Status section fits a 1080p screen together with the first Player row: what is going on
// right now, the ship at a glance, and the session's activity.
panels.push(row('Status'));
panels.push(
  stat({
    title: 'Telemetry',
    description: 'Connection from the exporter to the game. "Waiting for game" is normal while the game is closed or telemetry is off.',
    w: 3,
    h: 3,
    targets: [{ expr: `sc_telemetry_connection_status{${I}}`, instant: true }],
    mappings: connectionStatus,
  }),
  stat({
    title: 'Game',
    w: 3,
    h: 3,
    noValue: '—',
    targets: [{ expr: `sc_game_state{${I}}`, instant: true }],
    mappings: gameState,
  }),
  stat({
    title: 'Location',
    description: 'Star map location of the player character.',
    w: 7,
    h: 3,
    textMode: 'name',
    targets: [
      {
        expr: `sc_actor_location_info{${I}} or on() label_replace(vector(1), "path", "—", "", "")`,
        legend: '{{path}}',
        instant: true,
      },
    ],
  }),
  stat({
    title: 'Balance (aUEC)',
    w: 3,
    h: 3,
    unit: 'locale',
    decimals: 0,
    noValue: '—',
    color: 'yellow',
    targets: [{ expr: `sc_actor_uec_balance{${I}}`, instant: true }],
  }),
  stat({
    title: 'CrimeStat',
    w: 2,
    h: 3,
    decimals: 0,
    noValue: '—',
    thresholds: [
      { value: null, color: GREEN },
      { value: 1, color: ORANGE },
      { value: 3, color: RED },
    ],
    targets: [{ expr: `sc_actor_crime_stat{${I}}`, instant: true }],
  }),
  stat({
    title: 'Armistice',
    w: 2,
    h: 3,
    noValue: '—',
    mappings: onOff,
    targets: [{ expr: `sc_actor_armistice_zone{${I}}`, instant: true }],
  }),
  stat({
    title: 'Shard',
    description: 'Needs Game Telemetry Debug Info turned on in the game.',
    w: 4,
    h: 3,
    textMode: 'name',
    targets: [
      {
        expr: `sc_shard_info{${I}} or on() label_replace(vector(1), "shard_id", "—", "", "")`,
        legend: '{{shard_id}}',
        instant: true,
      },
    ],
  }),
);

panels.push(
  stat({
    title: 'Contract',
    description: 'The tracked contract and its current objective.',
    w: 12,
    h: 3,
    textMode: 'name',
    targets: [
      {
        expr: `label_join(sc_contract_info{${I}}, "text", " — ", "title", "objective") or on() label_replace(vector(1), "text", "No contract tracked", "", "")`,
        legend: '{{text}}',
        instant: true,
      },
    ],
  }),
  stat({
    title: 'Objectives',
    w: 3,
    h: 3,
    decimals: 0,
    unit: 'percentunit',
    noValue: '—',
    targets: [
      {
        expr: `sc_contract_objectives{${I},state="completed"} / ignoring(state) sc_contract_objectives{${I},state="total"}`,
        instant: true,
      },
    ],
  }),
  stat({
    title: 'Deaths',
    description: 'Deaths in the selected time range.',
    w: 3,
    h: 3,
    decimals: 0,
    targets: [{ expr: `round(sum(increase(sc_game_events_total{${I},type="actor_dead"}[$__range])))`, instant: true }],
  }),
  stat({
    title: 'QT jumps',
    description: 'Quantum travels started in the selected time range.',
    w: 3,
    h: 3,
    decimals: 0,
    targets: [{ expr: `round(sum(increase(sc_quantum_travels_total{${I}}[$__range])))`, instant: true }],
  }),
  stat({
    title: 'QT distance',
    description: 'Planned length of the quantum travels started in the selected time range.',
    w: 3,
    h: 3,
    unit: 'lengthm',
    targets: [{ expr: `sum(increase(sc_quantum_distance_meters_total{${I}}[$__range]))`, instant: true }],
  }),
);

const ratioThresholds = [
  { value: null, color: RED },
  { value: 0.25, color: ORANGE },
  { value: 0.5, color: GREEN },
];
panels.push(
  stat({
    title: 'Vehicle',
    w: 5,
    h: 3,
    textMode: 'name',
    // A stat in text mode "name" ignores noValue, so the query supplies the fallback name.
    targets: [
      {
        expr: `sc_vehicle_info{${I}} or on() label_replace(vector(1), "vehicle", "No vehicle", "", "")`,
        legend: '{{vehicle}}',
        instant: true,
      },
    ],
  }),
  stat({
    title: 'Speed',
    w: 3,
    h: 3,
    unit: 'velocityms',
    decimals: 0,
    noValue: '—',
    targets: [{ expr: `sc_vehicle_speed_meters_per_second{${I}}`, instant: true }],
  }),
  stat({
    title: 'Altitude',
    description: 'Above sea level near a planet, otherwise above the terrain below.',
    w: 3,
    h: 3,
    unit: 'lengthm',
    decimals: 0,
    noValue: '—',
    targets: [
      {
        expr: `sc_vehicle_altitude_meters{${I}} or sc_vehicle_radar_altitude_meters{${I}} < 1e30`,
        instant: true,
      },
    ],
  }),
  stat({
    title: 'Hull',
    w: 2,
    h: 3,
    unit: 'percentunit',
    decimals: 0,
    noValue: '—',
    thresholds: ratioThresholds,
    targets: [{ expr: `sc_vehicle_health_ratio{${I}}`, instant: true }],
  }),
  stat({
    title: 'Shields',
    w: 2,
    h: 3,
    unit: 'percentunit',
    decimals: 0,
    noValue: '—',
    thresholds: ratioThresholds,
    targets: [{ expr: `sc_vehicle_shield_ratio{${I}}`, instant: true }],
  }),
  stat({
    title: 'Hydrogen',
    w: 2,
    h: 3,
    unit: 'percentunit',
    decimals: 0,
    noValue: '—',
    thresholds: ratioThresholds,
    targets: [{ expr: `sc_vehicle_fuel_ratio{${I},fuel="hydrogen"}`, instant: true }],
  }),
  stat({
    title: 'QT fuel',
    w: 2,
    h: 3,
    unit: 'percentunit',
    decimals: 0,
    noValue: '—',
    thresholds: ratioThresholds,
    targets: [{ expr: `sc_vehicle_fuel_ratio{${I},fuel="quantum"}`, instant: true }],
  }),
  stat({
    title: 'Mode',
    w: 2,
    h: 3,
    noValue: '—',
    mappings: masterMode,
    targets: [{ expr: `sc_vehicle_master_mode{${I}}`, instant: true }],
  }),
  stat({
    title: 'Quantum drive',
    w: 3,
    h: 3,
    noValue: '—',
    mappings: quantumState,
    targets: [{ expr: `sc_vehicle_quantum_state{${I}}`, instant: true }],
  }),
);

panels.push(
  stateTimeline({
    title: 'Activity',
    w: 24,
    h: 4,
    targets: [
      { expr: `sc_game_state{${I}}`, legend: 'Game' },
      { expr: `sc_actor_locomotion_state{${I}}`, legend: 'Movement' },
      { expr: `sc_actor_operator_mode{${I}}`, legend: 'Seat mode' },
    ],
    mappings: gameState,
    overrides: [
      {
        matcher: { id: 'byName', options: 'Movement' },
        properties: [{ id: 'mappings', value: valueMappings(locomotion) }],
      },
      {
        matcher: { id: 'byName', options: 'Seat mode' },
        properties: [{ id: 'mappings', value: valueMappings(operatorMode) }],
      },
    ],
  }),
);

panels.push(row('Player'));
panels.push(
  timeseries({
    title: 'Vitals',
    description: 'Each vital as a share of its maximum.',
    w: 9,
    h: 7,
    unit: 'percentunit',
    min: 0,
    max: 1,
    fill: 0,
    targets: [
      { expr: `sc_actor_health{${I}} / sc_actor_health_max{${I}}`, legend: 'Health' },
      { expr: `sc_actor_oxygen{${I}} / sc_actor_oxygen_max{${I}}`, legend: 'Oxygen' },
      { expr: `sc_actor_hunger{${I}} / sc_actor_hunger_max{${I}}`, legend: 'Hunger' },
      { expr: `sc_actor_thirst{${I}} / sc_actor_thirst_max{${I}}`, legend: 'Thirst' },
    ],
  }),
  timeseries({
    title: 'Heart rate',
    w: 5,
    h: 7,
    unit: 'suffix: bpm',
    color: 'red',
    targets: [{ expr: `sc_actor_heart_rate_bpm{${I}}`, legend: 'Heart rate' }],
  }),
  timeseries({
    title: 'Temperature',
    w: 5,
    h: 7,
    unit: 'celsius',
    fill: 0,
    targets: [
      { expr: `sc_actor_body_temperature_celsius{${I}}`, legend: 'Body' },
      { expr: `sc_actor_external_temperature_celsius{${I}}`, legend: 'Outside suit' },
    ],
  }),
  barGauge({
    title: 'Time by movement',
    description: 'Game time per movement mode in the selected time range.',
    w: 5,
    h: 7,
    unit: 's',
    color: 'blue',
    overrides: displayNames({ on_foot: 'On foot', eva: 'EVA', seated: 'Seated' }),
    targets: [{ expr: `sum by (state) (increase(sc_actor_locomotion_seconds_total{${I}}[$__range]))`, legend: '{{state}}', instant: true }],
  }),
  timeseries({
    title: 'Balance',
    w: 18,
    h: 7,
    unit: 'locale',
    decimals: 0,
    color: 'yellow',
    targets: [{ expr: `sc_actor_uec_balance{${I}}`, legend: 'aUEC' }],
  }),
  barGauge({
    title: 'Events',
    description: 'Game events in the selected time range.',
    w: 6,
    h: 7,
    decimals: 0,
    color: 'purple',
    overrides: displayNames({
      actor_spawn: 'Spawn',
      actor_dead: 'Death',
      actor_downed: 'Downed',
      actor_respawn: 'Respawn',
      actor_enter_seat: 'Enter seat',
      actor_leave_seat: 'Leave seat',
      unknown: 'Unknown',
    }),
    targets: [{ expr: `round(sum by (type) (increase(sc_game_events_total{${I}}[$__range])))`, legend: '{{type}}', instant: true }],
  }),
);

panels.push(row('Vehicle'));
panels.push(
  timeseries({
    title: 'Speed',
    w: 8,
    h: 7,
    unit: 'velocityms',
    color: 'blue',
    targets: [{ expr: `sc_vehicle_speed_meters_per_second{${I}}`, legend: 'Speed' }],
  }),
  timeseries({
    title: 'Altitude',
    description: 'Above sea level is only set near a planet.',
    w: 8,
    h: 7,
    unit: 'lengthm',
    fill: 0,
    targets: [
      { expr: `sc_vehicle_altitude_meters{${I}}`, legend: 'Above sea level' },
      // sc-analytics 0.1.0 exported f32::MAX with no terrain in range; hide those old samples.
      { expr: `sc_vehicle_radar_altitude_meters{${I}} < 1e30`, legend: 'Above terrain' },
    ],
  }),
  timeseries({
    title: 'G-force',
    w: 8,
    h: 7,
    unit: 'suffix: G',
    fill: 0,
    targets: [
      { expr: `sc_vehicle_g_force{${I}}`, legend: 'Current' },
      { expr: `sc_vehicle_g_force_peak{${I}}`, legend: 'Peak since reset' },
    ],
  }),
  timeseries({
    title: 'Fuel',
    w: 8,
    h: 7,
    unit: 'percentunit',
    min: 0,
    max: 1,
    fill: 0,
    targets: [
      { expr: `sc_vehicle_fuel_ratio{${I},fuel="hydrogen"}`, legend: 'Hydrogen' },
      { expr: `sc_vehicle_fuel_ratio{${I},fuel="quantum"}`, legend: 'Quantum' },
      { expr: `sc_vehicle_boost_reserves_ratio{${I}}`, legend: 'Boost reserves' },
    ],
  }),
  timeseries({
    title: 'Hull and shields',
    w: 8,
    h: 7,
    unit: 'percentunit',
    min: 0,
    max: 1,
    fill: 0,
    targets: [
      { expr: `sc_vehicle_health_ratio{${I}}`, legend: 'Hull' },
      { expr: `sc_vehicle_shield_ratio{${I}}`, legend: 'Shields' },
    ],
  }),
  stateTimeline({
    title: 'Drive and mode',
    w: 8,
    h: 7,
    targets: [
      { expr: `sc_vehicle_master_mode{${I}}`, legend: 'Master mode' },
      { expr: `sc_vehicle_quantum_state{${I}}`, legend: 'Quantum drive' },
      { expr: `sc_vehicle_landed{${I}}`, legend: 'Landed' },
    ],
    mappings: masterMode,
    overrides: [
      {
        matcher: { id: 'byName', options: 'Quantum drive' },
        properties: [{ id: 'mappings', value: valueMappings(quantumState) }],
      },
      {
        matcher: { id: 'byName', options: 'Landed' },
        properties: [{ id: 'mappings', value: valueMappings(onOff) }],
      },
    ],
  }),
  stateTimeline({
    title: 'Warning panel',
    description: 'Annunciators of the ship: power, weapons, thrusters, shields, cooling, quantum, radar, proximity, hit, missile.',
    w: 24,
    h: 8,
    targets: [{ expr: `sc_vehicle_annunciator_state{${I}}`, legend: '{{system}}' }],
    mappings: annunciator,
  }),
  barGauge({
    title: 'Time at the controls',
    description: 'Game time at the controls of each vehicle in the selected time range.',
    w: 12,
    h: 6,
    text: { titleSize: 16, valueSize: 22 },
    unit: 's',
    color: 'blue',
    targets: [
      {
        expr: `sort_desc(sum by (vehicle) (increase(sc_vehicle_control_seconds_total{${I}}[$__range])) > 0)`,
        legend: '{{vehicle}}',
        instant: true,
      },
    ],
  }),
  barGauge({
    title: 'Distance flown',
    description: 'Distance at the controls of each vehicle in the selected time range, without quantum travel.',
    w: 12,
    h: 6,
    text: { titleSize: 16, valueSize: 22 },
    unit: 'lengthm',
    color: 'green',
    targets: [
      {
        expr: `sort_desc(sum by (vehicle) (increase(sc_vehicle_distance_meters_total{${I}}[$__range])) > 0)`,
        legend: '{{vehicle}}',
        instant: true,
      },
    ],
  }),
);

panels.push(row('Performance'));
panels.push(
  timeseries({
    title: 'Client FPS',
    description: 'Needs Game Telemetry Debug Info turned on in the game.',
    w: 8,
    h: 7,
    color: 'green',
    targets: [{ expr: `sc_client_fps{${I}}`, legend: 'FPS' }],
  }),
  timeseries({
    title: 'Frame times',
    w: 8,
    h: 7,
    unit: 's',
    fill: 0,
    targets: [
      { expr: `sc_client_frame_time_seconds{${I}}`, legend: 'Frame' },
      { expr: `sc_client_thread_time_seconds{${I}}`, legend: '{{thread}} thread' },
      { expr: `sc_client_gpu_time_seconds{${I}}`, legend: 'GPU' },
    ],
  }),
  timeseries({
    title: 'Video memory',
    w: 8,
    h: 7,
    unit: 'bytes',
    fill: 0,
    targets: [
      { expr: `sc_client_vram_used_bytes{${I}}`, legend: 'Used' },
      { expr: `sc_client_vram_budget_bytes{${I}}`, legend: 'Budget' },
    ],
  }),
  timeseries({
    title: 'Ping',
    w: 6,
    h: 7,
    unit: 's',
    color: 'blue',
    targets: [{ expr: `sc_network_ping_seconds{${I}}`, legend: 'Ping' }],
  }),
  timeseries({
    title: 'Packet loss',
    w: 6,
    h: 7,
    unit: 'percentunit',
    min: 0,
    softMax: 0.05,
    color: 'red',
    targets: [{ expr: `sc_network_packet_loss_ratio{${I}}`, legend: 'Loss' }],
  }),
  timeseries({
    title: 'Network traffic',
    w: 6,
    h: 7,
    unit: 'Bps',
    fill: 0,
    targets: [
      { expr: `sc_network_receive_bytes_per_second{${I}}`, legend: 'Received' },
      { expr: `sc_network_transmit_bytes_per_second{${I}}`, legend: 'Sent' },
    ],
  }),
  timeseries({
    title: 'Server FPS',
    description: 'Mean frame rate of the game server, as it last reported.',
    w: 6,
    h: 7,
    color: 'purple',
    targets: [{ expr: `sc_server_fps{${I}}`, legend: 'Server FPS' }],
  }),
);

const exporterRow = row('Exporter', true);
const exporterPanels: Panel[] = [
  timeseries({
    title: 'Telemetry frames per second',
    w: 12,
    h: 7,
    fill: 0,
    targets: [
      { expr: `rate(sc_telemetry_frames_total{${I}}[$__rate_interval])`, legend: 'Received' },
    ],
  }),
  timeseries({
    title: 'Last frame age',
    w: 12,
    h: 7,
    unit: 's',
    color: 'orange',
    targets: [{ expr: `sc_telemetry_last_frame_age_seconds{${I}}`, legend: 'Age' }],
  }),
];
exporterRow.panels = exporterPanels;
panels.push(exporterRow);

const dashboard = {
  __inputs: [
    {
      name: 'DS_PROMETHEUS',
      label: 'Prometheus',
      type: 'datasource',
      pluginId: 'prometheus',
      pluginName: 'Prometheus',
    },
  ],
  uid: 'sc-analytics',
  title: 'Star Citizen Telemetry (sc-analytics)',
  description: 'Unofficial dashboard for the sc-analytics exporter. Not endorsed or supported by RSI or CIG.',
  tags: ['game', 'prometheus', 'sc-analytics'],
  editable: true,
  graphTooltip: 1,
  refresh: '5s',
  time: { from: 'now-3h', to: 'now' },
  timepicker: {},
  timezone: 'browser',
  schemaVersion: 42,
  templating: {
    list: [
      {
        name: 'datasource',
        label: 'Data source',
        type: 'datasource',
        query: 'prometheus',
        current: { text: '${DS_PROMETHEUS}', value: '${DS_PROMETHEUS}' },
        hide: 0,
      },
      {
        name: 'instance',
        label: 'Instance',
        type: 'query',
        datasource: DS,
        query: { qryType: 1, query: 'label_values(sc_analytics_build_info, instance)', refId: 'PrometheusVariableQueryEditor-VariableQuery' },
        definition: 'label_values(sc_analytics_build_info, instance)',
        refresh: 2,
        includeAll: true,
        multi: false,
        allValue: '.*',
        current: { text: 'All', value: '$__all' },
        hide: 0,
        sort: 1,
      },
    ],
  },
  annotations: {
    list: [
      {
        name: 'Deaths',
        datasource: DS,
        enable: true,
        iconColor: 'red',
        expr: `changes(sc_game_events_total{${I},type="actor_dead"}[30s]) > 0`,
        step: '30s',
        titleFormat: 'Death',
        useValueForTime: false,
      },
      {
        name: 'Quantum travel',
        datasource: DS,
        enable: false,
        iconColor: 'purple',
        expr: `changes(sc_quantum_travels_total{${I}}[30s]) > 0`,
        step: '30s',
        titleFormat: 'Quantum travel',
      },
    ],
  },
  panels,
};

const out = new URL('./sc-analytics.json', import.meta.url);
writeFileSync(out, `${JSON.stringify(dashboard, null, 2)}\n`);
console.log(`wrote ${out.pathname} with ${nextId - 1} panels`);
