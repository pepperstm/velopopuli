// The three.js world for the ride screen: sky, light and haze, the route's road and its
// structures, barriers, the other riders and their name signs, and the cameras. Everything it
// draws is built in Rust (see `crates/core/src/world`); this file asks for the buffers and
// uploads them. The native renderer (`src-tauri/src/native`) draws the same things on macOS,
// so a change to what's drawn here usually needs the same change there.

import * as THREE from 'three'
import { Barriers } from './barriers'
import { createRenderer } from './gl'
import { SURFACES, surfaceRuns, surfaceTexture } from './surfaces'
import { api } from '../bridge'
import { bankAt, halfWidthAt, leanAt, sampleAt, wrapDist, wrapGap, type Route, type RoutePos } from '../core/gpx'
import type { Landmark, WorldLayout } from '../types'
import { RiderModel } from './rider'
import { Terrain } from './terrain'
import { packNative } from './native'
import { loadTrees, type TreeKit } from './trees'
import { Precipitation, type Look } from './weather'

export interface WorldRival {
  id: string
  name: string
  color: number
  ghost: boolean
  distance: number
  speed: number
}

export interface WorldFrame {
  distance: number
  speed: number
  cadence: number
  rivals: WorldRival[]
}

const HORIZON = 0xbfd6e8
const ZENITH = 0x3f86d6

const CAMERAS = [
  { back: 7.5, up: 3.0, side: 0, lookAhead: 9, lookUp: 1.3 },
  { back: 24, up: 13, side: 0, lookAhead: 6, lookUp: 1 },
  { back: -1.5, up: 2.0, side: 9, lookAhead: 0, lookUp: 1.1 },
  // From high above, for seeing where you are in the map.
  { back: 38, up: 62, side: 0, lookAhead: 22, lookUp: 0 }
]

/** A rounded rectangle path. Drawn with arcTo, not ctx.roundRect, which some older macOS web views lack (#93). */
function roundedRect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number): void {
  ctx.moveTo(x + r, y)
  ctx.arcTo(x + w, y, x + w, y + h, r)
  ctx.arcTo(x + w, y + h, x, y + h, r)
  ctx.arcTo(x, y + h, x, y, r)
  ctx.arcTo(x, y, x + w, y, r)
  ctx.closePath()
}

function textSprite(text: string, background: string, color = '#ffffff', border?: string): THREE.Sprite {
  const canvas = document.createElement('canvas')
  const ctx = canvas.getContext('2d')!
  const font = '600 44px system-ui, sans-serif'
  ctx.font = font
  const w = Math.ceil(ctx.measureText(text).width) + 48
  canvas.width = w
  canvas.height = 72
  ctx.font = font
  ctx.fillStyle = background
  ctx.beginPath()
  roundedRect(ctx, 0, 0, w, 72, 18)
  ctx.fill()
  if (border) {
    ctx.strokeStyle = border
    ctx.lineWidth = 8
    ctx.beginPath()
    roundedRect(ctx, 4, 4, w - 8, 64, 14)
    ctx.stroke()
  }
  ctx.fillStyle = color
  ctx.textBaseline = 'middle'
  ctx.fillText(text, 24, 38)
  const texture = new THREE.CanvasTexture(canvas)
  texture.colorSpace = THREE.SRGBColorSpace
  const sprite = new THREE.Sprite(new THREE.SpriteMaterial({ map: texture, transparent: true, depthWrite: false }))
  sprite.userData.aspect = w / 72
  return sprite
}

const POI_ICON: Record<string, string> = {
  cafe: '☕',
  restaurant: '🍴',
  pub: '🍺',
  water: '💧',
  bike_shop: '🔧',
  viewpoint: '👁',
  church: '⛪',
  castle: '🏰',
  monument: '🗿',
  museum: '🏛',
  hut: '🛖',
  attraction: '★'
}

export function roadTexture(): THREE.CanvasTexture {
  return surfaceTexture(0)
}

/**
 * Wraps the road ribbon computed in Rust (`section` vertices across, per route sample) in a mesh,
 * each stretch textured for its surface: tarmac, concrete, cobbles, gravel or dirt.
 */
