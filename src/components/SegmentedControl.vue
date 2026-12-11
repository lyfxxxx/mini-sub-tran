<script lang="ts">
export interface SegmentedOption {
  id: string;
  label: string;
  testId?: string;
  disabled?: boolean;
  dotClass?: string;
}
</script>

<script setup lang="ts">
const props = withDefaults(
  defineProps<{
    modelValue: string;
    options: SegmentedOption[];
    ariaLabel?: string;
    size?: 'sm' | 'md';
    /** Stretch tabs to fill the container (docked inspector panels). */
    stretch?: boolean;
  }>(),
  {
    size: 'md',
    stretch: false,
  },
);

const emit = defineEmits<{
  'update:modelValue': [id: string];
}>();

function tabClasses(option: SegmentedOption): string[] {
  const sizing = props.size === 'sm' ? 'h-7 px-2 text-[12px]' : 'h-8 px-2.5 text-[13px]';
  const base = [
    'inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-[8px] border border-transparent font-medium',
    'transition-[background-color,color,box-shadow] duration-fast ease-out-expo',
    'disabled:cursor-not-allowed disabled:opacity-50',
    sizing,
  ];
  if (props.stretch) {
    base.unshift('flex-1');
  }
  if (option.id === props.modelValue) {
    return [...base, 'bg-surface shadow-tab text-ink font-semibold'];
  }
  return [...base, 'text-ink-muted hover:text-ink hover:bg-hover-bg'];
}

function select(option: SegmentedOption): void {
  if (option.disabled || option.id === props.modelValue) {
    return;
  }
  emit('update:modelValue', option.id);
}
</script>

<template>
  <div
    role="tablist"
    :aria-label="ariaLabel"
    class="items-center gap-0.5 rounded-control bg-surface-muted p-0.5"
    :class="stretch ? 'flex w-full' : 'inline-flex'"
  >
    <button
      v-for="option in options"
      :key="option.id"
      type="button"
      role="tab"
      :aria-selected="option.id === modelValue"
      :data-testid="option.testId"
      :disabled="option.disabled"
      :class="tabClasses(option)"
      @click="select(option)"
    >
      <span
        v-if="option.dotClass"
        aria-hidden="true"
        class="h-1.5 w-1.5 shrink-0 rounded-full"
        :class="option.dotClass"
      />
      <span>{{ option.label }}</span>
    </button>
  </div>
</template>
