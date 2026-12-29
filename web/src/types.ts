// Shapes of the data exchanged with the Rust side. The Rust structs in
// `crates/core/src/types.rs` and `src-tauri/src` are the source of truth.

import type { Climb } from './core/gpx'

export interface Settings {
  rider: { name: string; weightKg: number; bikeKg: number; ftp: number; maxHr: number }
  physics: { cda: number; crr: number; maxSpeedKph: number; roadSurfaces: boolean }
  trainer: {
    difficulty: number
    mode: 'sim' | 'erg'
    ergWatts: number
    virtualPower: boolean
    maxGrade: number
    downhill: number
    workoutErg: boolean
    freewheel: boolean
  }
  units: 'metric' | 'imperial'
  bots: { enabled: boolean; wkg: number[] }
  realTerrain: boolean
  buildings: boolean
  scenery: boolean
  /** Connector ids (see ConnectorInfo) every finished ride is sent to without asking. */
  autoUpload: string[]
  /** Rides shorter than this many minutes aren't uploaded automatically: the summary asks first. 0 uploads every ride. */
  autoUploadMinMinutes: number
  exportDir: string
  goal: { name: string; distanceKm: number; deadline: string; from: string }
  look: { timeOfDay: TimeOfDay; weather: Weather; landmarks: boolean; photos: boolean; mapillaryToken: string }
  smart: {
    kind: 'none' | 'homeassistant' | 'shelly' | 'tasmota' | 'webhook'
    url: string
    fanEntity: string
    lightEntity: string
    fanBy: 'speed' | 'power' | 'hr'
    fanFrom: number
    fanFull: number
  }
  group: { relayUrl: string }
  /** Draw the 3D world with the GPU directly instead of in the page (macOS, experimental). */
  nativeRenderer: boolean
  diagnostics: boolean
  gears: GearSettings
  /** How the app's screens look: frosted glass (the default) or the flat, solid look from before. */
  theme: Theme
  /** Beeps, chimes and fanfares during a ride. */
  sound: { volume: number; workout: boolean; moments: boolean }
  /** The last Closed race / Road ride choice, where the ride setup screen starts (#98). */
  course: Course
}

export type Theme = 'glass' | 'simple'

/** Real gears (shift the bike as normal) or virtual gears (the bike stays in one gear). */
export interface GearSettings {
  mode: 'real' | 'virtual'
  /** A preset gear set's id, or 'custom'. */
  preset: string
  chainrings: number[]
  cogs: number[]
  realChainring: number
  realCog: number
  wheelMm: number
  feel: 'realistic' | 'steps'
  step: number
  /** From 1; 0 = closest to the real gear. */
  startGear: number
  keysHarder: string[]
  keysEasier: string[]
}

export interface GearPreview {
  presets: [string, string][]
  gears: [string, number][]
  start: number
  realRatio: number
}

export type TimeOfDay = 'dawn' | 'day' | 'evening' | 'dusk' | 'night' | 'clock'
export type Weather = 'clear' | 'cloudy' | 'rain' | 'fog' | 'snow' | 'live'

/** Mirrors `Settings::default()` in `crates/core/src/types.rs`: keep the two the same. */
export const DEFAULT_SETTINGS: Settings = {
  rider: { name: 'Rider', weightKg: 75, bikeKg: 9, ftp: 200, maxHr: 185 },
  physics: { cda: 0.32, crr: 0.004, maxSpeedKph: 80, roadSurfaces: true },
  trainer: { difficulty: 0.75, mode: 'sim', ergWatts: 150, virtualPower: false, maxGrade: 0.15, downhill: 0.5, workoutErg: true, freewheel: true },
  units: 'metric',
  bots: { enabled: true, wkg: [1.5, 2.2, 3.0] },
  realTerrain: true,
  buildings: true,
  scenery: true,
  autoUpload: [],
  autoUploadMinMinutes: 15,
  exportDir: '',
  goal: { name: 'Winter miles', distanceKm: 1000, deadline: '', from: '' },
  look: { timeOfDay: 'day', weather: 'clear', landmarks: true, photos: false, mapillaryToken: '' },
  smart: { kind: 'none', url: '', fanEntity: '', lightEntity: '', fanBy: 'speed', fanFrom: 10, fanFull: 35 },
  group: { relayUrl: 'ws://127.0.0.1:47800' },
  nativeRenderer: false,
  diagnostics: true,
  gears: {
    mode: 'real',
    preset: 'even-24',
    chainrings: [50, 34],
    cogs: [11, 12, 13, 14, 15, 17, 19, 21, 24, 27, 30, 34],
    realChainring: 50,
    realCog: 17,
    wheelMm: 2105,
    feel: 'realistic',
    step: 0.01,
    startGear: 0,
    keysHarder: [']', '=', 'PageDown', 'ArrowRight'],
    keysEasier: ['[', '-', 'PageUp', 'ArrowLeft']
  },
  theme: 'glass',
  sound: { volume: 0.6, workout: true, moments: true },
  course: 'race'
}

