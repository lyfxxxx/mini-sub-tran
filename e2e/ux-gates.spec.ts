import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

/**
 * Runtime UX gates (UX-G1-2 / G1-3 / G2-1 / G2-2 / G3-1 / G5-1 / G6-1).
 *
 * Runs against the browser mock (`VITE_MOCK_TAURI=1`). `?mockCues=<n>` seeds task-1 with a
 * deterministic subtitle document so the virtualization and quality-count gates are exact.
 */

const AWAITING_REVIEW_RE = /Awaiting Review|待校对|待校對|校正待ち/;

async function boot(page: Page, query = ''): Promise<void> {
  await page.goto(`/${query}`);
  await expect(page.getByTestId('nav-history-section')).toBeVisible();
  await expect(page.getByTestId('history-task-task-1')).toBeVisible();
}

async function openProofread(page: Page, taskId = 'task-1'): Promise<void> {
  await page.getByTestId(`history-task-${taskId}`).click();
  await expect(page.getByTestId('task-detail-view')).toBeVisible();
  await page.getByTestId('tab-proofread').click();
  await expect(page.getByTestId('save-proofread-btn')).toBeVisible();
}

/** Max CSS transition duration (ms) for an element, including shorthand values. */
async function maxTransitionMs(page: Page, selector: string): Promise<number> {
  return page.evaluate((sel) => {
    const el = document.querySelector<HTMLElement>(sel);
    if (!el) {
      return -1;
    }
    const raw = getComputedStyle(el).transitionDuration || '0s';
    const parts = raw.split(',').map((part) => part.trim());
    let max = 0;
    for (const part of parts) {
      if (part.endsWith('ms')) {
        max = Math.max(max, Number.parseFloat(part));
      } else if (part.endsWith('s')) {
        max = Math.max(max, Number.parseFloat(part) * 1000);
      }
    }
    return max;
  }, selector);
}

async function accessibleViolations(page: Page, label: string): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(['wcag22aa']).analyze();
  const blocking = results.violations
    .filter((v) => v.impact === 'critical' || v.impact === 'serious')
    .map((v) => `${v.id} (${v.impact}): ${v.nodes.length} node(s) @ ${label}`);
  expect(blocking).toEqual([]);
}

