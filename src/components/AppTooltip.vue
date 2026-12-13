<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { computeTooltipPosition, useTooltip } from '@/composables/useTooltip';

const { state, hideTooltip } = useTooltip();

const tooltipEl = ref<HTMLElement | null>(null);
const pos = ref({ left: 8, top: 8 });

async function reposition(): Promise<void> {
  if (!state.visible || !state.anchorRect) {
    return;
  }
  await nextTick();
  if (!state.visible || !state.anchorRect) {
    return;
  }
  const measured = tooltipEl.value?.getBoundingClientRect();
  const width =
    measured && measured.width > 0 ? measured.width : Math.min(state.maxWidth, 200);
  const height = measured && measured.height > 0 ? measured.height : 32;

  const viewport = {
    width: typeof window !== 'undefined' ? window.innerWidth : 1280,
    height: typeof window !== 'undefined' ? window.innerHeight : 800,
  };

  const resolved = computeTooltipPosition(
    state.anchorRect,
    { width, height },
    viewport,
    state.placement,
  );
  pos.value = { left: resolved.left, top: resolved.top };
}

watch(
  [
    () => state.visible,
    () => state.text,
    () => state.detail,
    () => state.anchorRect,
    () => state.placement,
    () => state.maxWidth,
  ],
  () => {
    void reposition();
  },
  { immediate: true },
);

function onGlobalScrollOrBlur(): void {
  if (state.visible) {
    hideTooltip(true);
  }
}

function onGlobalKeydown(e: KeyboardEvent): void {
  if (e.key === 'Escape' && state.visible) {
    hideTooltip(true);
  }
}

onMounted(() => {
  window.addEventListener('scroll', onGlobalScrollOrBlur, true);
  window.addEventListener('blur', onGlobalScrollOrBlur);
  window.addEventListener('keydown', onGlobalKeydown);
});

onUnmounted(() => {
  window.removeEventListener('scroll', onGlobalScrollOrBlur, true);
  window.removeEventListener('blur', onGlobalScrollOrBlur);
  window.removeEventListener('keydown', onGlobalKeydown);
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="state.visible && state.text"
      id="app-tooltip"
      ref="tooltipEl"
      role="tooltip"
      data-testid="app-tooltip"
      class="fixed z-[90] pointer-events-none px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-ink shadow-clarity text-xs leading-snug break-words"
      :class="state.instant ? '' : 'transition-opacity duration-fast ease-out-expo'"
      :style="{
        left: `${pos.left}px`,
        top: `${pos.top}px`,
        maxWidth: `${state.maxWidth}px`,
      }"
    >
      <div>{{ state.text }}</div>
      <div v-if="state.detail" class="text-xs text-ink-secondary mt-0.5">
        {{ state.detail }}
      </div>
    </div>
  </Teleport>
</template>
