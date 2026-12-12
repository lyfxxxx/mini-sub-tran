<script setup lang="ts">
import { computed, ref } from 'vue';
import {
  AlertCircle,
  ArrowLeft,
  ArrowRight,
  CheckCircle2,
  Cloud,
  HardDrive,
  Loader2,
  Subtitles,
  X,
} from 'lucide-vue-next';
import AsrConfigModule from '@/components/config-modules/AsrConfigModule.vue';
import BaseEnginesModule from '@/components/config-modules/BaseEnginesModule.vue';
import LlmConfigModule from '@/components/config-modules/LlmConfigModule.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import type { ReadinessItem } from '@/utils/readiness';
import { READINESS_STATUS_TONE } from '@/utils/readiness';

type PresetId = 'hybrid' | 'local' | 'cloud';
type WizardStep = 'preset' | 'engines' | 'asr' | 'llm' | 'summary';

const { t } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const step = ref<WizardStep>('preset');
/** Drives the directional slide class on the step body (forward vs back). */
const stepDirection = ref<'wizard-forward' | 'wizard-back'>('wizard-forward');
const chosenPreset = ref<PresetId>('hybrid');
const finishing = ref(false);
/** Records whether the user finished or skipped, for diagnostics and follow-up UX. */
const skippedIntent = ref(false);

const STEPS: WizardStep[] = ['preset', 'engines', 'asr', 'llm', 'summary'];

const presets: Array<{
  id: PresetId;
  testId: string;
  icon: typeof HardDrive;
  titleKey: string;
  descKey: string;
}> = [
  {
    id: 'hybrid',
    testId: 'wizard-preset-hybrid',
    icon: HardDrive,
    titleKey: 'onboarding.presets.hybrid.title',
    descKey: 'onboarding.presets.hybrid.desc',
  },
  {
    id: 'local',
    testId: 'wizard-preset-local',
    icon: Subtitles,
    titleKey: 'onboarding.presets.local.title',
    descKey: 'onboarding.presets.local.desc',
  },
  {
    id: 'cloud',
    testId: 'wizard-preset-cloud',
    icon: Cloud,
    titleKey: 'onboarding.presets.cloud.title',
    descKey: 'onboarding.presets.cloud.desc',
  },
];

const stepIndex = computed(() => STEPS.indexOf(step.value));
const isLastStep = computed(() => step.value === 'summary');
/** Step 3 gate: the mandatory ASR fallback must be ready before continuing. */
const asrGateBlocksNext = computed(
  () => step.value === 'asr' && readiness.value.asr.status !== 'ready',
);
const canGoBack = computed(() => stepIndex.value > 0 && !finishing.value);

const readiness = computed(() => configStore.readiness);
const summaryItems = computed<ReadinessItem[]>(() => [
  readiness.value.engines,
  readiness.value.asr,
  readiness.value.llm,
]);

const dimensionLabel = computed<Record<string, string>>(() => ({
  engines: t('readiness.dimensions.engines'),
  asr: t('readiness.dimensions.asr'),
  llm: t('readiness.dimensions.llm'),
}));

/** Applies the chosen preset to global settings (ASR mode + LLM skip mode). */
async function applyPreset(id: PresetId): Promise<void> {
  chosenPreset.value = id;
  const patch =
    id === 'hybrid'
      ? { active_asr_mode: 'local' as const, llm_skip_mode: false }
      : id === 'local'
        ? { active_asr_mode: 'local' as const, llm_skip_mode: true }
        : { active_asr_mode: 'cloud' as const, llm_skip_mode: false };
  await configStore
    .patchSettings(patch)
    .catch((err) => appStore.setError(err));
}

/**
 * Closes the wizard into the workspace.
 *
 * Both paths land on `new-task`: a finished setup normally satisfies every dimension there, while a
 * skipped setup is taken over by the centered readiness gate card — never a sparse task form.
 */
async function finish(skipped = false): Promise<void> {
  finishing.value = true;
  try {
    // Both paths write the same flag; the difference is only which surface takes over next, and
    // `new-task` renders the centered readiness gate whenever something is still missing.
    skippedIntent.value = skipped;
    await configStore.saveSettings({
      ...configStore.settings,
      onboarding_completed: true,
    });
    appStore.closeOnboardingWizard();
    appStore.navigateTo('new-task');
  } finally {
    finishing.value = false;
  }
}

