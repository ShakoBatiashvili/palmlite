import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let conn: typeof import('../src/lib/connection')
let input: typeof import('../src/lib/input')

beforeEach(async () => {
  vi.stubGlobal('WebSocket', FakeSocket)
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('palmlite.token', 'saved')
  vi.resetModules()
  conn = await import('../src/lib/connection')
  input = await import('../src/lib/input')
})

afterEach(() => {
  conn.disconnect(false)
  vi.unstubAllGlobals()
})

function connect() {
  conn.connect()
  const socket = lastSocket()
  socket.open()
  socket.receive(welcome)
  socket.sent.length = 0
  return socket
}

describe('gesture and top-row shortcuts', () => {
  it('press ordinary keys, clicks and media keys', async () => {
    const socket = connect()
    const { Key } = await import('../src/lib/keys')
    const { Mod } = await import('../src/lib/protocol')
    input.pressShortcut('missionControl')
    input.pressShortcut('spaceLeft')
    input.pressShortcut('middleClick')
    input.pressShortcut('playPause')
    expect(socket.sent).toEqual([
      { t: 'tap', code: Key.Up, mods: Mod.Control },
      { t: 'tap', code: Key.Left, mods: Mod.Control },
      { t: 'button', button: 'middle', op: 'click' },
      { t: 'media', key: 'playPause', op: 'click' },
    ])
  })

  it('find letter keys on the Mac’s layout', async () => {
    const socket = connect()
    const { Key } = await import('../src/lib/keys')
    const { Mod } = await import('../src/lib/protocol')
    input.pressShortcut('fullscreen')
    // Dvorak types f with the key in QWERTY's Y position.
    socket.receive({ t: 'layout', layout: { id: 'dvorak', name: 'Dvorak', iso: false, keys: [{ code: Key.F, base: 'u', shift: 'U' }, { code: Key.Y, base: 'f', shift: 'F' }] } })
    input.pressShortcut('fullscreen')
    expect(socket.sent).toEqual([
      { t: 'tap', code: Key.F, mods: Mod.Control | Mod.Command },
      { t: 'tap', code: Key.Y, mods: Mod.Control | Mod.Command },
    ])
  })
})

describe('text too long for the Mac', () => {
  it('is not sent, and says why', () => {
    const socket = connect()
    const long = 'é'.repeat(2049)
    expect(input.typeText(long)).toBe(false)
    expect(input.sendText(long, 'unicode')).toBe(false)
    expect(input.edit(0, long)).toBe(false)
    expect(input.edit(4097, '')).toBe(false)
    expect(socket.sent).toEqual([])
    expect(conn.state.notices.at(-1)).toMatchObject({ level: 'warning', code: 'tooLong' })

    expect(input.typeText('é'.repeat(2048))).toBe(true)
    expect(socket.sent).toEqual([{ t: 'text', text: 'é'.repeat(2048), mode: 'unicode' }])
  })
})
