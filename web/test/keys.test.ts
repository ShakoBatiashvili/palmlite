import { describe, expect, it } from 'vitest'
import { Key, LabelMap, keyboardRows, modsLabel, plainMods } from '../src/lib/keys'
import { Mod } from '../src/lib/protocol'
import { migrate } from '../src/lib/settings'

describe('layout labels', () => {
  it('labels right-side modifiers like the left ones', () => {
    expect(plainMods(Mod.RightShift | Mod.Command)).toBe(Mod.Shift | Mod.Command)
    expect(new LabelMap().label(Key.Two, Mod.RightShift)).toBe('@')
    expect(modsLabel(Mod.RightCommand | Mod.Shift)).toBe('⇧⌘')
    const bottom = keyboardRows(false).at(-1)!
    const rightCommand = bottom.find((k) => k.kind === 'mod' && k.code === Key.RightCommand)
    expect(rightCommand?.kind === 'mod' && rightCommand.mod).toBe(Mod.RightCommand)
  })

  it('defaults to US and follows the Mac layout when known', () => {
    const us = new LabelMap()
    expect(us.label(Key.Q, 0)).toBe('Q')
    expect(us.label(Key.Two, Mod.Shift)).toBe('@')
    const azerty = new LabelMap({
      id: 'fr',
      name: 'French',
      iso: true,
      keys: [
        { code: Key.Q, base: 'a', shift: 'A' },
        { code: Key.A, base: 'q', shift: 'Q', option: '‡' },
        { code: Key.E, base: 'e', shift: 'E', option: '´' },
      ],
    })
    expect(azerty.label(Key.Q, 0)).toBe('A')
    expect(azerty.forChar('q')).toEqual({ code: Key.A, mods: 0 })
    expect(azerty.forChar('Q')).toEqual({ code: Key.A, mods: Mod.Shift })
    expect(azerty.forChar('‡')).toEqual({ code: Key.A, mods: Mod.Option })
  })

  it('lists modifiers in Mac order', () => {
    expect(modsLabel(Mod.Command | Mod.Shift)).toBe('⇧⌘')
    expect(modsLabel(Mod.Control | Mod.Option | Mod.Fn)).toBe('⌃⌥fn')
  })

  it('uses key symbols that phones draw as text, not emoji', () => {
    const symbols = [
      ...[false, true].flatMap((iso) => keyboardRows(iso).flat()).flatMap((spec) => ('symbol' in spec ? [spec.symbol] : [])),
      modsLabel(Mod.Control | Mod.Option | Mod.Shift | Mod.Command),
    ]
    for (const symbol of symbols) expect(symbol, symbol).not.toMatch(/\p{Extended_Pictographic}/u)
  })
})

describe('settings', () => {
  it('drops malformed values and clamps ranges', () => {
    const s = migrate({ pointerSpeed: 99, naturalScroll: 'yes', threeFinger: { up: null, sideways: 1 }, bogus: true })
    expect(s.pointerSpeed).toBe(4)
    expect(s.naturalScroll).toBe(true)
    expect(s.threeFinger.up).toBeNull()
    expect(s.threeFinger.down).toBe('appExpose')
    expect('bogus' in s).toBe(false)
  })
})
