<script setup lang="ts">
defineProps<{
  title: string;
  subtitle?: string;
  titleTestId?: string;
  /** Full, untruncated title exposed through the native tooltip. */
  fullTitle?: string;
}>();
</script>

<template>
  <header
    class="h-12 sticky top-0 z-20 px-6 bg-app/95 backdrop-blur-sm border-b border-hairline flex items-center justify-between gap-4 shrink-0 overflow-hidden"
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
  </header>
</template>
