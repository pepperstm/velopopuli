// The app's frame: the tabs, which screen is showing (home, a ride, its summary…), the settings
// and profile every screen shares, the prompt for a ride cut short, and the smoke harness's
// entry point (`runSmoke`), which opens a screen, waits, and reports a frame and the visible
// text back to Rust. Screens get their data from Rust through `state.ts`/`bridge.ts`.

import { useEffect, useMemo, useState } from 'react'
import { levelFor } from './core/fmt'
import { api, applyTheme, mergeSettings, refreshDevices, SettingsContext, smokeHooks, useDevices } from './state'
import { EMPTY_PROFILE, type Profile, type RideCheckpoint, type RideRequest, type RideSummary, type RouteMeta, type Settings } from './types'
import { Devices } from './ui/Devices'
import { Explore } from './ui/Explore'
import { History } from './ui/History'
import { Home } from './ui/Home'
import { ResumeRide } from './ui/ResumeRide'
import { Ride } from './ui/Ride'
import { SettingsScreen } from './ui/Settings'
import { Summary } from './ui/Summary'
import { Workouts } from './ui/Workouts'

type Screen =
  | { name: 'home' | 'explore' | 'workouts' | 'devices' | 'history' | 'settings' }
  | { name: 'ride'; request: RideRequest }
  | { name: 'summary'; ride: RideSummary }

const TABS = [
  { name: 'home', label: 'Routes' },
  { name: 'explore', label: 'Find a route' },
  { name: 'workouts', label: 'Workouts' },
  { name: 'devices', label: 'Devices' },
  { name: 'history', label: 'Progress' },
  { name: 'settings', label: 'Settings' }
] as const

/** Automated check: open a screen, let it run, then report a frame and the visible text. */
async function runSmoke(setScreen: (s: Screen) => void): Promise<void> {
  const smoke = await api.smoke.config()
  if (!smoke) return
  if (smoke.screen === 'ride') {
    // Ride the newest library route (or the demo) with the simulated rider.
    const routes = await api.kv.get<RouteMeta[]>('routes')
    await api.devices.demoAdd()
    setScreen({
      name: 'ride',
      request: {
        routeId: smoke.route ?? routes?.[0]?.id ?? 'demo',
        workoutId: smoke.workout,
        groupRoom: smoke.room,
        ghostIds: smoke.ghosts ?? [],
        laps: smoke.laps ?? null,
        course: smoke.course ?? 'race',
        resume: smoke.resume,
        direction: smoke.direction ?? 'forward'
      }
    })
  } else if (
    smoke.screen === 'devices' ||
    smoke.screen === 'history' ||
    smoke.screen === 'settings' ||
    smoke.screen === 'workouts' ||
    smoke.screen === 'home' ||
    smoke.screen === 'explore'
  ) {
    if (smoke.screen === 'devices') await api.devices.demoAdd()
    setScreen({ name: smoke.screen })
  }
  // Demo clips: window frames at 15 a second over the last `clip` seconds.
  if (smoke.clip) {
    const count = Math.round(smoke.clip * 15)
    setTimeout(
      () => {
        let i = 0
        const timer = window.setInterval(() => {
          void api.smoke.frame(i++)
          if (i >= count) window.clearInterval(timer)
        }, 1000 / 15)
      },
      Math.max(0, smoke.ms - smoke.clip * 1000 - 300)
    )
  }
  // Scroll a section into view for the screenshot.
  if (smoke.scroll) {
    setTimeout(
      () => {
        const heading = Array.from(document.querySelectorAll('h1, h2, h3')).find((h) => h.textContent?.trim() === smoke.scroll)
        heading?.scrollIntoView({ block: 'start' })
      },
      Math.max(0, smoke.ms - 1500)
    )
  }
  setTimeout(async () => {
    // The native renderer saves its own picture of the next frame.
    let native = ''
    if (smokeHooks.native) {
      const [frames, error] = await api.native.capture()
      // Wait for it to be written (a debug build takes a few seconds), but not for ever.
      for (let waited = 0; waited < 30000 && (await api.native.saving()); waited += 200) {
        await new Promise((r) => setTimeout(r, 200))
      }
      native = `\n--- native frames drawn: ${frames}${error ? ` (error: ${error})` : ''}`
    }
    const tiles = document.querySelectorAll('.leaflet-tile-loaded').length
    const info = `${document.body.innerText}\n\n--- map tiles loaded: ${tiles}\n--- world: ${JSON.stringify(smokeHooks.world)}\n--- frames drawn: ${(smokeHooks.world as { frames?: () => number } | null)?.frames?.() ?? 0}\n--- last frame: ${JSON.stringify((smokeHooks.world as { drawn?: () => unknown } | null)?.drawn?.() ?? null)}, ${((smokeHooks.world as { frameMs?: () => number } | null)?.frameMs?.() ?? 0).toFixed(1)} ms a frame\n--- last ride state: ${JSON.stringify(smokeHooks.state)}${native}`
    void api.smoke.done(smokeHooks.capture?.() ?? null, info)
  }, smoke.ms)
}

