// Settings kept on this device only. Nothing here is sent to the Mac except
// the device name and whether to remember the pairing, in the hello message.

import { reactive, watch } from 'vue'
import type { TextMode } from './protocol'
import { isShortcut, type Shortcut } from './shortcuts'

export type GestureSlot = 'left' | 'right' | 'up' | 'down' | 'tap' | 'pinchIn' | 'pinchOut'
export type GestureMap = Record<GestureSlot, Shortcut | null>

export interface Settings {
  version: 1
  pointerSpeed: number
  pointerAcceleration: number
  tapToClick: boolean
  twoFingerTapRightClick: boolean
  longPress: 'drag' | 'rightClick' | 'off'
  tapAndDrag: boolean
  dragLock: boolean
  clickButtons: boolean
  scrollSpeed: number
  naturalScroll: boolean
  momentum: boolean
  scrollStrip: 'short' | 'long' | 'off'
  scrollStripSide: 'right' | 'left'
  scrollStripWidth: 'normal' | 'wide' | 'wider'
  /** The strip runs along the screen edge instead of inside the trackpad. */
  scrollStripEdge: boolean
  scrollHold: boolean
  pinchToZoom: boolean
  /** Pinching zooms smoothly like a Mac trackpad, or presses ⌘+ and ⌘−. */
  pinchStyle: 'smooth' | 'keys'
  rotateGesture: boolean
  smartZoom: boolean
  threeFingerDrag: boolean
  threeFinger: GestureMap
  fourFinger: GestureMap
  keyboard: 'auto' | 'mac' | 'phone'
  functionRow: 'media' | 'function'
  /** On a phone held upright, the Mac keyboard fills the screen turned on its side. */
  sidewaysKeyboard: boolean
  /** Which way the phone is turned to read it. */
  sidewaysTurn: 'left' | 'right'
  keyRepeat: boolean
  textMode: TextMode
  liveTyping: boolean
  haptics: boolean
  /** A tap felt on each key press. */
  keyHaptics: boolean
  theme: 'system' | 'dark' | 'light'
  keepAwake: boolean
  showTouches: boolean
  rememberDevice: boolean
  deviceName: string
  showAdvanced: boolean
  tab: Tab
}

export type Tab = 'trackpad' | 'keyboard' | 'media'

export function defaultSettings(): Settings {
  return {
    version: 1,
    pointerSpeed: 1.2,
    pointerAcceleration: 0.6,
    tapToClick: true,
    twoFingerTapRightClick: true,
    longPress: 'drag',
    tapAndDrag: true,
    dragLock: false,
    clickButtons: true,
    scrollSpeed: 1,
    naturalScroll: true,
    momentum: true,
    scrollStrip: 'short',
    scrollStripSide: 'right',
    scrollStripWidth: 'normal',
    scrollStripEdge: false,
    scrollHold: true,
    pinchToZoom: true,
    pinchStyle: 'smooth',
    rotateGesture: true,
    smartZoom: false,
    threeFingerDrag: false,
    threeFinger: {
      up: 'missionControl',
      down: 'appExpose',
      // Swiping left reveals the space to the right, as on a Mac trackpad.
      left: 'spaceRight',
      right: 'spaceLeft',
      tap: 'middleClick',
      pinchIn: null,
      pinchOut: null,
    },
    fourFinger: {
      up: null,
      down: 'showDesktop',
      left: 'nextTab',
      right: 'previousTab',
      tap: null,
      pinchIn: null,
      // As on a Mac trackpad: thumb and three fingers spread apart.
      pinchOut: 'showDesktop',
    },
    keyboard: 'auto',
    functionRow: 'media',
    sidewaysKeyboard: false,
    sidewaysTurn: 'left',
    keyRepeat: true,
    textMode: 'unicode',
    liveTyping: true,
    haptics: true,
    keyHaptics: true,
    theme: 'system',
    keepAwake: true,
    showTouches: true,
    rememberDevice: true,
    deviceName: '',
    showAdvanced: false,
    tab: 'trackpad',
  }
}

