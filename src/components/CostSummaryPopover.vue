<script setup lang="ts">
import { computed, ref } from 'vue';
import { ChevronRight, Coins } from 'lucide-vue-next';
import AccordionPanel from '@/components/AccordionPanel.vue';
import NumericTick from '@/components/NumericTick.vue';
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

/** Flattened total so `NumericTick` keeps a single text node (gate 2 parses it). */
const costTotalRangeText = computed(() => {
  const summary = props.summary;
  if (!summary) {
    return t('cost.noData');
  }
  if (summary.totals_by_currency.length > 0) {
    return summary.totals_by_currency
      .map((amt) => {
        if (summary.stage === 'final' || amt.actual_spent > 0) {
          const actual = formatCurrency(amt.actual_spent, amt.currency);
          if (amt.estimated_max > 0) {
            return `${actual} + ${t('cost.estimatedRange', {
              min: formatCurrency(amt.estimated_min, amt.currency),
              max: formatCurrency(amt.estimated_max, amt.currency),
            })}`;
          }
          return actual;
        }
        return t('cost.estimatedRange', {
          min: formatCurrency(amt.estimated_min, amt.currency),
          max: formatCurrency(amt.estimated_max, amt.currency),
        });
      })
      .join(' + ');
  }
  if (summary.has_unconfigured_pricing) {
    return t('cost.unconfigured');
  }
  return t('cost.localFree');
});

const costTotalTokensText = computed(() => {
  const summary = props.summary;
  if (!summary) {
    return '';
  }
  if (actualTotalTokens.value > 0) {
    const reasoning = summary.total_usage.reasoning_tokens
      ? ` · ${t('cost.reasoningTokens', { count: formatTokenCount(summary.total_usage.reasoning_tokens) })}`
      : '';
    return `${formatTokenCount(actualTotalTokens.value)} tokens${reasoning}`;
  }
  if (estimatedTokens.value.max > 0) {
    return t('cost.tokenRange', {
      min: formatTokenCount(estimatedTokens.value.min),
      max: formatTokenCount(estimatedTokens.value.max),
    });
  }
  return '';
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
            class="text-xs font-medium px-2 py-0.5 rounded-full bg-accent-soft text-accent-text"
          >
            {{ t(`cost.stage.${summary.stage}`) }}
          </span>
          <span
            v-if="summary?.has_unconfigured_pricing"
            data-testid="cost-unconfigured-badge"
            class="text-xs font-medium px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-700 dark:text-amber-300"
          >
            {{ t('cost.unconfigured') }}
          </span>
          <span
            v-else-if="summary && allStepsLocalFree"
            data-testid="cost-local-free-badge"
            class="text-xs font-medium px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-700 dark:text-emerald-300"
          >
            {{ t('cost.localFree') }}
          </span>
        </div>

        <div v-if="summary" class="flex flex-wrap items-baseline gap-3 pt-1">
          <NumericTick
            data-testid="cost-total-range"
            :value="costTotalRangeText"
            class="text-lg font-semibold tabular-nums text-ink"
          />

          <NumericTick
            v-if="costTotalTokensText"
            data-testid="cost-total-tokens"
            :value="costTotalTokensText"
            class="text-xs text-ink-secondary tabular-nums"
          />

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
          class="text-xs leading-relaxed text-amber-700 dark:text-amber-300"
        >
          {{ t('cost.unconfiguredHint') }}
        </p>
      </div>

      <button
        v-if="summary && summary.steps.length > 0"
        type="button"
        data-testid="cost-breakdown-toggle"
        :data-open="expanded ? 'true' : 'false'"
        :aria-expanded="expanded"
        class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-surface-muted hover:text-ink shrink-0"
        @click="expanded = !expanded"
      >
        <span>
          {{ expanded ? t('newTask.estimatedCostCollapse') : t('newTask.estimatedCostExpand') }}
        </span>
        <ChevronRight class="w-3.5 h-3.5 chevron-rotate" />
      </button>
    </div>

    <AccordionPanel v-if="summary && summary.steps.length > 0" :open="expanded">
      <div class="pt-2 border-t border-hairline space-y-1.5">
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
            class="text-xs text-emerald-600 dark:text-emerald-400 tabular-nums shrink-0"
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
    </AccordionPanel>
  </div>
</template>
