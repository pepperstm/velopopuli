# The world

The 3D landscape is built in Rust ([`crates/core/src/world`](../../crates/core/src/world)), from the route, elevation data and OpenStreetMap. The page only uploads the buffers it's given to the GPU (see [Drawing](drawing.md)). All the geometry is computed off the render thread: the road ribbon, terrain chunks, the distant sheet, buildings, bridges, tunnels, barriers and trees.

## The inputs

| Input | Where it comes from | Code |
|---|---|---|
| **The route** | [Routes](routes.md) | `gpx.rs` |
| **Elevation** | "Terrarium" tiles (Tilezen data on AWS Open Data, no key): heights packed into RGB PNGs. Zoom 12, dropping a level until the route and a 6.5 km margin fit in 64 tiles; all fetched in parallel, 15 s budget. Not cached. | `dem.rs` (`Dem::plan`, decoding, sampling), `src-tauri/src/terrain.rs` (fetching) |
| **Buildings, roads, forests, water, bridges, tunnels** | OpenStreetMap vector tiles (Shortbread schema, zoom 14) from `vector.openstreetmap.org`: at most 500 tiles and 80,000 buildings, 40 s budget | `mvt.rs`, `src-tauri/src/mapdata.rs` |
| **Detail the tiles lack** | The Overpass API: building heights and levels, the route's own road tags (surface, width, lanes, trail grades), field boundaries, fords, places and points of interest. Three public servers are asked in parallel: overpass-api.de, overpass.openstreetmap.fr and overpass.private.coffee. The first good answer within 12 s wins, 45 s overall. | `mapdata.rs`, `scenery.rs`, `buildings.rs` |

Map data never fails a ride. Offline, it falls back to what's cached, then to nothing: procedural hills, no buildings, a tarmac road.

### Caching

Map data is cached per route in the store (see [Data and diagnostics](data-and-diagnostics.md)):

