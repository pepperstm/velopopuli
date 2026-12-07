import { useCallback, useEffect, useRef, useState } from 'react'
import { createClickV2Navigation } from './clickV2'
import { errorText } from '../bridge'
import { distUnit, distValue, fmtDist, fmtEle, fmtTime, gradeColor, powerZone, speedUnit, speedValue, zoneColor } from '../core/fmt'
import { wrapDist, wrapGap, type Route } from '../core/gpx'
import { api, smokeHooks, useSettings } from '../state'
import type { RideInit, RideRequest, RideState, RideSummary } from '../types'
import { WorkoutShape } from './Workouts'
import { World } from '../world/scene'
import { look, timeFromHour, weatherFromCode } from '../world/weather'
import { MiniMap } from './MiniMap'
import { OverlayPanel } from './OverlayPanel'
import { KeyboardHelp } from './KeyboardHelp'
import { generalShortcuts, rideKeyAction, rideShortcuts } from './shortcuts'
import { StreetPhoto } from './StreetPhoto'
import { RideSounds } from './rideSounds'
import * as sound from '../core/sound'
import { ProfileChart } from './ProfileChart'

interface Props {
  request: RideRequest
  onExit: () => void
  onDevices: () => void
  onFinish: (ride: RideSummary) => void
}

/** Rides shorter than this many recorded seconds are not saved (enforced by the backend). */
const MIN_SAMPLES = 60

const hex = (c: number): string => `#${c.toString(16).padStart(6, '0')}`

function fmtGap(seconds: number): string {
  const s = Math.abs(seconds)
  return `${seconds <= 0 ? '−' : '+'}${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`
}