function buildRoad(buffer: ArrayBuffer, n: number, section: number, dim: (sample: number) => number): THREE.Mesh {
  const verts = n * section
  const pos = new Float32Array(buffer, 0, verts * 3)
  const uv = new Float32Array(buffer, verts * 12, verts * 2)
  const surfaces = buffer.byteLength >= verts * 20 + n * 4 ? new Float32Array(buffer, verts * 20, n) : new Float32Array(n)
  const nor = new Float32Array(verts * 3)
  for (let i = 1; i < nor.length; i += 3) nor[i] = 1
  // Daylight doesn't follow the road into a tunnel.
  const col = new Float32Array(verts * 3)
  for (let i = 0; i < n; i++) col.fill(dim(i), i * section * 3, (i + 1) * section * 3)
  const idx = new Uint32Array((n - 1) * (section - 1) * 6)
  let w = 0
  for (let i = 0; i < n - 1; i++) {
    for (let k = 0; k < section - 1; k++) {
      const a = i * section + k
      const b = a + section
      idx[w++] = a
      idx[w++] = b
      idx[w++] = a + 1
      idx[w++] = a + 1
      idx[w++] = b
      idx[w++] = b + 1
    }
  }
  const geo = new THREE.BufferGeometry()
  geo.setAttribute('position', new THREE.BufferAttribute(pos, 3))
  geo.setAttribute('normal', new THREE.BufferAttribute(nor, 3))
  geo.setAttribute('uv', new THREE.BufferAttribute(uv, 2))
  geo.setAttribute('color', new THREE.BufferAttribute(col, 3))
  geo.setIndex(new THREE.BufferAttribute(idx, 1))
  // One draw group per stretch of surface; the quads after sample i start at index i·(section−1)·6.
  const perSample = (section - 1) * 6
  for (const [from, to, surface] of surfaceRuns(surfaces)) geo.addGroup(from * perSample, (Math.min(to, n - 1) - from) * perSample, surface)
  const materials = SURFACES.map((_, s) => new THREE.MeshLambertMaterial({ map: surfaceTexture(s), side: THREE.DoubleSide, vertexColors: true }))
  const mesh = new THREE.Mesh(geo, materials)
  // One mesh spans the whole route, so its bounding sphere is useless for culling.
  mesh.frustumCulled = false
  return mesh
}

/**
 * Bridges, tunnels and whatever crosses overhead, computed in Rust: `[sunlit vertices,
 * unlit vertices]`, then sunlit positions, normals and colours; unlit positions and colours.
 */
function buildStructures(buffer: ArrayBuffer): THREE.Mesh[] {
  const [lit, unlit] = new Uint32Array(buffer, 0, 2)
  let offset = 8
  const take = (count: number): THREE.BufferAttribute => {
    const view = new Float32Array(buffer, offset, count * 3)
    offset += count * 12
    return new THREE.BufferAttribute(view, 3)
  }
  const meshes: THREE.Mesh[] = []
  if (lit) {
    const geo = new THREE.BufferGeometry()
    for (const name of ['position', 'normal', 'color']) geo.setAttribute(name, take(lit))
    meshes.push(new THREE.Mesh(geo, new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide })))
  }
  if (unlit) {
    const geo = new THREE.BufferGeometry()
    for (const name of ['position', 'color']) geo.setAttribute(name, take(unlit))
    meshes.push(new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ vertexColors: true, side: THREE.DoubleSide })))
  }
  // Like the road, these span the whole route.
  for (const mesh of meshes) mesh.frustumCulled = false
  return meshes
}

function buildSky(): THREE.Mesh {
  const material = new THREE.ShaderMaterial({
    uniforms: { top: { value: new THREE.Color(ZENITH) }, bottom: { value: new THREE.Color(HORIZON) } },
    vertexShader: 'varying vec3 vDir; void main() { vDir = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }',
    fragmentShader: `uniform vec3 top; uniform vec3 bottom; varying vec3 vDir;
      void main() {
        float h = clamp(normalize(vDir).y, 0.0, 1.0);
        gl_FragColor = vec4(mix(bottom, top, pow(h, 0.55)), 1.0);
        #include <colorspace_fragment>
      }`,
    side: THREE.BackSide,
    depthWrite: false,
    depthTest: false,
    fog: false
  })
  const sky = new THREE.Mesh(new THREE.SphereGeometry(1000, 24, 12), material)
  sky.renderOrder = -1
  sky.frustumCulled = false
  return sky
}

interface Other {
  model: RiderModel
  label: THREE.Sprite
  lane: number
}

