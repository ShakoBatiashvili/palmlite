<script setup lang="ts">
import { LoaderCircle, QrCode, ShieldCheck } from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { connect, state } from '@/lib/connection'
import { deviceModel, token } from '@/lib/device'
import { takePairingCode } from '@/lib/pairing'
import { settings } from '@/lib/settings'
import Toggle from '@/components/Toggle.vue'

const macName = ref('')
/** Opened from the pairing QR code, rather than reconnecting with a saved token. */
const pairing = ref(false)

onMounted(async () => {
  const code = takePairingCode()
  if (code) {
    pairing.value = true
    connect({ method: 'pair', code })
  }
  try {
    const info = (await (await fetch('/api/info', { cache: 'no-store' })).json()) as { name?: unknown }
    if (typeof info.name === 'string') macName.value = info.name
  } catch {
    // Offline: the instructions still apply once the Mac is reachable.
  }
})

const incompatible = computed(() => state.status === 'denied' && state.denied?.reason === 'incompatible')
const reload = () => location.reload()
const busy = computed(() => state.status === 'connecting')
const mac = computed(() => macName.value || 'your Mac')
// Disconnected from the Mac while still paired.
const canReconnect = computed(() => state.status === 'idle' && !!token.get())
const disconnected = computed(() => (canReconnect.value && !state.byeReason ? 'Disconnected from the Mac.' : ''))

const error = computed(() => {
  if (state.status === 'idle' && state.byeReason) return state.byeReason
  if (state.status !== 'denied' || !state.denied) return ''
  switch (state.denied.reason) {
    case 'expiredCode':
      return 'That pairing code expired or was already used. Scan the QR code on the Mac again.'
    case 'incompatible':
      return 'This page doesn’t match the PalmLite version on the Mac. Reload the page.'
    case 'unknown':
      return 'This device is no longer paired with the Mac. Scan the pairing QR code on the Mac to pair it again.'
    default:
      return 'Couldn’t connect.'
  }
})

function reconnect() {
  pairing.value = false
  connect()
}
</script>

<template>
  <main class="safe-top safe-bottom safe-x flex h-full flex-col items-center overflow-y-auto">
    <div class="flex w-full max-w-sm flex-1 flex-col justify-center px-6 py-10">
      <div class="mb-8 flex flex-col items-center text-center">
        <img src="/icon.svg" alt="" class="mb-5 size-16 rounded-[22%] shadow-lg" />
        <h1 class="text-[26px] font-semibold tracking-tight">Connect to {{ mac }}</h1>
        <p class="mt-2 text-[15px] leading-relaxed text-muted">
          Open PalmLite in the Mac’s menu bar and scan its pairing QR code with this {{ deviceModel() }}’s camera.
        </p>
      </div>

      <div v-if="busy" class="flex flex-col items-center gap-4 rounded-3xl border border-line bg-surface p-6 text-center" aria-live="polite">
        <LoaderCircle :size="28" class="animate-spin text-muted" />
        <div class="text-[15px] text-muted">{{ pairing ? 'Pairing…' : 'Connecting…' }}</div>
      </div>

      <div v-else class="rounded-3xl border border-line bg-surface p-5">
        <div class="flex items-start gap-3">
          <QrCode :size="22" class="mt-0.5 shrink-0 text-accent" />
          <p class="text-[14px] leading-snug text-muted">
            The pairing QR code is on the Mac, not on this phone. Each code works once; scanning pairs this device right away.
          </p>
        </div>
        <p v-if="error" class="mt-4 text-center text-[14px] leading-snug text-bad" role="alert">{{ error }}</p>
        <p v-else-if="disconnected" class="mt-4 text-center text-[14px] leading-snug text-muted" role="status">{{ disconnected }}</p>
        <button
          v-if="incompatible"
          type="button"
          class="mt-3 h-11 w-full rounded-2xl text-[15px] font-medium text-accent"
          @click="reload"
        >
          Reload
        </button>
        <button
          v-if="canReconnect"
          type="button"
          class="mt-3 h-12 w-full rounded-2xl bg-accent text-[16px] font-semibold text-accent-text"
          @click="reconnect"
        >
          Reconnect
        </button>
      </div>

      <div class="mt-6 rounded-2xl px-1">
        <Toggle v-model="settings.rememberDevice" label="Remember this device" hint="Reconnect automatically next time. Turn off on shared devices." />
        <label class="mt-1 block py-2">
          <span class="text-[15px]">Device name</span>
          <input
            v-model="settings.deviceName"
            :placeholder="deviceModel()"
            maxlength="40"
            autocomplete="off"
            class="mt-2 h-11 w-full rounded-xl border border-line bg-surface px-3 text-[15px] outline-none focus:border-accent"
          />
        </label>
      </div>

      <p class="mt-6 flex items-start gap-2 text-[13px] leading-relaxed text-faint">
        <ShieldCheck :size="16" class="mt-0.5 shrink-0" />
        Encrypted, and only on your local network. Nothing is sent to the internet.
      </p>
    </div>
  </main>
</template>
