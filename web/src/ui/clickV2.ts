import type { ClickV2Button, ControllerAction } from '../types'

const CONTROLS = 'button, a[href], select, summary, input[type="checkbox"], input[type="radio"], [role="button"][tabindex]'
const DIRECTIONS = {
  left: [-1, 0],
  up: [0, -1],
  right: [1, 0],
  down: [0, 1]
} as const

type Direction = keyof typeof DIRECTIONS
type RideAction = Extract<ControllerAction, 'shiftHarder' | 'shiftEasier' | 'camera' | 'lap'>

const RIDE_ACTIONS: Record<Extract<ClickV2Button, 'plus' | 'minus' | 'y' | 'z'>, RideAction> = {
  plus: 'shiftHarder',
  minus: 'shiftEasier',
  y: 'camera',
  z: 'lap'
}

function visible(el: HTMLElement): boolean {
  return !!el.getClientRects().length && getComputedStyle(el).visibility === 'visible' && !el.closest('[inert], [hidden], [aria-hidden="true"]')
}

function enabled(el: HTMLElement): boolean {
  return visible(el) && !el.matches(':disabled, [aria-disabled="true"]') && el.tabIndex >= 0
}

function modalScope(): HTMLElement | undefined {
  let top: HTMLElement | undefined
  let topLayer = -Infinity
  for (const modal of document.querySelectorAll<HTMLElement>('[data-click-v2-modal]')) {
    if (!visible(modal)) continue
    const backdrop = modal.closest('.modal-backdrop, .ride-overlay')
    const layer = backdrop ? Number(getComputedStyle(backdrop).zIndex) || 0 : 0
    if (layer >= topLayer) {
      top = modal
      topLayer = layer
    }
  }
  return top
}

function directionalTarget(current: HTMLElement, candidates: HTMLElement[], direction: Direction): HTMLElement | undefined {
  const box = current.getBoundingClientRect()
  const x = box.left + box.width / 2
  const y = box.top + box.height / 2
  const [dx, dy] = DIRECTIONS[direction]
  let best: HTMLElement | undefined
  let bestScore = Infinity
  let bestInLane = false
  for (const candidate of candidates) {
    if (candidate === current) continue
    const next = candidate.getBoundingClientRect()
    const offsetX = next.left + next.width / 2 - x
    const offsetY = next.top + next.height / 2 - y
    const forward = offsetX * dx + offsetY * dy
    if (forward <= 1) continue
    const sideways = Math.abs(offsetX * dy + offsetY * dx)
    const lanePenalty = Math.max(0, sideways - (dx ? (box.height + next.height) / 2 : (box.width + next.width) / 2))
    const inLane = lanePenalty === 0
    const score = Math.hypot(forward, sideways) + 2 * lanePenalty
    if ((inLane && !bestInLane) || (inLane === bestInLane && score < bestScore)) {
      best = candidate
      bestScore = score
      bestInLane = inLane
    }
  }
  return best
}

/** Move and activate real in-app controls from Bluetooth events. */
export function createClickV2Navigation(back: () => void, rideAction?: (action: RideAction) => void): (button: ClickV2Button) => void {
  let highlight: HTMLElement | undefined
  let select: { element: HTMLSelectElement; original: number } | undefined

  const clearHighlight = (): void => {
    highlight?.removeAttribute('data-click-v2-focus')
    highlight = undefined
  }

  const closeSelect = (commit: boolean): void => {
    if (!select) return
    const { element, original } = select
    select = undefined
    element.removeAttribute('data-click-v2-select')
    if (!commit) element.selectedIndex = original
    else if (element.selectedIndex !== original) element.dispatchEvent(new Event('change', { bubbles: true }))
  }

  const focus = (el: HTMLElement | undefined): void => {
    if (!el) return
    if (highlight !== el) {
      clearHighlight()
      highlight = el
      el.dataset.clickV2Focus = ''
      el.addEventListener(
        'blur',
        () => {
          if (select?.element === el) closeSelect(false)
          if (highlight === el) clearHighlight()
        },
        { once: true }
      )
    }
    el.focus({ preventScroll: true })
    el.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }

  return (button) => {
    const modal = modalScope()
    const scope = modal ?? document
    if (button === 'plus' || button === 'minus' || button === 'y' || button === 'z') {
      if (!modal) rideAction?.(RIDE_ACTIONS[button])
      return
    }

    const controls = Array.from(scope.querySelectorAll<HTMLElement>(CONTROLS)).filter(enabled)
    const active = controls.find((el) => el === document.activeElement)
    const cancel = controls.find((el) => el.hasAttribute('data-click-v2-back'))
    const initial = () => cancel ?? controls.find((el) => el.matches('.topbar .tab.active')) ?? controls[0]

    if (select && select.element !== active) closeSelect(false)
    if (button === 'b') {
      if (select) closeSelect(false)
      else if (modal) cancel?.click()
      else back()
      return
    }
    if (button === 'a') {
      if (select) closeSelect(true)
      else if (!active) focus(initial())
      else if (active instanceof HTMLSelectElement) {
        select = { element: active, original: active.selectedIndex }
        active.dataset.clickV2Select = ''
        if (highlight !== active) focus(active)
      } else active.click()
      return
    }
    if (select) {
      const { element } = select
      const step = button === 'up' || button === 'left' ? -1 : 1
      for (let i = element.selectedIndex + step; i >= 0 && i < element.options.length; i += step) {
        if (!element.options[i].matches(':disabled, [hidden]')) {
          element.selectedIndex = i
          break
        }
      }
      return
    }
    focus(active ? directionalTarget(active, controls, button) : initial())
  }
}
