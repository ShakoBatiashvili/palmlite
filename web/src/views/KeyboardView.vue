<script setup lang="ts">
import { RotateCcwSquare, RotateCwSquare } from '@lucide/vue'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import Composer from '@/components/Composer.vue'
import ScrollRail from '@/components/ScrollRail.vue'
import Segmented from '@/components/Segmented.vue'
import TrackpadSurface from '@/components/TrackpadSurface.vue'
import VirtualKeyboard from '@/components/VirtualKeyboard.vue'
import { isTablet } from '@/lib/device'
import { layout } from '@/lib/layout'
import { settings } from '@/lib/settings'

const root = ref<HTMLElement>()
const size = ref({ width: 0, height: 0 })
let observer: ResizeObserver | undefined

onMounted(() => {
  observer = new ResizeObserver(([entry]) => {
    if (entry) size.value = { width: entry.contentRect.width, height: entry.contentRect.height }
  })
  if (root.value) observer.observe(root.value)
})
onBeforeUnmount(() => observer?.disconnect())

type Mode = 'mac' | 'phone'

// "Auto" picks the full Mac keyboard where it fits (tablets, landscape
// phones) and the phone's own keyboard on narrow screens.
const mode = computed<Mode>(() => {
  if (settings.keyboard !== 'auto') return settings.keyboard
  return isTablet() || settings.sidewaysKeyboard || size.value.width >= 560 ? 'mac' : 'phone'
})

const upright = computed(() => size.value.height > size.value.width)
const sideways = computed(() => settings.sidewaysKeyboard && upright.value)
// Laid out at the screen's height and width, then turned to fill it. Touches
// still find their keys: hit testing follows the turn.
const sidewaysStyle = computed(() => ({
  width: `${size.value.height}px`,
  height: `${size.value.width}px`,
  transform: `translate(-50%, -50%) rotate(${settings.sidewaysTurn === 'left' ? 90 : -90}deg)`,
}))

const choice = computed({
  get: () => mode.value,
  set: (value: Mode) => (settings.keyboard = value),
})

// Rows about 1.6 key-widths tall (capped), so portrait phones get keys that
// can actually be hit; what is left goes to a trackpad above, like a laptop.
const macLayout = computed(() => {
  const { width, height } = size.value
  const usable = Math.min(width, 1100)
  const unit = usable / 15.5
  const wanted = 5.72 * Math.min(unit * 1.6, 64) + 5 * 6
  const keys = Math.min(wanted, height * 0.62)
  const pad = height - keys - 8 >= 150
  return { pad, height: pad ? `${Math.round(keys)}px` : '100%' }
})
</script>

<template>
  <div class="flex h-full flex-col gap-2 px-2 pb-2" :class="layout.compact ? 'pt-0' : 'pt-1'">
    <div class="flex items-center justify-center">
      <div class="flex w-full max-w-xs items-center gap-2">
        <Segmented
          v-model="choice"
          class="min-w-0 flex-1 py-0!"
          :options="[
            { value: 'mac', label: 'Mac' },
            { value: 'phone', label: 'Type' },
          ]"
        />
        <button
          v-if="mode === 'mac' && upright"
          type="button"
          class="grid size-8 shrink-0 place-items-center rounded-full transition-colors"
          :class="settings.sidewaysKeyboard ? 'bg-accent text-accent-text' : 'bg-surface-3 text-muted'"
          :aria-pressed="settings.sidewaysKeyboard"
          aria-label="Sideways keyboard"
          @click="settings.sidewaysKeyboard = !settings.sidewaysKeyboard"
        >
          <RotateCcwSquare v-if="settings.sidewaysTurn === 'left'" :size="17" />
          <RotateCwSquare v-else :size="17" />
        </button>
      </div>
    </div>

    <div ref="root" class="flex min-h-0 flex-1 flex-col gap-2">
      <div v-if="mode === 'mac' && sideways" class="relative min-h-0 flex-1 overflow-hidden">
        <div class="absolute top-1/2 left-1/2" :style="sidewaysStyle">
          <VirtualKeyboard />
        </div>
      </div>
      <template v-else-if="mode === 'mac'">
        <TrackpadSurface v-if="macLayout.pad" class="min-h-0 flex-1">
          <ScrollRail v-if="settings.scrollStrip !== 'off'" />
        </TrackpadSurface>
        <div class="mx-auto w-full max-w-[1100px] shrink-0" :style="{ height: macLayout.height }">
          <VirtualKeyboard />
        </div>
      </template>

      <div v-else class="flex min-h-0 flex-1 flex-col justify-end">
        <TrackpadSurface class="mb-2 min-h-24 flex-1">
          <ScrollRail v-if="settings.scrollStrip !== 'off'" />
        </TrackpadSurface>
        <Composer />
      </div>
    </div>
  </div>
</template>
