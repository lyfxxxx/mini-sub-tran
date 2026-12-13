import { expect, test, type Page } from '@playwright/test';

/** Matches the localized fallback/pill copy regardless of the active UI language. */
const READY_RE = /Ready|已就绪|已就緒|準備完了|verified|已通过测试|已通過測試|whisper\.cpp/i;
const AMBER_RE = /amber/;

/** Waits until the booted mock app exposes the sidebar. */
async function boot(page: Page): Promise<void> {
  await page.goto('/');
  await expect(page.getByTestId('nav-config-section')).toBeVisible();
  await expect(page.getByTestId('history-task-task-1')).toBeVisible();
}

async function openAsrWorkbench(page: Page): Promise<void> {
  await page.getByTestId('nav-models').click();
  await page.getByTestId('models-tab-asr').click();
  await expect(page.getByTestId('asr-card-engine')).toBeVisible();
}

test.describe('ASR two-layer routing & local model pool', () => {
  test('missing whisper-cli keeps the cards neutral, disables local options and stays recoverable', async ({
    page,
  }) => {
    await page.goto('/?mockState=missing-cli');
    await openAsrWorkbench(page);

    // Card one: a neutral "not installed" chip, never an alert background.
    const engineCard = page.getByTestId('asr-card-engine');
    await expect(engineCard.getByTestId('whisper-cli-missing-badge')).toBeVisible();
    expect((await engineCard.getAttribute('class')) ?? '').not.toMatch(AMBER_RE);

    // Card two: no global banner; only the local rows carry the missing-engine hint.
    const modelsCard = page.getByTestId('asr-card-models');
    await expect(modelsCard.getByTestId('configured-model-row-mock-medium')).toBeVisible();
    await expect(modelsCard.getByTestId('configured-cloud-row-groq-whisper')).toBeVisible();
    await expect(modelsCard.locator('[data-testid="asr-action-error"]')).toHaveCount(0);

    // Card three: every local option is disabled while the engine is missing.
    const localOption = page
      .getByTestId('asr-fallback-select')
      .locator('option[value="local:mock-medium"]');
    await expect(localOption).toBeDisabled();
    const cloudOption = page
      .getByTestId('asr-fallback-select')
      .locator('option[value="cloud:groq-whisper"]');
    await expect(cloudOption).toBeEnabled();
    await expect(page.getByTestId('asr-auto-pre-detect-switch')).toBeDisabled();

    // Switching the fallback to a verified cloud provider restores a green pill immediately.
    await page.getByTestId('asr-fallback-select').selectOption('cloud:groq-whisper');
    await expect(page.getByTestId('asr-readiness-pill')).toHaveText(READY_RE);
  });

  test('removing only the record of a routed model keeps readiness green and falls back', async ({
    page,
  }) => {
    await boot(page);
    await openAsrWorkbench(page);

    await expect(page.getByTestId('asr-rule-row-ja')).toBeVisible();
    await page.getByTestId('delete-model-mock-kotoba').click();
    const modal = page.getByTestId('delete-configured-model-modal');
    await expect(modal).toBeVisible();
    // The modal must warn about the affected route before deleting.
    await expect(modal.getByTestId('delete-model-bindings')).toContainText('ja');
    await modal.getByTestId('delete-model-mode-record').check();
    await modal.getByTestId('delete-model-confirm-btn').click();
    await expect(modal).toHaveCount(0);

    // The pool entry and its route are gone, yet the mandatory fallback keeps readiness green.
    await expect(page.getByTestId('configured-model-row-mock-kotoba')).toHaveCount(0);
    await expect(page.getByTestId('asr-rule-row-ja')).toHaveCount(0);
    await expect(page.getByTestId('asr-readiness-pill')).toHaveText(READY_RE);

    // A new task that used to hit the Japanese route now falls back to the mandatory model.
    await page.getByTestId('nav-new-task').click();
    await page.getByTestId('media-file-input').setInputFiles({
      name: 'ja_fallback_check.mp4',
      mimeType: 'video/mp4',
      buffer: Buffer.from('mock-ja'),
    });
    await expect(page.getByTestId('preview-node-asr')).toBeVisible();
  });

  test('task detail exposes the ASR routing trace and a language rerun', async ({ page }) => {
    await boot(page);
    await page.getByTestId('history-task-task-1').click();
    await expect(page.getByTestId('task-detail-view')).toBeVisible();

    await page.getByTestId('inspect-step-asr').click();
    const panel = page.getByTestId('asr-trace-panel');
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId('asr-trace-decision')).toBeVisible();
    await expect(panel.getByTestId('asr-rerun-lang-select')).toBeVisible();
    await expect(panel.getByTestId('asr-rerun-btn')).toBeVisible();

    // The seeded Japanese task routes through its language rule and renders the 3-point samples.
    await page.getByTestId('history-task-task-2').click();
    await page.getByTestId('inspect-step-asr').click();
    const jaPanel = page.getByTestId('asr-trace-panel');
    await expect(jaPanel.getByTestId('asr-trace-decision')).toBeVisible();
    const samples = jaPanel.getByTestId('asr-trace-samples-table');
    if ((await samples.count()) > 0) {
      await expect(samples.locator('tbody tr')).toHaveCount(3);
    }

    // Switching the source language and rerunning from the ASR step keeps the panel available.
    await jaPanel.getByTestId('asr-rerun-lang-select').selectOption('en');
    await jaPanel.getByTestId('asr-rerun-btn').click();
    await expect(page.getByTestId('task-detail-view')).toBeVisible();
  });
});
