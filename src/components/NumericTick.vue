<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';

const props = withDefaults(
  defineProps<{
    value: string | number;
    throttleMs?: number;
  }>(),
  {
    throttleMs: 180,
  },
);

/**
 * Single text node contract: the value is rendered through exactly one
 * interpolation so `element.textContent` always matches the source value
 * (gate 2 parses `$0.01–$0.02` style ranges straight from textContent).
 * Only the bump class is throttled, never the text itself.
 */
const display = computed(() => String(props.value ?? ''));

const elRef = ref<HTMLSpanElement | null>(null);

let lastBumpAt = 0;
let trailingTimer: ReturnType<typeof setTimeout> | null = null;
let clearTimer: ReturnType<typeof setTimeout> | null = null;

function clearClassTimer(): void {
  if (clearTimer !== null) {
    clearTimeout(clearTimer);
    clearTimer = null;
  }
}

function playBump(): void {
  const el = elRef.value;
  if (!el) {
    return;
  }
  el.classList.remove('numeric-tick-bump');
  // Force a style recalc so the keyframes restart on rapid consecutive ticks.
  void el.offsetWidth;
  el.classList.add('numeric-tick-bump');
  clearClassTimer();
  clearTimer = setTimeout(() => {
    clearTimer = null;
    el.classList.remove('numeric-tick-bump');
  }, 170);
}

function scheduleBump(): void {
  const now = Date.now();
  const elapsed = now - lastBumpAt;
  if (elapsed >= props.throttleMs) {
    lastBumpAt = now;
    playBump();
    return;
  }
  if (trailingTimer !== null) {
    return;
  }
  trailingTimer = setTimeout(() => {
    trailingTimer = null;
    lastBumpAt = Date.now();
    playBump();
  }, props.throttleMs - elapsed);
}

watch(display, () => scheduleBump(), { flush: 'post' });

onBeforeUnmount(() => {
  if (trailingTimer !== null) {
    clearTimeout(trailingTimer);
    trailingTimer = null;
  }
  clearClassTimer();
});
</script>

<template>
  <span ref="elRef" class="tabular-nums">{{ display }}</span>
</template>
