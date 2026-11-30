<script setup lang="ts">
import { computed, ref } from 'vue';
import { ChevronDown, ChevronUp, Coins } from 'lucide-vue-next';
import type { PipelineNode, StepCostSummary, TaskCostSummary } from '@/bindings';
import { useI18n } from '@/composables/useI18n';
import {
  formatCurrency,
  formatPercent,
  formatTokenCount,
  resolveStepI18nKey,
  sumEstimatedTokens,
} from '@/utils/format';

const props = withDefaults(
  defineProps<{
    summary: TaskCostSummary | null;
    nodes?: PipelineNode[];
    defaultExpanded?: boolean;
  }>(),
  {
    nodes: undefined,
    defaultExpanded: true,
  },
);

const { t, translateBuiltinName } = useI18n();
const expanded = ref(props.defaultExpanded);

const actualTotalTokens = computed(() => {
  if (!props.summary) {
    return 0;
  }
  return (
    props.summary.total_usage.prompt_tokens + props.summary.total_usage.completion_tokens
  );
});

const estimatedTokens = computed(() => {
  if (!props.summary) {
    return { min: 0, max: 0 };
  }
  return sumEstimatedTokens(props.summary);
});

const allStepsLocalFree = computed(() => {
  if (!props.summary || props.summary.steps.length === 0) {
    return false;
  }
  return props.summary.steps.every((s) => s.price_state.kind === 'local_free');
});

function stepDisplayName(step: StepCostSummary): string {
  const key = resolveStepI18nKey(step.node_id, props.nodes);
  return translateBuiltinName(key, step.node_name);
}

function formatStepPrice(step: StepCostSummary): string {
  const ps = step.price_state;
  if (ps.kind === 'local_free') {
    return t('cost.localFree');
  }
  if (ps.kind === 'unconfigured') {
    return t('cost.unconfigured');
  }
  const currency = step.currency ?? 'usd';
  if (ps.kind === 'estimated_range') {
    return t('cost.estimatedRange', {
      min: formatCurrency(ps.min, currency),
      max: formatCurrency(ps.max, currency),
    });
  }
  return t('cost.actual', {
    amount: formatCurrency(step.actual_cost ?? 0, currency),
  });
}

function formatStepTokens(step: StepCostSummary): string | null {
  if (step.usage) {
    const total = step.usage.prompt_tokens + step.usage.completion_tokens;
    return `${formatTokenCount(total)} tok`;
  }
  if (step.estimated_tokens_max !== null && step.estimated_tokens_min !== null) {
    return t('cost.tokenRange', {
      min: formatTokenCount(step.estimated_tokens_min),
      max: formatTokenCount(step.estimated_tokens_max),
    });
  }
  return null;
}
</script>

