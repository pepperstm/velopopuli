# VeloPopuli handoff notes

Everything someone needs to pick up the project: what it is, where it stands, how it is built and tested, how releases work, what is unfinished, and the decisions and traps that aren't obvious from the code. Keep this file current when you change something it describes.

- Website: <https://velopopuli.com> · Repository: <https://github.com/pepperstm/velopopuli> · User's manual: [wiki](https://github.com/pepperstm/velopopuli/wiki) (source in [`docs/wiki/`](docs/wiki)) · How it's built: [`docs/developers/`](docs/developers/README.md)
- Maintainer: Graham Barber (GitHub `pepperstm`)
- Licence: GPL-3.0-or-later for all versions (versions up to v0.2.0 were first published as MIT and relicensed on 2026-10-19; see *Decisions*)

## 1. What it is

A free, open-source indoor-cycling app: import any GPX route, ride it on a smart trainer, and see it as a 3D world built from open data (OpenStreetMap, open elevation tiles). The trainer's resistance follows the real gradient (or holds ERG targets in workouts); speed is simulated from power. Gamified with pace riders, ghosts, timed climbs, Strava segments, XP, badges, a season goal and streaks. Group rides go through a small self-hostable relay. Windows, macOS and Linux.

It started on 2026-10-13 as "WinterMiles" (an icTrainer alternative for riding GPX routes over winter), was rewritten the same day from Electron/TypeScript into Rust + Tauri for low overhead, renamed "Velo Populi" and then "VeloPopuli" to match the website.

## 2. Where it stands (27 December 2026: v0.4.0 in release candidates, v0.3.10 the latest full release)

**Solid and tested:** route building (GPX parsing, resampling, smoothing, climb detection), physics, ride recording and FIT export, workouts (.zwo/.erg/.mrc and built-ins), fitness maths, gamification, the 3D world (terrain with roads cut into hillsides, buildings, forests of six kinds of tree with sprites in the distance, field boundaries and hedge-banked lanes, water, the surrounding road network, bridges, tunnels, overpasses, road surface/width/markings, race barriers that lean with the road and netting round hairpins, landmarks, weather), the virtual-gear maths, diagnostics, the relay. 178 automated tests (148 core, 1 relay, 29 app; four of the app tests need the network and are skipped by default), plus visual checks through the automated smoke harness (section 6).

**Built but not proven with real use:**

