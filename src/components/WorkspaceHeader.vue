<script setup lang="ts">
defineProps<{
  title: string;
  subtitle?: string;
  titleTestId?: string;
}>();
</script>

<template>
  <header
    class="h-12 sticky top-0 z-20 px-6 bg-app/95 backdrop-blur-sm border-b border-hairline flex items-center justify-between gap-4 shrink-0"
  >
    <div class="flex items-center gap-3 min-w-0">
      <slot name="leading" />
      <h1
        v-if="title"
        :data-testid="titleTestId"
        class="text-base font-semibold text-ink truncate"
      >
        {{ title }}
      </h1>
      <span v-if="subtitle" class="text-xs text-ink-muted truncate">
        {{ subtitle }}
      </span>
      <slot name="meta" />
    </div>
    <div v-if="$slots.actions" class="flex items-center gap-2 shrink-0">
      <slot name="actions" />
    </div>
  </header>
</template>
