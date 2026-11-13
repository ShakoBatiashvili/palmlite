import { describe, expect, it } from 'vitest'
import { defaultSettings, migrate } from '../src/lib/settings'

describe('migrating stored settings', () => {
  it('keeps other settings when a gesture map is null', () => {
    const out = migrate({ pointerSpeed: 2, theme: 'light', threeFinger: null, fourFinger: null })
    expect(out.pointerSpeed).toBe(2)
    expect(out.theme).toBe('light')
    expect(out.threeFinger).toEqual(defaultSettings().threeFinger)
    expect(out.fourFinger).toEqual(defaultSettings().fourFinger)
  })

  it('keeps known gesture slots holding a known shortcut, and drops the rest', () => {
    const out = migrate({
      threeFinger: { up: null, down: 'nope', left: 'fullscreen', tap: { kind: 'shell', command: 'true' }, extra: null },
    })
    expect(out.threeFinger.up).toBeNull()
    expect(out.threeFinger.down).toEqual(defaultSettings().threeFinger.down)
    expect(out.threeFinger.left).toBe('fullscreen')
    // A CmdPalm action object is not a shortcut.
    expect(out.threeFinger.tap).toEqual(defaultSettings().threeFinger.tap)
    expect(out.threeFinger).not.toHaveProperty('extra')
    expect(migrate({ fourFinger: { up: 'toString' } }).fourFinger.up).toEqual(defaultSettings().fourFinger.up)
  })

  it('drops values of the wrong type or outside the choices', () => {
    const out = migrate({ theme: 'sepia', haptics: 'yes', scrollSpeed: 99, scrollStripWidth: 'huge' })
    expect(out.theme).toBe('system')
    expect(out.scrollStripWidth).toBe('normal')
    expect(out.haptics).toBe(true)
    expect(out.scrollSpeed).toBe(4)
  })

  it('drops choices that only removed features offered', () => {
    const out = migrate({ tab: 'deck', keyboard: 'custom', textMode: 'paste', deckButtonSize: 1.2, deckPage: 'p' })
    expect(out.tab).toBe('trackpad')
    expect(out.keyboard).toBe('auto')
    expect(out.textMode).toBe('unicode')
    expect(out).not.toHaveProperty('deckButtonSize')
    expect(out).not.toHaveProperty('deckPage')
    expect(migrate({ tab: 'apps' }).tab).toBe('trackpad')
  })

  it('keeps the device name short', () => {
    expect(migrate({ deviceName: 'x'.repeat(100) }).deviceName).toHaveLength(40)
  })
})
