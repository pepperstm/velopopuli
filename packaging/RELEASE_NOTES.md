**VeloPopuli: the people's indoor ride.** Ride real GPX routes in 3D on your smart trainer. Free and open source. [velopopuli.com](https://velopopuli.com) · [Guides](https://github.com/pepperstm/velopopuli/wiki)

> This is an early release. The 3D world, physics, workouts and progress tracking are well tested; real trainers and sensors are only now being tried, and the Windows and Linux builds have had little use. If something doesn't work, the app's **Report a problem → Report on GitHub** builds a diagnostics report for you. Please send one.

## What's new in 0.4.0

- **Overlay mode.** Press **O** or **Overlay** during a ride and the app shrinks to a see-through panel that floats over everything: power, speed, heart rate, cadence, the workout, the map and the gear buttons, on top of a video or a stream in another window. Drag it anywhere, and change how see-through it is. Press **O** again to go back.
- **A new look.** The app now has the glassy style of the website, called **Glass**. The flat look from before is still there as **Simple**, under **Settings → Rider → Theme**.
- **Sound.** A fanfare at the top of every climb and a grander one at the finish, bells for a personal best or a lap, three beeps before each workout step changes, and a soft warning if a sensor drops out. All made by the app, with no sound files. Set the volume or turn them off under **Settings → Sound**.
- **A bigger route finder.** Six routing styles (road bike, quiet roads, gravel, touring, safest, mountain bike), set for each part of the route. Drag the route to add a waypoint, undo and redo, reverse, close the loop or go out and back. **Make a loop** plans a round trip of the distance and direction you choose. A breakdown shows the surfaces and road types, the climbs, and how long the ride should take you.
- **Reversed, and out and back.** Ride any route backwards, or to the end and back again, so a point-to-point route takes you home. Climbs are found and timed the way you ride.
- **Rides survive a crash.** The ride is saved every half a minute. If the app quits mid-ride, the next launch offers to **carry on** where you were, **save what you rode**, or discard it.
- **Freewheeling.** Stop pedalling and the bike coasts as it would outdoors, picking up speed downhill, so descents are a chance to rest. The trainer eases off while you coast and takes up the road again smoothly when you pedal. Turn it off under **Settings → Trainer & physics → Freewheel**.
- **Laps.** Press **Lap** (or `L`, or Lap on a handlebar controller) to mark a lap without stopping, and see its time and average power. Each workout step and each time round a loop is a lap too, so training sites show every interval on its own.
- **Intervals.icu.** Connect it under **Settings → Intervals.icu** with your athlete ID and API key. Rides upload to it like they do to Strava, and the workouts planned on your Intervals.icu calendar show on the **Workouts** screen, ready to add and ride.
- **Target power in your rides.** In ERG and workouts, the `.FIT` file now records the power the trainer was asked to hold, so sites like Intervals.icu and GoldenCheetah can show it next to the power you rode. Thanks to david-uhlig for adding it.
- **Steep climbs.** On a very steep climb at low power, the rider now crawls up slowly instead of stalling at 0 km/h. Thanks to david-uhlig for reporting it.
- **AppImage updates.** On Linux, the AppImage can be updated with AppImageUpdate, which downloads only what has changed.
- **Trainers that stop answering.** A trainer that went quiet or turned down a request part-way through connecting, often one still holding on to the app from moments before, made the app give up, sometimes after waiting 25 seconds. Each step now has a time limit, the app tries again by itself, and if the controls still don't answer the trainer is kept for its power and cadence. Thanks to ciampo77 for the logs.
- **Wahoo KICKR SNAP and older KICKRs.** Wahoo trainers without the standard FTMS service, such as the KICKR SNAP, used to connect only as a power meter, with nothing controlling the resistance. They're now controlled through Wahoo's own connection, so the resistance follows the road and ERG holds its target. Thanks to wagyus for adding it and trying it on a SNAP.
- **The 3D view on older graphics.** If the 3D view can't start, it tries again with plainer graphics settings instead of stopping, and the diagnostics log records why the system turned it down. Thanks to ciampo77 for reporting it from a 2013 MacBook Air.
- **The group-ride relay on Docker.** Host group rides on a home server, a NAS or a Raspberry Pi with one command: `docker run -d --restart unless-stopped -p 47800:47800 ghcr.io/pepperstm/velopopuli-relay` (on a release candidate, add `:next` to the end). See [Group rides and self-hosting](https://github.com/pepperstm/velopopuli/wiki/Group-rides-and-self-hosting#running-a-relay-with-docker) in the wiki.

## Download

| System | File | Notes |
|---|---|---|
| **macOS** (Apple Silicon and Intel, 10.15+) | `VeloPopuli_*_universal.dmg` | Drag to Applications. Not notarised yet: the first time, open **System Settings → Privacy & Security → Open Anyway** (or run `xattr -dr com.apple.quarantine /Applications/VeloPopuli.app`). |
| **Windows** 10/11 (64-bit) | `VeloPopuli_*_x64-setup.exe` or `VeloPopuli_*_x64_en-US.msi` | Not code-signed yet: if SmartScreen warns, choose **More info → Run anyway**. ANT+ sticks need the WinUSB driver ([Zadig](https://zadig.akeo.ie)). |
| **Ubuntu / Debian** (and Mint, Pop!_OS…; 64-bit) | `VeloPopuli_*_amd64.deb` | `sudo apt install ./VeloPopuli_*_amd64.deb`. It installs the ANT+ stick permission rule too. |
| **Arch Linux** (and Manjaro, EndeavourOS…) | `velopopuli-bin-*-x86_64.pkg.tar.zst` | `sudo pacman -U velopopuli-bin-*.pkg.tar.zst`. The `PKGBUILD` is attached too. Install `bluez` for Bluetooth. |
| **Any other Linux** (64-bit) | `VeloPopuli_*_amd64.AppImage` | `chmod +x` and run. Later versions can be installed with AppImageUpdate, which downloads only what has changed. |

**Group-ride relay** (optional, for hosting rides with friends): `velopopuli-relay-*` for macOS, Windows and Linux; see [Group rides and self-hosting](https://github.com/pepperstm/velopopuli/wiki/Group-rides-and-self-hosting).

Setting up: [Installing](https://github.com/pepperstm/velopopuli/wiki/Installing) · [Connecting your trainer](https://github.com/pepperstm/velopopuli/wiki/Connecting-your-trainer) · [Your first ride](https://github.com/pepperstm/velopopuli/wiki/Your-first-ride)