/** The 3D view of a ride: road, landscape, riders and a chase camera. */
export class World {
  private renderer: THREE.WebGLRenderer
  private scene = new THREE.Scene()
  private camera = new THREE.PerspectiveCamera(58, 1, 0.5, 20000)
  private sky = buildSky()
  private hemi = new THREE.HemisphereLight(0xe6f1ff, 0x6b7a4f, 2.0)
  private sun = new THREE.DirectionalLight(0xfff1d6, 2.4)
  private lamp = new THREE.PointLight(0xfff4e0, 0, 32, 1.6)
  private precipitation: Precipitation | null = null
  private terrain: Terrain
  /** The tree models and their sprites, shared by every chunk (and handed to the native renderer). */
  private trees: Promise<TreeKit>
  private rider = new RiderModel(0xe9ff60)
  private others = new Map<string, Other>()
  private pos = {} as RoutePos
  private otherPos = {} as RoutePos
  private camPos = {} as RoutePos
  private camHeading: number | null = null
  private camMode = 0
  private barriers: Barriers | null = null
  private camInit = false
  private lookAt = new THREE.Vector3()

  constructor(
    canvas: HTMLCanvasElement,
    private route: Route,
    private layout: WorldLayout,
    /** Stretches of the route in a tunnel or under cover, as `[from, to]` in metres. */
    private covered: [number, number][],
    kmLabel: (km: number) => string,
    markerSpacing: number,
    private landmarks: Landmark[] = [],
    /** A lap ride goes round a closed route: distances wrap at the line, and there is no finish arch. */
    private lapRide = false,
    /** A velodrome's track, with its own finish line painted on it: no arches. */
    private venue = false
  ) {
    this.renderer = createRenderer(canvas)
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2))
    // Long-range haze: nearby hills stay crisp, far ranges fade into the sky.
    this.scene.fog = new THREE.Fog(HORIZON, 300, 8500)
    this.scene.add(this.sky)
    this.scene.add(this.hemi)
    this.sun.position.set(0.5, 1, 0.35)
    this.scene.add(this.sun, this.lamp)

    this.trees = loadTrees(this.renderer)
    this.terrain = new Terrain(layout, this.trees)
    this.scene.add(this.terrain.group)
    this.scene.add(this.rider.group)
    this.addMarkers(kmLabel, markerSpacing)
  }

  /** Fetches the road and the landscape around the start; resolves when the first frame can be drawn. */
  async load(): Promise<void> {
    const start = sampleAt(this.route, 0)
    const [road, structures, barriers] = await Promise.all([
      api.ride.roadMesh(),
      api.ride.structures(),
      api.ride.barriers(),
      this.terrain.prime(start.x, start.z)
    ])
    this.barriers = new Barriers(barriers)
    this.scene.add(this.barriers.group)
    for (let k = 0; k < SURFACES.length; k++) surfaceTexture(k).anisotropy = this.renderer.capabilities.getMaxAnisotropy()
    const dim = (sample: number): number => 1 - 0.62 * this.cover(sample * this.route.step, 12)
    // Per section: positions and uvs (5 floats a vertex) and its look; a closed loop has one section more than samples.
    const sections = road.byteLength / ((this.layout.roadSection * 5 + 1) * 4)
    this.scene.add(buildRoad(road, sections, this.layout.roadSection, dim), ...buildStructures(structures))
  }

  /** Everything the native renderer needs from this scene (see `native.ts`). */
  async nativeAssets(rivals: { id: string; name: string; kind: string }[], l: Look): Promise<Uint8Array> {
    const trees = await this.trees
    const tags = rivals.map((r) => {
      const sprite = textSprite(r.name, r.kind === 'ghost' ? 'rgba(255,255,255,0.25)' : 'rgba(20,24,32,0.7)')
      sprite.scale.set(sprite.userData.aspect, 1, 1)
      return { sprite, rider: r.id }
    })
    const skip = (o: THREE.Object3D): boolean => o === this.sky || o === this.terrain.group || o === this.rider.group || o === this.precipitation?.object
    return packNative(this.scene, skip, tags, l, trees.atlas)
  }

  /** Sets the time of day and weather. */
  setLook(l: Look): void {
    const sky = this.sky.material as THREE.ShaderMaterial
    sky.uniforms.top.value.copy(l.zenith)
    sky.uniforms.bottom.value.copy(l.horizon)
    const fog = this.scene.fog as THREE.Fog
    fog.color.copy(l.fog.color)
    fog.near = l.fog.near
    fog.far = l.fog.far
    this.hemi.color.copy(l.hemi.sky)
    this.hemi.groundColor.copy(l.hemi.ground)
    this.hemi.intensity = l.hemi.intensity
    this.sun.color.copy(l.sun.color)
    this.sun.intensity = l.sun.intensity
    this.sun.position.copy(l.sun.dir)
    this.lamp.intensity = l.lamp * 14
    if (this.precipitation) {
      this.scene.remove(this.precipitation.object)
      this.precipitation.dispose()
      this.precipitation = null
    }
    if (l.precipitation !== 'none') {
      this.precipitation = new Precipitation(l.precipitation)
      this.scene.add(this.precipitation.object)
    }
  }

  /** Renders a frame and returns it as a PNG data URL (for the automated check). */
  capture(): string {
    this.renderer.render(this.scene, this.camera)
    return this.renderer.domElement.toDataURL('image/png')
  }

  /** How far under cover a point of the route is: 0 in the open, 1 once `fade` metres inside. */
  private cover(dist: number, fade: number): number {
    let deepest = 0
    for (const [from, to] of this.covered) deepest = Math.max(deepest, Math.min(dist - from, to - dist))
    return Math.max(0, Math.min(1, deepest / fade))
  }

  /** True if any of the route between `from` and `to` metres is under cover. */
  private underCover(from: number, to: number): boolean {
    return this.covered.some(([a, b]) => from < b && to > a)
  }

  private sideOfRoad(dist: number, side: number, height: number, out: THREE.Object3D): RoutePos {
    const p = sampleAt(this.route, dist)
    out.position.set(p.x + Math.cos(p.heading) * side, p.ele + height, p.z - Math.sin(p.heading) * side)
    return p
  }

  private addMarkers(kmLabel: (i: number) => string, spacing: number): void {
    const route = this.route
    const count = Math.min(400, Math.floor(route.total / spacing))
    if (count > 0) {
      const posts = new THREE.InstancedMesh(new THREE.CylinderGeometry(0.06, 0.06, 2.2, 6), new THREE.MeshLambertMaterial({ color: 0xe9e9e9 }), count)
      const holder = new THREE.Object3D()
      for (let i = 1; i <= count; i++) {
        this.sideOfRoad(i * spacing, halfWidthAt(route, i * spacing) + 1.6, 1.0, holder)
        holder.updateMatrix()
        posts.setMatrixAt(i - 1, holder.matrix)
        const sign = textSprite(kmLabel(i), 'rgba(20,24,32,0.85)')
        this.sideOfRoad(i * spacing, halfWidthAt(route, i * spacing) + 1.6, 2.6, sign)
        sign.scale.set(0.9 * sign.userData.aspect, 0.9, 1)
        this.scene.add(sign)
      }
      posts.instanceMatrix.needsUpdate = true
      posts.frustumCulled = false
      this.scene.add(posts)
    }

    route.climbs.forEach((c, i) => {
      const foot = textSprite(`▲ Climb ${i + 1} · ${(c.length / 1000).toFixed(1)} km · ${(c.avgGrade * 100).toFixed(1)}%`, 'rgba(200,60,40,0.92)')
      this.sideOfRoad(c.start, -halfWidthAt(route, c.start) - 2, 3.4, foot)
      foot.scale.set(1.3 * foot.userData.aspect, 1.3, 1)
      const named = this.landmarks.find((m) => m.kind === 'summit' && Math.abs(m.distance - c.end) < 1)
      const top = textSprite(
        `${named && !named.name.startsWith('Climb ') ? named.name : 'Summit'} · ${Math.round(route.ele[Math.round(c.end / route.step)])} m`,
        'rgba(40,150,90,0.92)'
      )
      this.sideOfRoad(c.end, -halfWidthAt(route, c.end) - 2, 3.4, top)
      top.scale.set(1.3 * top.userData.aspect, 1.3, 1)
      this.scene.add(foot, top)
    })

    this.addLandmarks()
    if (this.venue) return
    this.addArch(Math.min(12, route.total), 0x2f7fd8, 'START')
    if (!this.lapRide) this.addArch(route.total - 4, 0xd8382f, 'FINISH')
  }

  /** Place-name signs on posts where the road enters a village or town, and roadside points of interest. */
  private addLandmarks(): void {
    const posts: THREE.Matrix4[] = []
    const holder = new THREE.Object3D()
    for (const m of this.landmarks) {
      if (m.kind === 'summit') continue
      const place = ['city', 'town', 'village', 'hamlet', 'suburb', 'locality'].includes(m.kind)
      const off = (halfWidthAt(this.route, m.distance) + (place ? 2.2 : 3.2)) * m.side
      const sign = place ? textSprite(m.name, '#ffffff', '#1a1a1a', '#d42020') : textSprite(`${POI_ICON[m.kind] ?? '•'} ${m.name}`, 'rgba(30,70,140,0.9)')
      const height = place ? 2.3 : 2.0
      this.sideOfRoad(m.distance, off, height, sign)
      const size = place ? (m.kind === 'city' || m.kind === 'town' ? 1.5 : 1.2) : 1.0
      sign.scale.set(size * sign.userData.aspect, size, 1)
      this.scene.add(sign)
      this.sideOfRoad(m.distance, off, (height - size / 2) / 2, holder)
      holder.scale.set(1, height - size / 2, 1)
      holder.updateMatrix()
      posts.push(holder.matrix.clone())
    }
    if (!posts.length) return
    const mesh = new THREE.InstancedMesh(new THREE.CylinderGeometry(0.05, 0.05, 1, 6), new THREE.MeshLambertMaterial({ color: 0x9aa0a6 }), posts.length)
    posts.forEach((m, i) => mesh.setMatrixAt(i, m))
    mesh.instanceMatrix.needsUpdate = true
    mesh.frustumCulled = false
    this.scene.add(mesh)
  }

  private addArch(dist: number, color: number, text: string): void {
    const p = sampleAt(this.route, dist)
    const arch = new THREE.Group()
    const mat = new THREE.MeshLambertMaterial({ color })
    const half = halfWidthAt(this.route, dist) + 0.6
    for (const side of [-1, 1]) {
      const post = new THREE.Mesh(new THREE.CylinderGeometry(0.22, 0.22, 5.2, 10), mat)
      post.position.set(side * half, 2.6, 0)
      arch.add(post)
    }
    const beam = new THREE.Mesh(new THREE.BoxGeometry(half * 2 + 0.44, 1.1, 0.5), mat)
    beam.position.y = 5.2
    arch.add(beam)
    arch.position.set(p.x, p.ele, p.z)
    arch.rotation.y = p.heading
    const label = textSprite(text, 'rgba(0,0,0,0)')
    label.position.set(p.x, p.ele + 5.2, p.z)
    label.scale.set(0.95 * label.userData.aspect, 0.95, 1)
    label.renderOrder = 2
    ;(label.material as THREE.SpriteMaterial).depthTest = false
    this.scene.add(arch, label)
  }

  cycleCamera(): void {
    this.camMode = (this.camMode + 1) % CAMERAS.length
  }

  resize(width: number, height: number): void {
    if (width < 2 || height < 2) return
    this.renderer.setSize(width, height, false)
    this.camera.aspect = width / height
    this.camera.updateProjectionMatrix()
  }

  /** On a berm, a rider stands on the slope where they are across the trail and leans with it. */
  /** Riders also lean into bends, by what balances the turn at their speed. */
  private place(group: THREE.Object3D, p: RoutePos, dist: number, lane: number, speed: number): void {
    const [bank, lift] = bankAt(this.route, dist, lane)
    group.position.set(p.x + Math.cos(p.heading) * lane, p.ele + this.layout.roadLift + lift, p.z - Math.sin(p.heading) * lane)
    group.rotation.set(-Math.atan(p.grade), p.heading, Math.atan(bank) + leanAt(this.route, dist, speed), 'YXZ')
  }

  frame(dt: number, f: WorldFrame): void {
    const p = sampleAt(this.route, f.distance, this.pos)
    this.place(this.rider.group, p, f.distance, 0, f.speed)
    this.rider.update(dt, f.speed, f.cadence)

    const seen = new Set<string>()
    f.rivals.forEach((r, i) => {
      seen.add(r.id)
      let other = this.others.get(r.id)
      if (!other) {
        const label = textSprite(r.name, r.ghost ? 'rgba(255,255,255,0.25)' : 'rgba(20,24,32,0.7)')
        other = { model: new RiderModel(r.color, r.ghost), label, lane: (i % 2 ? 1 : -1) * (1.3 + 0.5 * Math.floor(i / 2)) }
        this.others.set(r.id, other)
        this.scene.add(other.model.group, label)
      }
      const gap = this.lapRide ? Math.abs(wrapGap(this.route.total, f.distance, r.distance)) : Math.abs(r.distance - f.distance)
      const visible = gap < 700 && (this.lapRide || (r.distance > 0 && r.distance < this.route.total))
      other.model.group.visible = visible
      other.label.visible = visible && gap < 250 && gap > 12
      if (!visible) return
      const op = sampleAt(this.route, r.distance, this.otherPos)
      // Kept on the road where it is narrow.
      const room = Math.max(0.4, halfWidthAt(this.route, r.distance) - 0.6)
      this.place(other.model.group, op, r.distance, Math.sign(other.lane) * Math.min(Math.abs(other.lane), room), r.speed)
      other.model.update(dt, r.speed, r.speed > 0.5 ? 85 : 0)
      other.label.position.copy(other.model.group.position)
      other.label.position.y += 2.3
      // Scale with distance from the camera so labels stay a steady, modest size on screen.
      const size = Math.max(0.3, Math.min(3, other.label.position.distanceTo(this.camera.position) / 55))
      other.label.scale.set(size * other.label.userData.aspect, size, 1)
    })
    for (const [id, other] of this.others) {
      if (seen.has(id)) continue
      this.scene.remove(other.model.group, other.label)
      other.model.dispose()
      this.others.delete(id)
    }

    this.terrain.update(p.x, p.z)
    this.barriers?.update(f.distance, this.lapRide ? this.route.total : undefined)
    this.updateCamera(dt, p, f.distance)
    this.sky.position.copy(this.camera.position)
    // The rider's lamp, just ahead and above, lights the road at night.
    this.lamp.position.set(p.x + Math.sin(p.heading) * 6, p.ele + 3, p.z + Math.cos(p.heading) * 6)
    this.precipitation?.update(dt, this.camera.position, f.speed, p.heading)
    this.renderer.render(this.scene, this.camera)
  }

  /** What the last frame drew, for the automated check: triangles and draw calls. */
  drawn(): { triangles: number; calls: number } {
    const { triangles, calls } = this.renderer.info.render
    return { triangles, calls }
  }

  private updateCamera(dt: number, p: RoutePos, dist: number): void {
    // Ease the camera's heading so hairpins swing round rather than snap.
    if (this.camHeading === null) this.camHeading = p.heading
    let dh = p.heading - this.camHeading
    dh = Math.atan2(Math.sin(dh), Math.cos(dh))
    this.camHeading += dh * (1 - Math.exp(-dt * 2.2))
    const fx = Math.sin(this.camHeading)
    const fz = Math.cos(this.camHeading)
    let c = CAMERAS[this.camMode]
    let tx = p.x - fx * c.back + fz * c.side
    let tz = p.z - fz * c.back - fx * c.side
    let ty = p.ele + c.up
    // In a tunnel there is only one place for the camera: on the road, close behind
    // the rider. It drops in a little before the mouth and stays until it is out again.
    const back = Math.max(c.back, CAMERAS[0].back)
    if (this.underCover(dist - back - 6, dist + 30)) {
      c = CAMERAS[0]
      const behind = sampleAt(this.route, this.lapRide ? wrapDist(this.route.total, dist - c.back) : Math.max(0, dist - c.back), this.camPos)
      tx = behind.x
      tz = behind.z
      ty = behind.ele + c.up
    }
    // Never let a hillside swallow the camera.
    ty = Math.max(ty, (this.terrain.heightAt(tx, tz) ?? -Infinity) + 1.4)
    const k = this.camInit ? 1 - Math.exp(-dt * 4) : 1
    this.camInit = true
    const cam = this.camera.position
    cam.set(cam.x + (tx - cam.x) * k, cam.y + (ty - cam.y) * k, cam.z + (tz - cam.z) * k)
    const lx = p.x + fx * c.lookAhead
    const lz = p.z + fz * c.lookAhead
    const ly = p.ele + c.lookUp + p.grade * c.lookAhead
    this.lookAt.set(this.lookAt.x + (lx - this.lookAt.x) * k, this.lookAt.y + (ly - this.lookAt.y) * k, this.lookAt.z + (lz - this.lookAt.z) * k)
    this.camera.lookAt(this.lookAt)
  }

  dispose(): void {
    this.terrain.dispose()
    this.rider.dispose()
    this.precipitation?.dispose()
    for (const other of this.others.values()) other.model.dispose()
    this.scene.traverse((obj) => {
      const mesh = obj as THREE.Mesh
      mesh.geometry?.dispose()
      const materials = Array.isArray(mesh.material) ? mesh.material : mesh.material ? [mesh.material] : []
      for (const m of materials) {
        ;(m as THREE.MeshLambertMaterial).map?.dispose()
        m.dispose()
      }
    })
    this.renderer.dispose()
  }
}