test.describe('UX runtime gates', () => {
  test('ux_g1_2_numeric_nodes_use_tabular_nums_and_proofread_body_is_14px', async ({ page }) => {
    await boot(page);
    await openProofread(page);
    await expect(page.getByTestId('cue-row').first()).toBeVisible();

    const numeric = await page.evaluate(() => {
      const selectors = [
        '[data-testid="task-cost-header"]',
        '[data-testid="task-cache-hit-rate"]',
        '[data-testid="cue-start-1"]',
        '[data-testid="cue-end-1"]',
        '[data-testid="proofread-filter-issues"]',
      ];
      return selectors.map((sel) => {
        const el = document.querySelector<HTMLElement>(sel);
        if (!el) {
          return { sel, found: false, numeric: '', fontSize: 0 };
        }
        const style = getComputedStyle(el);
        return {
          sel,
          found: true,
          numeric: style.fontVariantNumeric,
          fontSize: Number.parseFloat(style.fontSize),
        };
      });
    });

    const found = numeric.filter((n) => n.found);
    expect(found.length).toBeGreaterThanOrEqual(3);
    for (const node of found) {
      expect(node.numeric, `${node.sel} must use tabular-nums`).toContain('tabular-nums');
      expect(node.fontSize, `${node.sel} must stay >= 12px`).toBeGreaterThanOrEqual(12);
    }

    for (const testId of ['cue-source-1', 'cue-target-1']) {
      const fontSize = await page
        .getByTestId(testId)
        .evaluate((el) => Number.parseFloat(getComputedStyle(el).fontSize));
      expect(fontSize, `${testId} body copy must be >= 14px`).toBeGreaterThanOrEqual(14);
    }
  });

  test('ux_g2_1_ten_thousand_cues_render_few_rows_without_transitions', async ({ page }) => {
    await boot(page, '?mockCues=10000');
    await openProofread(page);

    const rows = page.getByTestId('cue-row');
    await expect(rows.first()).toBeVisible();
    const rowCount = await rows.count();
    expect(rowCount, 'virtualised rows must stay well under 80').toBeLessThan(80);
    expect(rowCount).toBeGreaterThan(0);

    expect(await maxTransitionMs(page, '[data-testid="cue-row"]')).toBe(0);
    for (const sel of [
      '[data-testid="cue-start-1"]',
      '[data-testid="cue-end-1"]',
      '[data-testid="cue-source-1"]',
      '[data-testid="cue-target-1"]',
    ]) {
      expect(await maxTransitionMs(page, sel), `${sel} must not animate`).toBe(0);
    }
  });

  test('ux_g2_2_style_preview_overlay_text_has_no_transition', async ({ page }) => {
    await boot(page);
    await page.getByTestId('history-task-task-1').click();
    await page.getByTestId('tab-style').click();
    await expect(page.getByTestId('preview-primary-line')).toBeVisible();

    expect(await maxTransitionMs(page, '[data-testid="preview-primary-line"]')).toBe(0);
    expect(await maxTransitionMs(page, '[data-testid="preview-secondary-line"]')).toBe(0);
  });

  test('ux_g3_1_reduced_motion_zeroes_core_transitions', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await boot(page);
    await expect(page.getByTestId('nav-new-task')).toBeVisible();

    for (const sel of [
      '[data-testid="nav-new-task"]',
      '[data-testid="nav-settings"]',
      '[data-testid="media-file-input"]',
    ]) {
      const ms = await maxTransitionMs(page, sel);
      expect(ms, `${sel} must honour prefers-reduced-motion`).toBeLessThanOrEqual(1);
    }

    await openProofread(page);
    await expect(page.getByTestId('cue-row').first()).toBeVisible();
    expect(await maxTransitionMs(page, '[data-testid="cue-target-1"]')).toBeLessThanOrEqual(1);
  });

  test('ux_g5_1_issue_counter_matches_backend_quality_report', async ({ page }) => {
    await boot(page, '?mockCues=120');
    await openProofread(page);

    const filterBtn = page.getByTestId('proofread-filter-issues');
    // Mock seeds 120 cues and inverts every 10th one -> exactly 12 flagged rows from quality.rs parity.
    await expect(filterBtn).toHaveAttribute('data-issue-count', '12');

    const flagged = page.locator('[data-testid="cue-row"][data-issue-severity]');
    expect(await flagged.count()).toBeGreaterThan(0);
    for (const value of await flagged.evaluateAll((els) =>
      els.map((el) => el.getAttribute('data-issue-severity')),
    )) {
      expect(['danger', 'warning']).toContain(value);
    }

    await filterBtn.click();
    await expect(page.getByTestId('proofread-filter-issues')).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    const visibleIssues = await page.getByTestId('cue-row').count();
    expect(visibleIssues).toBeLessThanOrEqual(12);
    await expect(page.getByTestId('cue-issue-10')).toBeVisible();
  });

  test('ux_g1_3_axe_wcag22aa_finds_no_critical_or_serious_violations', async ({ page }) => {
    await boot(page);
    await expect(page.getByTestId('media-dropzone')).toBeVisible();
    await accessibleViolations(page, 'new-task');

    await page.getByTestId('nav-presets').click();
    await expect(page.getByTestId('create-preset-btn')).toBeVisible();
    await accessibleViolations(page, 'presets');

    await page.getByTestId('nav-models').click();
    await page.getByTestId('models-tab-engines').click();
    await expect(page.getByTestId('download-ffmpeg-btn')).toBeVisible();
    await accessibleViolations(page, 'models-engines');

    await page.getByTestId('nav-settings').click();
    await expect(page.getByTestId('save-settings-btn')).toBeVisible();
    await accessibleViolations(page, 'settings');

    await page.getByTestId('history-task-task-1').click();
    await expect(page.getByTestId('task-detail-status')).toHaveText(AWAITING_REVIEW_RE);
    await accessibleViolations(page, 'task-detail-pipeline');

    await page.getByTestId('tab-proofread').click();
    await expect(page.getByTestId('save-proofread-btn')).toBeVisible();
    await accessibleViolations(page, 'task-detail-proofread');

    await page.getByTestId('tab-style').click();
    await expect(page.getByTestId('style-preview-stage')).toBeVisible();
    await accessibleViolations(page, 'task-detail-style');
  });

  test('ux_g6_1_narrow_viewport_has_no_overflow_in_all_four_locales', async ({ page }) => {
    await boot(page);
    await page.setViewportSize({ width: 1024, height: 680 });

    const readHeaderHeight = async (): Promise<number> =>
      page.evaluate(() => {
        const header = document.querySelector('main header');
        return header ? Math.round(header.getBoundingClientRect().height) : -1;
      });

    const assertNoOverflow = async (label: string): Promise<void> => {
      const metrics = await page.evaluate(() => {
        const containers = ['aside', 'main'].map((selector) => {
          const el = document.querySelector<HTMLElement>(selector);
          return {
            selector,
            scrollWidth: el?.scrollWidth ?? 0,
            clientWidth: el?.clientWidth ?? 0,
          };
        });
        return {
          docScroll: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
          containers,
        };
      });
      expect(metrics.docScroll, `document overflow on ${label}`).toBeLessThanOrEqual(
        metrics.innerWidth,
      );
      for (const c of metrics.containers) {
        expect(
          c.scrollWidth,
          `${c.selector} overflow on ${label}`,
          ).toBeLessThanOrEqual(c.clientWidth + 1);
      }
      const headerHeight = await readHeaderHeight();
      expect(headerHeight, `header height on ${label}`).toBeGreaterThan(0);
      expect(headerHeight, `header must stay single-line (<= 56px) on ${label}`).toBeLessThanOrEqual(
        56,
      );
    };

    for (const locale of ['zh-CN', 'zh-TW', 'en-US', 'ja-JP']) {
      await page.getByTestId('nav-settings').click();
      await page.getByTestId('settings-ui-language').selectOption(locale);
      await expect(page.locator('html')).toHaveAttribute(
        'lang',
        locale === 'en-US' ? 'en' : locale === 'ja-JP' ? 'ja' : locale,
      );
      await assertNoOverflow(`settings ${locale}`);

      await page.getByTestId('history-task-task-1').click();
      await expect(page.getByTestId('task-detail-view')).toBeVisible();
      for (const tab of ['pipeline', 'proofread', 'style']) {
        await page.getByTestId(`tab-${tab}`).click();
        await assertNoOverflow(`task-detail-${tab} ${locale}`);
      }

      await page.getByTestId('nav-new-task').click();
      await expect(page.getByTestId('start-tasks-btn')).toBeVisible();
      await assertNoOverflow(`new-task ${locale}`);

      await page.getByTestId('nav-models').click();
      await expect(page.getByTestId('models-tab-llm')).toBeVisible();
      await assertNoOverflow(`models ${locale}`);

      await page.getByTestId('nav-presets').click();
      await expect(page.getByTestId('create-preset-btn')).toBeVisible();
      await assertNoOverflow(`presets ${locale}`);
    }
  });
});
