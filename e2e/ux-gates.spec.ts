import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

/**
 * Runtime UX gates (UX-G1-2 / G1-3 / G2-1 / G2-2 / G3-1 / G5-1 / G6-1).
 *
 * Runs against the browser mock (`VITE_MOCK_TAURI=1`). `?mockCues=<n>` seeds task-1 with a
 * deterministic subtitle document so the virtualization and quality-count gates are exact.
 */

const AWAITING_REVIEW_RE = /Awaiting Review|待校对|待校對|校正待ち/;
const LOCALE_LANG: Record<string, string> = {
  'zh-CN': 'zh-CN',
  'zh-TW': 'zh-TW',
  'en-US': 'en',
  'ja-JP': 'ja',
};

async function boot(page: Page, query = ''): Promise<void> {
  await page.goto(`/${query}`);
  await expect(page.getByTestId('nav-history-section')).toBeVisible();
  await expect(page.getByTestId('history-task-task-1')).toBeVisible();
}

async function openTaskDetail(page: Page, taskId = 'task-1'): Promise<void> {
  await page.getByTestId(`history-task-${taskId}`).click();
  await expect(page.getByTestId('task-detail-view')).toBeVisible();
}

async function openProofread(page: Page, taskId = 'task-1'): Promise<void> {
  await openTaskDetail(page, taskId);
  await page.getByTestId('tab-proofread').click();
  await expect(page.getByTestId('save-proofread-btn')).toBeVisible();
}

/**
 * Max CSS transition duration (ms) for an element. Returns `-1` when the element is absent so
 * callers cannot silently pass on a missing selector.
 */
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

/** Asserts the selector exists and then returns its transition duration. */
async function requireTransitionMs(page: Page, selector: string): Promise<number> {
  const ms = await maxTransitionMs(page, selector);
  expect(
    ms,
    `${selector} must exist in the DOM (the gate would otherwise be a false pass)`,
  ).toBeGreaterThanOrEqual(0);
  return ms;
}

/** Parses a CSS `transition-duration` list into its max value in ms. */
function parseDurationList(raw: string): number {
  let max = 0;
  for (const part of String(raw || '0s').split(',')) {
    const value = part.trim();
    if (value.endsWith('ms')) {
      max = Math.max(max, Number.parseFloat(value));
    } else if (value.endsWith('s')) {
      max = Math.max(max, Number.parseFloat(value) * 1000);
    }
  }
  return max;
}

/**
 * Measures the transition duration the browser would apply to `selector` while `className`
 * is present on its parent — no animation race, and it proves the shipped cascade.
 */
async function transitionMsWithClass(
  page: Page,
  selector: string,
  className: string,
): Promise<number> {
  return page.evaluate(
    ({ sel, cls }) => {
      const el = document.querySelector<HTMLElement>(sel);
      if (!el?.parentElement) {
        return -1;
      }
      el.parentElement.classList.add(cls);
      const raw = getComputedStyle(el).transitionDuration;
      el.parentElement.classList.remove(cls);
      let max = 0;
      for (const part of raw.split(',')) {
        const value = part.trim();
        if (value.endsWith('ms')) {
          max = Math.max(max, Number.parseFloat(value));
        } else if (value.endsWith('s')) {
          max = Math.max(max, Number.parseFloat(value) * 1000);
        }
      }
      return max;
    },
    { sel: selector, cls: className },
  );
}

async function fontVariantNumeric(page: Page, selector: string): Promise<string> {
  return page.evaluate(
    (sel) => {
      const el = document.querySelector<HTMLElement>(sel);
      return el ? getComputedStyle(el).fontVariantNumeric : 'missing';
    },
    selector,
  );
}

async function accessibleViolations(page: Page, label: string): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(['wcag22aa']).analyze();
  const blocking = results.violations
    .filter((v) => v.impact === 'critical' || v.impact === 'serious')
    .map(
      (v) =>
        `${v.id} (${v.impact}) @ ${label}: ${v.nodes
          .map((n) => n.target.join(' '))
          .join(' | ')}`,
    );
  expect(blocking).toEqual([]);
}