const KEY = 'palmlite.settings'

const clamp = (value: unknown, lo: number, hi: number, fallback: number) =>
  typeof value === 'number' && Number.isFinite(value) ? Math.min(hi, Math.max(lo, value)) : fallback

// A value saved by a newer or older version may no longer be offered.
const CHOICES: Partial<Record<keyof Settings, readonly string[]>> = {
  longPress: ['drag', 'rightClick', 'off'],
  scrollStrip: ['short', 'long', 'off'],
  scrollStripSide: ['right', 'left'],
  scrollStripWidth: ['normal', 'wide', 'wider'],
  pinchStyle: ['smooth', 'keys'],
  keyboard: ['auto', 'mac', 'phone'],
  functionRow: ['media', 'function'],
  sidewaysTurn: ['left', 'right'],
  textMode: ['unicode', 'keystrokes'],
  theme: ['system', 'dark', 'light'],
  tab: ['trackpad', 'keyboard', 'media'],
}

/** Merge stored values over defaults, dropping anything malformed. */
export function migrate(raw: unknown): Settings {
  const defaults = defaultSettings()
  if (!raw || typeof raw !== 'object') return defaults
  const stored = raw as Partial<Record<keyof Settings, unknown>>
  const out: Settings = { ...defaults }
  for (const key of Object.keys(defaults) as (keyof Settings)[]) {
    const value = stored[key]
    const fallback = defaults[key]
    if (value === undefined || typeof value !== typeof fallback) continue
    if (CHOICES[key] && !CHOICES[key].includes(value as string)) continue
    if (fallback !== null && typeof fallback === 'object') {
      // Gesture maps: keep known slots holding a known shortcut or nothing.
      if (value === null) continue
      const map = { ...(fallback as GestureMap) }
      for (const slot of Object.keys(map) as GestureSlot[]) {
        const shortcut = (value as Record<string, unknown>)[slot]
        if (shortcut === null || isShortcut(shortcut)) map[slot] = shortcut
      }
      ;(out as unknown as Record<string, unknown>)[key] = map
    } else {
      ;(out as unknown as Record<string, unknown>)[key] = value
    }
  }
  out.pointerSpeed = clamp(out.pointerSpeed, 0.2, 4, defaults.pointerSpeed)
  out.pointerAcceleration = clamp(out.pointerAcceleration, 0, 1, defaults.pointerAcceleration)
  out.scrollSpeed = clamp(out.scrollSpeed, 0.2, 4, defaults.scrollSpeed)
  out.deviceName = out.deviceName.slice(0, 40)
  return out
}

function load(): Settings {
  try {
    return migrate(JSON.parse(localStorage.getItem(KEY) ?? 'null'))
  } catch {
    return defaultSettings()
  }
}

export const settings = reactive<Settings>(load())

let saveTimer: ReturnType<typeof setTimeout> | undefined
function store() {
  clearTimeout(saveTimer)
  saveTimer = undefined
  try {
    localStorage.setItem(KEY, JSON.stringify(settings))
  } catch {
    // Private browsing or full storage: settings last for this session.
  }
}
watch(
  settings,
  () => {
    clearTimeout(saveTimer)
    saveTimer = setTimeout(store, 150)
  },
  { deep: true },
)
if (typeof document !== 'undefined') {
  // A hidden page can be closed before the delay runs out.
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden' && saveTimer !== undefined) store()
  })
}

export function resetSettings(section?: (keyof Settings)[]) {
  const defaults = defaultSettings()
  const keys = section ?? (Object.keys(defaults) as (keyof Settings)[])
  for (const key of keys) {
    if (key === 'deviceName' || key === 'tab') continue
    ;(settings as unknown as Record<string, unknown>)[key] = structuredClone(defaults[key])
  }
}
