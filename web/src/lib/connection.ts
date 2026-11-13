// The control connection to the Mac: authentication, reconnects, heartbeats
// and coalesced pointer traffic.

import { reactive, shallowRef } from 'vue'
import { deviceInfo, lastHost, token } from './device'
import { LabelMap } from './keys'
import {
  PROTOCOL_VERSION,
  ScrollPhase,
  encodeFling,
  encodeGesture,
  encodeMove,
  GestureKind,
  encodeScroll,
  encodeTouch,
  type AuthRequest,
  type ClientMessage,
  type DenyReason,
  type Features,
  type ServerMessage,
  type VolumeState,
} from './protocol'
import { settings } from './settings'

export type Status =
  | 'idle' // not paired, or disconnected until the person reconnects
  | 'connecting'
  | 'connected'
  | 'reconnecting'
  | 'denied'

export interface Notice {
  id: number
  level: 'info' | 'warning' | 'error'
  message: string
  code?: string
}

const HEARTBEAT_MS = 2000
const DEAD_AFTER_MS = 6000
const OPEN_TIMEOUT_MS = 5000
const BACKOFF_MS = [250, 500, 1000, 2000, 3500, 5000]
const PAIR_ATTEMPTS = 3
const PAIR_RETRY_MS = 1000
const MAX_BUFFERED = 64 * 1024

export const state = reactive({
  status: 'idle' as Status,
  hostName: '',
  hostVersion: '',
  features: { secure: true, permission: true } as Features,
  volume: null as VolumeState | null,
  paused: false,
  /** Caps Lock on the Mac, so the keyboard can show it like the key's light. */
  capsLock: false,
  denied: null as { reason: DenyReason } | null,
  byeReason: '',
  latency: 0,
  attempts: 0,
  notices: [] as Notice[],
})

export const labels = shallowRef(new LabelMap())

type Listener = (message: ServerMessage) => void
const listeners = new Set<Listener>()
export function onMessage(listener: Listener): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

let ws: WebSocket | null = null
let pendingAuth: AuthRequest | null = null
let answered = false
let pairTries = 0
let heartbeat: ReturnType<typeof setInterval> | undefined
let retryTimer: ReturnType<typeof setTimeout> | undefined
let openTimer: ReturnType<typeof setTimeout> | undefined
let lastHeard = 0
/** When the current socket was created. */
let openedAt = 0
let pingId = 0
let pingSent = new Map<number, number>()
let noticeId = 0

export function notify(message: string, level: Notice['level'] = 'info', code?: string) {
  // Repeated warnings (e.g. secure input) replace the previous one.
  if (code) state.notices = state.notices.filter((n) => n.code !== code)
  const notice = { id: ++noticeId, level, message, code }
  state.notices = [...state.notices.slice(-2), notice]
  setTimeout(() => dismiss(notice.id), level === 'error' ? 7000 : 4500)
}

export function dismiss(id: number) {
  state.notices = state.notices.filter((n) => n.id !== id)
}

/**
 * The control socket on the Mac that served this page. The Mac refuses it
 * over plain HTTP and only serves this page over HTTPS. The dev server alone
 * serves the page over HTTP, and proxies the socket to the Mac over TLS (see
 * vite.config.ts).
 */
export function socketUrl(page: Pick<Location, 'protocol' | 'host'> = location, dev: boolean = import.meta.env.DEV): string {
  const scheme = dev && page.protocol === 'http:' ? 'ws' : 'wss'
  return `${scheme}://${page.host}/ws`
}

function clearTimers() {
  clearInterval(heartbeat)
  clearTimeout(retryTimer)
  clearTimeout(openTimer)
  heartbeat = undefined
  retryTimer = undefined
  openTimer = undefined
}

function teardown() {
  clearTimers()
  if (ws) {
    ws.onopen = ws.onclose = ws.onmessage = ws.onerror = null
    try {
      ws.close()
    } catch {
      // already closed
    }
    ws = null
  }
  pointer.reset()
}

