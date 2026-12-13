import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils';
import { nextTick } from 'vue';
import { resetApiClient, setApiClient } from '@/api/client';
import type { SubtitleCue } from '@/bindings';
import AppTooltip from '@/components/AppTooltip.vue';
import ProofreadTable from '@/components/ProofreadTable.vue';
import StylePreviewPanel from '@/components/StylePreviewPanel.vue';
import SubtitleTimelineNavigator from '@/components/SubtitleTimelineNavigator.vue';
import { useI18n } from '@/composables/useI18n';
import { hideTooltip, resetTooltipForTests, useTooltip } from '@/composables/useTooltip';
import { createMockApiClient } from '@/mocks/tauriMock';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore } from '@/stores/useTaskStore';
import {
  clusterIssueMarkers,
  computeDensityBuckets,
  effectiveTimelineDurationMs,
  findCueIndexByTimeMs,
  formatTimelineHms,
  parseTimelineJumpQuery,
} from '@/utils/timeline';

const wrappers: VueWrapper[] = [];
const originalScrollTo = HTMLElement.prototype.scrollTo;

function track<T extends VueWrapper>(w: T): T {
  wrappers.push(w);
  return w;
}

function dispatchPointerEvent(target: EventTarget, type: string, clientX: number): void {
  target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, clientX }));
}

function makeCues(count: number, stepMs = 2500): SubtitleCue[] {
  return Array.from({ length: count }, (_, idx) => {
    const id = idx + 1;
    const startMs = idx * stepMs;
    return {
      id,
      start_ms: startMs,
      end_ms: startMs + Math.round(stepMs * 0.72),
      source_text: `Source cue ${id}`,
      target_text: `译文第${id}句`,
      words: null,
    };
  });
}