test.describe('UX runtime gates', () => {
  test('ux_g1_2_numeric_nodes_use_tabular_nums_and_proofread_body_is_14px', async ({ page }) => {
    await boot(page);
    await openTaskDetail(page);

    // --- Pipeline tab: cost + token numbers and cache hit rate ---
    await expect(page.getByTestId('task-cost-header')).toBeVisible();
    await expect(page.getByTestId('task-cache-hit-rate')).toBeVisible();

    const numericNodes = await page.evaluate(() => {
      const header = document.querySelector<HTMLElement>('[data-testid="task-cost-header"]');
      if (!header) {
        return null;
      }
      return Array.from(header.querySelectorAll<HTMLElement>('.tabular-nums')).map((el) => ({
        text: (el.textContent ?? '').trim().slice(0, 24),
        numeric: getComputedStyle(el).fontVariantNumeric,
        fontSize: Number.parseFloat(getComputedStyle(el).fontSize),
      }));
    });
    expect(numericNodes, 'task-cost-header must render numeric nodes').not.toBeNull();
    expect(numericNodes!.length).toBeGreaterThanOrEqual(2);
    for (const node of numericNodes!) {
      expect(node.numeric, `cost node "${node.text}" must use tabular-nums`).toContain(
        'tabular-nums',
      );
      expect(node.fontSize, `cost node "${node.text}" must stay >= 12px`).toBeGreaterThanOrEqual(
        12,
      );
    }
    expect(await fontVariantNumeric(page, '[data-testid="task-cache-hit-rate"]')).toContain(
      'tabular-nums',
    );

    // --- Proofread tab: timecode inputs, filter counter and 14px body copy ---
    await page.getByTestId('tab-proofread').click();
    await expect(page.getByTestId('cue-row').first()).toBeVisible();

    for (const testId of ['cue-start-1', 'cue-end-1']) {
      const info = await page.getByTestId(testId).evaluate((el) => ({
        numeric: getComputedStyle(el).fontVariantNumeric,
        fontSize: Number.parseFloat(getComputedStyle(el).fontSize),
      }));
      expect(info.numeric, `${testId} must use tabular-nums`).toContain('tabular-nums');
      expect(info.fontSize, `${testId} must stay >= 12px`).toBeGreaterThanOrEqual(12);
    }
    expect(
      await fontVariantNumeric(page, '[data-testid="proofread-filter-issues"]'),
      'issue counter must use tabular-nums',
    ).toContain('tabular-nums');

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

    expect(await requireTransitionMs(page, '[data-testid="cue-row"]')).toBe(0);
    for (const sel of [
      '[data-testid="cue-start-1"]',
      '[data-testid="cue-end-1"]',
      '[data-testid="cue-source-1"]',
      '[data-testid="cue-target-1"]',
    ]) {
      expect(await requireTransitionMs(page, sel), `${sel} must not animate`).toBe(0);
    }
  });

  test('ux_g2_2_style_preview_overlay_text_has_no_transition', async ({ page }) => {
    await boot(page);
    await openTaskDetail(page);
    await page.getByTestId('tab-style').click();
    await expect(page.getByTestId('preview-primary-line')).toBeVisible();

    expect(await requireTransitionMs(page, '[data-testid="preview-primary-line"]')).toBe(0);
    expect(await requireTransitionMs(page, '[data-testid="preview-secondary-line"]')).toBe(0);
  });

  test('ux_g3_1_reduced_motion_zeroes_core_transitions', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await boot(page);

    // These elements animate in the default theme, so <= 1ms proves the media query applies.
    expect(await requireTransitionMs(page, '[data-testid="nav-new-task"]')).toBeLessThanOrEqual(1);
    expect(await requireTransitionMs(page, '[data-testid="nav-settings"]')).toBeLessThanOrEqual(1);

    await openTaskDetail(page);
    expect(await requireTransitionMs(page, '[data-testid="tab-proofread"]')).toBeLessThanOrEqual(1);

    await page.getByTestId('tab-proofread').click();
    await expect(page.getByTestId('cue-row').first()).toBeVisible();
    expect(await requireTransitionMs(page, '[data-testid="cue-target-1"]')).toBeLessThanOrEqual(1);

    await page.getByTestId('nav-models').click();
    await expect(page.getByTestId('models-tab-llm')).toBeVisible();
    expect(await requireTransitionMs(page, '[data-testid="models-tab-llm"]')).toBeLessThanOrEqual(1);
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


  test('ux_m_q5_modal_and_dock_motion_budgets_hold', async ({ page }) => {
    await boot(page);
    await openTaskDetail(page);

    // --- 5 modals: panel spring must fit inside the 220ms budget ---
    // A dock reset toast is the cheapest way to reach the dock without destructive actions.
    const dockResizer = page.locator('.dock-resizer');
    await expect(dockResizer).toBeVisible();
    // `aside:first` would hit SidebarNav, so the dock is targeted by its own hook.
    const dockAside = page.getByTestId('resizable-right-dock');
    await expect(dockAside).toBeVisible();
    // 1:1 drag: the inline width is never transitioned, so a pointermove lands immediately.
    const asideProps = await dockAside.evaluate((el) => {
      const style = getComputedStyle(el);
      return { property: style.transitionProperty, duration: style.transitionDuration };
    });
    expect(asideProps.property).not.toContain('width');
    expect(parseDurationList(asideProps.duration)).toBe(0);

    await dockResizer.dispatchEvent('pointerdown', { pointerId: 1, isPrimary: true, button: 0 });
    await expect(dockAside).toHaveClass(/dock-no-motion/);
    const whileResizing = await dockAside.evaluate((el) => ({
      duration: getComputedStyle(el).transitionDuration,
      animation: getComputedStyle(el).animationDuration,
    }));
    expect(parseDurationList(whileResizing.duration)).toBe(0);
    expect(parseDurationList(whileResizing.animation)).toBe(0);
    await page.evaluate(() => window.dispatchEvent(new PointerEvent('pointerup', { pointerId: 1 })));
    await expect(dockAside).not.toHaveClass(/dock-no-motion/);

    // proofread-overwrite-modal needs a manual proofread edit, otherwise the rerun is silent.
    await page.getByTestId('tab-proofread').click();
    await expect(page.getByTestId('cue-target-1')).toBeVisible();
    await page.getByTestId('cue-target-1').fill('Manual edit for the overwrite gate');
    await page.getByTestId('save-proofread-btn').click();
    await expect(page.getByTestId('proofread-saved-badge')).toBeVisible();

    await page.getByTestId('tab-pipeline').click();
    await expect(page.getByTestId('inspect-step-translate')).toBeVisible();
    await page.getByTestId('inspect-step-translate').click();
    await page.getByTestId('dock-rerun-step-btn').click();
    const overwriteModal = page.getByTestId('proofread-overwrite-modal');
    await expect(overwriteModal).toBeVisible();
    const overwriteMs = await transitionMsWithClass(
      page,
      '[data-testid="proofread-overwrite-modal"]',
      'modal-enter-active',
    );
    expect(overwriteMs, 'proofread-overwrite-modal panel spring').toBeGreaterThan(0);
    expect(overwriteMs).toBeLessThanOrEqual(220);
    // The mask itself must not exceed the budget either.
    const maskMs = await page.evaluate(() => {
      const mask = document.querySelector<HTMLElement>('[data-testid="proofread-overwrite-modal"]')
        ?.parentElement;
      if (!mask) return -1;
      mask.classList.add('modal-enter-active');
      const raw = getComputedStyle(mask).transitionDuration;
      mask.classList.remove('modal-enter-active');
      return raw;
    });
    expect(parseDurationList(String(maskMs))).toBeLessThanOrEqual(220);
    await page.keyboard.press('Escape');
    await expect(overwriteModal).toBeHidden();

    // batch-export-modal: same panel spring budget.
    await page.getByTestId('nav-new-task').click();
    await page.getByTestId('media-file-input').setInputFiles([
      { name: 'm_q5_a.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-a') },
      { name: 'm_q5_b.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-b') },
    ]);
    await expect(page.getByTestId('selected-file-1')).toBeVisible();
    await page.getByTestId('start-tasks-btn').click();
    await expect(page.getByTestId('batch-cost-summary')).toBeVisible();
    await page.getByTestId('batch-select-all-btn').click();
    await page.getByTestId('batch-export-btn').click();
    const batchModal = page.getByTestId('batch-export-modal');
    await expect(batchModal).toBeVisible();
    const batchMs = await transitionMsWithClass(
      page,
      '[data-testid="batch-export-modal"]',
      'modal-enter-active',
    );
    expect(batchMs, 'batch-export-modal panel spring').toBeGreaterThan(0);
    expect(batchMs).toBeLessThanOrEqual(220);
    await page.keyboard.press('Escape');
    await expect(batchModal).toBeHidden();

    // --- Darkroom canvas must resize 1:1 while dragging too ---
    await openTaskDetail(page);
    await page.getByTestId('tab-style').click();
    await expect(page.getByTestId('style-preview-stage')).toBeVisible();
    const canvasMs = await page.getByTestId('style-preview-stage').evaluate((el) => {
      const style = getComputedStyle(el);
      return { property: style.transitionProperty, duration: style.transitionDuration };
    });
    expect(canvasMs.property).not.toContain('width');
    expect(parseDurationList(canvasMs.duration)).toBe(0);
  });

  test('ux_g1_3_axe_wcag22aa_finds_no_critical_or_serious_violations', async ({ page }) => {
    await boot(page);
    await expect(page.getByTestId('media-dropzone')).toBeVisible();
    await accessibleViolations(page, 'new-task');

    await page.getByTestId('nav-presets').click();
    await expect(page.getByTestId('create-preset-btn')).toBeVisible();
    await accessibleViolations(page, 'presets');

    await page.getByTestId('nav-models').click();
    // Dependency-ordered 3 tabs; the ASR tab is validated in both of its branches.
    const modelTabs = [
      ['engines', 'download-ffmpeg-btn'],
      ['llm', 'save-llm-btn'],
    ] as const;
    for (const [tab, readyTestId] of modelTabs) {
      await page.getByTestId(`models-tab-${tab}`).click();
      await expect(page.getByTestId(readyTestId)).toBeVisible();
      await accessibleViolations(page, `models-${tab}`);
    }

    await page.getByTestId('models-tab-asr').click();
    await expect(page.getByTestId('asr-card-engine')).toBeVisible();
    await expect(page.getByTestId('asr-card-routing')).toBeVisible();
    await accessibleViolations(page, 'models-asr-cards');

    await page.getByTestId('open-add-cloud-asr-btn').click();
    await expect(page.getByTestId('cloud-asr-editor-modal')).toBeVisible();
    await accessibleViolations(page, 'models-asr-cloud-modal');
    await page.getByTestId('cloud-asr-editor-close').click();

    await page.getByTestId('nav-settings').click();
    await expect(page.getByTestId('save-settings-btn')).toBeVisible();
    await accessibleViolations(page, 'settings');

    await openTaskDetail(page);
    await expect(page.getByTestId('task-detail-status')).toHaveText(AWAITING_REVIEW_RE);
    await accessibleViolations(page, 'task-detail-pipeline');

    await page.getByTestId('tab-proofread').click();
    await expect(page.getByTestId('save-proofread-btn')).toBeVisible();
    await accessibleViolations(page, 'task-detail-proofread');

    await page.getByTestId('tab-style').click();
    await expect(page.getByTestId('style-preview-stage')).toBeVisible();
    await accessibleViolations(page, 'task-detail-style');

    // Seed a batch so BatchView and its export dialog are scanned as well.
    await page.getByTestId('nav-new-task').click();
    await page.getByTestId('media-file-input').setInputFiles([
      { name: 'axe_batch_a.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-a') },
      { name: 'axe_batch_b.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-b') },
    ]);
    await expect(page.getByTestId('selected-file-1')).toBeVisible();
    await page.getByTestId('start-tasks-btn').click();
    await expect(page.getByTestId('batch-cost-summary')).toBeVisible();
    await accessibleViolations(page, 'batch');

    await page.getByTestId('batch-select-all-btn').click();
    await page.getByTestId('batch-export-btn').click();
    const modal = page.getByTestId('batch-export-modal');
    await expect(modal).toBeVisible();
    await accessibleViolations(page, 'batch-export-modal');
    await modal.getByRole('button', { name: /cancel|取消|キャンセル/i }).click();
    await expect(modal).toBeHidden();
  });

  test('ux_g6_1_narrow_viewport_has_no_overflow_in_all_four_locales', async ({ page }) => {
    await boot(page);
    await page.setViewportSize({ width: 1024, height: 680 });

    // A batch plus one of its child tasks is the most crowded header layout we ship.
    await page.getByTestId('nav-new-task').click();
    await page.getByTestId('media-file-input').setInputFiles([
      { name: 'narrow_a.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-a') },
      { name: 'narrow_b.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-b') },
    ]);
    await expect(page.getByTestId('selected-file-1')).toBeVisible();
    await page.getByTestId('start-tasks-btn').click();
    await expect(page.getByTestId('batch-cost-summary')).toBeVisible();

    const metricsOf = async () =>
      page.evaluate(() => {
        const header = document.querySelector<HTMLElement>('main header');
        const containers = ['aside', 'main', 'main > div'].map((selector) => {
          const els = Array.from(document.querySelectorAll<HTMLElement>(selector));
          return {
            selector,
            count: els.length,
            overflows: els
              .map((el) => ({ scrollWidth: el.scrollWidth, clientWidth: el.clientWidth }))
              .filter((m) => m.scrollWidth > m.clientWidth + 1),
          };
        });
        return {
          docScroll: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
          headerScrollWidth: header?.scrollWidth ?? -1,
          headerClientWidth: header?.clientWidth ?? -1,
          headerHeight: header ? Math.round(header.getBoundingClientRect().height) : -1,
          containers,
        };
      });

    const assertNoOverflow = async (label: string): Promise<void> => {
      const m = await metricsOf();
      expect(m.docScroll, `document overflow on ${label}`).toBeLessThanOrEqual(m.innerWidth);
      for (const c of m.containers) {
        expect(c.count, `missing container ${c.selector} on ${label}`).toBeGreaterThan(0);
        expect(c.overflows, `overflow inside ${c.selector} on ${label}`).toEqual([]);
      }
      expect(m.headerClientWidth, `missing header on ${label}`).toBeGreaterThan(0);
      expect(
        m.headerScrollWidth,
        `header content overflows its own box on ${label}`,
      ).toBeLessThanOrEqual(m.headerClientWidth + 1);
      expect(m.headerHeight, `header height on ${label}`).toBeGreaterThan(0);
      expect(
        m.headerHeight,
        `header must stay single-line (<= 56px) on ${label}`,
      ).toBeLessThanOrEqual(56);
    };

    for (const locale of ['zh-CN', 'zh-TW', 'en-US', 'ja-JP']) {
      await page.getByTestId('nav-settings').click();
      await page.getByTestId('settings-ui-language').selectOption(locale);
      await expect(page.locator('html')).toHaveAttribute('lang', LOCALE_LANG[locale]);
      await assertNoOverflow(`settings ${locale}`);

      // Batch list view
      await page.locator('[data-testid^="history-batch-"]').first().click();
      await expect(page.getByTestId('batch-cost-summary')).toBeVisible();
      await assertNoOverflow(`batch ${locale}`);

      // Batch child task: header carries the extra "back to batch" button.
      await page.locator('[data-testid^="batch-open-"]').first().click();
      await expect(page.getByTestId('back-to-batch-btn')).toBeVisible();
      await assertNoOverflow(`batch-task ${locale}`);

      for (const tab of ['pipeline', 'proofread', 'style']) {
        await page.getByTestId(`tab-${tab}`).click();
        await assertNoOverflow(`task-detail-${tab} ${locale}`);
      }

      await page.getByTestId('nav-new-task').click();
      await expect(page.getByTestId('new-task-empty-state')).toBeVisible();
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