export type SurfaceClass = 'paved' | 'cobbles' | 'gravel' | 'dirt' | 'unknown'
export type WayClass = 'mainRoad' | 'minorRoad' | 'cyclePath' | 'track' | 'path'

/** What a planned route is made of: how much of each surface and kind of way, and where. */
export interface Breakdown {
  surfaces: { class: SurfaceClass; metres: number }[]
  ways: { class: WayClass; metres: number }[]
  runs: { surface: SurfaceClass; way: WayClass; from: number; to: number; line: [number, number][] }[]
}

/** A route ready to preview and save: planned on the map, a waymarked route, or one from a service. */
export interface Planned {
  gpx: string
  distance: number
  ascent: number
  climbs: number
  climbList: Climb[]
  /** `[lat, lon]` outline and `[distance, elevation]` profile, thinned for drawing. */
  line: [number, number][]
  profile: [number, number][]
  name: string | null
  /** Where a waymarked route's mapped ways don't meet. */
  gaps: number
  /** Only the part of a waymarked route in the area searched. */
  clipped: boolean
  /** Planned on the map: where each waypoint falls in `line`, and each section's length. */
  ends: number[]
  sections: number[]
  breakdown: Breakdown | null
  /** How long it takes at an easy endurance effort (three quarters of FTP). */
  estimate: { seconds: number; watts: number }
}

export interface RouteMeta {
  id: string
  name: string
  distance: number
  ascent: number
  climbs: number
  addedAt: number
  /** Simplified [lat, lon] outline for list previews. */
  preview: [number, number][]
}

export interface RideSummary {
  id: string
  routeId: string
  routeName: string
  startedAt: number
  durationS: number
  distanceM: number
  ascentM: number
  avgPower: number
  maxPower: number
  np: number
  avgHr: number
  maxHr: number
  avgCadence: number
  avgSpeed: number
  kj: number
  tss: number
  completed: boolean
  isPb: boolean
  xp: number
  newBadges: string[]
  filePath: string
  /** Where the ride has been sent, by connector id. */
  uploads?: Record<string, UploadRecord>
  /** Older profiles recorded a Strava upload here; read through uploadOf(). */
  stravaActivityId?: number
  curve: number[]
  workout?: string
  ftpEstimate?: FtpEstimate
  segmentPrs: string[]
  group: boolean
}

export interface FtpEstimate {
  watts: number
  method: string
}

export interface WorkoutStep {
  kind: 'power' | 'free' | 'max'
  durationS: number
  from: number
  to: number
  cadence?: number
}

export interface Workout {
  id: string
  name: string
  description: string
  steps: WorkoutStep[]
  cues: { atS: number; text: string }[]
}

export interface WorkoutMeta {
  id: string
  name: string
  description: string
  durationS: number
  stress: number
  builtIn: boolean
  /** [seconds, fraction of FTP] corners. */
  shape: [number, number][]
}

export interface WorkoutPos {
  index: number
  kind: 'power' | 'free' | 'max'
  target: number
  stepLeftS: number
  cadence: number | null
}

export interface Segment {
  id: string
  name: string
  source: 'climb' | 'remote'
  /** The connector a remote segment came from. */
  connector?: string
  start: number
  end: number
  avgGrade: number
  record?: string
}

export interface SegmentLive {
  id: string
  name: string
  source: 'climb' | 'remote'
  toGo: number
  length: number
  elapsed: number
  gap: number | null
  best: number | null
  record: string | null
}

export interface SegmentResult {
  id: string
  name: string
  source: 'climb' | 'remote'
  timeS: number
  previousBest: number | null
}

export interface GhostMeta {
  id: string
  name: string
  color: number
  distance: number
  timeS: number
}

/** One of the rider's past rides on a connector, for racing it as a ghost. */
export interface RemoteRide {
  id: string
  name: string
  start: string
  distance: number
  movingTime: number
  /** The service's sport type in Strava's vocabulary ("Ride", "GravelRide", …); empty if unknown. */
  sport: string
  /** A few `[lat, lon]` points of its outline, when listed for importing as a route. */
  preview?: [number, number][]
  /** Its outline rides the route from its start for most of it. */
  followsRoute: boolean
  /** How far along the route it follows it, in metres. */
  followedM: number
}