export function App(): React.JSX.Element | null {
  const [settings, setSettings] = useState<Settings | null>(null)
  const [profile, setProfile] = useState<Profile>(EMPTY_PROFILE)
  const [screen, setScreen] = useState<Screen>({ name: 'home' })
  const [cutShort, setCutShort] = useState<RideCheckpoint | null>(null)
  const { devices } = useDevices()

  // A ride cut short by the app quitting (or one that couldn't be saved or carried on): offer
  // to carry it on or save it. A ride being ridden clears its own when it's saved.
  const riding = screen.name === 'ride'
  useEffect(() => {
    if (!riding) api.ride.checkpoint().then(setCutShort, () => setCutShort(null))
  }, [riding])

  useEffect(() => {
    void api.kv.get<Partial<Settings>>('settings').then((s) => {
      setSettings(mergeSettings(s))
      void runSmoke(setScreen)
    })
  }, [])

  // The theme: on the page itself, and remembered so the next launch starts in it (see main.tsx).
  const theme = settings?.theme
  useEffect(() => {
    if (theme) applyTheme(theme)
  }, [theme])

  // The profile changes when a ride is saved, so refresh it whenever a screen opens.
  useEffect(() => {
    void api.kv.get<Profile>('profile').then((p) => setProfile(p ?? EMPTY_PROFILE))
    void refreshDevices()
  }, [screen])

  const store = useMemo(
    () => ({
      settings: settings!,
      update: (patch: (s: Settings) => Settings) =>
        setSettings((prev) => {
          const next = patch(prev!)
          void api.kv.set('settings', next)
          // A ride in progress picks up trainer mode, ERG target and difficulty changes live.
          void api.ride.updateSettings(next)
          return next
        })
    }),
    [settings]
  )
  if (!settings) return null

  let body: React.JSX.Element
  if (screen.name === 'ride') {
    body = (
      <Ride
        request={screen.request}
        onExit={() => setScreen({ name: 'home' })}
        onDevices={() => setScreen({ name: 'devices' })}
        onFinish={(ride) => setScreen({ name: 'summary', ride })}
      />
    )
  } else {
    const level = levelFor(profile.xp)
    const connected = devices.filter((d) => d.status === 'connected').length
    body = (
      <div className="shell">
        <header className="topbar">
          <div className="brand">
            <svg className="brand-mark" viewBox="0 0 36 36" aria-hidden="true">
              <path d="M3 8h8l7 18L29 8h5L20 32h-7z" fill="currentColor" />
              <path d="M15 8h8l-4 9z" fill="currentColor" />
            </svg>
            <span>
              velo<span className="brand-populi">populi</span>
            </span>
          </div>
          <nav>
            {TABS.map((t) => (
              <button key={t.name} className={screen.name === t.name ? 'tab active' : 'tab'} onClick={() => setScreen({ name: t.name })}>
                {t.label}
              </button>
            ))}
          </nav>
          <div className="topbar-right">
            <button className={connected ? 'chip ok' : 'chip'} onClick={() => setScreen({ name: 'devices' })}>
              {connected ? `${connected} sensor${connected > 1 ? 's' : ''} connected` : 'No sensors'}
            </button>
            <div className="level" title={`${profile.xp} XP`}>
              <span>Lv {level.level}</span>
              <div className="bar">
                <div style={{ width: `${(level.into / level.span) * 100}%` }} />
              </div>
            </div>
          </div>
        </header>
        <main className="page">
          {screen.name === 'home' && <Home onRide={(request) => setScreen({ name: 'ride', request })} />}
          {screen.name === 'workouts' && <Workouts />}
          {screen.name === 'explore' && <Explore onSaved={() => undefined} />}
          {screen.name === 'devices' && <Devices />}
          {screen.name === 'history' && <History profile={profile} />}
          {screen.name === 'settings' && <SettingsScreen />}
          {screen.name === 'summary' && <Summary ride={screen.ride} onDone={() => setScreen({ name: 'home' })} />}
        </main>
        {cutShort && (
          <ResumeRide
            checkpoint={cutShort}
            onCarryOn={(request) => {
              setCutShort(null)
              setScreen({ name: 'ride', request })
            }}
            onSaved={(ride) => {
              setCutShort(null)
              setScreen({ name: 'summary', ride })
            }}
            onClose={() => setCutShort(null)}
          />
        )}
      </div>
    )
  }
  return <SettingsContext.Provider value={store}>{body}</SettingsContext.Provider>
}