describe('Phase 4 timeline utils & navigation gates', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    resetTooltipForTests();
    HTMLElement.prototype.scrollTo = function (opts?: ScrollToOptions | number, y?: number) {
      const top = typeof opts === 'object' && opts !== null ? (opts.top ?? 0) : (y ?? 0);
      this.scrollTop = top;
      this.dispatchEvent(new Event('scroll'));
    };
  });

  afterEach(() => {
    while (wrappers.length > 0) {
      wrappers.pop()?.unmount();
    }
    HTMLElement.prototype.scrollTo = originalScrollTo;
    resetTooltipForTests();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('timeline.ts binary search, time formatting, quick-jump parsing, density and clustering handle 10k cues', () => {
    const cues = makeCues(10_000, 1000);
    expect(effectiveTimelineDurationMs(cues, null)).toBe(9_999_720);
    expect(effectiveTimelineDurationMs(cues, 12_000_000)).toBe(12_000_000);

    // Binary search bounds, inside-cue hits, and nearest-gap fallback
    expect(findCueIndexByTimeMs([], 1000)).toBe(-1);
    expect(findCueIndexByTimeMs(cues, -50)).toBe(0);
    expect(findCueIndexByTimeMs(cues, 9_999_999)).toBe(9_999);
    expect(findCueIndexByTimeMs(cues, 4_250_300)).toBe(4250);
    // Gap between cue 0 (end 720ms) and cue 1 (start 1000ms) -> 950ms is nearer cue 1
    expect(findCueIndexByTimeMs(cues, 950)).toBe(1);
    expect(findCueIndexByTimeMs(cues, 800)).toBe(0);

    expect(formatTimelineHms(-100)).toBe('00:00:00');
    expect(formatTimelineHms(3_661_000)).toBe('01:01:01');

    // Query parser: #id, MM:SS, HH:MM:SS, seconds, and invalid inputs
    const byId = parseTimelineJumpQuery('#5000', cues);
    expect(byId?.cue.id).toBe(5000);
    expect(parseTimelineJumpQuery('02:05', cues)?.cue.id).toBe(126);
    expect(parseTimelineJumpQuery('01:00:00', cues)?.cue.id).toBe(3601);
    expect(parseTimelineJumpQuery('750s', cues)?.cue.id).toBe(751);
    expect(parseTimelineJumpQuery('750', cues)?.cue.id).toBe(751);
    expect(parseTimelineJumpQuery('#99999', cues)).toBeNull();
    expect(parseTimelineJumpQuery('12:99', cues)).toBeNull();
    expect(parseTimelineJumpQuery('invalid-query', cues)).toBeNull();

    const buckets = computeDensityBuckets(cues, 10_000_000, 40);
    expect(buckets).toHaveLength(40);
    expect(buckets.every((val) => val >= 0.08 && val <= 1)).toBe(true);

    const clustered = clusterIssueMarkers(
      [
        { cueId: 10, startMs: 10_000, severity: 'warning' },
        { cueId: 11, startMs: 11_000, severity: 'danger' },
        { cueId: 9000, startMs: 9_000_000, severity: 'warning' },
      ],
      10_000_000,
      50,
    );
    expect(clustered.length).toBe(2);
    expect(clustered[0].severity).toBe('danger');
  });

  it('SubtitleTimelineNavigator handles drag (commit false -> true), instant AppTooltip, keyboard nav & quick-jump', async () => {
    const cues = makeCues(100, 1000);
    track(mount(AppTooltip));
    const wrapper = track(
      mount(SubtitleTimelineNavigator, {
        props: {
          cues,
          totalDurationMs: 100_000,
          currentCueId: 1,
          variant: 'bar',
          showStepButtons: true,
          issueMarkers: [{ cueId: 50, startMs: 49_000, severity: 'danger' }],
        },
      }),
    );
    await flushPromises();

    expect(wrapper.findAll('[data-testid="timeline-issue-marker"]')).toHaveLength(1);

    const trackEl = wrapper.get('[data-testid="timeline-track"]').element as HTMLElement;
    vi.spyOn(trackEl, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      right: 400,
      top: 10,
      bottom: 42,
      width: 400,
      height: 32,
      x: 0,
      y: 10,
      toJSON: () => ({}),
    });

    const { state: tooltipState } = useTooltip();
    await wrapper.get('[data-testid="timeline-track"]').trigger('pointerdown', {
      button: 0,
      pointerId: 1,
      clientX: 100,
    });
    expect(tooltipState.visible).toBe(true);
    expect(tooltipState.instant).toBe(true);

    dispatchPointerEvent(window, 'pointermove', 200);
    await nextTick();
    dispatchPointerEvent(window, 'pointerup', 200);
    await nextTick();

    const jumped = wrapper.emitted('jump') ?? [];
    expect(jumped.length).toBeGreaterThanOrEqual(3);
    expect((jumped[0][0] as { commit: boolean }).commit).toBe(false);
    expect((jumped.at(-1)?.[0] as { commit: boolean; ms: number }).commit).toBe(true);
    expect((jumped.at(-1)?.[0] as { ms: number }).ms).toBe(50_000);
    expect(tooltipState.visible).toBe(false);

    // Quick-jump valid and invalid
    await wrapper.get('[data-testid="timeline-jump-input"]').setValue('#75');
    await wrapper.get('form').trigger('submit');
    const afterForm = (wrapper.emitted('jump') ?? []).at(-1)?.[0] as { cue: SubtitleCue; commit: boolean };
    expect(afterForm.cue.id).toBe(75);
    expect(afterForm.commit).toBe(true);

    await wrapper.get('[data-testid="timeline-jump-input"]').setValue('#999999');
    await wrapper.get('form').trigger('submit');
    expect(wrapper.get('[data-testid="timeline-jump-input"]').attributes('aria-invalid')).toBe('true');

    // Keyboard & step buttons
    await wrapper.get('[data-testid="timeline-track"]').trigger('keydown', { key: 'End' });
    const endJump = (wrapper.emitted('jump') ?? []).at(-1)?.[0] as { cue: SubtitleCue };
    expect(endJump.cue.id).toBe(100);

    await wrapper.setProps({ currentCueId: 50 });
    await wrapper.get('[data-testid="timeline-step-prev"]').trigger('click');
    await wrapper.get('[data-testid="timeline-step-next"]').trigger('click');
    expect(wrapper.emitted('step')).toEqual([[-1], [1]]);
  });

  it('ProofreadTable timeline jump clears blocking filters, highlights cue row and strictly preserves UX-G2-1 0s transitions', async () => {
    const cues = makeCues(80, 2000);
    // Mark cue 15 and cue 42 with inverted timestamps so mock quality report flags both
    cues[14] = { ...cues[14], start_ms: 31_000, end_ms: 28_000 };
    cues[41] = { ...cues[41], start_ms: 85_000, end_ms: 82_000 };

    const mock = createMockApiClient();
    vi.spyOn(mock, 'evaluateProofreadQuality').mockResolvedValue({
      timeline_overlaps: [],
      inverted_cues: [15, 42],
      too_short_or_long_cues: [],
      line_length_violations: [],
      cps_violations: [],
      llm_artifact_leaks: [],
      script_mismatch_cues: [],
      glossary_hit_rate: null,
      passed_hard_gates: false,
    });
    setApiClient(mock);

    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');

    const wrapper = track(
      mount(ProofreadTable, {
        props: {
          cues,
          taskId: 'task-1',
          durationMs: 160_000,
          language: 'en',
          hasWordTimestamps: true,
          isManual: false,
        },
        attachTo: document.body,
      }),
    );
    await flushPromises();

    const scrollEl = wrapper.get('[data-testid="proofread-scroll-container"]').element as HTMLElement;
    Object.defineProperty(scrollEl, 'clientHeight', { value: 600, configurable: true });
    Object.defineProperty(scrollEl, 'scrollHeight', { value: cues.length * 68, configurable: true });

    // Turn on issue filter, then quick-jump to cue #35 (non-issue): filter auto-clears and #35 highlights
    await wrapper.get('[data-testid="proofread-filter-issues"]').trigger('click');
    await nextTick();
    expect(wrapper.find('[data-testid="proofread-filter-issues"]').attributes('aria-pressed')).toBe('true');

    await wrapper.get('[data-testid="timeline-jump-input"]').setValue('#35');
    await wrapper.get('form').trigger('submit');
    await flushPromises();
    await nextTick();
    await nextTick();

    expect(wrapper.find('[data-testid="proofread-filter-issues"]').attributes('aria-pressed')).toBe('false');
    const highlightedRow = wrapper.find('[data-testid="cue-row"][data-cue-id="35"]');
    expect(highlightedRow.exists()).toBe(true);
    expect(highlightedRow.attributes('data-jump-highlighted')).toBe('true');
    expect(highlightedRow.find('[data-testid="cue-jump-highlight"]').exists()).toBe(true);

    // UX-G2-1: row and all 4 inline inputs keep 0s transition even while highlighted
    const rowCandidates = [
      highlightedRow.element,
      ...highlightedRow.element.querySelectorAll('[data-testid^="cue-start-"], [data-testid^="cue-end-"], [data-testid^="cue-source-"], [data-testid^="cue-target-"]'),
    ];
    for (const el of rowCandidates) {
      expect(Array.from(el.classList).join(' ')).not.toMatch(/\btransition(-|\[)|animate-|duration-/);
      expect((el as HTMLElement).style.transitionDuration).toBe('');
    }

    // Issue stepper Next jumps to #42 (after #35)
    await wrapper.get('[data-testid="proofread-next-issue-btn"]').trigger('click');
    await flushPromises();
    await nextTick();
    await nextTick();
    const issueRow = wrapper.find('[data-testid="cue-row"][data-cue-id="42"]');
    expect(issueRow.exists()).toBe(true);
    expect(issueRow.attributes('data-jump-highlighted')).toBe('true');
  });

  it('StylePreviewPanel removes cue limit (300 cues), debounces timeline scrub with monotonic guard, and renders all 7 preset mini-cards', async () => {
    const cues = makeCues(300, 1500);
    const mock = createMockApiClient();

    let callCount = 0;
    let resolveSlowFirst: (path: string) => void = () => {};
    const extractSpy = vi.spyOn(mock, 'extractPreviewFrame').mockImplementation(async (_taskId, ms) => {
      callCount += 1;
      if (callCount === 2) {
        return new Promise<string>((resolve) => {
          resolveSlowFirst = resolve;
        });
      }
      return `mock://preview/${ms}.jpg`;
    });
    setApiClient(mock);

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = track(
      mount(StylePreviewPanel, {
        props: {
          task: taskStore.activeTaskDetail!.task,
          cues,
        },
      }),
    );
    await flushPromises();

    // 1. All 7 built-in style preset mini-cards render & switch template
    expect(wrapper.findAll('[data-testid^="style-preset-card-"]')).toHaveLength(7);
    await wrapper.get('[data-testid="style-preset-card-style-bilingual-study"]').trigger('click');
    await nextTick();
    expect(
      (wrapper.get('[data-testid="style-template-select"]').element as HTMLSelectElement).value,
    ).toBe('style-bilingual-study');

    // 2. Full-cue searchable picker reaches cue #285 beyond legacy 200 cap
    await wrapper.get('[data-testid="preview-cue-picker"]').trigger('click');
    await nextTick();
    await wrapper.get('[data-testid="preview-cue-search"]').setValue('#285');
    await nextTick();
    await wrapper.get('[data-testid="preview-cue-option-285"]').trigger('click');
    // Call 2 (cue #285) stays pending; now pick #290 right away -> call 3 resolves immediately
    await nextTick();
    expect(wrapper.get('[data-testid="preview-primary-line"]').text()).toContain('译文第285句');

    await wrapper.get('[data-testid="preview-cue-picker"]').trigger('click');
    await nextTick();
    await wrapper.get('[data-testid="preview-cue-search"]').setValue('#290');
    await nextTick();
    await wrapper.get('[data-testid="preview-cue-option-290"]').trigger('click');
    await flushPromises();

    const frameAfter290 = wrapper.get('[data-testid="preview-frame-img"]').attributes('src');
    expect(frameAfter290).toContain('434');

    // Resolve stale slow request #2: monotonic frameLoadSeq must ignore it!
    resolveSlowFirst('mock://preview/stale-should-ignore.jpg');
    await flushPromises();
    expect(wrapper.get('[data-testid="preview-frame-img"]').attributes('src')).toBe(frameAfter290);

    // 3. Timeline drag (commit: false) updates overlay synchronously with zero extractPreviewFrame calls;
    // pointerup (commit: true) debounces 180ms before firing extractPreviewFrame
    extractSpy.mockClear();
    vi.useFakeTimers();

    const trackEl = wrapper.get('[data-testid="timeline-track"]').element as HTMLElement;
    vi.spyOn(trackEl, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      right: 300,
      top: 0,
      bottom: 28,
      width: 300,
      height: 28,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });

    await wrapper.get('[data-testid="timeline-track"]').trigger('pointerdown', {
      button: 0,
      pointerId: 1,
      clientX: 150,
    });
    dispatchPointerEvent(window, 'pointermove', 60);
    await nextTick();

    // Live overlay updated synchronously during drag & still obeys UX-G2-2 0s transition
    const primaryEl = wrapper.get('[data-testid="preview-primary-line"]');
    expect(primaryEl.text()).toContain('译文');
    expect(Array.from(primaryEl.element.classList).join(' ')).not.toMatch(
      /\btransition(-|\[)|animate-|duration-/,
    );
    expect(extractSpy).not.toHaveBeenCalled();

    // Release (commit: true): still 0ms before 180ms debounce expires, then fires after 180ms
    dispatchPointerEvent(window, 'pointerup', 60);
    await nextTick();
    expect(extractSpy).not.toHaveBeenCalled();

    vi.advanceTimersByTime(190);
    await flushPromises();
    expect(extractSpy).toHaveBeenCalledTimes(1);
  });
});
