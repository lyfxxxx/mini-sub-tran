<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { SUPPORTED_MAJOR_LANGUAGES, useI18n } from '@/composables/useI18n';

const props = defineProps<{
  modelValue: string;
  selectTestId: string;
  customInputTestId: string;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: string): void;
}>();

const { t } = useI18n();

const CUSTOM_SENTINEL = '__custom__';

const isPresetLanguage = (val: string): boolean =>
  (SUPPORTED_MAJOR_LANGUAGES as readonly string[]).includes(val);

const selectValue = ref<string>(
  isPresetLanguage(props.modelValue) ? props.modelValue : CUSTOM_SENTINEL,
);
const customValue = ref<string>(
  isPresetLanguage(props.modelValue) ? '' : props.modelValue,
);

watch(
  () => props.modelValue,
  (next) => {
    const trimmed = next.trim();
    if (isPresetLanguage(trimmed)) {
      selectValue.value = trimmed;
      customValue.value = '';
    } else if (trimmed.length > 0) {
      selectValue.value = CUSTOM_SENTINEL;
      customValue.value = next;
    } else {
      selectValue.value = CUSTOM_SENTINEL;
      customValue.value = '';
    }
  },
);

const isCustomSelected = computed(() => selectValue.value === CUSTOM_SENTINEL);

function onSelectChange(event: Event): void {
  const next = (event.target as HTMLSelectElement).value;
  selectValue.value = next;
  if (next === CUSTOM_SENTINEL) {
    emit('update:modelValue', customValue.value.trim());
    return;
  }
  customValue.value = '';
  emit('update:modelValue', next);
}

function onCustomInput(event: Event): void {
  const next = (event.target as HTMLInputElement).value;
  customValue.value = next;
  const trimmed = next.trim();
  if (trimmed.length > 0) {
    selectValue.value = CUSTOM_SENTINEL;
    emit('update:modelValue', trimmed);
  } else if (selectValue.value === CUSTOM_SENTINEL) {
    emit('update:modelValue', '');
  }
}
</script>

<template>
  <div class="space-y-2">
    <select
      :data-testid="selectTestId"
      :value="selectValue"
      class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
      @change="onSelectChange"
    >
      <option v-for="lang in SUPPORTED_MAJOR_LANGUAGES" :key="lang" :value="lang">
        {{ t(`languages.${lang}`) }}
      </option>
      <option :value="CUSTOM_SENTINEL">{{ t('newTask.customLanguage') }}</option>
    </select>

    <Transition name="list-item">
      <input
        v-if="isCustomSelected"
        :data-testid="customInputTestId"
        type="text"
        :value="customValue"
        :placeholder="t('languages.customPlaceholder')"
        class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        @input="onCustomInput"
      />
    </Transition>
  </div>
</template>
