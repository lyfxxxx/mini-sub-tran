import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount, type VueWrapper } from '@vue/test-utils';
import AppTooltip from '@/components/AppTooltip.vue';
import {
  computeTooltipPosition,
  hideTooltip,
  resetTooltipForTests,
  showTooltip,
  updateTooltip,
} from '@/composables/useTooltip';

let mounted: VueWrapper | null = null;

function queryTooltip(): HTMLElement | null {
  return document.body.querySelector('[data-testid="app-tooltip"]');
}

describe('AppTooltip & useTooltip', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    resetTooltipForTests();
  });

  afterEach(() => {
    mounted?.unmount();
    mounted = null;
    resetTooltipForTests();
    vi.useRealTimers();
  });

  it('auto-flips when overflowing preferred edge and clamps within viewport padding', () => {
    const flippedBottom = computeTooltipPosition(
      { left: 200, top: 6, width: 40, height: 24 },
      { width: 120, height: 32 },
      { width: 800, height: 600 },
      'top',
    );
    expect(flippedBottom.placement).toBe('bottom');
    expect(flippedBottom.top).toBe(38);

    const flippedRight = computeTooltipPosition(
      { left: 4, top: 120, width: 20, height: 24 },
      { width: 140, height: 32 },
      { width: 800, height: 600 },
      'left',
    );
    expect(flippedRight.placement).toBe('right');
    expect(flippedRight.left).toBe(32);

    const clamped = computeTooltipPosition(
      { left: 785, top: 580, width: 15, height: 20 },
      { width: 140, height: 40 },
      { width: 800, height: 600 },
      'top',
    );
    expect(clamped.left).toBeLessThanOrEqual(800 - 140 - 8);
    expect(clamped.left).toBeGreaterThanOrEqual(8);
    expect(clamped.top).toBeGreaterThanOrEqual(8);
  });

  it('honors 280ms show / 80ms hide delay, instant scrub updates, and Escape dismissal', async () => {
    mounted = mount(AppTooltip);
    const anchor = { left: 120, top: 180, width: 64, height: 28 };

    showTooltip(anchor, 'Standard delayed tooltip', { detail: 'Extra context' });
    vi.advanceTimersByTime(279);
    await Promise.resolve();
    expect(queryTooltip()).toBeNull();

    vi.advanceTimersByTime(1);
    await Promise.resolve();
    const tooltip = queryTooltip();
    expect(tooltip).not.toBeNull();
    expect(tooltip?.getAttribute('role')).toBe('tooltip');
    expect(tooltip?.classList.contains('pointer-events-none')).toBe(true);
    expect(tooltip?.textContent).toContain('Standard delayed tooltip');
    expect(tooltip?.textContent).toContain('Extra context');

    hideTooltip();
    vi.advanceTimersByTime(79);
    await Promise.resolve();
    expect(queryTooltip()).not.toBeNull();

    vi.advanceTimersByTime(1);
    await Promise.resolve();
    expect(queryTooltip()).toBeNull();

    updateTooltip(anchor, 'Scrubbing 01:12', { instant: true });
    await Promise.resolve();
    expect(queryTooltip()?.textContent).toContain('Scrubbing 01:12');

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await Promise.resolve();
    expect(queryTooltip()).toBeNull();
  });

  it('links the anchor with aria-describedby and restores it on hide', async () => {
    mounted = mount(AppTooltip);
    const anchor = document.createElement('button');
    anchor.setAttribute('aria-describedby', 'existing-hint');
    document.body.appendChild(anchor);

    try {
      showTooltip(anchor, 'Anchored tooltip', { instant: true });
      await Promise.resolve();
      expect(queryTooltip()?.textContent).toContain('Anchored tooltip');
      expect(anchor.getAttribute('aria-describedby')).toBe('app-tooltip');

      hideTooltip(true);
      await Promise.resolve();
      expect(queryTooltip()).toBeNull();
      // A pre-existing description is preserved verbatim.
      expect(anchor.getAttribute('aria-describedby')).toBe('existing-hint');

      // A bare anchor gets the attribute removed again (never left dangling).
      anchor.removeAttribute('aria-describedby');
      showTooltip(anchor, 'Second tooltip', { instant: true });
      await Promise.resolve();
      expect(anchor.getAttribute('aria-describedby')).toBe('app-tooltip');

      resetTooltipForTests();
      await Promise.resolve();
      expect(anchor.hasAttribute('aria-describedby')).toBe(false);
    } finally {
      anchor.remove();
    }
  });
});