export function Ride({ request, onExit, onDevices, onFinish }: Props): React.JSX.Element {
  const routeId = request.routeId
  const { settings, update } = useSettings()
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const worldRef = useRef<World | null>(null)
  const settingsRef = useRef(settings)
  settingsRef.current = settings
  // The world must not be rebuilt when the parent re-renders, so the effect below
  // reaches the latest callbacks through a ref instead of depending on them.
  const callbacks = useRef({ onExit, onFinish })
  callbacks.current = { onExit, onFinish }
  const [route, setRoute] = useState<Route | null>(null)
  const [init, setInit] = useState<RideInit | null>(null)
  const [loading, setLoading] = useState('Loading route…')
  const [error, setError] = useState('')
  const [hud, setHud] = useState<RideState | null>(null)
  const [saving, setSaving] = useState(false)
  /** End ride was pressed before the ride was long enough to save: asking whether to leave. */
  const [leaving, setLeaving] = useState(false)
  const finishing = useRef(false)
  const units = settings.units

  const finish = useCallback(async (): Promise<void> => {
    if (finishing.current) return
    finishing.current = true
    setSaving(true)
    try {
      const summary = await api.ride.finish()
      if (summary) callbacks.current.onFinish(summary)
      else callbacks.current.onExit()
    } catch (err) {
      finishing.current = false
      setSaving(false)
      setError(`Could not save the ride: ${errorText(err)}`)
    }
  }, [])

  // Start the ride session in the backend, build the 3D view, then render until unmount.
  // The simulation itself runs in Rust; this loop only draws its latest state.
  useEffect(() => {
    let disposed = false
    let raf = 0
    let pump = 0
    let observer: ResizeObserver | null = null
    let offState: (() => void) | null = null
    const offLoading = api.ride.onLoading(setLoading)

    void (async () => {
      try {
        const started = await api.ride.start(request)
        if (disposed) return void api.ride.abort()
        const data = await api.ride.routeData()
        if (disposed) return
        const n = started.n
        const block = (i: number): Float64Array => new Float64Array(data, i * n * 8, n)
        const loaded: Route = {
          name: started.name,
          step: started.step,
          n,
          total: started.total,
          x: block(0),
          z: block(1),
          lat: block(2),
          lon: block(3),
          ele: block(4),
          grade: block(5),
          width: data.byteLength >= n * 56 ? block(6) : new Float64Array(n).fill(6.5),
          bank: data.byteLength >= n * 64 ? block(7) : new Float64Array(n),
          dip: data.byteLength >= n * 72 ? block(8) : new Float64Array(n),
          climbs: started.climbs
        }
        const canvas = canvasRef.current!
        const imperial = settingsRef.current.units === 'imperial'
        // The banners on the barriers are lettered in the website's typeface; make sure it is loaded first.
        await document.fonts.load('800 60px Manrope').catch(() => undefined)
        if (disposed) return
        const world = new World(
          canvas,
          loaded,
          started.layout,
          started.covered,
          (i) => `${i} ${imperial ? 'mi' : 'km'}`,
          imperial ? 1609.344 : 1000,
          started.landmarks,
          started.laps !== null,
          started.venue
        )
        worldRef.current = world
        const native = settingsRef.current.nativeRenderer && (await api.native.available())
        if (!native) await world.load()
        if (disposed) return
        const lookCfg = settingsRef.current.look
        const time = lookCfg.timeOfDay === 'clock' ? timeFromHour(started.hour) : lookCfg.timeOfDay
        let weather = lookCfg.weather === 'live' ? 'clear' : lookCfg.weather
        if (lookCfg.weather === 'live') {
          // The weather there right now; if it can't be had, a clear day.
          weather = await api.weatherNow(started.centre[0], started.centre[1]).then(weatherFromCode, () => 'clear' as const)
        }
        const theLook = look(time, weather)
        world.setLook(theLook)
        if (native) {
          // The GPU draws the world natively beneath this page; the page only shows the HUD.
          try {
            await api.native.start(await world.nativeAssets(started.rivals, theLook))
            if (disposed) return void api.native.stop()
            nativeRef.current = true
            document.body.classList.add('native-3d')
          } catch (err) {
            void api.log(`native renderer unavailable, using the built-in one: ${errorText(err)}`)
            await world.load()
          }
        }
        observer = new ResizeObserver(() => world.resize(canvas.clientWidth, canvas.clientHeight))
        observer.observe(canvas)
        world.resize(canvas.clientWidth, canvas.clientHeight)
        smokeHooks.capture = () => world.capture()
        smokeHooks.world = {
          realTerrain: started.realTerrain,
          buildings: started.buildings,
          scenery: started.scenery,
          covered: started.covered,
          native: nativeRef.current,
          frames: () => frames,
          drawn: () => world.drawn(),
          // Average time between frames over the last few seconds, ms.
          frameMs: () => (recent.length > 1 ? (recent[recent.length - 1] - recent[0]) / (recent.length - 1) : 0)
        }
        smokeHooks.native = nativeRef.current
        const smoke = await api.smoke.config()
        // Automated check: float as an overlay from 3 s in.
        if (smoke?.overlay) setTimeout(() => void toggleOverlay(), 3000)
        for (let i = 0; i < (smoke?.camera ?? 0); i++) cycleCamera()
        // Automated check: shift this many gears (negative: easier), one every 0.4 s from 3 s in.
        const shifts = smoke?.shift ?? 0
        for (let i = 0; i < Math.abs(shifts); i++) setTimeout(() => void api.ride.shift(Math.sign(shifts)), 3000 + i * 400)
        // Automated check: press Lap this many seconds in.
        if (smoke?.lap) setTimeout(() => void api.ride.lap(), smoke.lap * 1000)
        if (smoke?.coast) setTimeout(() => void api.devices.demoNudge(-1000), smoke.coast * 1000)

        let latest: { s: RideState; at: number } | null = null
        let received = 0
        const sounds = new RideSounds(() => settingsRef.current.sound)
        offState = api.ride.onState((s) => {
          latest = { s, at: performance.now() }
          sounds.update(s)
          smokeHooks.state = s
          // The simulation reports 20 times a second; the HUD only needs 5.
          if (received++ % 4 === 0) setHud(s)
          if (s.finished) void finish()
        })
        setRoute(loaded)
        setInit(started)
        setLoading('')

        let last = performance.now()
        let frames = 0
        const recent: number[] = []
        let frameFailed = false
        const lapRide = started.laps !== null
        const loop = (now: number): void => {
          raf = requestAnimationFrame(loop)
          const dt = Math.min(0.1, (now - last) / 1000)
          last = now
          // In overlay mode nothing of the 3D view is shown: don't spend the GPU on it.
          if (!latest || nativeRef.current || overlayRef.current) return
          const s = latest.s
          // Glide between state updates so motion is smooth at any display refresh rate.
          const ahead = s.moving ? Math.min(0.25, (now - latest.at) / 1000) : 0
          try {
            world.frame(dt, {
              distance: lapRide && !s.finished ? wrapDist(loaded.total, s.distance + s.speed * ahead) : Math.min(loaded.total, s.distance + s.speed * ahead),
              speed: s.speed,
              cadence: s.freewheeling ? 0 : (s.cadence ?? (s.moving && s.power > 20 ? 80 : 0)),
              rivals: s.rivals.map((r) => ({
                id: r.id,
                name: r.name,
                color: r.color,
                ghost: r.kind === 'ghost',
                distance: lapRide ? wrapDist(loaded.total, r.distance + r.speed * ahead) : Math.min(loaded.total, r.distance + r.speed * ahead),
                speed: r.speed
              }))
            })
            frames++
            recent.push(now)
            if (recent.length > 300) recent.shift()
          } catch (err) {
            // Report a broken frame once, rather than failing silently sixty times a second.
            if (!frameFailed) void api.log(`frame failed: ${err instanceof Error ? (err.stack ?? err.message) : String(err)}`)
            frameFailed = true
          }
        }
        raf = requestAnimationFrame(loop)
        // A window that is hidden behind others gets no animation frames. The automated check must
        // still end up with a picture, so there it also draws on a timer.
        if (smoke) {
          pump = window.setInterval(() => {
            cancelAnimationFrame(raf)
            loop(performance.now())
          }, 100)
        }
      } catch (err) {
        if (!disposed) setError(errorText(err))
      }
    })()

    return () => {
      disposed = true
      cancelAnimationFrame(raf)
      window.clearInterval(pump)
      observer?.disconnect()
      offState?.()
      offLoading()
      if (overlayRef.current) {
        overlayRef.current = false
        document.body.classList.remove('overlay')
        // The ride's end puts the window back too; this covers leaving without one.
        void api.overlay(false)
      }
      smokeHooks.capture = null
      smokeHooks.native = false
      if (nativeRef.current) {
        nativeRef.current = false
        document.body.classList.remove('native-3d')
        void api.native.stop()
      }
      worldRef.current?.dispose()
      worldRef.current = null
      // Harmless if the ride was already finished and saved.
      void api.ride.abort()
    }
    // The request is fixed for the life of this screen.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [routeId, finish])

  const nativeRef = useRef(false)
  /** Overlay mode: the window is a small see-through panel floating over other apps. */
  const [overlay, setOverlay] = useState(false)
  /** The keyboard shortcuts panel. */
  const [help, setHelp] = useState(false)
  const overlayRef = useRef(false)
  const toggleOverlay = async (): Promise<void> => {
    const on = !overlayRef.current
    try {
      if (nativeRef.current) await api.native.pause(on)
      await api.overlay(on)
    } catch (err) {
      void api.log(`overlay: ${errorText(err)}`)
      if (nativeRef.current) void api.native.pause(false)
      return
    }
    overlayRef.current = on
    document.body.classList.toggle('overlay', on)
    setOverlay(on)
  }
  const workoutRef = useRef(false)
  workoutRef.current = Boolean(init?.workout)
  const pausedRef = useRef(false)
  pausedRef.current = hud?.paused ?? false
  const togglePause = (): void => void api.ride.togglePause()
  function cycleCamera(): void {
    if (nativeRef.current) void api.native.camera()
    else worldRef.current?.cycleCamera()
  }
  const setTrainer = (patch: Partial<typeof settings.trainer>): void => update((s) => ({ ...s, trainer: { ...s.trainer, ...patch } }))
  const nudge = (delta: number): void => {
    const cfg = settingsRef.current.trainer
    if (workoutRef.current) void api.ride.intensity(delta > 0 ? 0.05 : -0.05)
    else if (cfg.mode === 'erg') setTrainer({ ergWatts: Math.max(50, Math.min(1000, cfg.ergWatts + delta)) })
    else void api.devices.demoNudge(delta)
  }

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      // Keys typed into a box (a chat message, say) aren't shortcuts.
      const t = e.target as HTMLElement
      if (t.tagName === 'INPUT' || t.tagName === 'SELECT' || t.tagName === 'TEXTAREA') return
      const action = rideKeyAction(e.key, settingsRef.current)
      if (action === 'shiftHarder') void api.ride.shift(1)
      else if (action === 'shiftEasier') void api.ride.shift(-1)
      else if (action === 'pause') togglePause()
      else if (action === 'lap') void api.ride.lap()
      else if (action === 'camera') cycleCamera()
      else if (action === 'overlay') void toggleOverlay()
      else if (action === 'harder') nudge(10)
      else if (action === 'easier') nudge(-10)
      else if (action === 'help' && !overlayRef.current) setHelp((h) => !h)
      else return
      e.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const rideReadyRef = useRef(false)
  rideReadyRef.current = Boolean(route && init && hud && !hud.finished && !saving && !error)
  useEffect(
    () =>
      api.devices.onClickV2Press(
        createClickV2Navigation(
          () => {
            if (rideReadyRef.current) setLeaving(true)
          },
          (action) => {
            if (!rideReadyRef.current) return
            if (settingsRef.current.sound.moments && settingsRef.current.sound.volume > 0) sound.tick()
            if (action === 'shiftHarder') void api.ride.shift(1)
            else if (action === 'shiftEasier') void api.ride.shift(-1)
            else if (action === 'lap') void api.ride.lap()
            else cycleCamera()
          }
        )
      ),
    // cycleCamera uses the current renderer through refs.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    []
  )

  // Handlebar controllers do what the keys do; the Rust side has picked one action per press.
  useEffect(
    () =>
      api.ride.onControllerAction((action) => {
        // A click, so the rider knows the press arrived without looking.
        if (settingsRef.current.sound.moments && settingsRef.current.sound.volume > 0) sound.tick()
        if (action === 'shiftHarder') void api.ride.shift(1)
        else if (action === 'shiftEasier') void api.ride.shift(-1)
        else if (action === 'harder') nudge(10)
        else if (action === 'easier') nudge(-10)
        else if (action === 'skipStep') void api.ride.skipStep()
        else if (action === 'lap') void api.ride.lap()
        else if (action === 'camera') cycleCamera()
        else if ((action === 'pause') !== pausedRef.current) togglePause()
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    []
  )

  if (error) {
    return (
      <div className="ride-overlay solid">
        <div className="modal" data-click-v2-modal>
          <h2>Something went wrong</h2>
          <p>{error}</p>
          <button className="primary" data-click-v2-back onClick={onExit}>
            Back to routes
          </button>
        </div>
      </div>
    )
  }

  const ready = route && init && hud
  const climb = ready && hud.climbIndex !== null ? route.climbs[hud.climbIndex] : null
  const climbBest = ready && hud.climbIndex !== null ? init.pbClimbs[hud.climbIndex] : undefined
  // A lap the rider just marked shows for a few seconds, in place of a climb or segment's progress.
  const lapDone = hud?.lapResult?.manual && !hud.segmentResult && !hud.climbResult ? hud.lapResult : null
  const mode = settings.trainer.mode
  const lapRide = init?.laps != null
  const landmarksAhead = ready
    ? init.landmarks
        .map((m) => ({ m, ahead: lapRide ? wrapDist(init.total, m.distance - hud.distance) : m.distance - hud.distance }))
        .filter((l) => l.ahead > 0 && l.ahead < 5000)
        // Round a loop the next landmark may sit before the first in the list.
        .sort((a, b) => a.ahead - b.ahead)
    : []
  const standings = ready
    ? [
        { id: 'me', name: settings.rider.name || 'You', color: '#e9ff60', delta: 0, me: true },
        ...hud.rivals.map((r) => ({
          id: r.id,
          name: r.name,
          color: hex(r.color),
          delta: lapRide ? wrapGap(init.total, hud.distance, r.distance) : r.distance - hud.distance,
          me: false
        }))
      ].sort((a, b) => b.delta - a.delta)
    : []

  return (
    <div className="ride">
      <canvas ref={canvasRef} className="world" />

      {loading && (
        <div className="ride-overlay solid">
          <div className="spinner" />
          <div>{loading}</div>
        </div>
      )}

      {ready && overlay && (
        <OverlayPanel route={route} init={init} hud={hud} settings={settings} lapRide={lapRide} onLeave={() => void toggleOverlay()} onPause={togglePause} />
      )}

      {ready && !overlay && (
        <>
          <div className="hud top">
            <div className="hud-title">
              <b>{route.name}</b>
              <span>
                {lapRide
                  ? `Lap ${hud.lap}${init.laps ? ` of ${init.laps}` : ''} · ${fmtDist(hud.ridden, units, 2)}`
                  : `${fmtDist(hud.distance, units, 2)} / ${fmtDist(route.total, units)} · ${fmtDist(route.total - hud.distance, units)} to go`}
              </span>
            </div>
            <div className="hud-clock">{fmtTime(hud.elapsed)}</div>
            <div className="hud-grade" style={{ color: gradeColor(hud.grade) }}>
              <b>
                {hud.grade >= 0 ? '▲' : '▼'} {Math.abs(hud.grade * 100).toFixed(1)}%
              </b>
              <span>
                {fmtEle(hud.ele, units)} · ↗ {fmtEle(hud.ascent, units)}
              </span>
              {hud.trail && (
                <span>
                  {hud.ford && 'Ford · '}
                  {hud.trail.grade === null ? 'Trail' : hud.trail.estimated ? `Trail · about S${hud.trail.grade}` : `MTB trail · S${hud.trail.grade}`}
                </span>
              )}
            </div>
          </div>

          <div className="hud left">
            <div className="tile big" style={{ borderColor: zoneColor(hud.power, settings.rider.ftp) }}>
              <div className="tile-value" style={{ color: zoneColor(hud.power, settings.rider.ftp) }}>
                {Math.round(hud.power)}
              </div>
              <div className="tile-label">
                {hud.freewheeling
                  ? 'watts · freewheeling'
                  : `watts · ${(hud.power / settings.rider.weightKg).toFixed(1)} W/kg · Z${powerZone(hud.power, settings.rider.ftp)}`}
              </div>
            </div>
            <div className="tile">
              <div className="tile-value">{speedValue(hud.speed, units).toFixed(1)}</div>
              <div className="tile-label">{speedUnit(units)}</div>
            </div>
            <div className="tile">
              <div className="tile-value">{hud.hr === null ? '–' : Math.round(hud.hr)}</div>
              <div className="tile-label">♥ bpm</div>
            </div>
            <div className="tile">
              <div className="tile-value">{hud.cadence === null ? '–' : Math.round(hud.cadence)}</div>
              <div className="tile-label">{hud.cadenceEstimated ? 'rpm (from gear)' : 'rpm'}</div>
            </div>
            {hud.gear && (
              // Keyed on the gear so it flashes on each shift.
              <div key={hud.gear.index} className="tile gear-tile">
                <div className="tile-value">
                  {hud.gear.index + 1}
                  <small>/{hud.gear.count}</small>
                </div>
                <div className="tile-label">{hud.gear.label.startsWith('Gear ') ? 'gear' : `gear · ${hud.gear.label}`}</div>
              </div>
            )}
            {/* Coming up: below the tiles, where it can't run into them. */}
            {landmarksAhead.length > 0 && (
              <div className="coming-up-list">
                {landmarksAhead.slice(0, 3).map(({ m, ahead }, i) => (
                  <span key={i} className="coming-up">
                    <b>{fmtDist(ahead, units, 1)}</b> {m.kind === 'summit' ? `⛰ ${m.name} ${m.detail}` : m.name}
                  </span>
                ))}
              </div>
            )}
          </div>

          {init.workout && (
            <div className="hud workout-panel">
              {hud.workout ? (
                <>
                  <div className="wk-now">
                    <div>
                      <b style={{ color: zoneColor(hud.workoutTarget ?? 0, settings.rider.ftp) }}>
                        {hud.workout.kind === 'power' ? `${Math.round(hud.workoutTarget ?? 0)} W` : hud.workout.kind === 'max' ? 'ALL OUT' : 'Free ride'}
                      </b>
                      <span>
                        {hud.workout.kind === 'power' ? `${Math.round(hud.workout.target * 100 * hud.intensity)}% FTP` : 'no target'}
                        {hud.workout.cadence ? ` · ${hud.workout.cadence} rpm` : ''}
                      </span>
                    </div>
                    <div>
                      <b>{fmtTime(hud.workout.stepLeftS)}</b>
                      <span>
                        step {hud.workout.index + 1} of {init.workout.steps.length}
                      </span>
                    </div>
                    <div>
                      {(() => {
                        const next = init.workout.steps[hud.workout.index + 1]
                        if (!next) return <span>last step</span>
                        return (
                          <>
                            <b>
                              {next.kind === 'power'
                                ? `${Math.round(next.from * settings.rider.ftp * hud.intensity)} W`
                                : next.kind === 'max'
                                  ? 'All out'
                                  : 'Free'}
                            </b>
                            <span>next · {fmtTime(next.durationS)}</span>
                          </>
                        )
                      })()}
                    </div>
                  </div>
                  <WorkoutShape
                    shape={init.workout.steps.flatMap((st, i, all) => {
                      const t0 = all.slice(0, i).reduce((a, x) => a + x.durationS, 0)
                      const lvl = (v: number): number => (st.kind === 'power' ? v : st.kind === 'max' ? 1.6 : 0.6)
                      return [
                        [t0, lvl(st.from)],
                        [t0 + st.durationS, lvl(st.to)]
                      ] as [number, number][]
                    })}
                    height={34}
                    at={hud.workoutTime}
                  />
                  <div className="wk-controls">
                    <button onClick={() => void api.ride.intensity(-0.05)}>−</button>
                    <span>Intensity {Math.round(hud.intensity * 100)}%</span>
                    <button onClick={() => void api.ride.intensity(0.05)}>+</button>
                    <button className="ghost" onClick={() => void api.ride.skipStep()}>
                      Skip step
                    </button>
                  </div>
                </>
              ) : (
                <div className="wk-done">Workout complete: {init.workout.name}. Ride on freely.</div>
              )}
            </div>
          )}
          {hud.cue && <div className="banner cue">{hud.cue}</div>}
          {hud.groupStatus && <div className="group-chip">{hud.groupStatus}</div>}

          <div className="hud right">
            {hud.gap !== null && (
              <div className={hud.gap <= 0 ? 'gap ahead' : 'gap behind'}>
                {fmtGap(hud.gap)} <span>vs your best</span>
              </div>
            )}
            {standings.length > 1 && (
              <div className="standings">
                {standings.map((r) => (
                  <div key={r.id} className={r.me ? 'me' : ''}>
                    <i style={{ background: r.color }} />
                    <span>{r.name}</span>
                    <em>
                      {r.me
                        ? ''
                        : `${r.delta >= 0 ? '+' : '−'}${Math.abs(r.delta) >= 1000 ? `${distValue(Math.abs(r.delta), units).toFixed(1)} ${distUnit(units)}` : `${Math.round(Math.abs(r.delta))} m`}`}
                    </em>
                  </div>
                ))}
              </div>
            )}
            <MiniMap route={route} lat={hud.lat} lon={hud.lon} />
            {settings.look.photos && routeId !== 'demo' && <StreetPhoto distance={hud.distance} />}
          </div>

          {!lapDone && hud.segment && hud.segment.source === 'remote' && (
            <div className="banner climb segment">
              <b>
                ⏱ {hud.segment.name}
                {hud.segment.gap !== null && <em className={hud.segment.gap <= 0 ? 'ahead' : 'behind'}> {fmtGap(hud.segment.gap)} vs your best</em>}
              </b>
              <span>
                {fmtDist(hud.segment.toGo, units, 2)} to go · {fmtTime(hud.segment.elapsed)}
                {hud.segment.best !== null && ` (best ${fmtTime(hud.segment.best)})`}
              </span>
              <div className="bar">
                <div style={{ width: `${Math.min(100, (1 - hud.segment.toGo / hud.segment.length) * 100)}%` }} />
              </div>
            </div>
          )}
          {!(hud.segment && hud.segment.source === 'remote') && hud.segmentResult && hud.segmentResult.source === 'remote' && (
            <div className="banner summit">
              <b>
                {hud.segmentResult.name}: {fmtTime(hud.segmentResult.timeS)}
              </b>
              <span>
                {hud.segmentResult.previousBest === null
                  ? 'First time timed here.'
                  : hud.segmentResult.timeS < hud.segmentResult.previousBest
                    ? `New best, ${fmtTime(hud.segmentResult.previousBest - hud.segmentResult.timeS)} faster!`
                    : `${fmtTime(hud.segmentResult.timeS - hud.segmentResult.previousBest)} off your best.`}
              </span>
            </div>
          )}
          {!lapDone && climb && !(hud.segment && hud.segment.source === 'remote') && (
            <div className="banner climb">
              <b>
                Climb {hud.climbIndex! + 1}
                {climb.category && ` · Cat ${climb.category}`}
              </b>
              <span>
                {fmtDist(Math.max(0, climb.end - hud.distance), units, 2)} to the top · avg {(climb.avgGrade * 100).toFixed(1)}% · {fmtTime(hud.climbElapsed)}
                {climbBest !== undefined && ` (best ${fmtTime(climbBest)})`}
                {hud.segment?.source === 'climb' && hud.segment.gap !== null && ` · ${fmtGap(hud.segment.gap)} vs best`}
              </span>
              <div className="bar">
                <div style={{ width: `${Math.min(100, ((hud.distance - climb.start) / climb.length) * 100)}%` }} />
              </div>
            </div>
          )}
          {!climb && !hud.segment && !hud.segmentResult && hud.climbResult && (
            <div className="banner summit">
              <b>
                Summit! Climb {hud.climbResult.index + 1} in {fmtTime(hud.climbResult.timeS)}
              </b>
              <span>
                {hud.climbResult.previousBest === null
                  ? 'First time up — that is the time to beat.'
                  : hud.climbResult.timeS < hud.climbResult.previousBest
                    ? `New best, ${fmtTime(hud.climbResult.previousBest - hud.climbResult.timeS)} faster!`
                    : `${fmtTime(hud.climbResult.timeS - hud.climbResult.previousBest)} off your best.`}
              </span>
            </div>
          )}

          {lapDone && (
            <div className="banner">
              <b>
                Lap {lapDone.number} · {fmtTime(lapDone.timeS)}
              </b>
              <span>
                {fmtDist(lapDone.distanceM, units, 2)} · {Math.round(lapDone.avgPower)} W average
                {lapDone.avgHr !== null && ` · ${Math.round(lapDone.avgHr)} bpm`}
              </span>
            </div>
          )}

          {help && (
            <KeyboardHelp
              sections={[
                rideShortcuts(settings, { workout: !!(init.workout && hud.workout), erg: mode === 'erg', demo: hud.demoTarget !== null }),
                generalShortcuts()
              ]}
              onClose={() => setHelp(false)}
            />
          )}
          {leaving && !saving && !hud.finished && (
            <div className="ride-overlay">
              <div className="modal" data-click-v2-modal>
                {hud.samples >= MIN_SAMPLES ? (
                  <>
                    <h2>Long enough to save</h2>
                    <p className="muted">That's a minute ridden, so the ride can be saved now.</p>
                    <div className="row">
                      <button className="primary" onClick={() => void finish()}>
                        End and save
                      </button>
                      <button data-click-v2-back onClick={() => setLeaving(false)}>
                        Keep riding
                      </button>
                    </div>
                  </>
                ) : (
                  <>
                    <h2>Too short to save</h2>
                    <p className="muted">
                      Rides under a minute aren't saved. Leave now and there's no summary, no .FIT file and nothing to upload. Ride another{' '}
                      {MIN_SAMPLES - hud.samples} second{MIN_SAMPLES - hud.samples === 1 ? '' : 's'} to keep it.
                    </p>
                    <div className="row">
                      <button className="primary" data-click-v2-back onClick={() => setLeaving(false)}>
                        Keep riding
                      </button>
                      <button className="danger" onClick={onExit}>
                        Leave without saving
                      </button>
                    </div>
                  </>
                )}
              </div>
            </div>
          )}

          {!leaving && !hud.moving && !saving && !hud.finished && (
            <div className="ride-overlay">
              <div className="modal" data-click-v2-modal={hud.noSensors || hud.paused ? '' : undefined}>
                {hud.noSensors ? (
                  <>
                    <h2>No sensors connected</h2>
                    <p className="muted">Connect a trainer or power meter, or try the route with a simulated rider.</p>
                    <div className="row">
                      <button className="primary" onClick={onDevices}>
                        Connect devices
                      </button>
                      <button onClick={() => void api.devices.demoAdd()}>Use demo rider</button>
                    </div>
                  </>
                ) : hud.paused ? (
                  <>
                    <h2>Paused</h2>
                    <button className="primary" data-click-v2-back onClick={togglePause}>
                      Resume
                    </button>
                  </>
                ) : (
                  <>
                    <h2>{hud.elapsed > 0 ? 'Stopped' : 'Start pedalling'}</h2>
                    <p className="muted">
                      {hud.hasPower
                        ? 'The clock runs while you ride.'
                        : 'No power reading yet — wake your trainer or power meter. (Speed-sensor-only setups: enable power estimation in Settings.)'}
                    </p>
                  </>
                )}
              </div>
            </div>
          )}

          <div className="hud bottom">
            <div className="controls">
              <button onClick={togglePause}>{hud.paused ? 'Resume' : 'Pause'}</button>
              <button onClick={() => void api.ride.lap()} title="End this lap and start the next, without stopping the ride (L)">
                Lap
              </button>
              <button onClick={() => cycleCamera()}>Camera</button>
              <button onClick={() => void toggleOverlay()} title="Float the numbers and map over another app, such as a video (O)">
                Overlay
              </button>
              <button onClick={() => setHelp((h) => !h)} title="Keyboard shortcuts (?)" aria-label="Keyboard shortcuts">
                ?
              </button>
              {init.workout && hud.workout ? null : (
                <div className="seg">
                  <button className={mode === 'sim' ? 'on' : ''} onClick={() => setTrainer({ mode: 'sim' })} title="Trainer resistance follows the gradient">
                    Gradient
                  </button>
                  <button className={mode === 'erg' ? 'on' : ''} onClick={() => setTrainer({ mode: 'erg' })} title="Trainer holds a fixed power">
                    ERG
                  </button>
                </div>
              )}
              {init.workout && hud.workout ? null : mode === 'erg' ? (
                <div className="stepper">
                  <button onClick={() => nudge(-10)}>−</button>
                  <span>{settings.trainer.ergWatts} W</span>
                  <button onClick={() => nudge(10)}>+</button>
                </div>
              ) : (
                <div className="stepper" title="How much of the gradient the trainer applies">
                  <button onClick={() => setTrainer({ difficulty: Math.max(0, Math.round((settings.trainer.difficulty - 0.05) * 100) / 100) })}>−</button>
                  <span>Feel {Math.round(settings.trainer.difficulty * 100)}%</span>
                  <button onClick={() => setTrainer({ difficulty: Math.min(1, Math.round((settings.trainer.difficulty + 0.05) * 100) / 100) })}>+</button>
                </div>
              )}
              {hud.demoTarget !== null && mode === 'sim' && !(init.workout && hud.workout) && (
                <div className="stepper" title="Demo rider effort (↑/↓)">
                  <button onClick={() => nudge(-10)}>−</button>
                  <span>Demo {Math.round(hud.demoTarget)} W</span>
                  <button onClick={() => nudge(10)}>+</button>
                </div>
              )}
              {hud.gear && mode === 'sim' && (
                <div className="stepper" title={`Virtual gears (${settings.gears.keysEasier[0] ?? ''} / ${settings.gears.keysHarder[0] ?? ''})`}>
                  <button onClick={() => void api.ride.shift(-1)} aria-label="Easier gear">
                    −
                  </button>
                  <span>Gear {hud.gear.index + 1}</span>
                  <button onClick={() => void api.ride.shift(1)} aria-label="Harder gear">
                    +
                  </button>
                </div>
              )}
              {!hud.hasTrainer && !hud.noSensors && <span className="hint">No controllable trainer — resistance is manual</span>}
              <span className="spacer" />
              <button
                className="danger"
                disabled={saving}
                onClick={() => {
                  if (hud.samples >= MIN_SAMPLES) void finish()
                  else if (hud.samples === 0) onExit()
                  else setLeaving(true)
                }}
              >
                {saving ? 'Saving…' : 'End ride'}
              </button>
            </div>
            <div className="profiles">
              <div className="profile-next">
                <ProfileChart route={route} distance={hud.distance} from={hud.distance - 150} to={hud.distance + 1350} wrap={lapRide} />
                <label>Next {fmtDist(1350, units, 1)}</label>
              </div>
              <div className="profile-all">
                <ProfileChart
                  route={route}
                  distance={hud.distance}
                  wrap={lapRide}
                  markers={standings
                    .filter((r) => !r.me)
                    .map((r) => ({ distance: lapRide ? wrapDist(route.total, hud.distance + r.delta) : hud.distance + r.delta, color: r.color }))}
                />
              </div>
            </div>
          </div>
        </>
      )}
    </div>
  )
}
