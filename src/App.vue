<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';

const { t } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

onMounted(async () => {
  await appStore.initEventListeners();
  await Promise.all([configStore.loadAll(), appStore.refreshHistory()]);
});

onUnmounted(() => {
  appStore.disposeEventListeners();
});
</script>

<template>
  <main class="min-h-screen flex items-center justify-center p-8 bg-app text-ink">
    <div class="clarity-card max-w-lg w-full p-6 space-y-3">
      <div class="flex items-center justify-between">
        <h1 class="text-lg font-semibold tracking-tight">{{ t('app.name') }}</h1>
        <span class="text-xs px-2.5 py-1 rounded-full bg-accent-soft text-ink-secondary">
          {{ t('app.statusReady') }}
        </span>
      </div>
      <p class="text-sm text-ink-secondary">{{ t('app.tagline') }}</p>
    </div>
  </main>
</template>