/** A connector's rides, newest first, as far back as the search went. */
export interface RideSearch {
  rides: RemoteRide[]
  /** The service has older rides that weren't looked at. */
  more: boolean
}

export interface LoadDay {
  day: number
  tss: number
  fitness: number
  fatigue: number
  form: number
}

export interface FitnessOverview {
  durations: number[]
  curveAll: number[]
  curveRecent: number[]
  ftpEstimate: FtpEstimate | null
  load: LoadDay[]
  streaks: { weeks: number; bestWeeks: number; days: number }
  goal: { name: string; doneKm: number; targetKm: number; from: string; to: string; daysLeft: number; perWeekKm: number }
  weeks: { day: number; km: number; tss: number; hours: number }[]
}

export interface RideRequest {
  routeId: string
  workoutId?: string | null
  ghostIds?: string[]
  groupRoom?: string | null
  /** Laps on a closed route: absent or null = none, 0 = until I stop, n = n laps. Ghosts are off on lap rides. */
  laps?: number | null
  /** Which way to ride the route: as drawn, reversed, or there and back. Velodromes and group rides go forward. */
  direction?: RouteDirection
  /** Carry on the ride cut short (the backend uses its own saved request). */
  resume?: boolean
  /** A closed race (crowd barriers, the road to yourself) or a road ride (the open road). Absent = a closed race. */
  course?: Course
}

export type RouteDirection = 'forward' | 'reverse' | 'outAndBack'

/** A ride cut short by the app quitting, saved as it went. */
export interface RideCheckpoint {
  request: RideRequest
  routeName: string
  /** Unix ms. */
  savedAt: number
  durationS: number
  distanceM: number
  /** Recent enough to carry on; otherwise it can only be saved or discarded. */
  canCarryOn: boolean
}

export type Course = 'race' | 'road'

export interface Profile {
  xp: number
  rides: number
  totalDistance: number
  totalAscent: number
  badges: string[]
  segmentPrs?: number
}

export const EMPTY_PROFILE: Profile = { xp: 0, rides: 0, totalDistance: 0, totalAscent: 0, badges: [] }

export interface Badge {
  id: string
  name: string
  description: string
}

export interface UploadRecord {
  uploadedAt: number
  reference?: string
  url?: string
  message?: string
}

/** The upload of a ride to a connector, including Strava uploads recorded by older versions. */
export function uploadOf(ride: RideSummary, connector: string): UploadRecord | undefined {
  const record = ride.uploads?.[connector]
  if (record) return record
  if (connector === 'strava' && ride.stravaActivityId) {
    return { uploadedAt: ride.startedAt, reference: String(ride.stravaActivityId), url: `https://www.strava.com/activities/${ride.stravaActivityId}` }
  }
  return undefined
}

/** A connector as the backend describes it; the settings card is built from this. */
export interface ConnectorInfo {
  id: string
  name: string
  description: string
  auth: 'oauth' | 'token'
  fields: { key: string; label: string; hint: string; kind: 'text' | 'url' | 'secret' }[]
  setup: { text: string; link?: string }[]
}

export interface ConnectorStatus {
  id: string
  configured: boolean
  connected: boolean
  account: string
  fields: Record<string, string>
}

export interface ConnectorEntry {
  info: ConnectorInfo
  status: ConnectorStatus
  /** The service can list the rider's past rides (the "From <name>…" ghost import). */
  listsRides: boolean
  /** The service can find segments along a route. */
  findsSegments: boolean
  /** The service can list the rider's saved routes (Find a route). */
  listsRoutes: boolean
  /** One of the rider's rides on the service can be imported as a route. */
  importsRoutes: boolean
  /** The service has a training calendar whose planned workouts can be added (Workouts screen). */
  plansWorkouts: boolean
}

/** A workout planned on the rider's training calendar on a service. */
export interface PlannedWorkout {
  id: string
  /** YYYY-MM-DD, in the rider's time zone. */
  date: string
  name: string
  description: string
  durationS: number
  load: number | null
  /** Already in the workout library. */
  added: boolean
}

/** One of the rider's saved routes on a service. */
export interface RemoteRoute {
  /** The service's id, as text: Strava's are too big for a number. */
  id: string
  name: string
  distance: number
  ascent: number
  private: boolean
  starred: boolean
}

export interface RouteList {
  routes: RemoteRoute[]
  /** Private routes were left out: the link doesn't allow reading them. */
  privateHidden: boolean
}

export interface BtCandidate {
  id: string
  name: string
}

export interface Readings {
  power: number | null
  cadence: number | null
  hr: number | null
  wheelSpeed: number | null
}

