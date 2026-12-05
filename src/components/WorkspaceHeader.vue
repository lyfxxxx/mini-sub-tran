<script setup lang="ts">
withDefaults(
  defineProps<{
    title: string;
    subtitle?: string;
    titleTestId?: string;
    /** Full, untruncated title exposed through the native tooltip. */
    fullTitle?: string;
    /**
     * `true`: title and actions are wrapped in `.stage-inner` so they line up with the
     * body cards and the sticky footer. `false`: full-bleed `px-4 xl:px-5` so the right
     * dock toggle button lands directly above the docked panel.
     */
    centered?: boolean;
  }>(),
  { centered: true },
);
</script>

<template>
  <header
    class="h-12 shrink-0 bg-app border-b border-hairline flex items-center overflow-hidden"
    :class="centered ? '' : 'px-4 xl:px-5'"
  >
    <div
      class="flex items-center justify-between gap-4 w-full min-w-0 h-full"
      :class="centered ? 'stage-inner' : ''"
    >
      <div class="flex items-center gap-3 min-w-0 flex-1">
        <slot name="leading" />
        <h1
          v-if="title"
          :data-testid="titleTestId"
          :title="fullTitle ?? title"
          class="text-base font-semibold text-ink truncate min-w-0 whitespace-nowrap"
        >
          {{ title }}
        </h1>
        <span v-if="subtitle" :title="subtitle" class="text-xs text-ink-muted truncate min-w-0">
          {{ subtitle }}
        </span>
        <slot name="meta" />
      </div>
      <div v-if="$slots.actions" class="flex items-center gap-2 shrink-0">
        <slot name="actions" />
      </div>
    </div>
  </header>
</template>