- `buildings-<route id>`: footprints, refreshed after 180 days. If only outlines came back (no Overpass detail), they're refreshed after 14 days.
- `scenery-<route id>`: everything else, refreshed after 180 days.
- `extras-<route id>`: real lamps, power lines, cycle lanes, median barriers and water towers (see [Real things from the map](#real-things-from-the-map)), refreshed after 180 days. Its two sources have their own dates, so each is fetched again on its own, and a failed one is tried at most once a day. `EXTRAS_FORMAT` (now 1) in `extras.rs`.

Each cache carries a format number: `FORMAT` (buildings, now 2) and `SCENERY_FORMAT` (now 5) in `mapdata.rs`. **Bump the number whenever the parsed shape or its meaning changes**, and old caches are fetched again. One exception: a scenery cache from `SCENERY_READABLE_FROM` (now 4) up still stands in when the tiles can't be fetched, and its road tags are kept when they can. It is never saved back as current, so the next ride tries the tiles again. When a bump changes what existing fields mean, not only adds to them, raise `SCENERY_READABLE_FROM` to the new format. The route's own road tags have their own number, `WAY_TAGS` (now 4, in `world/surface.rs`). When it's out of date, only those tags are fetched again, at most once a day, without throwing away the rest.

## The coordinate frame

Everything is in the route's local metres: `x` east, `z` south, `y` up, with the origin at the route's centroid (see [Routes](routes.md#the-route)). The renderer uses the same frame, so no conversion happens anywhere.

## The height field

[`height.rs`](../../crates/core/src/world/height.rs) answers "how high is the ground here?" for any `(x, z)`, and everything else stands on it.

- **On and near the road** the ground is pinned to the route's own height, so the road never floats or sinks. The ground is flat at road level within 16 m of the centre line, a terrain cell beyond the widest road, so no cell can tilt up over its edge.
- **Beside it** the ground follows the shape real roads are built to: a cutting (slope 1.2, about 50°, steep enough to show as rock) where the terrain is above the road, an embankment (slope 0.67, about 34°, grassed) where it's below. Below the road the ground may fall away from 8 m out. Faces are at most 7 m high: most of a bigger difference is the terrain data being coarse, so it's blended away instead, and from 90 m out the ground is the terrain whatever.
- **Further out** it's the elevation data, shifted to match the route (`dem_offset`). Without data, it's procedural hills (fractal noise).
- **Under bridges** the embankment isn't built, so the valley shows. **Over tunnels** the hill stays, with at least 7 m of cover and 5.4 m of headroom.
- **Water** is cut 1.6 m deep, its surface 0.5 m below the banks.
- **A velodrome's grounds** are laid level.

## Chunks

The ground is drawn as square chunks of 240 m, each a grid of 24 by 24 cells (10 m cells), streamed in around the rider (`World::chunk`). Six chunks out in every direction are kept. Beyond that a coarse **far sheet** of 96 by 96 cells of 150 m reaches the horizon (`World::far`). `WorldLayout` sends these numbers to the page, so they're set in one place.

A chunk (`GridMesh`) holds:

- **Ground:** positions, normals, and vertex colours from `shade`: meadow tinted by noise, a worn verge beside the road, rock on steep faces, scree and then snow above the tree line, and forest floor, beach or shallows from the map's land cover.
- **Trees:** position, kind, size and turn of each tree (see [Trees](#trees)).
- **Buildings:** positions, normals, colours and texture coordinates for walls and roofs.
- **Water:** lakes, rivers and streams, with the shallows lighter.
- **Roads:** the map's other roads, paths and railways (see [Other roads](#other-roads)).

A chunk takes tens of milliseconds to build. The smoke harness prints how long.

## The route's own road

The road ridden is a separate ribbon (`World::road` → `RoadMesh`) along the route samples, `ROAD_WIDTH` 6.5 m wide by default, in sections of 6 m. Each vertex has a **look** that the page's road material uses to pick a texture:

| Look | Surface |
|---|---|
| 0–4 | Tarmac, concrete, cobbles, gravel, dirt |
| 5 | Tarmac with no centre line (lanes) |
| 6 | Timber (a log bridge) |
| 7 | Singletrack |
| 8 | A ford's stones |
| 9 | A velodrome's track, painted, its inside edge on the right |

### Matching the route to the map

[`scenery.rs`](../../crates/core/src/world/scenery.rs) works out which mapped road the route is on, sample by sample. A mapped way matches if it's within 6 m and runs the same way (direction cosine 0.94 or better) for at least 40 m. A match decides, for each sample:

- **Surface** ([`surface.rs`](../../crates/core/src/world/surface.rs), `Surface::from_osm`): `surface=asphalt` and the like → tarmac; `concrete*` → concrete; `sett`, `cobblestone`, `paving_stones` and the like → cobbles; `gravel`, `fine_gravel`, `compacted` → gravel; `dirt`, `earth`, `ground`, `grass`, `mud` → dirt. With no tag, a track or path defaults to dirt or gravel and a road to tarmac. The route's own road tags come from Overpass: a 15 m strip round the route, sampled every 25 m, in stretches of 20 km.
- **Width:** a `width` tag if there is one; otherwise `lanes × 3.25 + 0.5`; otherwise a figure for the road's class (`highway_width`: primary 7 m, residential 5 m, track 3 m, path 2 m, and so on). It's clamped to 2.4–11 m, and changes only after a run of at least 30 m.
- **Centre line:** only on main roads (motorway, trunk, primary, secondary and tertiary, and their slip roads, `highway_marked`). Anything smaller is tarmac with no line (look 5).
- **Trail grade:** a path or track counts as a trail (`is_trail`). Its grade comes from `mtb:scale` (or `mtb:scale:imba`), else is estimated from the hiking scale `sac_scale` (0–4). Steps count as S2. Trails narrower than 2.5 m are **singletrack**, 1.5 m wide unless tagged.
- **Off the map:** a route more than 100 m from any mapped way (a field, a beach) becomes a 3 m dirt track.
- **Roundabouts:** a closed ring of road under 450 m round is treated as a one-way roundabout, whatever the map says about its direction, so the route is matched to it the right way round.

The `[ride] surfaces … trails … berms … fords … widths …` line in the diagnostics log says what was found.

### Berms

On graded trails, tight turns are banked ([`berms.rs`](../../crates/core/src/world/berms.rs)). The radii are those of the route as ridden, after its corners are rounded (a switchback of a few metres becomes a bend of about 12–15 m). Bends tighter than 30 m start to bank, reaching the full angle at 12 m or tighter, up to 35°. The outside edge rises at most 1 m; the inside edge stays at the trail's height, so the ground beside it is undisturbed. Banks under 2° are left flat. The bank is stored per sample as a cross-slope, and riders stand and lean on it.

### Fords

Where a trail crosses a mapped stream with no bridge, it goes through the water ([`fords.rs`](../../crates/core/src/world/fords.rs)). The trail dips 0.3 m at the crossing, easing back over a sample either side. Its bed is stones (look 8), and the stream runs across it a little below the trail's surface either side, so the water is deepest in the middle. Streams within 15 m are brought down to the ford's level. Riding through is heavier and slower (see [Physics](physics-and-trainer-control.md#the-road-surface)).

### Bridges and tunnels

The map's `bridge=*` and `tunnel=*` ways are matched to the route like roads, but more loosely: within 9 m, direction cosine 0.85. A "tunnel" under 50 m is an underpass, so it's drawn as the road going under a bridge. [`structures.rs`](../../crates/core/src/world/structures.rs) builds:

- **Bridges:** parapets and piers. On a trail, a log bridge with a timber deck.
- **Tunnels:** the bore, the portals, and the land over them. The page dims the light inside (`covered` in `RideInit`).
- **Overbridges:** other roads and railways crossing above the route.

Lit and unlit parts come back separately (`ride_structures`).

## Other roads

[`roads.rs`](../../crates/core/src/world/roads.rs) lays the map's other roads, paths and railways within 700 m of the route (paths within 250 m) on the terrain. Each piece is cut along the terrain mesh's own triangles, so it lies exactly on the ground however that folds. They're drawn as part of each chunk.

## Buildings

[`buildings.rs`](../../crates/core/src/world/buildings.rs) extrudes OpenStreetMap footprints within 350 m of the route into simple blocks standing on the terrain. Height comes from `height`, or `building:levels` × 3 m + 1 m, else a typical height for the building's kind (3 m for a shed, 6.5 m for a house, and so on), between 2.5 and 150 m. Underground buildings and canopies (`building=roof`) are left out. Nothing is placed within 5.5 m of the road, so a badly mapped footprint can't block it. Walls use a window texture, darker at the foot than at the eaves.

**How a building looks** ([`styles.rs`](../../crates/core/src/world/styles.rs), decided once per building in `Buildings::new`):

- **What the map says comes first:** `building:colour` and `roof:colour` (named or `#hex`, muted a quarter towards grey, since mapped names are pure colours), then `building:material` and `roof:material` (brick, stone, slate, tile, metal, thatch…), and `roof:shape`. These come with the Overpass buildings (`Footprint::tags`); the vector-tile fallback has none.
- **Roofs:** gabled (ridge along the longer side, triangular gable walls), hipped (45° hips, roof-coloured ends) and pyramidal (to a point, convex outlines only) can be drawn; other mapped shapes are drawn as the nearest of those or flat. Tagged pitched roofs go on four-cornered outlines up to 2,000 m²; untagged, as before, only four-cornered outlines under 450 m² are pitched.
- **Sheds:** industrial, warehouse, retail and similar buildings are pale grey or metal with flat roofs anywhere, unless the map says otherwise.
- **Everything else takes its region's style** (`Style::at`, from the country, one lookup per tenth of a degree): wall and roof colours, and the share of small houses with flat or hipped roofs. The regions are temperate Europe (the default, unchanged from before), Britain and Ireland, the Nordic countries, the Mediterranean (its shore countries south of 44.5°, the line the field boundaries use), North Africa and the Middle East, the US and Canada, Latin America and the Caribbean, Africa south of the Sahara, South Asia, Japan and Korea, China and its neighbours, Southeast Asia, and Australia and New Zealand. The palettes are judgement calls, picked by eye as typical of ordinary streets (only the Nordic Falu red has a written source), and safe to tune.
- **Caches:** the tags are new in each footprint (`#[serde(default)]`), and the buildings `FORMAT` is unchanged, so routes aren't all fetched again at once. A route cached before this takes its region's style until its buildings are next refreshed (at most 180 days), when the mapped tags arrive.

## Trees

[`trees.rs`](../../crates/core/src/world/trees.rs): fifteen kinds, each one shared low-poly model drawn many times over: spruce, pine, broadleaf, birch, a narrow column like a cypress or poplar, a bush; the tropical palm, fan palm and rain tree; and, with the climates, eucalyptus, umbrella acacia, olive, columnar cactus, dry scrub and bamboo.

- **Where:** mapped woods are filled on a 5 m lattice at density 0.75. Elsewhere about 180 trees are scattered per chunk. Hedgerows have trees growing out of them too. None grow on the road, in water or on a velodrome's grounds.
- **Which:** the mix follows altitude and latitude. Conifers take over towards the tree line and in the north (from 52° to 62°); broadleaves in the middle latitudes; columns south of about 44°. The **tree line** is `3600 − 38 × |latitude|` metres, at least 600 m.
- **Climate:** each chunk looks up its Köppen-Geiger class ([`climate.rs`](../../crates/core/src/world/climate.rs), Beck et al. 2023, 1991–2020, at 0.1°) and its flora (`trees::Flora`, from the country's continent, with Australia on its own). Where `Climate::regional` has a mix for the pair, it replaces the rules above below the tree line: cacti and scrub in American deserts, acacia and scrub in the Old World's, eucalyptus across Australia, olive, pine and cypress round the Mediterranean (oak, chaparral and planted eucalyptus in California and Chile, fynbos scrub at the Cape), acacia on the African savanna, bamboo in tropical and subtropical Asia, pine and oak in the American subtropics. Temperate, boreal and polar climates, and the American tropics, keep the rules above, so Europe north of the Mediterranean is unchanged. The plants typical of each pair are from general knowledge of the biomes; the shares, and drawing a plant as its nearest model (mesquite as an acacia), are judgement calls.
- **Dry country:** outside mapped woods, a desert keeps 12% of the scattered trees and a steppe 40% (`Climate::cover`), and the ground browns towards bare earth (`DRY_GROUND`, by `climate::dryness_at`, blended between cells so there's no edge). Judgement calls.
- **The data:** `crates/core/data/climate.bin` (290 KB), made by [`scripts/climate.py`](../../scripts/climate.py) from the GeoTIFFs in Beck et al.'s archive; its header gives the source, command and layout. A sea cell within three cells of land takes the nearest land's class.
- **Adding a kind:** a model in `tree_model`, a `KINDS` bump, and a place in a mix. Both renderers take every kind from Rust; the page's sprite atlas is `KINDS` × 256 px wide (3,840 now), so keep it under 4,096.
- **Far away:** from 200 m, with the switch spread over 30 m so it isn't seen as one line the page draws trees as camera-facing sprites (`sprite_frame`).

## Fields

[`fields.rs`](../../crates/core/src/world/fields.rs): field boundaries mapped near the route (`barrier=hedge|wall|fence`, queried within 120 m) stand where the map has them. Elsewhere, within 1 km of the route, a pattern of fields is made up in the style of the region (`Region::at`), decided by the country the route starts in ([Countries](#countries)) and, within the bigger countries, by the boxes the regions were first drawn as:

| Region | Boundaries |
|---|---|
| Britain and Ireland | Hedgerows, with a tree growing out of one point in twenty; dry-stone walls in the uplands |
| Normandy, Brittany and the Loire | Bocage: small fields, all hedged |
| The Mediterranean | Terraces and stony fields: mostly dry-stone walls, some hedges |
| Scandinavia | Timber fences |
| The rest of Europe | Big open fields, the odd hedge or fence |
| Everywhere | Timber fences in the mountains |

In hedge country, lanes up to 6 m wide and below 260 m run between **hedge banks** with a gateway now and then. Higher up the lanes cross open moor.

## Countries

[`country.rs`](../../crates/core/src/world/country.rs): `country_at(lat, lon)` says which country a point is in, from Natural Earth's 1:10m borders (public domain) built into the app. Each country knows its continent and whether its traffic keeps left (from Wikipedia's "Left- and right-hand traffic"). The regional choices start here: field boundaries (above) and yellow road paint in the Americas (`in_americas`, by continent, so French Guiana, which is France, is white).

- **The data:** `crates/core/data/countries.bin`, about 1 MB, made by [`scripts/countries.py`](../../scripts/countries.py) from Natural Earth's GeoJSON, simplified to about 500 m. The script's header gives the source URL, the command and the file layout. Re-run it to update the borders.
- **Natural Earth's own choices:** a country's overseas parts belong to it (French Guiana, Réunion and Martinique are France, with France's continent, Europe). A few areas have no ISO code: the parts of Cyprus are taken as CY for traffic rules (they are all left-hand), Guantanamo Bay as US, and the rest (disputed or uninhabited) as no country.
- **Out at sea:** a point outside every country but within about 2 km of one takes the nearest (a coast road just outside the simplified coastline, a pier). Further out it is in no country, and gets the defaults.
- **Cost:** the borders are read the first time a place is looked up. A lookup tests only the outlines whose box holds the point, and only their edges in its band of latitude.

## Road paint by country

[`paint.rs`](../../crates/core/src/world/paint.rs): the route's main-road tarmac (`Surface::Asphalt`) takes the paint of the country under each stretch, looked up every 250 m, so a ride over a border changes paint where it crosses. Every rule quotes Wikipedia's "Road surface marking"; countries it doesn't cover keep white lines, the European norm it gives.

| `Paint` | Where | Two-way road | One carriageway of a divided road |
|---|---|---|---|
| `White` | Everywhere else, and Chile and Venezuela | White (`asphalt`) | White |
| `YellowCentre { median: true }` | The US, Canada, Norway, and the rest of the Americas | Broken yellow (`YELLOW`), double in the country (`DOUBLE_YELLOW`) | Yellow along the median edge (`ONEWAY_AMERICAS`, `_RIGHT`) |
| `YellowCentre { median: false }` | South Korea | As above | White |
| `YellowNoPassing` | Finland, Japan, New Zealand, the Philippines, Argentina, Uruguay | White, solid yellow where overtaking is banned (`SOLID_YELLOW`) | White |
| `YellowShoulders` | Ireland, Israel | Yellow edges, white centre (`YELLOW_SHOULDERS`) | Yellow along the outer edge (`ONEWAY_SHOULDER`, `_RIGHT`) |

- **No overtaking** can't be read from the map, so it is drawn on bends: where the road turns more than 20° within 100 m (`paint::no_passing`). Crests aren't counted. Judgement calls.
- **Not drawn:** Chile's yellow lines on snowy roads, the colours of lines between lanes going the same way, and the map's other roads, whose centre lines stay white (they share one texture, `waysTexture`). Lanes and streets without a centre line (`UNMARKED`) keep white edges everywhere.
- **Adding a country:** find what a source says, add it to `paint_of` with the quote, and a case to `tests/paint.rs`. A new kind of paint needs a look in `surface.rs`, its texture in `surfaces.ts` (in the same order) and its name in the native renderer's match.

## Barriers

[`barriers.rs`](../../crates/core/src/world/barriers.rs): crowd barriers along both sides of the route, as if the road were closed for a race. They set the road being ridden apart from the map's road network. Sections are 2.5 m long, set back 0.55 m from the road's edge. On bends tighter than 30 m radius (hairpins) they become netting fences. There are none on bridges (they have parapets), in tunnels, along trails or at a velodrome. `ride_barriers` returns `[x, y, z, yaw, distance, look, pitch]` per section, and the page draws only those near the rider.

## Landmarks

[`landmarks.rs`](../../crates/core/src/world/landmarks.rs): signs along the route. Place names where the road enters a town or village, names and heights at the summits of the climbs, and points of interest by the roadside (cafés and the like), each with its distance along the route and the side of the road it stands on. Places come from the map tiles' labels, and must be close to the route to get a sign.

## The velodrome

[`venue.rs`](../../crates/core/src/world/venue.rs) builds a velodrome round a built-in track's route (`World::with_venue`):

- **The track:** as wide as the real one, with tarmac everywhere, no trails or fords. Banked 26° on the bends and 7° on the straights (Herne Hill's 1992 rebuild; published figures range from 18° to 30°), with the banking eased in through the transitions.
- **Markings:** the lines painted across the track: the finish line (white with a black line down the middle), the 200 m line, and the red pursuit lines half-way along each straight.
- **Round it:** the railing, floodlights, the grounds laid level, the stands, the pavilion and the other buildings, placed where they stand at the real track.

Nothing grows on the grounds, and no fields are made up there.

## Adding to the world

- Keep it in `crates/core`, and add a test that builds a small world and checks one fact (see `crates/core/tests/core.rs`).
- If the new thing comes from map data, bump `SCENERY_FORMAT` (or `FORMAT`, or `WAY_TAGS`) so saved routes fetch it.
- Anything per route sample (like `widths`, `surfaces`, `banks`) lives on `Scene`, and goes to the page in `ride_route_data`. If you add one, add it there and read it in `web/src/world/scene.ts`.
- Check it with the smoke harness on a route that has it (see [Good test routes](building-and-testing.md#good-test-routes)).

## Real things from the map

[`opendata.rs`](../../crates/core/src/world/opendata.rs) (core) and [`extras.rs`](../../src-tauri/src/extras.rs) (fetching), part 2 of #98. On any route except a velodrome, with **Scenery** on:

- **What:** power lines on their towers or poles, with sagging wires; street lamps; cycle lanes and tracks along the route; concrete median barriers (`barrier=jersey_barrier`); water towers. Each kind is asked for within the distance it's drawn at (lamps 30 m from the route, supports 300 m, median barriers 60 m, water towers 2 km).
- **From where:** a second Overpass request (`extras_query`), kept apart from the road tags in `mapdata.rs` so a timeout can't lose those. With **Street photos** on and a token, also the street lamps and utility poles Mapillary has detected in its photos (its `map_features` search), added only where the map has none within a few metres.
- **Drawn:** lamps, supports, poles, barrier sections and water towers go through the barrier instancing as more looks (`TOWER`, `POLE`, `WATER_TOWER`; lamps use `LAMP_SINGLE`, barriers `JERSEY`), by `roadside::real_props`. Wires are tubes in the chunk's buildings mesh. Cycle lanes are green road strips (`RoadKind::Cycle`) just beyond the road's edge, on the side the map has them, and a road ride's pavement starts beyond them. Anything placed in the road itself (a mapping or GPS error) is left out, or for a power line's support, moved to the side.
- **With the tropical roadside:** the made-up lamps leave half a spacing either side of a real one, a made-up median barrier gives way to a mapped one, and median palms keep clear of real lamps, towers and poles.

vacagrande wrote the drawing side for #96, reading the same things from a pack made by a Python script; the app now fetches them itself.

## Closed race or road ride

The rider chooses when setting up a ride (`RideRequest::course`, a `types::Course`: `Race` by default, or `Road`). The last choice is kept in `Settings::course`, so the setup screen starts there. `session.rs` hands it to `World::with_roadside`, which keeps it in the `RoadsidePlan`. On a road ride `World::barriers` leaves out the crowd barriers and the hairpin netting, and `Scene::add_pavements` lays a pavement beside a town street (both sides) and along an avenue's outer side, as a road strip on the ground like the map's other roads, so both renderers draw it. A velodrome has neither choice nor barriers.

## The tropical roadside

In the lowland tropics the world follows its own rules, all switched by [`tropics.rs`](../../crates/core/src/world/tropics.rs) (`tropical_weight`: 1 within about 21° of the equator and below 900 m, blending out by 25° and 1,500 m; `in_americas` for yellow paint). Outside them every output is as before: the tree weight is exactly 0, and the roadside rules look at `RoadsidePlan::tropical` first.

- **Trees** ([`trees.rs`](../../crates/core/src/world/trees.rs)): three more kinds, `PALM`, `FAN_PALM` and `RAIN_TREE`. `Climate::kind_at` picks among them with the tropical weight and passes the rest of `roll` on to the temperate mix, so a weight of 0 changes nothing.
- **The plan** ([`roadside.rs`](../../crates/core/src/world/roadside.rs), `plan`, once per ride from `World::with_roadside`): per route sample, whether the route is one carriageway of a divided road (another one-way street or main road alongside, nearly parallel, its centre 1–40 m beyond the route's edge for at least 60 m; on an out-and-back ride, the route's own return leg). The route's own road must be mapped one-way there too (`Scene::route_oneway`): from shape alone, hairpins stacked close together and an out-and-back on a two-way road look divided, the median's width and side, and whether it is built up (six buildings within 150 m, or housing or commercial land use within 120 m). From those, each stretch is an `Avenue`, `Periurban`, `Rural` or `Town`, smoothed over 200 m. A route as a whole is tropical by its latitude and its median height, so a highland route in the tropics keeps the temperate roadside.
- **Props** (`roadside::props`, drawn by the barrier instancing as more `look`s, so both renderers have them): double lamps down an avenue's median every 38 m, single lamps along a town street, New Jersey sections down an open divided road, never on a bridge, in a tunnel, on a trail or in a side street. Palms and bushes down the median and along an avenue's outer side go in the chunk's tree list (`median_plants`). Cream walls along the edge of housing land use that faces the road (`walls`, drawn by `fields::draw` with `Stone::Plaster`).
- **Paint** (`World::road`): by country, on every route, not only tropical ones. See [Road paint by country](#road-paint-by-country).
- **Land use:** the vector tiles' `residential`, `commercial` and `retail` land become `AreaKind::Residential` and `AreaKind::Commercial`, which is why `SCENERY_FORMAT` is 5.