/** Connect with the stored token, or with `auth` when pairing. */
export function connect(auth?: AuthRequest) {
  // Pairing with a QR code wins over the saved token.
  if (!auth && (ws || retryTimer) && pendingAuth && pendingAuth.method !== 'token') return
  const saved = token.get()
  const request: AuthRequest | null = auth ?? (saved ? { method: 'token', token: saved } : null)
  if (!request) {
    if (!ws) state.status = 'idle'
    return
  }
  pairTries = 0
  open(request)
}

function open(request: AuthRequest) {
  teardown()
  pendingAuth = request
  answered = false
  state.denied = null
  state.byeReason = ''
  // A live session stays 'reconnecting' so the shell, and every view's state, stays up.
  state.status = state.status === 'connected' || state.status === 'reconnecting' ? 'reconnecting' : 'connecting'
  const socket = new WebSocket(socketUrl())
  socket.binaryType = 'arraybuffer'
  ws = socket
  openedAt = Date.now()
  // An unreachable address can leave the socket connecting for a long time.
  openTimer = setTimeout(() => {
    if (ws !== socket) return
    connectionLost()
  }, OPEN_TIMEOUT_MS)
  socket.onopen = () => {
    clearTimeout(openTimer)
    openTimer = undefined
    lastHeard = Date.now()
    // A link that dies before the welcome is caught too.
    startHeartbeat()
    const hello: ClientMessage = {
      t: 'hello',
      v: PROTOCOL_VERSION,
      device: deviceInfo(),
      auth: request,
      remember: settings.rememberDevice,
    }
    socket.send(JSON.stringify(hello))
  }
  socket.onmessage = (event) => {
    lastHeard = Date.now()
    answered = true
    if (typeof event.data !== 'string') return
    let message: ServerMessage
    try {
      message = JSON.parse(event.data) as ServerMessage
    } catch {
      return
    }
    handle(message)
  }
  socket.onclose = () => {
    if (ws !== socket) return
    ws = null
    if (state.status === 'denied' || state.status === 'idle') {
      teardown()
      return
    }
    connectionLost()
  }
}

function connectionLost() {
  teardown()
  const request = pendingAuth
  if (!request || request.method === 'token') {
    scheduleReconnect()
    return
  }
  // Until the Mac answers, it hasn't used the code, so the same one can be tried again.
  if (!answered && ++pairTries < PAIR_ATTEMPTS) {
    retryTimer = setTimeout(() => open(request), PAIR_RETRY_MS)
    return
  }
  pendingAuth = null
  state.status = 'idle'
  if (state.byeReason) return
  state.byeReason = answered
    ? 'Lost the connection to the Mac while pairing. Check that this phone is on the same network as the Mac, then scan the QR code again.'
    : 'Couldn’t reach the Mac. Check that this phone is on the same network as the Mac, then scan the QR code again.'
}

function scheduleReconnect() {
  // Pairing codes are single-use; only tokens reconnect on their own.
  if (!token.get()) {
    if (state.status !== 'denied') state.status = 'idle'
    return
  }
  state.status = 'reconnecting'
  const delay = BACKOFF_MS[Math.min(state.attempts, BACKOFF_MS.length - 1)]!
  state.attempts++
  clearTimeout(retryTimer)
  retryTimer = setTimeout(() => connect(), delay * (0.8 + Math.random() * 0.4))
}

/** Reconnect now (e.g. when the page becomes visible again). */
export function reconnectSoon() {
  const stale = state.status === 'connected' && Date.now() - lastHeard > DEAD_AFTER_MS
  if (state.status !== 'reconnecting' && !stale) return
  state.attempts = 0
  // visibilitychange, online and pageshow often arrive together; each would
  // otherwise throw away the attempt the previous one just started.
  if (!stale && ws && Date.now() - openedAt < OPEN_TIMEOUT_MS) return
  connect()
}

/** Try the Mac again right away, from a button the person pressed. */
export function retryNow() {
  state.attempts = 0
  connect()
}

