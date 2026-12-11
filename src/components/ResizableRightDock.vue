<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { useI18n } from '@/composables/useI18n';
import { useResizableDock } from '@/composables/useResizableDock';

const props = withDefaults(
  defineProps<{
    /** `localStorage` key persisting the dock width for this view. */
    storageKey: string;
    /** Single entry point for collapse lives in the view header, never inside the dock. */
    open: boolean;
    defaultWidth?: number;
    minWidth?: number;
    maxWidth?: number;
    /** Accessible name for the separator, e.g. "resize node detail panel". */
    resizerLabel?: string;
  }>(),
  {
    defaultWidth: 390,
    minWidth: 300,
    maxWidth: 580,
    resizerLabel: '',
  },
);

const emit = defineEmits<{
  (e: 'width-change', width: number): void;
  (e: 'reset-width', width: number): void;
}>();

const { t } = useI18n();

const dock = useResizableDock({
  storageKey: props.storageKey,
  defaultWidth: props.defaultWidth,
  minWidth: props.minWidth,
  maxWidth: props.maxWidth,
  onWidthChange: (width) => emit('width-change', width),
});

const resizerTitle = computed(() => props.resizerLabel || t('dock.resizerTitle'));

const resetToastVisible = ref(false);
let resetToastTimer: ReturnType<typeof setTimeout> | null = null;

function clearResetToastTimer(): void {
  if (resetToastTimer !== null) {
    clearTimeout(resetToastTimer);
    resetToastTimer = null;
  }
}

function handleReset(): void {
  dock.resetWidth();
  emit('reset-width', dock.width.value);
  resetToastVisible.value = true;
  clearResetToastTimer();
  resetToastTimer = setTimeout(() => {
    resetToastVisible.value = false;
    resetToastTimer = null;
  }, 2200);
}

// Re-clamp when the viewport shrinks while the dock is open.
watch(
  () => props.open,
  (open) => {
    if (!open) {
      dock.stopResize();
    }
  },
);

onBeforeUnmount(clearResetToastTimer);

defineExpose({
  width: dock.width,
  resetWidth: dock.resetWidth,
});
</script>

<template>
  <div
    v-if="open"
    class="dock-resizer"
    :class="dock.isResizing.value ? 'dragging' : ''"
    role="separator"
    aria-orientation="vertical"
    :aria-label="resizerTitle"
    :title="resizerTitle"
    :aria-valuenow="dock.width.value"
    :aria-valuemin="dock.minWidth"
    :aria-valuemax="dock.maxWidth"
    tabindex="0"
    @pointerdown="dock.startResize"
    @dblclick="handleReset"
    @keydown="dock.handleKeydown"
  />

  <!--
    Panel open/close spring. The inline width is deliberately never transitioned:
    drag-resize must stay 1:1, and `dock.isResizing` kills even the transform layer.
  -->
  <Transition name="dock-panel">
    <aside
      v-if="open"
      data-testid="resizable-right-dock"
      class="relative h-full shrink-0 bg-surface border-l border-hairline flex flex-col min-h-0 overflow-hidden"
      :class="dock.isResizing.value ? 'dock-no-motion' : ''"
      :style="{ width: `${dock.width.value}px` }"
      :aria-label="resizerLabel || undefined"
    >
      <div
        v-if="$slots.header"
        class="px-5 py-3 border-b border-hairline shrink-0 flex items-center justify-between gap-2"
      >
        <slot name="header" />
      </div>

      <div
        data-testid="dock-scroll-body"
        class="flex-1 min-h-0 overflow-y-auto overflow-x-hidden thin-scroll px-5 py-4"
      >
        <slot />
      </div>

      <div v-if="$slots.footer" class="px-5 py-3 border-t border-hairline shrink-0">
        <slot name="footer" />
      </div>

      <!-- Flex wrapper owns centring so the slide transition's transform stays uncontested. -->
      <div class="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center">
        <Transition name="toast-slide">
          <div
            v-if="resetToastVisible"
            role="status"
            data-testid="dock-reset-width-toast"
            class="px-3 py-1.5 rounded-[8px] bg-ink text-app text-xs font-medium shadow-clarity"
          >
            {{ t('dock.resetWidthToast') }}
          </div>
        </Transition>
      </div>
    </aside>
  </Transition>
</template>
