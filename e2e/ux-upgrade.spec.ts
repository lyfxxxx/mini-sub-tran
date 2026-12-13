import { expect, test, type Page } from '@playwright/test';

async function bootApp(page: Page, query = ''): Promise<string[]> {
  const pageErrors: string[] = [];
  page.on('pageerror', (err) => {
    pageErrors.push(err.message);
  });
  await page.goto(`/${query}`);
  await expect(page.getByTestId('nav-history-section')).toBeVisible();
  await expect(page.getByTestId('history-task-task-1')).toBeVisible();
  return pageErrors;
}

test.describe('Phase 4 E2E UX Upgrade Coverage (R1-R9)', () => {
  test('e2e_r5_empty_new_task_and_per_file_batch_customization', async ({ page }) => {
    const pageErrors = await bootApp(page);

    await page.getByTestId('nav-new-task').click();
    await expect(page.getByTestId('new-task-empty-state')).toBeVisible();
    await expect(page.getByTestId('new-task-defaults-summary')).toBeVisible();
    await expect(page.getByTestId('pick-files-btn')).toBeVisible();
    await expect(page.getByTestId('start-tasks-btn')).toHaveCount(0);

    await page.getByTestId('media-file-input').setInputFiles([
      { name: 'ep_01.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-a') },
      { name: 'ep_02.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-b') },
    ]);

    await expect(page.getByTestId('batch-config-scope-bar')).toBeVisible();
    await expect(page.getByTestId('new-task-eta-range')).toBeVisible();
    await expect(page.getByTestId('start-tasks-btn')).toBeVisible();

    await page.getByTestId('selected-file-1').click();
    await page.getByTestId('target-language-select').selectOption('en');
    await expect(page.getByTestId('file-custom-badge-1')).toBeVisible();
    await expect(page.getByTestId('file-custom-badge-0')).toHaveCount(0);

    await page.getByTestId('reset-file-override-btn').click();
    await expect(page.getByTestId('file-custom-badge-1')).toHaveCount(0);

    expect(pageErrors).toEqual([]);
  });

  test('e2e_r2_r6_r7_settings_fx_sidebar_delete_and_workflow_dock', async ({ page }) => {
    const pageErrors = await bootApp(page);

    // R2: Display currency, refresh FX & manual override
    await page.getByTestId('nav-settings').click();
    await expect(page.getByTestId('settings-currency-section')).toBeVisible();
    await page.getByTestId('settings-display-currency').selectOption('eur');
    await page.getByTestId('settings-refresh-rates-btn').click();
    await expect(page.getByTestId('settings-rate-refresh-notice')).toBeVisible();
    await page.getByTestId('settings-manual-rates-toggle').check();
    await expect(page.getByTestId('settings-manual-rates-panel')).toBeVisible();
    await page.getByTestId('settings-manual-rate-EUR').fill('0.91');
    await page.getByTestId('save-settings-btn').click();
    await expect(page.getByTestId('settings-saved-toast')).toBeVisible();

    // R7: WorkflowPresetsView dock collapsed by default, opens on node selection, collapses on preset switch
    await page.getByTestId('nav-presets').click();
    await expect(page.getByTestId('preset-dock-toggle-btn')).toHaveAttribute('aria-expanded', 'false');
    await page.locator('[data-testid="preset-node-translate"] button').first().click();
    await expect(page.getByTestId('preset-dock-toggle-btn')).toHaveAttribute('aria-expanded', 'true');
    await page.getByTestId('preset-item-preset-fast').click();
    await expect(page.getByTestId('preset-dock-toggle-btn')).toHaveAttribute('aria-expanded', 'false');

    // R6: Seed an extra task, open it, then delete it safely and verify redirect + intact history item
    await page.getByTestId('nav-new-task').click();
    await page.getByTestId('media-file-input').setInputFiles([
      { name: 'delete_me.mp4', mimeType: 'video/mp4', buffer: Buffer.from('mock-del') },
    ]);
    await expect(page.getByTestId('start-tasks-btn')).toBeVisible();
    await page.getByTestId('start-tasks-btn').click();
    await expect(page.getByTestId('task-detail-view')).toBeVisible();

    const newestHistory = page.locator('[data-testid^="history-task-"]').first();
    const newestTestId = (await newestHistory.getAttribute('data-testid')) ?? '';
    const newestId = newestTestId.replace('history-task-', '');

    await page.getByTestId(`delete-task-${newestId}`).click();
    await expect(page.getByTestId('delete-task-modal')).toBeVisible();
    await expect(page.getByTestId('delete-task-safe-notice')).toBeVisible();
    await page.getByTestId('delete-task-confirm-btn').click();

    await expect(page.getByTestId(`history-task-${newestId}`)).toHaveCount(0);
    await expect(page.getByTestId('new-task-empty-state')).toBeVisible();

    expect(pageErrors).toEqual([]);
  });

  test('e2e_r3_r4_r8_r9_pipeline_dual_bars_proofread_timeline_and_full_cue_style_preview', async ({
    page,
  }) => {
    const pageErrors = await bootApp(page, '?mockCues=500');

    await page.getByTestId('history-task-task-1').click();
    await expect(page.getByTestId('task-detail-view')).toBeVisible();

    // R9: Dual bars (4-segment Token Context Meter + Stage Duration Bar)
    await expect(page.locator('[data-testid^="meter-seg-"]')).toHaveCount(4);
    await expect(page.getByTestId('stage-duration-bar')).toBeVisible();
    await expect(page.getByTestId('stage-duration-total')).toBeVisible();

    // R3: Proofread fast timeline jump & issue stepper with UX-G2-1 0ms transition guarantee
    await page.getByTestId('tab-proofread').click();
    await expect(page.getByTestId('subtitle-timeline-navigator')).toBeVisible();

    await page.getByTestId('timeline-jump-input').fill('#420');
    await page.getByTestId('timeline-jump-btn').click();
    const jumpedRow = page.locator('[data-testid="cue-row"][data-cue-id="420"]');
    await expect(jumpedRow).toBeVisible();
    const rowTransition = await jumpedRow.evaluate(
      (el) => getComputedStyle(el).transitionDuration,
    );
    expect(rowTransition).toBe('0s');

    await page.getByTestId('proofread-next-issue-btn').click();
    await expect(page.locator('[data-testid="cue-row"][data-cue-id="430"]')).toBeVisible();

    // R4 & R8: Style preview full-cue searchable picker (beyond 200) + 7 built-in preset mini-cards
    await page.getByTestId('tab-style').click();
    await expect(page.getByTestId('style-preview-stage')).toBeVisible();
    await expect(page.locator('[data-testid^="style-preset-card-"]')).toHaveCount(7);

    await page.getByTestId('style-preset-card-style-bilingual-study').click();
    await expect(page.getByTestId('style-template-select')).toHaveValue('style-bilingual-study');

    await page.getByTestId('preview-cue-picker').click();
    await page.getByTestId('preview-cue-search').fill('#480');
    await page.getByTestId('preview-cue-option-480').click();
    await expect(page.getByTestId('preview-primary-line')).toContainText('第480条');

    expect(pageErrors).toEqual([]);
  });
});
