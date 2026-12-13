import { expect, test, type Page } from '@playwright/test';

const AWAITING_REVIEW_RE = /Awaiting Review|待校对|待校對|校正待ち/;
const RAW_I18N_KEY_RE =
  /\b(?:app|common|nav|status|languages|newTask|batch|taskDetail|proofread|styleExport|cost|presets|models|settings|workflow|style|errors)\.[a-zA-Z0-9_.]+/;

async function gotoBootedApp(page: Page): Promise<string[]> {
  const pageErrors: string[] = [];
  page.on('pageerror', (err) => {
    pageErrors.push(err.message);
  });

  await page.goto('/');
  await expect(page.getByTestId('nav-config-section')).toBeVisible();
  await expect(page.getByTestId('nav-history-section')).toBeVisible();
  await expect(page.getByTestId('history-task-task-1')).toBeVisible();
  return pageErrors;
}

test.describe('Phase 3 E2E UI & Workflow Gates', () => {
  test('e2e_sidebar_layout_and_theme_accent', async ({ page }) => {
    const pageErrors = await gotoBootedApp(page);

    const configBox = await page.getByTestId('nav-config-section').boundingBox();
    const historyBox = await page.getByTestId('nav-history-section').boundingBox();
    expect(configBox).not.toBeNull();
    expect(historyBox).not.toBeNull();
    expect(configBox!.y).toBeLessThan(historyBox!.y);
    expect(configBox!.y + configBox!.height).toBeLessThanOrEqual(historyBox!.y + 1);

    await page.getByTestId('nav-settings').click();
    await expect(page.getByTestId('theme-mode-dark')).toBeVisible();

    await page.getByTestId('theme-mode-light').click();
    await expect(page.locator('html')).not.toHaveClass(/\bdark\b/);
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');

    await page.getByTestId('theme-mode-dark').click();
    await expect(page.locator('html')).toHaveClass(/\bdark\b/);
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');

    await page.getByTestId('accent-custom-hex').fill('#FACC15');
    await expect
      .poll(() =>
        page.evaluate(() =>
          getComputedStyle(document.documentElement)
            .getPropertyValue('--accent')
            .trim()
            .toLowerCase(),
        ),
      )
      .toBe('#facc15');
    await expect
      .poll(() =>
        page.evaluate(() =>
          getComputedStyle(document.documentElement)
            .getPropertyValue('--accent-fg')
            .trim()
            .toLowerCase(),
        ),
      )
      .toBe('#111827');

    const saveBtn = page.getByTestId('save-settings-btn');
    await expect(saveBtn).toHaveCSS('background-color', 'rgb(250, 204, 21)');
    await expect(saveBtn).toHaveCSS('color', 'rgb(17, 24, 39)');

    const langSelect = page.getByTestId('settings-ui-language');
    const newTaskNav = page.getByTestId('nav-new-task');
    const appRoot = page.locator('#app');

    await langSelect.selectOption('zh-CN');
    await expect(newTaskNav).toContainText('新建任务');
    await expect(appRoot).not.toContainText(RAW_I18N_KEY_RE);

    await langSelect.selectOption('en-US');
    await expect(newTaskNav).toContainText('New Task');
    await expect(appRoot).not.toContainText(RAW_I18N_KEY_RE);

    await langSelect.selectOption('ja-JP');
    await expect(newTaskNav).toContainText('新規タスク');
    await expect(appRoot).not.toContainText(RAW_I18N_KEY_RE);

    expect(pageErrors).toEqual([]);
  });

  test('e2e_single_video_pipeline_cost_and_step_detail', async ({ page }) => {
    const pageErrors = await gotoBootedApp(page);

    await page.getByTestId('nav-new-task').click();
    await page.getByTestId('media-file-input').setInputFiles({
      name: 'lecture_demo.mp4',
      mimeType: 'video/mp4',
      buffer: Buffer.from('mock-mp4'),
    });

    await expect(page.getByTestId('selected-file-0')).toContainText('lecture_demo.mp4');

    const costSummary = page.getByTestId('new-task-cost-summary');
    await expect(costSummary).toBeVisible();
    await expect(costSummary.getByTestId('cost-total-range')).toContainText(/\$\d+\.\d+/);
    // Per-step costs live in the pipeline preview card, and the sticky footer keeps the total.
    await expect(page.getByTestId('cost-step-translate')).toContainText(/\$\d+\.\d+/);
    await expect(page.getByTestId('toggle-node-translate')).toBeVisible();

    await page.getByTestId('start-tasks-btn').click();
    await expect(page.getByTestId('task-detail-view')).toBeVisible();
    await expect(page.getByTestId('task-detail-title')).toHaveText('lecture_demo.mp4');
    await expect(page.getByTestId('task-detail-status')).toHaveText(AWAITING_REVIEW_RE);

    const costHeader = page.getByTestId('task-cost-header');
    await expect(costHeader).toBeVisible();
    await expect(costHeader).toContainText(/\$\d+\.\d+/);
    await expect(costHeader).toContainText(/\d/);
    await expect(page.getByTestId('task-cache-hit-rate')).toContainText(/%/);

    await page.getByTestId('inspect-step-translate').click();
    const detailPanel = page.getByTestId('step-detail-panel');
    await expect(detailPanel).toBeVisible();
    await expect(detailPanel).toContainText('gpt-4o-mini');
    await expect(detailPanel).toContainText('%');
    await expect(detailPanel).toContainText(/\d/);

    const diffComparison = detailPanel.getByTestId('step-diff-comparison');
    await expect(diffComparison).toBeVisible();
    await expect(diffComparison).toContainText('Welcome everyone');
    await expect(diffComparison).toContainText('欢迎各位');

    expect(pageErrors).toEqual([]);
  });

  test('e2e_rerun_warns_before_overwriting_proofread', async ({ page }) => {
    const pageErrors = await gotoBootedApp(page);

    await page.getByTestId('history-task-task-1').click();
    await expect(page.getByTestId('task-detail-view')).toBeVisible();
    await expect(page.getByTestId('task-detail-title')).toHaveText('TED_Talk_Demo.mp4');

    await page.getByTestId('tab-proofread').click();
    const cueTarget1 = page.getByTestId('cue-target-1');
    await expect(cueTarget1).toBeVisible();
    await cueTarget1.fill('手工校对修改文本');
    await page.getByTestId('save-proofread-btn').click();
    await expect(page.getByTestId('proofread-saved-badge')).toBeVisible();
    await expect(page.getByTestId('proofread-manual-badge')).toBeVisible();

    await page.getByTestId('tab-pipeline').click();
    await page.getByTestId('rerun-step-4').click();
    await expect(page.getByTestId('proofread-overwrite-modal')).toBeVisible();

    await page.getByTestId('rerun-confirm-cancel').click();
    await expect(page.getByTestId('proofread-overwrite-modal')).toBeHidden();

    await page.getByTestId('tab-proofread').click();
    await expect(page.getByTestId('cue-target-1')).toHaveValue('手工校对修改文本');
    await expect(page.getByTestId('proofread-manual-badge')).toBeVisible();

    await page.getByTestId('tab-pipeline').click();
    await page.getByTestId('rerun-step-4').click();
    await expect(page.getByTestId('proofread-overwrite-modal')).toBeVisible();
    await page.getByTestId('rerun-confirm-proceed').click();

    await expect(page.getByTestId('proofread-overwrite-modal')).toBeHidden();
    await expect(page.getByTestId('task-detail-status')).toHaveText(AWAITING_REVIEW_RE);

    await page.getByTestId('tab-proofread').click();
    await expect(page.getByTestId('cue-target-1')).not.toHaveValue('手工校对修改文本');
    await expect(page.getByTestId('proofread-manual-badge')).toBeHidden();

    expect(pageErrors).toEqual([]);
  });

  test('e2e_style_frame_preview_and_export', async ({ page }) => {
    const pageErrors = await gotoBootedApp(page);

    await page.getByTestId('history-task-task-1').click();
    await expect(page.getByTestId('task-detail-view')).toBeVisible();
    await page.getByTestId('tab-style').click();

    const frameImg = page.getByTestId('preview-frame-img');
    await expect(frameImg).toBeVisible();
    await expect
      .poll(() =>
        frameImg.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0),
      )
      .toBe(true);

    await page.getByTestId('style-template-select').selectOption('style-cinema');
    const primaryLine = page.getByTestId('preview-primary-line');
    const secondaryLine = page.getByTestId('preview-secondary-line');
    await expect(primaryLine).toBeVisible();

    const initialFontSize = await primaryLine.evaluate((el) =>
      Number.parseFloat(getComputedStyle(el).fontSize),
    );
    await page.getByTestId('style-primary-font-size').fill('84');
    await expect
      .poll(() =>
        primaryLine.evaluate((el) => Number.parseFloat(getComputedStyle(el).fontSize)),
      )
      .toBeGreaterThan(initialFontSize);

    await page.getByTestId('preview-cue-picker').click();
    await page.getByTestId('preview-cue-option-2').click();
    await expect(primaryLine).toContainText('mini-sub-tran');
    await expect(secondaryLine).toContainText(
      'We built mini-sub-tran to keep bilingual subtitling fast and transparent.',
    );
    await expect
      .poll(async () => {
        const src = await frameImg.getAttribute('src');
        return src ? decodeURIComponent(src) : '';
      })
      .toContain('5.90s');
    await expect
      .poll(() =>
        frameImg.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth > 0),
      )
      .toBe(true);

    await page.getByTestId('export-format-ass').click();
    await page.getByTestId('export-submit-btn').click();
    await expect(page.getByTestId('export-notice')).toBeVisible();
    await expect(page.getByTestId('export-notice')).toContainText('.ass');

    await page.getByTestId('export-format-hard-mp4').click();
    await page.getByTestId('export-submit-btn').click();
    const exportJob = page.locator('[data-testid^="export-job-"]').first();
    await expect(exportJob).toBeVisible();
    await expect(exportJob).toContainText('100%');
    await expect(exportJob).toContainText('hardsub.mp4');

    expect(pageErrors).toEqual([]);
  });

  test('e2e_batch_upload_drilldown_and_batch_export', async ({ page }) => {
    const pageErrors = await gotoBootedApp(page);

    await page.getByTestId('nav-new-task').click();
    await page.getByTestId('media-file-input').setInputFiles([
      { name: 'clip_a.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-a') },
      { name: 'clip_b.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-b') },
      { name: 'clip_c.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-c') },
    ]);

    await expect(page.getByTestId('selected-file-0')).toBeVisible();
    await expect(page.getByTestId('selected-file-1')).toBeVisible();
    await expect(page.getByTestId('selected-file-2')).toBeVisible();
    await expect(page.getByTestId('batch-name-input')).toBeVisible();

    await page.getByTestId('start-tasks-btn').click();
    await expect(page.getByTestId('batch-cost-summary')).toBeVisible();

    const batchRows = page.locator('[data-testid^="batch-row-"]');
    await expect(batchRows).toHaveCount(3);
    for (let i = 0; i < 3; i++) {
      await expect(batchRows.nth(i)).toContainText(AWAITING_REVIEW_RE);
      await expect(batchRows.nth(i).locator('[data-testid^="batch-select-"]')).toBeEnabled();
    }

    const allBatchText = (await batchRows.allInnerTexts()).join('\n');
    expect(allBatchText).toContain('clip_a.mp4');
    expect(allBatchText).toContain('clip_b.mp4');
    expect(allBatchText).toContain('clip_c.mp4');

    const secondRow = batchRows.nth(1);
    const secondRowText = await secondRow.innerText();
    const secondClipName = ['clip_a.mp4', 'clip_b.mp4', 'clip_c.mp4'].find((name) =>
      secondRowText.includes(name),
    );
    expect(secondClipName).toBeTruthy();

    await secondRow.locator('[data-testid^="batch-open-"]').click();
    await expect(page.getByTestId('task-detail-view')).toBeVisible();
    await expect(page.getByTestId('task-detail-title')).toHaveText(secondClipName!);

    await page.getByTestId('back-to-batch-btn').click();
    await expect(page.getByTestId('batch-cost-summary')).toBeVisible();
    await expect(batchRows).toHaveCount(3);

    await page.getByTestId('batch-select-all-btn').click();
    for (let i = 0; i < 3; i++) {
      await expect(batchRows.nth(i).locator('[data-testid^="batch-select-"]')).toBeChecked();
    }

    await page.getByTestId('batch-export-btn').click();
    const modal = page.getByTestId('batch-export-modal');
    await expect(modal).toBeVisible();
    await modal.getByTestId('batch-export-style-select').selectOption('style-cinema');
    await modal.getByTestId('batch-export-format-hard_sub_mp4').click();
    await modal.getByTestId('batch-export-submit-btn').click();

    await expect(modal).toBeHidden();
    const notice = page.getByTestId('batch-export-notice');
    await expect(notice).toBeVisible();
    await expect(notice).toContainText('3');

    expect(pageErrors).toEqual([]);
  });

  test('e2e_ui_standards_quantified_gates', async ({ page }) => {
    const pageErrors = await gotoBootedApp(page);

    async function assertAccentBudget(viewName: string): Promise<void> {
      const visibleAccentButtons = page.locator('main .btn-accent:visible');
      const count = await visibleAccentButtons.count();
      expect(count, `UI-Q9 accent budget exceeded on ${viewName}`).toBeLessThanOrEqual(1);
    }

    async function assertNoHorizontalOverflow(
      viewName: string,
      viewport: { width: number; height: number },
    ): Promise<void> {
      const metrics = await page.evaluate(() => {
        const containerChecks = ['aside', 'main', 'main > div'].map((selector) => {
          const els = Array.from(document.querySelectorAll(selector));
          return {
            selector,
            count: els.length,
            overflows: els
              .map((el) => ({
                scrollWidth: el.scrollWidth,
                clientWidth: el.clientWidth,
              }))
              .filter((m) => m.scrollWidth > m.clientWidth + 1),
          };
        });
        return {
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
          containerChecks,
        };
      });
      expect(
        metrics.scrollWidth,
        `UI-Q10 horizontal overflow on ${viewName} at ${viewport.width}x${viewport.height}`,
      ).toBeLessThanOrEqual(metrics.innerWidth);
      for (const check of metrics.containerChecks) {
        expect(
          check.count,
          `UI-Q10 missing container ${check.selector} on ${viewName}`,
        ).toBeGreaterThan(0);
        expect(
          check.overflows,
          `UI-Q10 horizontal overflow inside ${check.selector} on ${viewName} at ${viewport.width}x${viewport.height}`,
        ).toEqual([]);
      }
    }

    async function assertReadableFontSizes(contextLabel: string): Promise<void> {
      const undersized = await page.evaluate(() => {
        const root = document.querySelector('#app');
        if (!root) {
          return [{ tag: '#app', text: 'missing #app root', fontSize: 0 }];
        }
        const offenders: Array<{ tag: string; text: string; fontSize: number }> = [];
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
        let current = walker.nextNode() as HTMLElement | null;

        while (current) {
          const tag = current.tagName.toLowerCase();
          if (
            tag !== 'script' &&
            tag !== 'style' &&
            tag !== 'noscript' &&
            tag !== 'template' &&
            tag !== 'option' &&
            tag !== 'optgroup' &&
            !current.closest('svg') &&
            !current.closest('.sr-only') &&
            !current.closest('[data-testid="style-preview-stage"]')
          ) {
            const hasDirectText = Array.from(current.childNodes).some(
              (node) => node.nodeType === Node.TEXT_NODE && (node.textContent ?? '').trim().length > 0,
            );
            if (hasDirectText) {
              const style = getComputedStyle(current);
              const rect = current.getBoundingClientRect();
              const isVisible =
                style.display !== 'none' &&
                style.visibility !== 'hidden' &&
                Number.parseFloat(style.opacity) > 0 &&
                current.getClientRects().length > 0 &&
                rect.width > 0 &&
                rect.height > 0;

              if (isVisible) {
                const fontSize = Number.parseFloat(style.fontSize);
                if (Number.isFinite(fontSize) && fontSize < 12) {
                  offenders.push({
                    tag,
                    text: (current.textContent ?? '').trim().slice(0, 60),
                    fontSize,
                  });
                }
              }
            }
          }
          current = walker.nextNode() as HTMLElement | null;
        }
        return offenders;
      });

      expect(undersized, `UI-Q11 undersized text (< 12px) on ${contextLabel}`).toEqual([]);
    }

    // Seed a batch once so BatchView can be traversed across both viewports
    await page.getByTestId('nav-new-task').click();
    await page.getByTestId('media-file-input').setInputFiles([
      { name: 'gate_batch_a.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-a') },
      { name: 'gate_batch_b.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-b') },
    ]);
    await expect(page.getByTestId('selected-file-0')).toBeVisible();
    await expect(page.getByTestId('selected-file-1')).toBeVisible();
    await page.getByTestId('start-tasks-btn').click();
    await expect(page.getByTestId('batch-cost-summary')).toBeVisible();
    await expect(page.locator('[data-testid^="history-batch-"]').first()).toBeVisible();

    const coreViews: Array<{ name: string; navigate: () => Promise<void> }> = [
      {
        name: 'new-task',
        navigate: async () => {
          await page.getByTestId('nav-new-task').click();
          await expect(page.getByTestId('new-task-empty-state')).toBeVisible();
        },
      },
      {
        name: 'batch',
        navigate: async () => {
          await page.locator('[data-testid^="history-batch-"]').first().click();
          await expect(page.getByTestId('batch-cost-summary')).toBeVisible();
        },
      },
      {
        name: 'presets',
        navigate: async () => {
          await page.getByTestId('nav-presets').click();
          await expect(page.getByTestId('create-preset-btn')).toBeVisible();
        },
      },
      {
        name: 'presets-custom',
        navigate: async () => {
          await page.getByTestId('nav-presets').click();
          await expect(page.getByTestId('duplicate-preset-btn')).toBeVisible();
          await page.getByTestId('duplicate-preset-btn').click();
          await expect(page.getByTestId('save-preset-btn')).toBeVisible();
        },
      },
      {
        name: 'models',
        navigate: async () => {
          await page.getByTestId('nav-models').click();
          await page.getByTestId('models-tab-llm').click();
          await expect(page.getByTestId('save-llm-btn')).toBeVisible();
        },
      },
      {
        name: 'models-asr-pool',
        navigate: async () => {
          await page.getByTestId('nav-models').click();
          await page.getByTestId('models-tab-asr').click();
          await expect(page.getByTestId('asr-card-models')).toBeVisible();
          await expect(page.getByTestId('open-add-cloud-asr-btn')).toBeVisible();
        },
      },
      {
        name: 'models-asr-cloud-modal',
        navigate: async () => {
          await page.getByTestId('nav-models').click();
          await page.getByTestId('models-tab-asr').click();
          await page.getByTestId('open-add-cloud-asr-btn').click();
          await expect(page.getByTestId('cloud-asr-editor-modal')).toBeVisible();
          // Leave no overlay behind: the next view must stay clickable.
          await page.getByTestId('cloud-asr-editor-close').click();
          await expect(page.getByTestId('cloud-asr-editor-modal')).toHaveCount(0);
        },
      },
      {
        name: 'models-engines',
        navigate: async () => {
          await page.getByTestId('nav-models').click();
          await page.getByTestId('models-tab-engines').click();
          await expect(page.getByTestId('download-ffmpeg-btn')).toBeVisible();
        },
      },
      {
        name: 'settings',
        navigate: async () => {
          await page.getByTestId('nav-settings').click();
          await expect(page.getByTestId('save-settings-btn')).toBeVisible();
        },
      },
      {
        name: 'task-detail',
        navigate: async () => {
          await page.getByTestId('history-task-task-1').click();
          await expect(page.getByTestId('task-detail-view')).toBeVisible();
          await page.getByTestId('tab-pipeline').click();
          await expect(page.getByTestId('save-snapshot-btn')).toBeVisible();
        },
      },
      {
        name: 'task-detail-proofread',
        navigate: async () => {
          await page.getByTestId('history-task-task-1').click();
          await expect(page.getByTestId('task-detail-view')).toBeVisible();
          await page.getByTestId('tab-proofread').click();
          await expect(page.getByTestId('save-proofread-btn')).toBeVisible();
        },
      },
      {
        name: 'task-detail-style',
        navigate: async () => {
          await page.getByTestId('history-task-task-1').click();
          await expect(page.getByTestId('task-detail-view')).toBeVisible();
          await page.getByTestId('tab-style').click();
          await expect(page.getByTestId('style-preview-stage')).toBeVisible();
        },
      },
    ];

    const viewports = [
      // UX-G6-1: the smallest supported window must not overflow either.
      { width: 1024, height: 680 },
      { width: 1280, height: 800 },
      { width: 1920, height: 1080 },
    ];

    for (const viewport of viewports) {
      await page.setViewportSize(viewport);
      for (const view of coreViews) {
        await view.navigate();
        await assertAccentBudget(view.name);
        await assertNoHorizontalOverflow(view.name, viewport);
        if (viewport.width === 1280) {
          await assertReadableFontSizes(view.name);
        }
      }
    }

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.getByTestId('nav-settings').click();
    const langSelect = page.getByTestId('settings-ui-language');
    await expect(langSelect).toBeVisible();

    const localeExpectations: Array<{ option: string; expectedLang: string }> = [
      { option: 'zh-CN', expectedLang: 'zh-CN' },
      { option: 'en-US', expectedLang: 'en' },
      { option: 'ja-JP', expectedLang: 'ja' },
    ];

    for (const { option, expectedLang } of localeExpectations) {
      await langSelect.selectOption(option);
      await expect(page.locator('html')).toHaveAttribute('lang', expectedLang);
      await assertReadableFontSizes(`settings (${option})`);
    }

    expect(pageErrors).toEqual([]);
  });
});
