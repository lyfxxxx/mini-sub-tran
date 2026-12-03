<script setup lang="ts">
import { computed, onBeforeUnmount, watch } from 'vue';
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

let dismissTimer: ReturnType<typeof setTimeout> | null = null;

function clearDismissTimer(): void {
  if (dismissTimer !== null) {
    clearTimeout(dismissTimer);
    dismissTimer = null;
  }
}

function handleClose(): void {
  clearDismissTimer();
  emit('close');
}

watch(
  [() => props.message, () => props.durationMs],
  ([msg, duration]) => {
    clearDismissTimer();
    if (msg && duration > 0) {
      dismissTimer = setTimeout(() => {
        dismissTimer = null;
        emit('close');
      }, duration);
    }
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
  <div
    v-if="message"
    role="status"
    aria-live="polite"
    class="px-4 py-2.5 rounded-[12px] border flex items-center justify-between gap-3 text-xs font-medium"
    :class="toneClasses"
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
</template>