export interface DeviceInfo {
  id: string
  name: string
  transport: 'ble' | 'ant' | 'sim'
  kind: 'trainer' | 'power' | 'hr' | 'cadence' | 'speed' | 'controller'
  status: 'connecting' | 'connected' | 'searching' | 'disconnected'
  controllable: boolean
  readings: Readings
}

export interface DevicesSnapshot {
  devices: DeviceInfo[]
  ant: { state: 'off' | 'opening' | 'scanning' | 'error'; message: string }
  /** Bluetooth sensors connected before and not connected yet, while the app looks for them. */
  /** Remembered Bluetooth sensors not connected yet; `problem` is why the last try failed. */
  lookingFor: { id: string; name: string; problem?: string }[]
}

export interface WorldLayout {
  /** Vertices across the road ribbon, per route sample. */
  roadSection: number
  chunk: number
  cells: number
  farCells: number
  farCell: number
  viewChunks: number
  roadWidth: number
  roadLift: number
}

export interface RivalInfo {
  id: string
  name: string
  kind: 'ghost' | 'bot' | 'remote'
  color: number
}

/** What the Rust side returns when a ride session starts. */
export interface RideInit {
  name: string
  step: number
  n: number
  total: number
  climbs: Climb[]
  realTerrain: boolean
  /** How many OpenStreetMap buildings were placed along the route. */
  buildings: number
  /** What other OpenStreetMap scenery the route has. */
  scenery: { forests: number; waters: number; bridges: number; tunnels: number; overbridges: number; roads: number; roadBridges: number }
  /** Stretches of the route in a tunnel or under cover, as `[from, to]` in metres. */
  covered: [number, number][]
  layout: WorldLayout
  rivals: RivalInfo[]
  pbClimbs: Record<number, number>
  workout: Workout | null
  segments: Segment[]
  /** [lat, lon] of the route's middle. */
  centre: [number, number]
  /** Local hour when the ride started. */
  hour: number
  landmarks: Landmark[]
  /** Laps the ride was started with, as the engine understood them; null on a ride without laps. */
  laps: number | null
  /** The route is a velodrome's track, which has its own finish line rather than arches. */
  venue: boolean
}

export interface Landmark {
  distance: number
  side: number
  kind: string
  name: string
  detail: string
}

/** A lap just finished: by the Lap button (`manual`), a workout step or a loop's line. */
export interface LapResult {
  /** From 1. */
  number: number
  manual: boolean
  timeS: number
  distanceM: number
  avgPower: number
  avgHr: number | null
}

export interface ClimbResult {
  index: number
  climb: Climb
  timeS: number
  previousBest: number | null
}

/** A handlebar-controller press, already narrowed to one action (see `devices/obc.rs`). */
export type ControllerAction = 'shiftHarder' | 'shiftEasier' | 'harder' | 'easier' | 'skipStep' | 'pause' | 'resume' | 'lap' | 'camera'

/** Streamed from the simulation about 20 times a second. */
export interface RideState {
  /** Position on the route (on a lap ride, on the loop). */
  distance: number
  /** Current lap, from 1 (1 on a ride without laps). */
  lap: number
  /** The lap just finished, for a few seconds after it ends. */
  lapResult: LapResult | null
  /** Total metres ridden, across all laps. */
  ridden: number
  speed: number
  power: number
  hr: number | null
  cadence: number | null
  /** True when cadence is worked out from speed and the virtual gear. */
  cadenceEstimated: boolean
  /** The virtual gear, when virtual gears are on. */
  gear: { index: number; count: number; label: string } | null
  /** The trail the rider is on (grade on the mtb:scale, S0–S6, perhaps estimated from a hiking grade), if any. */
  trail: { grade: number | null; estimated: boolean } | null
  /** Riding through a ford. */
  ford: boolean
  elapsed: number
  grade: number
  ele: number
  ascent: number
  moving: boolean
  /** Rolling along without pedalling. */
  freewheeling: boolean
  paused: boolean
  finished: boolean
  hasPower: boolean
  noSensors: boolean
  hasTrainer: boolean
  lat: number
  lon: number
  gap: number | null
  climbIndex: number | null
  climbElapsed: number
  climbResult: ClimbResult | null
  rivals: { id: string; name: string; kind: 'ghost' | 'bot' | 'remote'; color: number; distance: number; speed: number }[]
  demoTarget: number | null
  /** Seconds recorded so far; rides under 60 are not saved. */
  samples: number
  workout: WorkoutPos | null
  workoutTime: number
  workoutTarget: number | null
  intensity: number
  cue: string | null
  segment: SegmentLive | null
  segmentResult: SegmentResult | null
  groupStatus: string | null
}