/** Jumps back to the wizard step that owns a readiness dimension. */
function goToStep(dimension: 'engines' | 'asr' | 'llm'): void {
  stepDirection.value = STEPS.indexOf(dimension) < stepIndex.value ? 'wizard-back' : 'wizard-forward';
  step.value = dimension;
}

function next(): void {
  if (asrGateBlocksNext.value) {
    return;
  }
  const idx = stepIndex.value;
  if (idx >= STEPS.length - 1) {
    void finish();
    return;
  }
  stepDirection.value = 'wizard-forward';
  step.value = STEPS[idx + 1];
}

function back(): void {
  const idx = stepIndex.value;
  if (idx > 0) {
    stepDirection.value = 'wizard-back';
    step.value = STEPS[idx - 1];
  }
}

async function recheckAll(): Promise<void> {
  await Promise.all([
    configStore.refreshEngineStatus(),
    configStore.loadProviders(),
    configStore.loadSettings(),
  ]);
  await configStore.verifyAllConfiguredCloud();
}
</script>

<template>
  <div
    data-testid="onboarding-wizard"
    class="fixed inset-0 z-50 flex flex-col bg-app text-ink"
  >
    <!-- Header -->
    <header class="h-[56px] shrink-0 px-5 flex items-center justify-between gap-4 border-b border-hairline bg-app">
      <div class="flex items-center gap-2 min-w-0 font-semibold text-sm">
        <span
          class="w-[22px] h-[22px] rounded-md inline-flex items-center justify-center shrink-0 bg-accent text-accent-fg"
        >
          <Subtitles class="w-3.5 h-3.5" />
        </span>
        <span class="truncate">{{ t('onboarding.title') }}</span>
      </div>

      <div class="flex items-center gap-3 min-w-0">
        <ol class="hidden md:flex items-center gap-1.5" :aria-label="t('onboarding.progressLabel')">
          <li
            v-for="(item, index) in STEPS"
            :key="item"
            class="flex items-center gap-1.5"
          >
            <span
              class="w-5 h-5 rounded-full inline-flex items-center justify-center text-xs font-semibold border"
              :data-completed="index < stepIndex ? 'true' : 'false'"
              :class="[
                index < stepIndex ? 'step-complete-pop' : '',
                index <= stepIndex
                  ? 'bg-active-bg text-ink border-accent'
                  : 'bg-surface-muted text-ink-muted border-hairline',
              ]"
            >
              {{ index + 1 }}
            </span>
            <span
              v-if="index < STEPS.length - 1"
              class="w-4 h-px bg-hairline-strong"
              aria-hidden="true"
            />
          </li>
        </ol>
        <button
          type="button"
          data-testid="wizard-skip-btn"
          class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[8px] text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="finish(true)"
        >
          <X class="w-3.5 h-3.5" />
          <span>{{ t('onboarding.skip') }}</span>
        </button>
      </div>
    </header>

    <!-- Body -->
    <div class="fluid-scroll flex-1 min-h-0">
      <div class="stage-inner py-6 space-y-5">
        <div class="space-y-1">
          <h1 class="text-base font-semibold text-ink">
            {{ t(`onboarding.steps.${step}.title`) }}
          </h1>
          <p class="text-xs text-ink-secondary leading-relaxed">
            {{ t(`onboarding.steps.${step}.desc`) }}
          </p>
        </div>

        <!-- Step body: clipped horizontally so directional slides never overflow 1024×680 -->
        <div class="overflow-x-hidden">
          <Transition :name="stepDirection" mode="out-in">
            <!-- Step 1: preset -->
            <div v-if="step === 'preset'" key="preset" class="grid grid-cols-1 md:grid-cols-3 gap-3">
              <button
                v-for="preset in presets"
                :key="preset.id"
                type="button"
                :data-testid="preset.testId"
                class="rounded-[12px] border p-4 text-left interactive-press focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :class="
                  chosenPreset === preset.id
                    ? 'bg-active-bg text-ink border-accent'
                    : 'bg-surface border-hairline text-ink hover:bg-hover-bg shadow-clarity'
                "
                @click="applyPreset(preset.id)"
              >
                <div class="flex items-center gap-2 min-w-0">
                  <component :is="preset.icon" class="w-4 h-4 shrink-0" />
                  <span class="text-sm font-semibold truncate">{{ t(preset.titleKey) }}</span>
                </div>
                <p class="text-xs mt-1.5 leading-relaxed text-ink-secondary">
                  {{ t(preset.descKey) }}
                </p>
              </button>
            </div>

            <BaseEnginesModule v-else-if="step === 'engines'" key="engines" host="wizard" />
            <AsrConfigModule v-else-if="step === 'asr'" key="asr" host="wizard" />
            <LlmConfigModule v-else-if="step === 'llm'" key="llm" host="wizard" />

            <!-- Step 5: summary -->
            <div v-else key="summary" class="space-y-3">
              <ul class="space-y-2">
                <li
                  v-for="item in summaryItems"
                  :key="item.dimension"
                  :data-testid="`wizard-summary-${item.dimension}`"
                  class="clarity-card px-4 py-3 flex flex-wrap items-center justify-between gap-3"
                >
                  <div class="min-w-0">
                    <p class="text-sm font-medium text-ink">
                      {{ dimensionLabel[item.dimension] }}
                    </p>
                    <p
                      class="text-xs text-ink-secondary mt-0.5 truncate"
                      :data-testid="`wizard-summary-${item.dimension}-reason`"
                    >
                      {{ t(`readiness.reasons.${item.reason}`, item.params ?? {}) }}
                    </p>
                  </div>
                  <div class="flex items-center gap-2 shrink-0">
                    <span
                      class="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-xs font-medium border"
                      :class="[
                        READINESS_STATUS_TONE[item.status],
                        item.status === 'checking' ? 'animate-status-pulse' : '',
                      ]"
                    >
                      <Loader2 v-if="item.status === 'checking'" class="w-3 h-3 animate-spin" />
                      <CheckCircle2 v-else-if="item.status === 'ready'" class="w-3 h-3" />
                      <AlertCircle v-else class="w-3 h-3" />
                      <span>{{ t(`readiness.status.${item.status}`) }}</span>
                    </span>
                    <button
                      type="button"
                      :data-testid="`wizard-summary-goto-${item.dimension}`"
                      class="px-2.5 py-1.5 rounded-[8px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      @click="goToStep(item.dimension)"
                    >
                      {{ t('readiness.gateAction') }}
                    </button>
                  </div>
                </li>
              </ul>

              <button
                type="button"
                data-testid="wizard-recheck-btn"
                class="px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="recheckAll"
              >
                {{ t('readiness.recheckAll') }}
              </button>
            </div>
          </Transition>
        </div>
      </div>
    </div>

    <!-- Footer: exactly one .btn-accent -->
    <footer class="h-16 shrink-0 border-t border-hairline bg-elevated">
      <div class="stage-inner h-full flex items-center justify-between gap-3">
        <button
          v-if="canGoBack"
          type="button"
          data-testid="wizard-back-btn"
          class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="back"
        >
          <ArrowLeft class="w-3.5 h-3.5" />
          <span>{{ t('onboarding.back') }}</span>
        </button>
        <span v-else class="text-xs text-ink-muted">
          {{ t('onboarding.stepCounter', { current: stepIndex + 1, total: STEPS.length }) }}
        </span>

        <button
          type="button"
          :disabled="finishing || asrGateBlocksNext"
          :aria-disabled="asrGateBlocksNext"
          :title="asrGateBlocksNext ? t('asr.wizard.gateHint') : undefined"
          :data-testid="isLastStep ? 'wizard-finish-btn' : 'wizard-next-btn'"
          class="btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-sm font-semibold disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="next"
        >
          <span>{{ isLastStep ? t('onboarding.finish') : t('onboarding.next') }}</span>
          <ArrowRight v-if="!isLastStep" class="w-3.5 h-3.5" />
        </button>
      </div>
    </footer>
  </div>
</template>
