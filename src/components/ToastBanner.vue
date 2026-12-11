<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { AlertTriangle, CheckCircle2, Info, X } from 'lucide-vue-next';
import { useI18n } from '@/composables/useI18n';

export type ToastTone = 'success' | 'info' | 'warning';

const props = withDefaults(
  defineProps<{
    message: string | null;
    tone?: ToastTone;
    durationMs?: number;
  }>(),
  {
    tone: 'success',
    durationMs: 2500,
  },
);

const emit = defineEmits<{
  close: [];
}>();

const { t } = useI18n();

// The <Transition> root must not swallow `data-testid`, otherwise 5 view-local
// test ids would stay in the DOM after the banner is dismissed.
defineOptions({ inheritAttrs: false });

/** Remaining lifetime is recomputed on pause so hover/focus never eats the countdown. */
const remainingMs = ref(0);
const hovered = ref(false);
const focused = ref(false);
let dismissTimer: ReturnType<typeof setTimeout> | null = null;
let startedAt = 0;
let paused = false;

function clearDismissTimer(): void {
  if (dismissTimer !== null) {
    clearTimeout(dismissTimer);
    dismissTimer = null;
  }
}

function armTimer(): void {
  clearDismissTimer();
  if (paused || remainingMs.value <= 0) {
    return;
  }
  startedAt = Date.now();
  dismissTimer = setTimeout(() => {
    dismissTimer = null;
    remainingMs.value = 0;
    emit('close');
  }, remainingMs.value);
}

function freezeTimer(): void {
  if (dismissTimer === null) {
    return;
  }
  clearTimeout(dismissTimer);
  dismissTimer = null;
  remainingMs.value = Math.max(0, remainingMs.value - (Date.now() - startedAt));
}

/**
 * Dismissing while hovered unmounts the banner without a `mouseleave`/`focusout`,
 * so the pause flags must be cleared explicitly — otherwise `armTimer()` would skip
 * every later toast and nothing would auto-dismiss again.
 */
function resetPauseState(): void {
  hovered.value = false;
  focused.value = false;
  paused = false;
}

function syncPauseState(): void {
  const shouldPause = hovered.value || focused.value;
  if (shouldPause && !paused) {
    paused = true;
    freezeTimer();
    return;
  }
  if (!shouldPause && paused) {
    paused = false;
    armTimer();
  }
}

function setHovered(value: boolean): void {
  hovered.value = value;
  syncPauseState();
}

function setFocused(value: boolean): void {
  focused.value = value;
  syncPauseState();
}

function handleClose(): void {
  clearDismissTimer();
  resetPauseState();
  remainingMs.value = 0;
  emit('close');
}

watch(
  [() => props.message, () => props.durationMs],
  ([msg, duration]) => {
    if (!msg) {
      // A cleared message is the other path that removes the element without a leave event.
      resetPauseState();
    }
    remainingMs.value = msg && duration > 0 ? duration : 0;
    armTimer();
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  clearDismissTimer();
});

const toneClasses = computed(() => {
  if (props.tone === 'warning') {
    return 'border-amber-500/25 bg-amber-500/15 text-amber-700 dark:text-amber-300';
  }
  if (props.tone === 'info') {
    return 'border-sky-500/25 bg-sky-500/15 text-sky-700 dark:text-sky-300';
  }
  return 'border-emerald-500/25 bg-emerald-500/15 text-emerald-700 dark:text-emerald-300';
});

const toneIcon = computed(() => {
  if (props.tone === 'warning') {
    return AlertTriangle;
  }
  if (props.tone === 'info') {
    return Info;
  }
  return CheckCircle2;
});
</script>

<template>
  <Transition name="toast-slide">
    <div
      v-if="message"
      v-bind="$attrs"
      role="status"
      aria-live="polite"
      class="px-4 py-2.5 rounded-[12px] border flex items-center justify-between gap-3 text-xs font-medium"
      :class="toneClasses"
      @mouseenter="setHovered(true)"
      @mouseleave="setHovered(false)"
      @focusin="setFocused(true)"
      @focusout="setFocused(false)"
    >
      <div class="flex items-center gap-2 min-w-0">
        <component :is="toneIcon" class="w-4 h-4 shrink-0" />
        <span class="truncate">{{ message }}</span>
      </div>
      <button
        type="button"
        :aria-label="t('common.dismiss')"
        class="p-1 rounded-[8px] hover:bg-hover-bg shrink-0 transition-colors"
        @click="handleClose"
      >
        <X class="w-3.5 h-3.5" />
      </button>
    </div>
  </Transition>
</template>