<template>
  <div class="clarity-card p-4 space-y-3">
    <div class="flex items-start justify-between gap-3">
      <div class="space-y-1">
        <div class="flex items-center gap-2 flex-wrap">
          <Coins class="w-4 h-4 text-ink-secondary shrink-0" />
          <span class="text-sm font-semibold text-ink">
            {{ t('newTask.estimatedCostTitle') }}
          </span>
          <span
            v-if="summary"
            data-testid="cost-stage-badge"
            class="text-[11px] font-medium px-2 py-0.5 rounded-full bg-accent-soft text-ink"
          >
            {{ t(`cost.stage.${summary.stage}`) }}
          </span>
          <span
            v-if="summary?.has_unconfigured_pricing"
            data-testid="cost-unconfigured-badge"
            class="text-[11px] font-medium px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-700 dark:text-amber-300"
          >
            {{ t('cost.unconfigured') }}
          </span>
          <span
            v-else-if="summary && allStepsLocalFree"
            data-testid="cost-local-free-badge"
            class="text-[11px] font-medium px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-700 dark:text-emerald-300"
          >
            {{ t('cost.localFree') }}
          </span>
        </div>

        <div v-if="summary" class="flex flex-wrap items-baseline gap-3 pt-1">
          <div data-testid="cost-total-range" class="text-lg font-semibold tabular-nums text-ink">
            <template v-if="summary.totals_by_currency.length > 0">
              <span
                v-for="(amt, idx) in summary.totals_by_currency"
                :key="amt.currency"
                class="inline-flex items-baseline gap-2"
              >
                <span v-if="idx > 0" class="text-ink-muted text-sm">+</span>
                <template v-if="summary.stage === 'final' || amt.actual_spent > 0">
                  {{ formatCurrency(amt.actual_spent, amt.currency) }}
                  <span
                    v-if="amt.estimated_max > 0"
                    class="text-xs font-normal text-ink-secondary"
                  >
                    + {{ t('cost.estimatedRange', { min: formatCurrency(amt.estimated_min, amt.currency), max: formatCurrency(amt.estimated_max, amt.currency) }) }}
                  </span>
                </template>
                <template v-else>
                  {{
                    t('cost.estimatedRange', {
                      min: formatCurrency(amt.estimated_min, amt.currency),
                      max: formatCurrency(amt.estimated_max, amt.currency),
                    })
                  }}
                </template>
              </span>
            </template>
            <template v-else-if="summary.has_unconfigured_pricing">
              {{ t('cost.unconfigured') }}
            </template>
            <template v-else>
              {{ t('cost.localFree') }}
            </template>
          </div>

          <span
            v-if="actualTotalTokens > 0"
            data-testid="cost-total-tokens"
            class="text-xs text-ink-secondary tabular-nums"
          >
            {{ formatTokenCount(actualTotalTokens) }} tokens
            <template v-if="summary.total_usage.reasoning_tokens">
              · {{ t('cost.reasoningTokens', { count: formatTokenCount(summary.total_usage.reasoning_tokens) }) }}
            </template>
          </span>
          <span
            v-else-if="estimatedTokens.max > 0"
            data-testid="cost-total-tokens"
            class="text-xs text-ink-secondary tabular-nums"
          >
            {{
              t('cost.tokenRange', {
                min: formatTokenCount(estimatedTokens.min),
                max: formatTokenCount(estimatedTokens.max),
              })
            }}
          </span>

          <span
            v-if="summary.overall_cache_hit_rate !== null"
            data-testid="cost-cache-hit-rate"
            class="text-xs font-medium px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-700 dark:text-emerald-300 tabular-nums"
          >
            {{ t('cost.cacheHit', { percent: formatPercent(summary.overall_cache_hit_rate) }) }}
          </span>
        </div>

        <p v-else class="text-xs text-ink-muted">{{ t('cost.noData') }}</p>

        <p
          v-if="summary?.has_unconfigured_pricing"
          data-testid="cost-unconfigured-hint"
          class="text-[11px] leading-relaxed text-amber-700 dark:text-amber-300"
        >
          {{ t('cost.unconfiguredHint') }}
        </p>
      </div>

      <button
        v-if="summary && summary.steps.length > 0"
        type="button"
        data-testid="cost-breakdown-toggle"
        class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-surface-muted hover:text-ink shrink-0"
        @click="expanded = !expanded"
      >
        <span>
          {{ expanded ? t('newTask.estimatedCostCollapse') : t('newTask.estimatedCostExpand') }}
        </span>
        <ChevronUp v-if="expanded" class="w-3.5 h-3.5" />
        <ChevronDown v-else class="w-3.5 h-3.5" />
      </button>
    </div>

    <div
      v-if="summary && expanded && summary.steps.length > 0"
      class="pt-2 border-t border-hairline space-y-1.5"
    >
      <div
        v-for="step in summary.steps"
        :key="step.node_id"
        :data-testid="`cost-step-${step.node_id}`"
        class="flex items-center justify-between gap-3 px-2.5 py-1.5 rounded-[10px] bg-surface-muted/60 text-xs"
      >
        <div class="min-w-0 flex items-center gap-2">
          <span class="font-medium text-ink truncate">{{ stepDisplayName(step) }}</span>
          <span
            v-if="step.cache_hit_rate !== null"
            class="text-[11px] text-emerald-600 dark:text-emerald-400 tabular-nums shrink-0"
          >
            {{ t('cost.cacheHit', { percent: formatPercent(step.cache_hit_rate) }) }}
          </span>
        </div>

        <div class="flex items-center gap-3 shrink-0 tabular-nums">
          <span v-if="formatStepTokens(step)" class="text-ink-muted">
            {{ formatStepTokens(step) }}
          </span>
          <span
            class="font-medium"
            :class="
              step.price_state.kind === 'local_free'
                ? 'text-emerald-600 dark:text-emerald-400'
                : step.price_state.kind === 'unconfigured'
                  ? 'text-amber-600 dark:text-amber-400'
                  : 'text-ink'
            "
          >
            {{ formatStepPrice(step) }}
          </span>
        </div>
      </div>
    </div>
  </div>
</template>