export function disconnect(forget: boolean) {
  if (forget) {
    token.set(null)
    lastHost.set('')
  }
  state.status = 'idle'
  teardown()
  pendingAuth = null
  state.attempts = 0
}

function handle(message: ServerMessage) {
  switch (message.t) {
    case 'welcome': {
      if (message.token) token.set(message.token)
      state.status = 'connected'
      state.attempts = 0
      state.hostName = message.host.name
      lastHost.set(message.host.name)
      state.hostVersion = message.host.version
      state.features = message.features
      state.volume = message.volume ?? null
      state.paused = message.paused
      state.capsLock = message.capsLock === true
      labels.value = new LabelMap(message.layout)
      pendingAuth = null
      break
    }
    case 'denied':
      // A version mismatch after a Mac update leaves the pairing intact.
      if (pendingAuth?.method === 'token' && message.reason === 'unknown') token.set(null)
      state.denied = { reason: message.reason }
      state.status = message.reason === 'unknown' ? 'idle' : 'denied'
      if (message.reason === 'unknown') state.byeReason = 'This device is no longer paired with the Mac. Scan the pairing QR code on the Mac to pair it again.'
      break
    case 'pong': {
      const sent = pingSent.get(message.id)
      if (sent) {
        const rtt = performance.now() - sent
        state.latency = state.latency ? Math.round(state.latency * 0.7 + rtt * 0.3) : Math.round(rtt)
        pingSent.delete(message.id)
      }
      break
    }
    case 'layout':
      labels.value = new LabelMap(message.layout)
      break
    case 'volume':
      state.volume = { value: message.value, muted: message.muted }
      break
    case 'volumeUnavailable':
      state.volume = null
      break
    case 'paused':
      state.paused = message.paused
      break
    case 'capsLock':
      state.capsLock = message.on
      break
    case 'features':
      state.features = message.features
      break
    case 'notice':
      notify(message.message, message.level, message.code)
      break
    case 'bye':
      state.byeReason = message.reason
      if (!message.reconnect) {
        // Disconnected or removed on the Mac: only the person here reconnects.
        teardown()
        state.status = 'idle'
      }
      break
    default:
      break
  }
  for (const listener of listeners) {
    // One failing listener must not keep the message from the rest, such as
    // the one that presses locked modifiers again after a reconnect.
    try {
      listener(message)
    } catch (error) {
      queueMicrotask(() => {
        throw error
      })
    }
  }
}

function startHeartbeat() {
  clearInterval(heartbeat)
  pingSent = new Map()
  heartbeat = setInterval(() => {
    if (!ws || ws.readyState !== WebSocket.OPEN) return
    if (Date.now() - lastHeard > DEAD_AFTER_MS) {
      // The socket looks open but nothing is arriving (Wi-Fi dropped). Its
      // close handshake can take a minute on a half-open link, so don't wait.
      connectionLost()
      return
    }
    const id = ++pingId
    pingSent.set(id, performance.now())
    if (pingSent.size > 8) pingSent.delete(pingSent.keys().next().value!)
    send({ t: 'ping', id })
  }, HEARTBEAT_MS)
}

export function isOpen(): boolean {
  return ws?.readyState === WebSocket.OPEN && state.status === 'connected'
}

export function send(message: ClientMessage): boolean {
  if (!ws || ws.readyState !== WebSocket.OPEN) return false
  // Input sent mid-handshake can reach the Mac after the welcome, which makes
  // this side forget held keys, so their key ups would never follow.
  if (state.status !== 'connected' && message.t !== 'hello' && message.t !== 'ping') return false
  // A click must land where the pointer is now, not before the last frame.
  if (message.t !== 'ping' && message.t !== 'hello') pointer.flush()
  ws.send(JSON.stringify(message))
  return true
}

export function sendBinary(data: ArrayBuffer): boolean {
  if (!ws || ws.readyState !== WebSocket.OPEN || state.status !== 'connected') return false
  ws.send(data)
  return true
}

