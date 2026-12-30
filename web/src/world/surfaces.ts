import * as THREE from 'three'

/**
 * Textures for the route's road, one per look (`Surface as u8` in Rust: asphalt, concrete,
 * cobbles, gravel, dirt; then 5, tarmac without a centre line, for anything below a main road;
 * then 6, the planks of a log bridge on a trail; 7, singletrack, a narrow earth trail; 8, the stones of a ford's bed; 9, a velodrome's
 * track, its inside at the right; then, in the Americas, 10, a broken yellow centre line; 11, a double
 * yellow one; 12, a divided road's carriageway, yellow along its left edge, which is the texture's right;
 * 13, the same with the median on the rider's right, so yellow along the texture's left; then, by
 * country (`paint.rs`), 14, a solid yellow centre line where overtaking is banned; 15, yellow
 * shoulders and a broken white centre line; 16, a divided road's carriageway with a yellow shoulder
 * along its right edge (the texture's left); 17, the same along its left edge). Across: the gravel shoulder on the outer 20/256ths
 * each side (stretched down the embankment), the surface between. Along: 12 m per repeat.
 *
 * In the order of the road looks Rust sends (`Surface as u8`, then `UNMARKED`, the trail
 * looks and the yellow paint in `crates/core/src/world/surface.rs`): keep the two in step.
 */
export const SURFACES = [
  'asphalt',
  'concrete',
  'cobbles',
  'gravel',
  'dirt',
  'lane',
  'timber',
  'singletrack',
  'ford',
  'track',
  'yellow',
  'double-yellow',
  'oneway-americas',
  'oneway-americas-right',
  'solid-yellow',
  'yellow-shoulders',
  'oneway-shoulder',
  'oneway-shoulder-right'
] as const

/** Deterministic noise, so both renderers get the same picture. */
function random(seed: number): () => number {
  let s = seed >>> 0
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0
    return s / 4294967296
  }
}

function canvas(w: number, h: number): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const c = document.createElement('canvas')
  c.width = w
  c.height = h
  return [c, c.getContext('2d')!]
}

/** Speckle of `count` dots in shades `[lo, lo + spread]` over the surface between the shoulders. */
function speckle(
  ctx: CanvasRenderingContext2D,
  w: number,
  h: number,
  rnd: () => number,
  count: number,
  rgb: [number, number, number],
  spread: number,
  alpha: number,
  size: number
): void {
  const edge = (w * 20) / 256
  for (let i = 0; i < count; i++) {
    const k = rnd() * spread - spread / 2
    ctx.fillStyle = `rgba(${rgb[0] + k},${rgb[1] + k},${rgb[2] + k},${alpha})`
    ctx.fillRect(edge + rnd() * (w - 2 * edge), rnd() * h, size, size)
  }
}

function shoulders(ctx: CanvasRenderingContext2D, w: number, h: number, colour: string): void {
  ctx.fillStyle = colour
  ctx.fillRect(0, 0, w, h)
}

/** Bare tarmac between gravel shoulders, speckled so the surface visibly moves at speed. */
function tarmac(rnd: () => number): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const [c, ctx] = canvas(256, 256)
  shoulders(ctx, 256, 256, '#6d6552')
  ctx.fillStyle = '#3d3f45'
  ctx.fillRect(20, 0, 216, 256)
  speckle(ctx, 256, 256, rnd, 2600, [70, 70, 74], 40, 0.5, 2)
  return [c, ctx]
}

