<script setup lang="ts">
withDefaults(
  defineProps<{
    open: boolean;
    unmountWhenClosed?: boolean;
  }>(),
  {
    unmountWhenClosed: false,
  },
);
</script>

<template>
  <div class="accordion-content" :data-open="open ? 'true' : 'false'">
    <div class="accordion-inner">
      <template v-if="!unmountWhenClosed || open">
        <slot />
      </template>
    </div>
  </div>
</template>