/**
 * Pointer and scroll deltas from one burst of touch events are summed and
 * sent together, at most every few milliseconds, and held back while the
 * socket is congested so motion never queues up behind stale packets.
 *
 * Timers rather than animation frames: Low Power Mode and some Android
 * browsers drop frames to 30 per second, which would halve the update rate.
 */
export const pointer = (() => {
  const MIN_GAP_MS = 6
  let mx = 0
  let my = 0
  let sx = 0
  let sy = 0
  let scrollPhase: number = ScrollPhase.None
  /** Zoom and rotation summed since the last frame, by gesture kind. */
  const gestures = new Map<GestureKind, { phase: number; value: number }>()
  let timer: ReturnType<typeof setTimeout> | undefined
  let queued = false
  let lastSent = 0

  const cancel = () => {
    clearTimeout(timer)
    timer = undefined
    queued = false
  }
  const flush = (force = false) => {
    cancel()
    if (!ws || ws.readyState !== WebSocket.OPEN) return
    if (!force && ws.bufferedAmount > MAX_BUFFERED) {
      queued = true
      timer = setTimeout(() => flush(), 8)
      return
    }
    if (mx !== 0 || my !== 0) {
      sendBinary(encodeMove(mx, my))
      mx = my = 0
    }
    if (scrollPhase !== ScrollPhase.None) {
      sendBinary(encodeScroll(scrollPhase, sx, sy))
      sx = sy = 0
      scrollPhase = ScrollPhase.None
    }
    for (const [kind, g] of gestures) sendBinary(encodeGesture(kind, g.phase, g.value))
    gestures.clear()
    lastSent = performance.now()
  }
  const schedule = () => {
    if (queued) return
    queued = true
    const wait = MIN_GAP_MS - (performance.now() - lastSent)
    if (wait <= 0) {
      // After the current event handler, so coalesced samples go out as one.
      queueMicrotask(() => queued && flush())
    } else {
      timer = setTimeout(() => flush(), wait)
    }
  }
  return {
    move(dx: number, dy: number) {
      mx += dx
      my += dy
      schedule()
    },
    scroll(phase: number, dx: number, dy: number) {
      if (phase === ScrollPhase.Ended || phase === ScrollPhase.Cancelled) {
        flush(true)
        sendBinary(encodeScroll(phase, 0, 0))
        return
      }
      if (phase === ScrollPhase.Began) {
        flush(true)
        scrollPhase = ScrollPhase.Began
      } else if (scrollPhase === ScrollPhase.None) {
        scrollPhase = ScrollPhase.Changed
      }
      sx += dx
      sy += dy
      schedule()
    },
    fling(vx: number, vy: number) {
      flush(true)
      sendBinary(encodeFling(vx, vy))
    },
    /** A zoom or rotation step, or a smart zoom. Steps between frames add up. */
    gesture(kind: GestureKind, phase: number, value: number) {
      if (kind === GestureKind.SmartZoom || phase === ScrollPhase.Ended || phase === ScrollPhase.Cancelled) {
        flush(true)
        sendBinary(encodeGesture(kind, phase, 0))
        return
      }
      if (phase === ScrollPhase.Began) flush(true)
      const pending = gestures.get(kind)
      if (pending) pending.value += value
      else gestures.set(kind, { phase, value })
      schedule()
    },
    touch() {
      sendBinary(encodeTouch())
    },
    /** Send anything pending now, before a discrete event like a click. */
    flush() {
      flush(true)
    },
    reset() {
      cancel()
      mx = my = sx = sy = 0
      scrollPhase = ScrollPhase.None
      gestures.clear()
    },
  }
})()

if (typeof document !== 'undefined') {
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') {
      // Never leave keys or buttons held while the phone is locked.
      send({ t: 'release' })
    } else {
      reconnectSoon()
    }
  })
  addEventListener('online', () => reconnectSoon())
  addEventListener('pageshow', (event) => {
    if (event.persisted) reconnectSoon()
  })
}