| Area | State |
|---|---|
| **Trainers and sensors** | Protocols unit-tested against the specs. Riders' reports so far: a **Wahoo KICKR CORE 2 on Linux** rode an hour of ERG (#142; a refused subscription while connecting is now retried, #145); a **KICKR CORE on Windows 11** works but once connected as a heart-rate sensor when Windows handed back empty services (#127, fix in draft PR #130); an **Elite Direto X on macOS** sometimes stopped answering while connecting (#138, each step now has a time limit and a retry, #139). The **Tacx Vortex Smart (T2180) over Bluetooth** connected but **kept dropping out and showed no power**: not yet diagnosed, a diagnostics report from a ride is needed. Wahoo trainers without FTMS, such as the **KICKR SNAP**, are controlled through Wahoo's own characteristic (#146), ridden on a real SNAP on Windows by the contributor. |
| **Virtual gears** | The maths is unit-tested and shifting was checked with the demo rider and the smoke harness (`VP_SMOKE_SHIFT`), but it has **never been felt on a real trainer**. |
| **OpenBikeControl controllers** | Button decoding and the choice of one action per press are unit-tested; never connected to a real controller. |
| **Herne Hill Velodrome** | Built-in track. The route is in `crates/core/src/velodrome.rs`; the banked track, its paint and the buildings are in `world/venue.rs`. Tested in code, and I've checked a live preview in demo mode on both renderers, each way round (`VP_SMOKE_ROUTE=herne-hill` or `herne-hill-clockwise`). Nobody has ridden it with a trainer yet. |
| **Laps on loop routes** | Lap engine, bests, segments and renderers unit-tested in `crates/core`; smoke-run across the line on Linux with three.js, not yet with the native renderer (macOS). Group standings don't show who is a lap up. |
| **Strava** (OAuth, upload, routes, segments, activities as ghosts) | Connecting, upload and the route list were run against the live API on 2026-11-12; segments and ghost import not yet confirmed. Users must create their own API key (open source can't ship a secret). Scope is `read,read_all,activity:read_all,activity:write`; links made before 0.3.10 lack `read_all`, so private routes are hidden until the rider reconnects. |
| **Intervals.icu** (athlete ID and API key, upload, planned workouts) | Tested against an in-process fake server (`connectors/intervals.rs` tests: connecting, upload, the calendar). Not yet run against the live service, and how it shows laps after an upload is unchecked. |
| **Dreeve** (API key, upload, rides as ghosts, rides imported as routes) | Request shapes and error mapping are tested against an in-process fake server (`connectors/dreeve.rs` tests). Connecting, listing rides, fetching a track and finding the rides that fit a route were run against a real Dreeve v5.8.2 with about 190 rides on 2026-11-10 (`live_dreeve_lists_rides_and_tracks`, ignored by default, takes `DREEVE_URL`, `DREEVE_API_KEY` and optionally `DREEVE_ROUTE_RIDE`). The upload was tested by hand against a real instance. |
| **Windows and Linux** | Built and packaged by CI on every push (and Arch's package is installed in a container and its libraries checked). A Linux rider has used it with real sensors (#70: BlueZ aborted connects made while scanning, fixed in 0.3.10 by pausing the scan; on 2026-11-18 the reporter confirmed their XOSS speed sensor now works and closed the issue). Another rode an hour of ERG on a KICKR CORE 2 (#142). Windows: a KICKR CORE on Windows 11 works (#127). |
| **Native renderer** (macOS, opt-in) | wgpu/Metal in an NSView under a transparent webview. Matches three.js in screenshots; HUD-over-native never checked in a real window; no clean release-build performance comparison. |
| **Dense woods and tree sprites** | Checked in both renderers with the smoke harness, and their cost measured only on Apple silicon (about 0.6 M triangles a frame on a wooded climb). Not tried on weaker graphics (Windows/Linux integrated GPUs). |
| **Mapillary street photos** | Needs a user token; never tried with a real one. |
| **Fan and lights** (Home Assistant, Shelly, Tasmota, webhook) | Tested against mocks only. |

**Removed for now:** Apple Health / Apple Watch integration (the maintainer asked; it's in git history before commit "Remove Apple Health…" if wanted back). A watch that broadcasts heart rate over Bluetooth still works as an HR sensor.

### Work in progress (27 December 2026)

`main` is version 0.4.0, released as candidates (`v0.4.0-rc.N`, see `docs/developers/releasing.md`) until the [v0.4.0 milestone](https://github.com/pepperstm/velopopuli/milestone/1) is done. Since v0.3.10 it has gained the route finder's routing styles, loops, drag to edit and route breakdown (#87), AppImage update information (#88), target power in the FIT file (#95), steady crawling on steep climbs (#94), overlay mode (#102), the Glass theme (#103) and sound (#119) for rc.1 and rc.2; then the relay as a container image (#132), laps (#133), Intervals.icu (#134), resuming a ride cut short (#135), reversed and out-and-back routes (#136), the WebGL fallback (#131), Bluetooth steps with time limits and retries (#139, #145) and freewheeling (#140), all going out in rc.3; then control of Wahoo trainers without FTMS (#146) and the workflow on Node.js 24 (#147), going out in rc.4, along with comments throughout the code saying why things are the way they are (#149 to #157, see `docs/developers/comments.md`). Three open milestone issues stand between rc.4 and the full release: #127 (PR #130), #98 (PR #99) and #69 (PR #89).

| Where | What | State |
|---|---|---|
| PR #130 (issue #127) | Don't set a trainer up as a heart-rate sensor when Bluetooth hands back empty services | Draft until the reporter tries it on Windows. Brought up to date with `main` on 13 December 2026 |
| PR #99 (from vacagrande, issue #98) | Tropical roadside, and the Road ride / Closed race choice | Awaiting review |
| PR #89 (from RalfLeonFasler, issue #69) | OpenBikeNet: meet riders from other apps on Herne Hill (`herne-hill-450`) | Draft. Changes requested on 2026-11-18, mostly around reconnects: stale riders after a drop, queued updates sent in a burst, fast retries after a fatal error, a group link left open, speed sent while paused. Still to do before merging: a live ride with a second app (OpenRadlr) through the public server |
| Branch `testing` (called `next` until 25 November 2026) | World update (#39): imagery on the ground (national orthophotos, Sentinel-2 cloudless, or the rider's own provider), buildings styled by region, skyline landmarks, live weather with its wind in the physics | Built, not in `main` or any release. Last brought up to date at v0.3.8, so it needs `main` merged in again (v0.3.9, v0.3.10 and later) before it can land. Not planned for 0.4.0; it lands in a later release |
| Branch `feature/visual-style` (issue #50) | Settings → Virtual world → Visual style: Simple or Satellite, replacing the imagery checkbox | One commit, built on `testing`, so it lands with or after it |

## 3. Repository map

```
crates/core/        Pure Rust, no I/O, fully unit-tested (tests in crates/core/tests/)
  gpx, physics      Route building; speed from power (CdA, Crr scaled by road surface, altitude-dependent air density)
  ride, gamify      50 Hz ride engine, rivals/ghosts, recorder; XP, levels, badges, streaks
  workout, fitness  Workouts; power curve, FTP estimate, zones, CTL/ATL/TSB
  gearing           Virtual gears: gear sets (presets, custom teeth), the effective gradient that makes the trainer feel like a gear
  segments, fit     Strava segments/ghost matching, photo picking; FIT encoder
  waymarked         Waymarked MTB routes (route=mtb relations): listing an area, joining a relation's ways into one line, GPX
  devices/          BLE GATT (FTMS, CPS, CSC, HR, Tacx FE-C tunnel) and ANT+ (framing, FE-C, power, HR, S&C) codecs; sensor hub (most direct source wins);
                    obc.rs: OpenBikeControl controller buttons, one action per press
  world/            mod.rs: World, chunk/horizon meshes, the route road ribbon
                    height.rs: height field pinned to the road; dem.rs: elevation tiles; berms.rs: banked trail turns
                    mvt.rs: vector-tile decoder; scenery.rs: forests, water, other roads, route↔map matching, Kerb lookups
                    roads.rs: draping other roads on terrain; structures.rs: decks, bores, overbridges
                    buildings.rs: OSM footprints → meshes; surface.rs: route surface/width/markings from OSM tags
                    barriers.rs: race barriers; landmarks.rs: signs, summits, POIs; trees.rs: the six tree models,
                    which kind grows where, and where trees turn into sprites
                    fields.rs: hedges, walls and fences, mapped and made up by region
                    country.rs: which country a point is in (built-in borders), traffic side
                    paint.rs: each country's road paint (sourced), no-overtaking bends
                    styles.rs: building colours and roofs, mapped tags then regional style
                    climate.rs: Köppen-Geiger class (built-in map), ground dryness
                    tropics.rs: where the lowland tropics and the Americas are; roadside.rs: stretch kinds (avenue,
                    periurban, rural, town), tropical props, median palms, estate walls, and what a road ride changes
crates/relay/       Group-ride relay (lib + bin `velopopuli-relay`, WebSocket, port 47800, stateless)
src-tauri/          The app (Tauri 2)
  main.rs           App state, command registration, data dir (VP_DATA_DIR override), diag init
  commands.rs       Every command the page calls (routes, ride data in binary form, settings, smoke hooks…)
  session.rs        Ride start (loads map data, builds World), the simulation loop, trainer commands, saving
  devices/          ble.rs (btleplug), ant.rs (rusb, vendored libusb), sim.rs (demo rider), mod.rs registry
  mapdata.rs        Downloading + caching vector tiles and Overpass data per route
  extras.rs         The real lamps, power lines, cycle lanes… along a route (Overpass, Mapillary)
  native/           Native renderer (mod.rs, host.rs NSView, shader.wgsl)
  diag.rs           Diagnostics log + reports; issues.rs: GitHub new-issue links; snapshot.rs: window PNGs (macOS)
  connectors/       Services a ride is uploaded to, and whose past rides can be raced as ghosts:
                    mod.rs (Connector trait, registry, descriptor types the settings card is built from),
                    strava.rs (OAuth, upload, recent rides, segments),
                    dreeve.rs (API key, upload, recent rides, ride GPX for route import; a self-hosted Dreeve).
                    intervals.rs (athlete ID and API key, upload, workouts planned on the calendar).
                    docs/ADDING_A_CONNECTOR.md explains adding one.
  geo, photos, smart, group, library, terrain, secrets, store
web/                React + three.js (Vite). ui/ screens, world/ the 3D scene (scene.ts, terrain.ts, trees.ts (tree models, sprite atlas), rider.ts,
                    barriers.ts, surfaces.ts, weather.ts, native.ts = assets handed to the native renderer)
docs/images/        README screenshots; docs/wiki/ wiki source (the user's manual)
docs/developers/    How the app is built, chapter by chapter
packaging/          arch/PKGBUILD, RELEASE_NOTES.md (body of every GitHub Release)
.github/workflows/build.yml   CI: all tests, installers for every platform, Arch package, releases
.github/ISSUE_TEMPLATE, PULL_REQUEST_TEMPLATE.md   Bug, hardware-report and feature forms; the pull-request checklist
resources/          99-ant-usb.rules (Linux udev rule for ANT+ sticks)
```

How a ride flows end to end, and how each part works, is in the [developer pages](docs/developers/README.md), starting with [Architecture](docs/developers/architecture.md).

## 4. Data and formats

- **App data folder:** macOS `~/Library/Application Support/org.velopopuli.VeloPopuli`, Windows `%APPDATA%\org.velopopuli.VeloPopuli`, Linux `~/.local/share/org.velopopuli.VeloPopuli`. Override with `VP_DATA_DIR`.
- `data/*.json` (store keys): `settings`, `routes` (library list) + `route-<id>` (name + GPX), `rides`, `profile`, `ghosts-<route>`, `scenery-<route>`, `buildings-<route>`, workouts, segments.
- **Caches have versions:** buildings `FORMAT` (2) and `SCENERY_FORMAT` (5, since housing and commercial land use) in `mapdata.rs` (an older scenery cache from `SCENERY_READABLE_FROM` (4) on has its Overpass road tags carried into the refetched one, and is used offline, but is never re-saved as current; raise `SCENERY_READABLE_FROM` with any bump that changes what existing fields mean); road tags `WAY_TAGS` (4, since field boundaries in #58) in `world/surface.rs`; the extras (lamps, power lines, cycle lanes…) `EXTRAS_FORMAT` (1) in `extras.rs`. Bump the relevant one when the cached shape changes, or old caches will be read wrongly.
- **Secrets** (Strava, Home Assistant, GitHub none): OS keychain on macOS/Windows under the service name **"Velo Populi"** (with the space, kept on purpose so saved logins survive the rename), files with 0600 permissions on Linux. Each connector's credentials are one entry named after its id (`strava`, …); the Home Assistant token is `homeassistant`.
- **Uploads:** a ride records where it went in `RideSummary.uploads` by connector id. Rides from before v0.3.10 carry `stravaActivityId` instead; `RideSummary::upload()` (Rust) and `uploadOf()` (page) read both, and `connector_upload` copies it into `uploads` when it next writes the list. The old field is kept alongside for a release or two so 0.3.9 still sees the ride as uploaded. The old `stravaAutoUpload` setting becomes `autoUpload: ["strava"]` in `mergeSettings`.
- **FIT files:** each record carries a `target_power` developer field (watts, invalid when the trainer wasn't holding a target), declared at the start of the file under VeloPopuli's application UUID `d15c7f0c-de7b-4272-8c63-37ff17f724f6` (`APP_ID` in `fit.rs`). Never change the UUID: readers use it to tell our fields from other apps'. More per-second values (gradient, gear) can be added the same way with `Writer::message_ext`.
- **Logs:** `logs/diagnostics-<time>.log`, last 12 runs kept.

## 5. Building

Rust stable + Node 20+. Linux needs `libwebkit2gtk-4.1-dev build-essential libssl-dev libayatana-appindicator3-dev librsvg2-dev libdbus-1-dev libudev-dev pkg-config`.

```bash
npm install
npm run dev          # hot reload
npm test             # core library tests only (npm run check runs them all)
npm run build        # this platform's installer
npm run build:mac    # universal (arm64 + x86_64) app + DMG, ad-hoc signed
npx tauri build --debug --no-bundle   # quick debug binary at target/debug/velopopuli
```

Notes from experience:

- A full debug build plus a universal release build need ~10 GB in `target/`. On a nearly full disk, `rm -rf target/debug` before `npm run build:mac`.
- macOS builds are ad-hoc signed (`bundle.macOS.signingIdentity = "-"`, hardened runtime off), not notarised. Users need *Open Anyway* the first time. A Developer ID certificate and notarisation would remove that.
- Windows builds are unsigned (SmartScreen warns).
- The Linux binary is built on Ubuntu 22.04 (glibc 2.35); it runs on newer systems, including Arch.

## 5a. How changes reach `main`

The full process is in [CONTRIBUTING.md](CONTRIBUTING.md): issue first → branch (`fix/…`, `feature/…`, `docs/…`) → one logical change with tests and docs → pull request from the template → CI green → **squash merge**. `main` is protected: changes arrive only through pull requests whose checks (`test`, `Linux`, `Windows`, `macOS (Apple silicon + Intel)`) pass on a branch up to date with `main`. No approving review is required (set to 0 on 2026-10-23: the maintainer is the only reviewer). After a squash merge, a pull request stacked on the merged one needs `git rebase --onto origin/main <old base tip>`. `npm run format` formats everything (rustfmt.toml, .prettierrc.json); `npm run check` runs what CI runs. After merging, sync `docs/wiki/` to the wiki repository and tag releases as below.

## 6. Testing

- `cargo test --workspace`: 156 tests: 132 core, 1 relay, 23 app, of which four app tests need the network and are skipped unless asked for (`cargo test -p velopopuli -- --ignored`); `npx tsc --noEmit` for the page. CI runs all of them.
- **The smoke harness** is how most visual and end-to-end checking has been done: a debug build that rides (or opens a screen) by itself, saves pictures and the visible text, and quits. All the `VP_SMOKE_*` switches are documented in [Building and testing](docs/developers/building-and-testing.md#the-smoke-harness). The most useful: `VP_SMOKE_AT` (start part-way), `VP_SMOKE_CAM=3` (overhead, good for junctions), `VP_SMOKE_WINDOW=1` (whole window with HUD), `VP_SMOKE_CLIP=6` (frames for a demo clip), `VP_SMOKE_SURFACE`, `VP_SKIP_OVERPASS`, `VP_SMOKE_REPORT`. With `"nativeRenderer": true` in the data folder's `settings.json`, the native renderer's own frame is saved too, as `<name>.native.png`. That's the only way to see it, since window snapshots capture just the web view.
- The ride-start diagnostics line `[ride] surfaces … trails … berms … fords … widths …` shows what the map matching decided; a smoke run also prints each berm and ford.
- Good test routes: Bourg d'Oisans → Alpe d'Huez (town, river, hairpins; route it with BRouter); the Trouée d'Arenberg (OSM track "Drève des Boules d'Hérin", `surface=sett`); Meylan near Grenoble (roundabouts); any city crossing (viaducts). For trails, around Finale Ligure: graded singletrack and switchbacks (berms), Ponte dell'Acqua (OSM way 143650465, a log bridge), Strada Valle del Bosco (way 113195224, a ford over the Rio dell'Ericeto); a hike near Chamonix (grades estimated from `sac_scale`); a field near Chartres (the off-map dirt track). A test route is two files in the data folder: `data/routes.json` and `data/route-<id>.json` (`{name, gpx}`).
- A smoke window that opens behind other windows gets few animation frames. The `.txt` says how many were drawn; a stale picture means a hidden window, not a bug.
- **Things not to do on a maintainer's Mac:** don't script other apps with `osascript`/System Events, and don't run a Bluetooth scan or `screencapture` from the terminal without warning: each raises a macOS permission prompt (one hung a session).

## 7. Releases

1. Bump the version in `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, `crates/core/Cargo.toml`, `crates/relay/Cargo.toml` (and `pkgver` in `packaging/arch/PKGBUILD`). Rewrite the *What's new* section at the top of `packaging/RELEASE_NOTES.md` (it is the body of the GitHub Release), and update the rest if anything about installing changed.
2. Commit, then `git tag vX.Y.Z && git push origin vX.Y.Z`.
3. CI builds everything and publishes a release named "VeloPopuli vX.Y.Z" (the latest release for a plain version, a **pre-release** for a version with a suffix such as `v0.3.0-beta.1`) with: the universal DMG, Windows `.msi` and `-setup.exe`, `.deb`, `.AppImage`, the Arch `.pkg.tar.zst` and its `PKGBUILD` (with real checksums), the relay for each OS, and `SHA256SUMS.txt`.
4. **AUR:** the attached PKGBUILD is ready to publish as `velopopuli-bin` (not done yet: it needs an AUR account and `.SRCINFO` via `makepkg --printsrcinfo`).

CI also builds every push to `main`; installers can be downloaded from the run's artifacts.

## 8. Next steps, in priority order

1. **Get the Tacx Vortex working.** Ask for a diagnostics report (Report a problem → Report on GitHub); check whether the Vortex offers FTMS or only the Tacx FE-C tunnel (`6e40fec1…`) plus Cycling Power, whether notifications stop or the link drops (`[ble] dropped: …` lines and their cause), and whether page 0x19 power is present. Likely suspects: another app holding the connection; the FE-C-over-BLE path (written to spec, never tried); write-with-response on the Tacx characteristic. Then build up the tested-hardware table in the wiki.
2. **Try the Windows build** on a real machine (ANT+ on Windows needs WinUSB via Zadig). Linux has one confirmed rider with a Bluetooth sensor (#70); trainers and ANT+ on Linux are still untried.
3. **Strava** against the live API.
4. Pairing to a specific ANT+ device and more than one device per type.
5. Rolling resistance per road surface, trail grade and ford: built (`Surface::rolling_factor`, `Trail::rolling_factor`, `FORD_ROLLING`; the trainer gets the extra as gradient so every trainer feels it). Next: feel it on a real trainer and tune the factors and the trail speed limits.
5a. Virtual gears: built (keyboard, Bluetooth remotes, OpenBikeControl controllers, on-screen buttons, rider-defined gear sets); next: Di2 and Zwift Click/Play shifters, Zwift Hub native shifting, and feeling it on real trainers.
6. Native renderer: verify HUD in a real window, measure release-build overhead, then Windows/Linux hosts.
7. **Stretch: self-hosted group servers and clubs.** Design agreed in discussion: no central server; identity is a keypair created on the device (no accounts), friends lists stored locally and exchanged by friend codes/QR including the friend's home server address, clubs run their own server (the relay plus a small database: members, invites, scheduled rides, shared routes, leaderboards), optional community server, federation later. Package the relay as a Docker image with `wss://`. Leaderboards can't be cheat-proof (power comes from the rider's device).
7a. **Riding a real road, not a closed course** (README roadmap). Road rides look like a race circuit: `barriers.rs` lines every road ride with crowd barriers, and the ridden road is its own ribbon (`World::road`) that `roads.rs`'s other roads don't join. Aim: a choice in ride setup between **Closed race** (today's course, barriers and all) and **Road ride**: open roads (no barriers; kerbs, pavements, verges and mapped boundaries at the edge instead), junctions that join the ribbon as one surface with give-way/stop lines, the ridden road marked like the rest of the network (lanes, cycle lanes, widths at junctions), roadside furniture from the map (fingerposts, street lights, bus stops, parked cars), keeping to the country's side of the road, and optional light traffic.
8. More OpenStreetMap detail: roof shapes, other land cover, mapped leaf types (`leaf_type` needs Overpass; the vector tiles only say "forest"), squares.

## 9. Decisions and the reasons for them

- **Rust + Tauri, not Electron:** the maintainer's stated priority is low overhead. Everything computational or hardware-facing is Rust; the page only draws.
- **GPLv3 licence:** the project began under MIT. On 2026-10-19 the maintainer, as sole copyright holder, relicensed all of it, earlier versions included, under GPL-3.0-or-later so that everything built from it must also be open source. (AGPL was considered earlier; plain GPL was chosen. Note GPL's copyleft applies when software is *distributed*: someone running a modified relay server for others without distributing it isn't required to share the changes; AGPL would cover that.) Copies taken under MIT before the change keep MIT rights. Dependencies are MIT/Apache-2.0/BSD-style, all GPLv3-compatible; the bundled fonts are under the OFL, which is fine alongside GPL code.
- **Name "VeloPopuli"** (one word, as on the website; header wordmark lowercase "velo**populi**"). The bundle id `org.velopopuli.VeloPopuli` and the keychain service "Velo Populi" were left unchanged so user data and logins carry over.
- **Colours and type** follow velopopuli.com: paper `#f7f7ef`, ink `#24271f`, dark `#252d24`, lime accent `#e9ff60` (with ink text on it); DM Sans and Manrope, bundled under the OFL in `web/src/fonts/`. Checked against cycling brands: the old orange was too close to Strava/Zwift; the lime stays clear of Strava/Zwift/Tacx orange, Wahoo/Garmin blue-black and TrainerRoad red (nearest: Visma–Lease a Bike's pure yellow on black).
- **No central services:** map data from public OSM services; relay is self-hosted; Strava keys are per user.
- **Controllers speak OpenBikeControl over Bluetooth only:** it goes through the same btleplug link as every sensor; its network transport (mDNS + TCP) would need a new dependency. A press becomes one action in Rust (`obc::pick`, which knows virtual gears and ERG from the ride) and reaches the page as `controller:action`, which runs it like the matching key.
- **Speed from power, never from the trainer**, so every trainer gives the same speed for the same effort.
- **Map data:** vector tiles (`vector.openstreetmap.org/shortbread_v1`) for scenery, streams and roads (reliable); Overpass for building detail, the route's road tags (`surface`, `width`, `lanes`, `highway`, `mtb:scale`, `sac_scale`) with the field boundaries near it (`barrier=hedge|wall|fence`, in the same query) and waymarked routes (unreliable). Three servers are configured (`OVERPASS` in `mapdata.rs`); in October 2026 testing `overpass.openstreetmap.fr` answered most reliably and `overpass.private.coffee` sometimes stalled. Waymarked-route lookups ask all three at once and take the first answer (`overpass_first`). `overpass-api.de` rejects clients without a proper User-Agent (the app sends one). Failures fall back gracefully and are retried later (buildings after two weeks, road tags after a day).
- **The route's road is a "closed race road"**: barriers both sides, real surface and width, centre line only on main roads; the mapped copy of the route's own road is hidden. Where the map is loaded but has no road along the route for 100 m or more, it is a 3 m dirt track (`OFF_MAP_M` in `scenery.rs`); with no map data at all it stays tarmac, so missing data never looks like off-road. **Trails** (unpaved paths and bridleways, unpaved or hiking-graded footways, steps, anything with `mtb:scale`, and off-map tracks; ungraded ones get a grade estimated from `sac_scale`) are the exception to the race road: narrow (1.5 m default), no barriers, log bridges instead of concrete ones (`log_bridge` in `structures.rs`; the road mesh's deck section is slim there), fords where they cross a stream with no bridge (`fords.rs`), berms on tight turns of graded ones (`berms.rs`), and graded ones roll heavier and have a speed limit (`Trail::rolling_factor`, `Trail::max_speed`). Narrow earth trails look like singletrack (`SINGLETRACK`); the off-map track keeps two ruts.
- **Diagnostics are always on** (raw sensor data optional) so a user can send a useful report after the fact; reports strip names, tokens and locations.
- **GitHub reporting opens a pre-filled issue in the browser** rather than signing in from the app: a device-flow sign-in was started and dropped in favour of the simpler approach.
- **Apple Health removed** for now (no desktop HealthKit; export import was clunky).
- **Laps are `distance` on the loop plus `ridden` for totals.** `RideEngine` keeps `distance` as the position on the loop, in `[0, route.total]`, and adds `lap` (from 1) and `ridden` (metres across all laps). Everything meaning "where on the road" uses `distance`; everything meaning "how far ridden" (FIT, summary, progress, goal) uses `ridden`. Without laps `ridden == distance`, so ordinary rides are unchanged by construction. The choice is only accepted when the route is a loop (`Route.closed`, offered to the page by `route_is_loop`) and is kept on the ride as `laps`. Agreed with the maintainer (#67): ghosts off on lap rides, climbs and segments timed on each lap and kept fastest, and a lap ride never sets the route's best time.
- **Commits are under the maintainer's name only.**

- **Connectors are a trait plus a registry** (`src-tauri/src/connectors/`), not a Strava module with ifs, because Dreeve (self-hosted, API key, no activity page) differs from Strava in how it links, what an upload returns and what else it offers. The page draws each service's settings card from the connector's own description, so a new service is one Rust file. Listing past rides (for ghosts) and finding segments along a route are optional parts of the trait whose defaults say the service can't, because services offer different subsets: Strava has both, Dreeve's public API has rides but no segments. Two more optional parts both end in a GPX file but start from different things: `lists_routes` (`saved_routes`, `route_gpx`) lists routes the rider *planned or starred* and feeds Find a route (Strava); `imports_routes` (`ride_gpx`) turns a ride the rider *has ridden* into a route from the routes page (Dreeve). Dreeve has no saved routes, so it doesn't set `lists_routes`. `SegmentSource::Strava` became `Remote` plus a `connector` field on the segment; stored segments that still say "strava" are read as Remote from Strava.

## 10. Known traps

- **ANT+ network key** is in `devices/ant.rs`; distributors should register as an ANT+ adopter (free) at thisisant.com.
- **Tauri sync commands run on the main thread**: never block one waiting for something that completes on the main thread (e.g. a WebKit snapshot), because that deadlocks. See how `smoke_done` hands off to `snapshot::window_png`.
- **upload-artifact keeps the common parent path** of its inputs, so files land at different depths per OS; the release job finds relay binaries with `find`.
- **Vector-tile streets carry no `surface`**, only `kind`/`tracktype`, so surface and width needed Overpass.
- **Fonts on canvas:** barrier banners are drawn on a canvas in Manrope; `Ride.tsx` waits for `document.fonts.load` before building the world, or the banner falls back to a system font.
- **The native renderer is fed partly from the page** (`native.ts`: textures, text labels, props baked from the three.js scene, rider poses) and partly from Rust meshes; anything added to the three.js scene that native should also show must be either baked or reimplemented in `native/mod.rs` (barriers, road surfaces, precipitation and trees are reimplemented there; the tree sprites' atlas is drawn by the page and handed over as the `trees` texture).
- **Barriers and the road width:** anything placed beside the route must use `World::half_width(i)` (Rust) or `halfWidthAt()` (page), never a constant.
- **Field boundaries are drawn with the buildings** (`fields.rs`, in `chunk()`): into the buildings mesh, in plain vertex colours (uv 0,0 is a white corner of the window texture), so neither renderer needed a change. Made-up fields are a jittered grid turned to an angle fixed per ride, in world coordinates, and a piece belongs to the chunk holding its middle, so chunks join without seams; the kind of an edge is decided from the terrain at the middle of the whole edge (`field.surroundings`), not the chunk's own grid, for the same reason. They are only made in chunks within `FIELDS_REACH` (1 km) of the route: hedge country adds a few thousand triangles a chunk. Mapped boundaries come in the road-tags Overpass query (bumping `WAY_TAGS` refetches them); made-up ones keep out of the 25 m squares (and neighbours) that a mapped one passes through. Holloways are `Boundary::HedgeBank` runs along the route (offset `half_width + ROUTE_BANK_OFFSET`, clear of the barriers at `half_width + 0.55`) and along side minor roads and tracks, cut into `PIECE`-long pieces before a chunk claims them: a road strip can be 20 m long, and a piece reaching past the chunk's padded height grid stands on clamped heights (that drew a slab across the sky once). In hedge country, mapped boundaries within 9 m of the route or 3 m of a side lane are dropped in favour of the banks.
- **The ground beside the route has a road's cross-section** (`bank` with `Bank::ROUTE`, in `height.rs`): level out to `FLAT` (16 m from the centreline) on the uphill side, so no 10 m terrain cell can tilt up over the road's edge, but only to `FILL_FROM` (8 m) on the downhill side, where a cell leaning down goes under the road's embankment and retaining wall. Then a cutting (`CUT_SLOPE`, ~50°, shows as rock) or an embankment (`FILL_SLOPE`, ~34°), each at most `FACE_MAX` (7 m) high; the rest of any difference is blended away over `BLEND` as before. Other roads and railways get the same (`Bank::side`: level a cell past each edge on both sides, since they are draped on the mesh with nothing to cover a lean; faces up to 4 m), in the chunk builder rather than the height field, nearest way winning, fading out within 40 m of the route; paths, footways and service roads (`RoadKind::banked`) don't. Buildings stand on the height field, not the mesh, but their walls reach 1.5 m below the lowest corner, so a cut beside one shows more wall rather than a gap. The cap matters: coarse terrain data and the route's smoothed elevation disagree by tens of metres round hairpins, and uncapped faces turned that into bare cliffs with no trees (trees aren't planted where a cell drops more than 8 m).
- **Trees are 3D near the camera and sprites beyond about 200 m:** a chunk's trees are `[x, y, z, yaw, width, height, kind, shade]`, grouped by kind; each kind is one set of instances drawn twice, as its 3D model (`tree_model`) and as a camera-facing quad (`sprite_frame`) textured from an atlas that the page renders from the models at ride start (`trees.ts`) and hands to the native renderer as the `trees` texture. The vertex shaders split the trees one by one at each tree's own distance (`SPRITES_FROM` ± `SPRITE_SPREAD`/2, from a hash of its position), so the two copies of the rule (`spriteFrom` in `trees.ts` and `sprite_from` in `shader.wgsl`) must stay identical, or trees vanish or double at the switch. Atlas cells are cleared one at a time (`target.scissorTest`): three.js clears the whole target on every render otherwise.
- **Barrier sections lean with the road:** each is placed by `[x, y, z, yaw, distance, look, pitch]`, tipped about its own x axis first and then turned (`'YXZ'` in three.js, `vs_barrier` in the native shader), so both ends stand on the road and neighbours meet. A new renderer of them must apply the pitch, and in that order. Round a bend tighter than 30 m radius there are no sections; instead fence panels (look `FENCE`, orange netting) are laid evenly along the outside edge, so they meet end to end (`tight_bends` and `bend_fence` in `barriers.rs`). They are just another look, so neither renderer knows about them.
- **Berms tilt the riding surface and fords lower it:** anything standing *on* the route's surface (riders) must add `World::bank_at` (Rust) or `bankAt()` (page): the lift at its offset (negative in a ford), and the roll. The inside edge of a berm is at the centre-line height; the outside is raised. The route's own `ele` is never changed by either, so gradients and physics are unaffected.
- **Lap wrap-around:** on a lap ride `distance` jumps from `total` back to near 0 at the line, so anything comparing or extrapolating distances must use wrapped arithmetic. A climb or segment that ends exactly on the line must finish on the crossing tick, or it stays active after the wrap. A slower later lap must not overwrite a faster earlier lap in `new_segment_bests`. The chase camera, rivals just behind, the barriers and the profile behind the rider must come from the end of the loop, not clamp to 0. A remote rider sitting at exactly 0 or `total` must still be drawn on a lap ride.
- **Road looks are numbered across three places:** a new look needs its constant in `surface.rs`, its texture in `SURFACES` in `surfaces.ts` (same order), and its name in the native renderer's match in `native/mod.rs`. Today: 0–4 surfaces, 5 lane, 6 timber, 7 singletrack, 8 ford.
