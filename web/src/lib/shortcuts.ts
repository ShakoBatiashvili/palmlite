// Mac shortcuts that multi-finger gestures and the keyboard's top row can
// press. Each one is an ordinary key combo, mouse click or media key, so the
// Mac does nothing that pressing those keys on its own keyboard wouldn't.
// `pressShortcut` in input.ts sends them.

import { Key } from './keys'
import { Mod, type MediaKey, type MouseButton } from './protocol'

export type ShortcutPress =
  /** `char` presses the key for that character on the Mac's layout, falling back to `code`. */
  | { code: number; mods: number; char?: string }
  | { button: MouseButton }
  | { media: MediaKey }

export const SHORTCUTS = {
  missionControl: { label: 'Mission Control', code: Key.Up, mods: Mod.Control },
  appExpose: { label: 'App windows', code: Key.Down, mods: Mod.Control },
  showDesktop: { label: 'Show desktop', code: Key.F11, mods: 0 },
  spaceLeft: { label: 'Space on the left', code: Key.Left, mods: Mod.Control },
  spaceRight: { label: 'Space on the right', code: Key.Right, mods: Mod.Control },
  spotlight: { label: 'Spotlight', code: Key.Space, mods: Mod.Command },
  appSwitcher: { label: 'Previous app', code: Key.Tab, mods: Mod.Command },
  fullscreen: { label: 'Full screen', code: Key.F, char: 'f', mods: Mod.Control | Mod.Command },
  nextTab: { label: 'Next tab', code: Key.Tab, mods: Mod.Control },
  previousTab: { label: 'Previous tab', code: Key.Tab, mods: Mod.Control | Mod.Shift },
  back: { label: 'Back', code: Key.LeftBracket, mods: Mod.Command },
  forward: { label: 'Forward', code: Key.RightBracket, mods: Mod.Command },
  playPause: { label: 'Play / pause', media: 'playPause' },
  middleClick: { label: 'Middle click', button: 'middle' },
} as const satisfies Record<string, { label: string } & ShortcutPress>

export type Shortcut = keyof typeof SHORTCUTS

export const SHORTCUT_NAMES = Object.keys(SHORTCUTS) as Shortcut[]

export function isShortcut(value: unknown): value is Shortcut {
  return typeof value === 'string' && Object.hasOwn(SHORTCUTS, value)
}