function draw(surface: number): HTMLCanvasElement {
  // The same grain on tarmac with and without a centre line, so the change shows only in the paint.
  const plainTarmac = [
    'lane',
    'yellow',
    'double-yellow',
    'oneway-americas',
    'oneway-americas-right',
    'solid-yellow',
    'yellow-shoulders',
    'oneway-shoulder',
    'oneway-shoulder-right'
  ].includes(SURFACES[surface])
  const rnd = random(17 + (plainTarmac ? 0 : surface) * 101)
  switch (SURFACES[surface] ?? 'asphalt') {
    case 'track': {
      // A velodrome's track, 7.4 m across 216 px, its inside edge at the right: the light blue
      // côte d'azur, then the black measuring line (20 cm onto the track), the red sprinters'
      // line (85 cm) and the blue stayers' line (2.45 m). Grass either side.
      const [c, ctx] = canvas(256, 256)
      const px = 216 / 7.4
      shoulders(ctx, 256, 256, '#4f7a35')
      ctx.fillStyle = '#5b5d62'
      ctx.fillRect(20, 0, 216, 256)
      speckle(ctx, 256, 256, rnd, 2200, [92, 94, 99], 30, 0.45, 2)
      const inside = 236
      const cote = 0.9 * px
      ctx.fillStyle = '#74b8e2'
      ctx.fillRect(inside - cote, 0, cote, 256)
      const line = (fromInside: number, colour: string): void => {
        ctx.fillStyle = colour
        ctx.fillRect(inside - (0.9 + fromInside) * px - 1.5, 0, 3, 256)
      }
      line(0.2, '#141416')
      line(0.85, '#c8262c')
      line(2.45, '#2f5fb0')
      // A pale concrete lip along the outside.
      ctx.fillStyle = '#8d8c88'
      ctx.fillRect(20, 0, 3, 256)
      return c
    }
    case 'concrete': {
      // Pale slabs with a joint across every 4 m and one down the middle.
      const [c, ctx] = canvas(256, 256)
      shoulders(ctx, 256, 256, '#6d6552')
      ctx.fillStyle = '#9a978f'
      ctx.fillRect(20, 0, 216, 256)
      speckle(ctx, 256, 256, rnd, 2200, [150, 148, 140], 34, 0.45, 2)
      ctx.fillStyle = 'rgba(60,58,54,0.75)'
      for (let y = 0; y < 256; y += 256 / 3) ctx.fillRect(20, Math.round(y), 216, 2)
      ctx.fillRect(127, 0, 2, 256)
      ctx.fillStyle = '#e8e8e2'
      ctx.fillRect(25, 0, 3, 256)
      ctx.fillRect(228, 0, 3, 256)
      return c
    }
    case 'cobbles': {
      // Rows of setts, about 0.2 m across and 0.15 m along, in staggered courses.
      const [c, ctx] = canvas(512, 1024)
      shoulders(ctx, 512, 1024, '#6d6552')
      const left = 40
      const width = 432
      ctx.fillStyle = '#3c3a36' // the gaps between the stones
      ctx.fillRect(left, 0, width, 1024)
      const across = width / ((6.5 / 0.2) | 0)
      const along = 1024 / 80
      for (let row = 0; row < 80; row++) {
        const shift = row % 2 ? across / 2 : 0
        for (let x = left - shift; x < left + width; x += across) {
          const k = rnd()
          const r = 112 + k * 46
          ctx.fillStyle = `rgb(${r},${r - 6 - rnd() * 10},${r - 16 - rnd() * 14})`
          const x0 = Math.max(left, x + 1.2)
          const x1 = Math.min(left + width, x + across - 1.2)
          if (x1 > x0) ctx.fillRect(x0, row * along + 1.2, x1 - x0, along - 2.4)
          // A worn, lighter top to each stone.
          ctx.fillStyle = 'rgba(255,255,255,0.08)'
          if (x1 > x0 + 2) ctx.fillRect(x0 + 1, row * along + 2, x1 - x0 - 2, (along - 4) / 2)
        }
      }
      return c
    }
    case 'gravel': {
      // Pale compacted gravel, loose stones, and two darker wheel tracks.
      const [c, ctx] = canvas(256, 256)
      shoulders(ctx, 256, 256, '#6f7448')
      ctx.fillStyle = '#a8977a'
      ctx.fillRect(20, 0, 216, 256)
      ctx.fillStyle = 'rgba(110,96,74,0.35)'
      ctx.fillRect(62, 0, 34, 256)
      ctx.fillRect(160, 0, 34, 256)
      speckle(ctx, 256, 256, rnd, 4200, [150, 136, 112], 70, 0.6, 2)
      speckle(ctx, 256, 256, rnd, 500, [200, 190, 172], 30, 0.7, 1)
      return c
    }
    case 'timber': {
      // Planks laid across, about 0.2 m wide, each a slightly different brown, with dark gaps.
      const [c, ctx] = canvas(256, 512)
      shoulders(ctx, 256, 512, '#4f3a26')
      const plank = 512 / 60
      for (let k = 0; k < 60; k++) {
        const r = 128 + rnd() * 34
        ctx.fillStyle = `rgb(${r},${r * 0.76},${r * 0.5})`
        ctx.fillRect(20, k * plank, 216, plank - 1.4)
        // Grain along each plank, and a nail head near each end.
        ctx.fillStyle = 'rgba(70,48,28,0.25)'
        for (let g = 0; g < 3; g++) ctx.fillRect(20, k * plank + 1 + rnd() * (plank - 3), 216, 1)
        ctx.fillStyle = 'rgba(40,36,32,0.8)'
        ctx.fillRect(30, k * plank + plank / 2 - 1, 2, 2)
        ctx.fillRect(224, k * plank + plank / 2 - 1, 2, 2)
      }
      ctx.fillStyle = '#2c2116'
      for (let k = 0; k < 60; k++) ctx.fillRect(20, (k + 1) * plank - 1.4, 216, 1.4)
      return c
    }
    case 'dirt': {
      // Brown earth with ruts and grass creeping in at the edges and down the middle.
      const [c, ctx] = canvas(256, 256)
      shoulders(ctx, 256, 256, '#5f7a3c')
      ctx.fillStyle = '#7d6247'
      ctx.fillRect(20, 0, 216, 256)
      ctx.fillStyle = 'rgba(70,52,36,0.5)'
      ctx.fillRect(60, 0, 36, 256)
      ctx.fillRect(160, 0, 36, 256)
      speckle(ctx, 256, 256, rnd, 3200, [120, 94, 68], 50, 0.55, 2)
      ctx.fillStyle = 'rgba(92,122,60,0.55)'
      for (let i = 0; i < 700; i++) {
        const side = rnd()
        const x = side < 0.35 ? 20 + rnd() * 26 : side < 0.7 ? 210 + rnd() * 26 : 112 + rnd() * 32
        ctx.fillRect(x, rnd() * 256, 2, 3)
      }
      return c
    }
    case 'singletrack': {
      // Packed earth worn to one darker, smoother line down the middle, with stones, leaf
      // litter and grass at the edges, and roots across it here and there.
      const [c, ctx] = canvas(256, 256)
      shoulders(ctx, 256, 256, '#56703a')
      ctx.fillStyle = '#76593f'
      ctx.fillRect(20, 0, 216, 256)
      // The worn line: dark at its heart, fading out to the sides.
      for (let k = 0; k < 6; k++) {
        ctx.fillStyle = 'rgba(78,56,38,0.22)'
        ctx.fillRect(84 + k * 6, 0, 88 - k * 12, 256)
      }
      speckle(ctx, 256, 256, rnd, 2400, [112, 86, 62], 46, 0.5, 2)
      // Stones, mostly off the worn line.
      for (let i = 0; i < 90; i++) {
        const x = rnd() < 0.5 ? 24 + rnd() * 60 : 172 + rnd() * 60
        const g = 120 + rnd() * 50
        ctx.fillStyle = `rgb(${g},${g * 0.96},${g * 0.9})`
        ctx.fillRect(x, rnd() * 256, 2 + rnd() * 3, 2 + rnd() * 2)
      }
      // Leaf litter and grass creeping in from the edges.
      for (let i = 0; i < 900; i++) {
        const edge = rnd() < 0.5
        const x = edge ? 20 + rnd() * rnd() * 56 : 236 - rnd() * rnd() * 56
        ctx.fillStyle = rnd() < 0.6 ? 'rgba(86,112,58,0.7)' : 'rgba(120,84,44,0.6)'
        ctx.fillRect(x, rnd() * 256, 2, 3)
      }
      // Roots: dark, slightly bent bands running across the trail.
      for (let r = 0; r < 4; r++) {
        let y = 20 + r * 62 + rnd() * 30
        const tilt = (rnd() - 0.5) * 0.5
        const from = 20 + rnd() * 50
        const to = 236 - rnd() * 50
        const line: [number, number][] = []
        for (let x = from; x < to; x += 2) {
          y += tilt + (rnd() - 0.5) * 1.2
          line.push([x, y])
        }
        ctx.fillStyle = 'rgba(58,40,26,0.9)'
        for (const [x, y] of line) ctx.fillRect(x, y, 2, 3)
        // Worn pale on top where tyres cross it.
        ctx.fillStyle = 'rgba(150,118,84,0.5)'
        for (const [x, y] of line) ctx.fillRect(x, y - 1, 2, 1)
      }
      return c
    }
    case 'ford': {
      // Rounded stones, wet and dark, with silt between: a ford's bed, seen through its water.
      const [c, ctx] = canvas(256, 256)
      shoulders(ctx, 256, 256, '#4f5a3a')
      ctx.fillStyle = '#4a4438'
      ctx.fillRect(20, 0, 216, 256)
      for (let i = 0; i < 420; i++) {
        const r = 3 + rnd() * 7
        const x = 20 + r + rnd() * (216 - 2 * r)
        const y = rnd() * 256
        const g = 70 + rnd() * 60
        ctx.fillStyle = `rgb(${g},${g * 0.95},${g * 0.86})`
        ctx.beginPath()
        ctx.ellipse(x, y, r, r * (0.6 + rnd() * 0.3), rnd() * Math.PI, 0, Math.PI * 2)
        ctx.fill()
        // A wet glint on top.
        ctx.fillStyle = 'rgba(220,226,222,0.35)'
        ctx.fillRect(x - r * 0.3, y - r * 0.4, r * 0.5, 1.5)
      }
      return c
    }
    case 'yellow':
    case 'double-yellow':
    case 'oneway-americas':
    case 'oneway-americas-right': {
      // Tarmac painted the way the Americas paint it: yellow down the middle of a two-way
      // road (broken, or double in the country), yellow along the left edge of a divided road.
      const [c, ctx] = tarmac(rnd)
      const yellow = '#e3b324'
      const white = '#e8e8e2'
      const name = SURFACES[surface]
      // The texture's right edge is the rider's left. The yellow edge line goes next to the
      // median: on the right for `oneway-americas`, on the left for `-right`.
      ctx.fillStyle = name === 'oneway-americas-right' ? yellow : white
      ctx.fillRect(25, 0, 4, 256)
      ctx.fillStyle = name === 'oneway-americas' ? yellow : white
      ctx.fillRect(227, 0, 4, 256)
      if (name === 'yellow') {
        ctx.fillStyle = yellow
        ctx.fillRect(126, 0, 4, 128)
      } else if (name === 'double-yellow') {
        ctx.fillStyle = yellow
        ctx.fillRect(121, 0, 4, 256)
        ctx.fillRect(131, 0, 4, 256)
      } else {
        ctx.fillStyle = white
        ctx.fillRect(126, 0, 4, 128)
      }
      return c
    }
    case 'solid-yellow':
    case 'yellow-shoulders':
    case 'oneway-shoulder':
    case 'oneway-shoulder-right': {
      // Paint by country (`paint.rs`): a solid yellow centre line where yellow means no
      // overtaking; yellow shoulders (the outer edges) where those are yellow, on a two-way
      // road or one carriageway of a divided road. The texture's left edge is the rider's right.
      const [c, ctx] = tarmac(rnd)
      const yellow = '#e3b324'
      const white = '#e8e8e2'
      const name = SURFACES[surface]
      const yellowRight = name === 'yellow-shoulders' || name === 'oneway-shoulder'
      const yellowLeft = name === 'yellow-shoulders' || name === 'oneway-shoulder-right'
      ctx.fillStyle = yellowRight ? yellow : white
      ctx.fillRect(25, 0, 4, 256)
      ctx.fillStyle = yellowLeft ? yellow : white
      ctx.fillRect(227, 0, 4, 256)
      if (name === 'solid-yellow') {
        ctx.fillStyle = yellow
        ctx.fillRect(126, 0, 4, 256)
      } else {
        ctx.fillStyle = white
        ctx.fillRect(126, 0, 4, 128)
      }
      return c
    }
    default: {
      // Tarmac with an edge line each side and, on a main road, a broken line down the middle.
      const [c, ctx] = tarmac(rnd)
      ctx.fillStyle = '#e8e8e2'
      ctx.fillRect(25, 0, 4, 256)
      ctx.fillRect(227, 0, 4, 256)
      if (SURFACES[surface] !== 'lane') ctx.fillRect(126, 0, 4, 128)
      return c
    }
  }
}

const cache = new Map<number, THREE.CanvasTexture>()

export function surfaceTexture(surface: number): THREE.CanvasTexture {
  const hit = cache.get(surface)
  if (hit) return hit
  const texture = new THREE.CanvasTexture(draw(surface))
  texture.colorSpace = THREE.SRGBColorSpace
  texture.wrapT = THREE.RepeatWrapping
  texture.wrapS = THREE.ClampToEdgeWrapping
  texture.anisotropy = 8
  cache.set(surface, texture)
  return texture
}

/** `[first sample, one past the last, surface]` for each stretch of one surface. */
export function surfaceRuns(surfaces: ArrayLike<number>): [number, number, number][] {
  const runs: [number, number, number][] = []
  for (let i = 0; i < surfaces.length; i++) {
    const last = runs[runs.length - 1]
    if (last && last[2] === surfaces[i]) last[1] = i + 1
    else runs.push([i, i + 1, surfaces[i]])
  }
  return runs
}
