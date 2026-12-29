# Riding

![On the climb](https://raw.githubusercontent.com/pepperstm/velopopuli/main/docs/images/ride-climb.jpg)

## Setting up a ride

Press **Ride** on a route. Before you start you can choose:

- **Direction:** ride the route **as drawn**, **reversed** (from the finish to the start), or **out and back** (to the finish, then back the same way, for a route that isn't a loop). Climbs are found and timed the way you ride, so a descent becomes a climb on the way back. Ghosts and saved segments follow the route as drawn, so they're off the other way round, and each direction keeps its own best time. A group ride always goes the way the route is drawn. On Herne Hill, the choice is anticlockwise, as raced, or clockwise. *(New in 0.4.0: in the [release candidates](https://github.com/pepperstm/velopopuli/releases) only for now.)*
- **Laps**, on a route that ends where it starts (see [below](#laps)).
- **The road:** a closed race or a road ride (see [below](#closed-race-or-road-ride)).
- **Workout:** ride a structured session on the route (see [[Workouts]]).
- **Ghosts to race:** your best ride on the route, and others you add (see [Racing](#racing)).
- **Segments:** with [[Strava]] connected, find the Strava segments along the route to be timed on.
- **Group ride:** ride with friends (see [[Group rides and self-hosting]]).

Then press **Start riding**.

## Closed race or road ride

- **Closed race:** the road closed to traffic, as on a race day: crowd barriers line both sides, with netting round the outside of tight hairpins.
- **Road ride:** the road as it is on an ordinary day. There are no crowd barriers or netting, and kerbs and pavements line the road where it is built up: along both sides of a town street, and along the outer side of a divided road through town.

The app remembers your last choice for next time.

More of the real road will come to road rides: junctions that join up, the road's own markings and street furniture.

## The screen

- **Left:** your power (with watts per kilo and your power zone), speed, heart rate and cadence. Below them, what's coming up: villages, summits, cafés.
- **Top:** the ride clock, and the gradient on the right.
- **Right:** the riders around you, and a map of where you are.
- **Bottom:** two height profiles: the next stretch, and the whole route.
- On a climb, a banner counts down to the top. On a Strava segment, it shows whether you're ahead of or behind your best.

### Keys

| Key | What it does |
|---|---|
| `Space` | Pause and resume |
| `L` | Mark a lap (new in 0.4.0) |
| `C` | Change camera: behind, high behind, alongside, overhead |
| `O` | Overlay mode on or off (new in 0.4.0) |
| `↑` / `↓` | Raise or lower the ERG target, the workout's intensity, or the demo rider's effort |
| `?` | Show the keyboard shortcuts (new in 0.4.0) |

The same controls are on screen, along the bottom; **?** there lists every key that works right now, including your gear keys. A [handlebar controller](Virtual-gears#controllers) can do them too. All of it is in [[Keyboard shortcuts]].

![Overhead camera](https://raw.githubusercontent.com/pepperstm/velopopuli/main/docs/images/ride-hairpins.jpg)

### Overlay mode: ride while watching something

> **New in 0.4.0.** This is in the [0.4.0 release candidates](https://github.com/pepperstm/velopopuli/releases), for testing, and not yet in a full release.

Press **Overlay** (or `O`) to shrink the ride to a small see-through panel that floats above every other window. It shows your power, speed, heart rate, cadence, gear, the gradient, distance to go, your workout step and the map, so you can watch YouTube, a race or a film in another app while you ride.

- Drag the panel by its top bar and resize it from its edges. It comes back in the same place next time.
- **◐** changes how see-through it is. **⤢** (or `O`) goes back to the full window.
- The 3D view stops drawing while the panel is up, leaving the graphics card to the video.
- A [handlebar controller](Virtual-gears#controllers) keeps working while the video has the keyboard.
- On macOS the panel floats over a normal or maximised browser window, but not over the browser's own full-screen mode. On Linux, the see-through look needs a compositing desktop.

## How hard it feels

- **Gradient mode** (the default): the trainer gets harder as the road climbs and eases off downhill. **Feel** scales it: 100% is the real gradient, 50% is half as steep. Under **Settings → Trainer & physics** you can also cap the steepest pitch and soften descents, so a 15% ramp is rideable on any trainer.
- **ERG mode:** the trainer holds a set power whatever the road does. Use `↑` and `↓` to change it.
- **Gears:** shift your bike's gears as you would on the road. If you'd rather shift with keys or buttons, see [[Virtual gears]].

Your speed comes from your power, your weight, the slope and the air, just as outdoors. The trainer's resistance changes how it feels, never how fast you go. That's why your speed can differ from what the trainer's own display says.

### Freewheeling

Stop pedalling and you coast, as outdoors: the bike slows gently on the flat and picks up speed downhill, so a descent is a chance to rest. The power tile says **freewheeling**, and anything the trainer reports while its flywheel spins down isn't counted. The trainer eases off so the flywheel spins down freely, and the resistance comes back over a couple of seconds when you pedal again. It's on by default; turn it off under **Settings → Trainer & physics → Freewheel**. *New in 0.4.0.*

### The road surface

Cobbles, gravel and dirt are slower than tarmac. You slow down on screen, and the trainer gets harder to match. At the same power you might do 34 km/h on tarmac, 31 on gravel and 29 on cobbles.

Mountain-bike trails are slower again, and the harder the trail's grade, the slower it gets. On technical trails there's also a speed limit, as you'd brake there outdoors.

To set your tyres, or turn this off, go to **Settings → Trainer & physics → Feel the road surface**. It does nothing in ERG mode.

## Laps

On a route that ends where it starts, such as the Demo Loop or Herne Hill, the setup screen offers **Laps**: once round, 2, 3, 5, 10 or 20 laps, or until you stop.

- The screen shows which lap you're on and the distance so far, such as **Lap 3 of 10 · 24.10 km**.
- Climbs and segments are timed on every lap, and your fastest counts.
- Ghosts are off on a lap ride, and a lap ride doesn't set the route's best time. Your distance, goals and badges count every lap.

## Racing

- **Pace riders** hold a steady effort, in watts per kilo, for you to chase or drop. Set them under **Settings → Virtual world → Pace riders**.
- **Your ghost** is your best ride on the route. Beat it and your new ride becomes the ghost.
- **Other rides as ghosts:** add a GPX or FIT file, or pick one of your rides with **From Strava…** or **From Dreeve…**. Rides that follow the route are listed first.
- **Climbs** along the route are found and graded, from category 4 up to HC, and timed every time you ride them.

## Time of day and weather

Ride at dawn, in the day, in the evening, at dusk or at night (with a lamp on the bike), or follow the real clock. Pick clear, cloudy, rain, fog or snow, or use the live weather where the route is. Both are under **Settings → Virtual world**.

| | |
|---|---|
| ![Dusk in the rain](https://raw.githubusercontent.com/pepperstm/velopopuli/main/docs/images/ride-dusk-rain.jpg) | ![Night](https://raw.githubusercontent.com/pepperstm/velopopuli/main/docs/images/ride-night.jpg) |

## Sound

> **New in 0.4.0.** This is in the [0.4.0 release candidates](https://github.com/pepperstm/velopopuli/releases), for testing, and not yet in a full release.

The app plays a few sounds during a ride, all made on the fly with no audio files:

- **A fanfare** at the top of every climb, and a grander one when you finish the route.
- **Bells** for a personal best on a climb or segment, and for each lap.
- **A countdown** of three beeps before a workout step changes, and a higher tone as the next step starts.
- **A soft warning** if your sensors drop out.
- **A click** when a handlebar controller button is pressed.

Set the volume, or turn off the workout beeps or the other sounds, under **Settings → Sound**. That section can also play the fanfare, a countdown and a best so you can hear them.

## Ending a ride

Finish the route, or press **End ride** at any time. The summary shows your distance, time, climbing, power and heart rate, and any personal bests, segment bests and badges you've earned. If the ride suggests a new FTP, you can set it in one click.

Every ride is saved as a `.FIT` file, which most training sites can import. **Show .FIT file** finds it on your computer. In ERG and workouts the file also records the power the trainer was asked to hold, so sites that chart extra data, such as Intervals.icu or GoldenCheetah, can show it next to the power you rode. *(New in 0.4.0: in the [release candidates](https://github.com/pepperstm/velopopuli/releases) only for now.)* With [[Strava]], [[Dreeve]] or [[Intervals.icu|Intervals-icu]] connected, upload the ride from the summary, or have it sent automatically. A short ride (under 15 minutes, unless you change it) asks before it's sent, so test rides don't end up in your feed. *(New in 0.4.0: in the [release candidates](https://github.com/pepperstm/velopopuli/releases) only for now.)*

### Laps

Press **Lap** (or `L`, or the Lap button on a [handlebar controller](Virtual-gears#controllers)) to end one lap and start the next without stopping the ride, for your own efforts on a free ride. A banner shows the lap you just finished: its time, distance, average power and heart rate. Laps are also made for you: each workout step is a lap, and so is each time round a loop. The `.FIT` file keeps them all, so Strava, Intervals.icu and other sites show each lap, or each interval, on its own. *(New in 0.4.0: in the [release candidates](https://github.com/pepperstm/velopopuli/releases) only for now.)*

Rides under a minute aren't saved. If you press **End ride** that early, the app asks whether you want to keep riding or leave without saving.

### If the app closes mid-ride

The ride is saved as you go, every half a minute. If VeloPopuli quits before the ride ends (it crashes, the power goes, or the window is closed by mistake), the next time you open it, it asks whether to **carry on your ride**:

- **Carry on** starts the ride again where you were. The clock picks up where it stopped, and the time away is left out, as if you'd paused. Laps, the workout step, pace riders and ghosts carry on too. A climb or segment you were part-way through isn't timed this time.
- **Save what you rode** ends it there, as if you'd pressed **End ride**: the summary, the `.FIT` file and uploads.
- **Discard** throws it away.

A ride more than three days old can only be saved or discarded. *(New in 0.4.0: in the [release candidates](https://github.com/pepperstm/velopopuli/releases) only for now.)*

## Native renderer (macOS, experimental)

**Settings → Virtual world → Native renderer** draws the world straight on the Mac's graphics chip rather than through the app's web view. It can run more smoothly. It's new, so if something looks wrong, turn it off and [[report it|Reporting problems]].
