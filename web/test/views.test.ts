import { mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let conn: typeof import('../src/lib/connection')

function connected() {
  conn.connect()
  lastSocket().open()
  lastSocket().receive(welcome)
  return lastSocket()
}

beforeEach(async () => {
  vi.useFakeTimers()
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal('fetch', () => Promise.reject(new Error('offline')))
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('palmlite.token', 'saved')
  vi.resetModules()
  conn = await import('../src/lib/connection')
})

afterEach(() => {
  conn.disconnect(false)
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('ConnectView', () => {
  it('offers to reconnect after disconnecting from Settings', async () => {
    connected()
    conn.disconnect(false)
    const { default: ConnectView } = await import('../src/views/ConnectView.vue')
    const view = mount(ConnectView)
    await nextTick()
    expect(view.text()).toContain('Disconnected from the Mac.')
    const reconnect = view.findAll('button').find((b) => b.text() === 'Reconnect')!
    await reconnect.trigger('click')
    expect(FakeSocket.all).toHaveLength(2)
    expect(conn.state.status).toBe('connecting')
    view.unmount()
  })

  async function connectView() {
    const { default: ConnectView } = await import('../src/views/ConnectView.vue')
    return mount(ConnectView)
  }

  it('points to the pairing QR code on the Mac, with no PIN to type', async () => {
    localStorage.clear()
    const view = await connectView()
    expect(view.text()).toContain('pairing QR code is on the Mac')
    expect(view.find('input[inputmode="numeric"]').exists()).toBe(false)
    expect(view.findAll('button').some((b) => /approve/i.test(b.text()))).toBe(false)
    view.unmount()
  })

  it('explains an expired or used pairing code', async () => {
    localStorage.clear()
    const view = await connectView()
    conn.connect({ method: 'pair', code: 'abc' })
    lastSocket().open()
    lastSocket().receive({ t: 'denied', reason: 'expiredCode' })
    await nextTick()
    expect(view.find('[role="alert"]').text()).toBe('That pairing code expired or was already used. Scan the QR code on the Mac again.')
    view.unmount()
  })

  it('offers to reload a page that doesn’t match the Mac', async () => {
    const view = await connectView()
    conn.connect()
    lastSocket().open()
    lastSocket().receive({ t: 'denied', reason: 'incompatible' })
    await nextTick()
    expect(view.find('[role="alert"]').text()).toContain('doesn’t match the PalmLite version on the Mac')
    expect(view.findAll('button').some((b) => b.text() === 'Reload')).toBe(true)
    view.unmount()
  })

  it('asks to pair again when the Mac no longer knows this device', async () => {
    const view = await connectView()
    conn.connect()
    lastSocket().open()
    lastSocket().receive({ t: 'denied', reason: 'unknown' })
    await nextTick()
    expect(view.find('[role="alert"]').text()).toContain('no longer paired')
    expect(view.findAll('button').some((b) => b.text() === 'Reconnect')).toBe(false)
    view.unmount()
  })
})

describe('KeyboardView', () => {
  it('offers only the Mac keyboard and typing', async () => {
    connected()
    const { default: KeyboardView } = await import('../src/views/KeyboardView.vue')
    const view = mount(KeyboardView, { attachTo: document.body })
    expect(view.findAll('[role="radio"]').map((b) => b.text())).toEqual(['Mac', 'Type'])
    view.unmount()
  })
})

describe('Composer live typing', () => {
  async function composer() {
    const { settings } = await import('../src/lib/settings')
    settings.liveTyping = true
    const { default: Composer } = await import('../src/components/Composer.vue')
    const view = mount(Composer)
    const field = view.find('textarea')
    const type = (value: string) => field.setValue(value)
    return { view, field, type }
  }

  const edits = (socket: FakeSocket) => socket.sent.filter((m) => m.t === 'edit')

  it('does not count text the Mac never got as typed', async () => {
    const first = connected()
    const { view, field, type } = await composer()
    await type('ab')
    expect(edits(first)).toEqual([{ t: 'edit', delete: 0, insert: 'ab' }])

    first.drop()
    await type('abc')
    expect(conn.state.status).toBe('reconnecting')

    vi.advanceTimersByTime(1000)
    const second = lastSocket()
    second.open()
    second.receive(welcome)
    await nextTick()
    expect((field.element as HTMLTextAreaElement).value).toBe('')

    await type('x')
    expect(edits(second)).toEqual([{ t: 'edit', delete: 0, insert: 'x' }])
    view.unmount()
  })

  it('takes back an insert too long for the Mac, and keeps typing', async () => {
    const socket = connected()
    const { view, field, type } = await composer()
    await type('ab')
    await type(`ab${'x'.repeat(5000)}`)
    expect((field.element as HTMLTextAreaElement).value).toBe('ab')
    expect(conn.state.notices.at(-1)?.code).toBe('tooLong')
    await type('abc')
    expect(edits(socket)).toEqual([
      { t: 'edit', delete: 0, insert: 'ab' },
      { t: 'edit', delete: 0, insert: 'c' },
    ])
    view.unmount()
  })

  it('pastes the phone’s clipboard as characters, never with the Mac’s clipboard', async () => {
    const readText = vi.fn(async () => 'from the phone')
    const original = Object.getOwnPropertyDescriptor(navigator, 'clipboard')
    Object.defineProperty(navigator, 'clipboard', { value: { readText }, configurable: true })
    try {
      const socket = connected()
      const { view } = await composer()
      await view.find('button[aria-label="Type the phone’s clipboard on the Mac"]').trigger('click')
      await Promise.resolve()
      await Promise.resolve()
      expect(readText).toHaveBeenCalledOnce()
      expect(socket.sent.filter((m) => m.t === 'text')).toEqual([{ t: 'text', text: 'from the phone', mode: 'unicode' }])
      expect(socket.sent.some((m) => String(m.t).startsWith('clipboard'))).toBe(false)
      view.unmount()
    } finally {
      if (original) Object.defineProperty(navigator, 'clipboard', original)
      else delete (navigator as { clipboard?: unknown }).clipboard
    }
  })

  it('keeps the text when sending fails', async () => {
    const { settings } = await import('../src/lib/settings')
    const { view, field } = await composer()
    settings.liveTyping = false
    await nextTick()
    await field.setValue('hello')
    await view.find('button[aria-label="Type on the Mac"]').trigger('click')
    expect((field.element as HTMLTextAreaElement).value).toBe('hello')

    const socket = connected()
    await view.find('button[aria-label="Type on the Mac"]').trigger('click')
    expect(socket.sent.filter((m) => m.t === 'text')).toMatchObject([{ text: 'hello' }])
    expect((field.element as HTMLTextAreaElement).value).toBe('')
    view.unmount()
  })
})
