// Mirrors core/src/protocol.rs. See docs/PROTOCOL.md.
//
// PalmLite: only trackpad, keyboard and media control exist on the wire.

export const PROTOCOL_VERSION = 2

/** Binary frame types (little-endian). */
export const Op = {
  Move: 0x01,
  Scroll: 0x02,
  Fling: 0x03,
  Touch: 0x04,
  Gesture: 0x05,
} as const

/** Trackpad gestures apps handle themselves, sent with `Op.Gesture`. */
export const GestureKind = {
  Zoom: 1,
  Rotate: 2,
  SmartZoom: 3,
} as const
export type GestureKind = (typeof GestureKind)[keyof typeof GestureKind]

export const ScrollPhase = {
  None: 0,
  Began: 1,
  Changed: 2,
  Ended: 4,
  Cancelled: 8,
} as const

/**
 * Wire modifier bits. A plain bit means either side (the left key unless the
 * right one is already held); a right-side bit means that exact key.
 */
export const Mod = {
  Command: 1,
  Shift: 2,
  Option: 4,
  Control: 8,
  Fn: 16,
  RightCommand: 0x100,
  RightShift: 0x200,
  RightOption: 0x400,
  RightControl: 0x800,
} as const

export type MouseButton = 'left' | 'right' | 'middle' | 'back' | 'forward'
export type PressOp = 'down' | 'up' | 'click'
export type MediaKey =
  | 'volumeUp'
  | 'volumeDown'
  | 'mute'
  | 'brightnessUp'
  | 'brightnessDown'
  | 'playPause'
  | 'next'
  | 'previous'
  | 'fastForward'
  | 'rewind'
  | 'illuminationUp'
  | 'illuminationDown'
  | 'illuminationToggle'

/** `unicode`: text events, independent of the Mac's layout. `keystrokes`: real key presses. */
export type TextMode = 'unicode' | 'keystrokes'

export interface DeviceInfo {
  id: string
  name: string
  model: string
}

export type AuthRequest =
  /** Reconnect with the token issued at pairing. */
  | { method: 'token'; token: string }
  /** The one-time code from the pairing QR code. */
  | { method: 'pair'; code: string }

export type ClientMessage =
  | { t: 'hello'; v: number; device: DeviceInfo; auth: AuthRequest; remember: boolean }
  | { t: 'ping'; id: number }
  /** Modifiers in `mods` are held only for this key. */
  | { t: 'key'; code: number; down: boolean; mods?: number; repeat?: boolean }
  | { t: 'tap'; code: number; mods?: number }
  | { t: 'button'; button: MouseButton; op: PressOp; mods?: number }
  | { t: 'media'; key: MediaKey; op: PressOp }
  | { t: 'text'; text: string; mode?: TextMode }
  /** Live typing: delete `delete` characters before the caret, then type `insert`. */
  | { t: 'edit'; delete: number; insert: string }
  | { t: 'release' }
  | { t: 'volume'; value?: number; muted?: boolean }

export interface HostInfo {
  name: string
  version: string
  os: string
}

export interface Features {
  secure: boolean
  permission: boolean
}

export interface KeyCap {
  code: number
  base: string
  shift: string
  option?: string
  optionShift?: string
  /** Bit mask of levels that are dead keys (1 base, 2 shift, 4 option, 8 option-shift). */
  dead?: number
}

export interface KeyboardLayout {
  id: string
  name: string
  iso: boolean
  keys: KeyCap[]
}

export interface VolumeState {
  value: number
  muted: boolean
}

/**
 * `unknown`: the token is unknown, expired or revoked; pair again.
 * `expiredCode`: the QR code expired or was already used.
 * `incompatible`: this page and the Mac speak different protocol versions.
 */
export type DenyReason = 'unknown' | 'expiredCode' | 'incompatible'

export type NoticeLevel = 'info' | 'warning' | 'error'

export type ServerMessage =
  | {
      t: 'welcome'
      v: number
      host: HostInfo
      token?: string
      features: Features
      layout?: KeyboardLayout
      volume?: VolumeState
      paused: boolean
      capsLock: boolean
    }
  | { t: 'denied'; reason: DenyReason }
  | { t: 'pong'; id: number }
  | { t: 'layout'; layout: KeyboardLayout }
  | ({ t: 'volume' } & VolumeState)
  /** The current output device has no software volume (e.g. HDMI). */
  | { t: 'volumeUnavailable' }
  | { t: 'paused'; paused: boolean }
  | { t: 'capsLock'; on: boolean }
  | { t: 'features'; features: Features }
  | { t: 'notice'; level: NoticeLevel; code: string; message: string }
  /** `reconnect`: the Mac only stopped or restarted its server, so retry with the token. */
  | { t: 'bye'; reason: string; reconnect?: boolean }

export function encodeMove(dx: number, dy: number): ArrayBuffer {
  const buf = new ArrayBuffer(9)
  const view = new DataView(buf)
  view.setUint8(0, Op.Move)
  view.setFloat32(1, dx, true)
  view.setFloat32(5, dy, true)
  return buf
}

export function encodeScroll(phase: number, dx: number, dy: number): ArrayBuffer {
  const buf = new ArrayBuffer(10)
  const view = new DataView(buf)
  view.setUint8(0, Op.Scroll)
  view.setUint8(1, phase)
  view.setFloat32(2, dx, true)
  view.setFloat32(6, dy, true)
  return buf
}

export function encodeFling(vx: number, vy: number): ArrayBuffer {
  const buf = new ArrayBuffer(9)
  const view = new DataView(buf)
  view.setUint8(0, Op.Fling)
  view.setFloat32(1, vx, true)
  view.setFloat32(5, vy, true)
  return buf
}

export function encodeGesture(kind: GestureKind, phase: number, value: number): ArrayBuffer {
  const buf = new ArrayBuffer(7)
  const view = new DataView(buf)
  view.setUint8(0, Op.Gesture)
  view.setUint8(1, kind)
  view.setUint8(2, phase)
  view.setFloat32(3, value, true)
  return buf
}

export function encodeTouch(): ArrayBuffer {
  return new Uint8Array([Op.Touch]).buffer
}
