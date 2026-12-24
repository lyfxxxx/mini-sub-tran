import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

const OVERFLOW_TOLERANCE_PX = 1;
const BADGE_PENDING_RE = /pending|待配|待設定/;
const BADGE_READY_RE = /^Ready$|^已就绪$|^已就緒$|^準備完了$/;
const STATE_UNTESTED_RE = /not yet verified|Untested|尚未测试|尚未測試|待测试|待測試|未テスト/;
const STATE_READY_RE = /^Ready$|verified \(|已通过测试|已通過測試|已就绪|已就緒|準備完了|テスト済み/;
const STATE_FAILED_RE = /Failed|test failed|测试失败|測試失敗|失敗|失败/;
const BADGE_FAILED_RE = /^Error$|^异常$|^異常$/;

async function expectNoHorizontalOverflow(page: Page): Promise<void> {
  const overflow = await page.evaluate(() => {
    const doc = document.documentElement;
    const body = document.body;
    return Math.max(
      doc.scrollWidth - doc.clientWidth,
      body ? body.scrollWidth - body.clientWidth : 0,
    );
  });
  expect(overflow, 'viewport must not scroll horizontally').toBeLessThanOrEqual(
    OVERFLOW_TOLERANCE_PX,
  );
}

async function expectNoAxeViolations(page: Page, label: string): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(['wcag22aa']).analyze();
  const serious = results.violations.filter(
    (violation) => violation.impact === 'critical' || violation.impact === 'serious',
  );
  expect(
    serious,
    `${label}: ${serious.map((v) => `${v.id} (${v.nodes.length})`).join(', ')}`,
  ).toHaveLength(0);
}

test.describe('Readiness gate & first-run onboarding', () => {
  test('fresh install walks the 5-step wizard into the workspace', async ({ page }) => {
    await page.setViewportSize({ width: 1024, height: 680 });
    await page.goto('/?mockState=fresh');

    const wizard = page.getByTestId('onboarding-wizard');
    await expect(wizard).toBeVisible();
    await expect(page.getByTestId('wizard-preset-hybrid')).toBeVisible();
    await expectNoAxeViolations(page, 'wizard-preset');
    await expectNoHorizontalOverflow(page);

    // Step 1 -> 2: pick the fully local preset (skips the LLM requirement).
    await page.getByTestId('wizard-preset-local').click();
    await page.getByTestId('wizard-next-btn').click();
    await expect(page.getByTestId('base-engines-card')).toBeVisible();
    await expect(page.getByTestId('download-channel-bar')).toBeVisible();
    await expectNoAxeViolations(page, 'wizard-engines');

    // Step 2 -> 3: engines -> ASR. The mandatory fallback gate keeps "Next" locked.
    await page.getByTestId('wizard-next-btn').click();
    await expect(page.getByTestId('wizard-asr-branch-local')).toBeVisible();
    await expect(page.getByTestId('wizard-download-models-tile')).toBeVisible();
    await expect(page.getByTestId('wizard-next-btn')).toBeDisabled();
    await expect(page.getByTestId('wizard-skip-btn')).toBeEnabled();
    await expectNoAxeViolations(page, 'wizard-asr');

    // Closed loop: install whisper-cli, download the recommended model, fallback auto-binds.
    await page.getByTestId('download-whisper-cli-btn').click();
    await page.getByTestId('wizard-download-models-tile').click();
    await expect(page.getByTestId('download-whisper-models-modal')).toBeVisible();
    await page.getByTestId('download-models-btn-ggml-small-q5_1').click();
    await expect(page.getByTestId('download-whisper-models-modal')).toHaveCount(0);
    await expect(page.getByTestId('wizard-next-btn')).toBeEnabled();

    // Step 3 -> 4: ASR -> LLM.
    await page.getByTestId('wizard-next-btn').click();
    await expect(page.getByTestId('llm-skip-strip')).toBeVisible();
    await expectNoAxeViolations(page, 'wizard-llm');

    // Step 4 -> 5: summary.
    await page.getByTestId('wizard-next-btn').click();
    await expect(page.getByTestId('wizard-finish-btn')).toBeVisible();
    await expect(page.getByTestId('wizard-summary-engines')).toBeVisible();
    await expectNoAxeViolations(page, 'wizard-summary');
    await expectNoHorizontalOverflow(page);

    await page.getByTestId('wizard-finish-btn').click();
    await expect(wizard).toHaveCount(0);
    // A fresh install that skipped engine setup lands on the readiness gate, never the dropzone.
    await expect(page.getByTestId('new-task-readiness-gate')).toBeVisible();
    await expect(page.getByTestId('media-dropzone')).toHaveCount(0);
    await expectNoAxeViolations(page, 'readiness-gate');
  });

  test('unready workspace shows only the gate card and routes to the matching tab', async ({
    page,
  }) => {
    await page.goto('/?mockState=unready');

    await expect(page.getByTestId('sidebar-models-badge')).toBeVisible();
    await expect(page.getByTestId('sidebar-models-badge-label')).toHaveText(BADGE_PENDING_RE);

    const gate = page.getByTestId('new-task-readiness-gate');
    await expect(gate).toBeVisible();
    await expect(page.getByTestId('media-dropzone')).toHaveCount(0);
    await expect(page.getByTestId('start-tasks-btn')).toHaveCount(0);

    // Exactly one primary action is visible inside <main> (UI-Q9).
    await expect(page.locator('main .btn-accent')).toHaveCount(1);
    await expectNoAxeViolations(page, 'unready-gate');

    await page.getByTestId('readiness-gate-engines').click();
    await page.getByTestId('readiness-goto-engines').click();
    await expect(page.getByTestId('models-tab-engines')).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await expect(page.getByTestId('base-engines-card')).toBeVisible();
  });

  test('cloud ASR stays unverified for an unsaved draft and turns ready after save', async ({
    page,
  }) => {
    await page.goto('/?mockState=cloud-unverified');
    await page.getByTestId('nav-models').click();
    await page.getByTestId('models-tab-asr').click();

    await expect(page.getByTestId('asr-readiness-pill')).toHaveText(STATE_UNTESTED_RE);

    // Editing the shared proxy and endpoint through the modal invalidates the saved verification.
    await page.getByTestId('edit-cloud-groq-whisper').click();
    await page.getByTestId('cloud-asr-proxy').fill('http://127.0.0.1:7890');
    await expect(page.getByTestId('asr-readiness-pill')).toHaveText(STATE_UNTESTED_RE);
    await page.getByTestId('cloud-asr-base-url').fill('https://api.groq.com/openai/v2');
    await expect(page.getByTestId('asr-readiness-pill')).toHaveText(STATE_UNTESTED_RE);

    // Testing an unsaved draft must NOT mark the stored provider ready.
    await page.getByTestId('cloud-asr-test-btn').click();
    await expect(page.getByTestId('cloud-asr-test-ok')).toBeVisible();
    await expect(page.getByTestId('asr-readiness-pill')).toHaveText(STATE_UNTESTED_RE);
    await expect(page.getByTestId('sidebar-models-badge-label')).toHaveText(BADGE_PENDING_RE);

    // Saving the very same draft promotes the draft probe: no second round-trip needed.
    await page.getByTestId('cloud-asr-save-btn').click();
    await expect(page.getByTestId('cloud-asr-editor-modal')).toHaveCount(0);
    await expect(page.getByTestId('asr-readiness-pill')).toHaveText(STATE_READY_RE);

    // Re-detect the LLM against the adopted proxy to reach a fully ready workspace.
    await page.getByTestId('models-tab-llm').click();
    await page.getByTestId('test-llm-btn').click();
    await expect(page.getByTestId('llm-test-success')).toBeVisible();
    await expect(page.getByTestId('sidebar-models-badge-label')).toHaveText(BADGE_READY_RE);
  });

  test('a draft probe is discarded when the form is edited again before saving', async ({
    page,
  }) => {
    await page.goto('/?mockState=cloud-unverified');
    await page.getByTestId('nav-models').click();
    await page.getByTestId('models-tab-asr').click();
    await page.getByTestId('edit-cloud-groq-whisper').click();

    const urlField = page.getByTestId('cloud-asr-base-url');
    await urlField.fill('https://api.groq.com/openai/v2');
    await page.getByTestId('cloud-asr-test-btn').click();
    await expect(page.getByTestId('cloud-asr-test-ok')).toBeVisible();

    // Editing after the probe invalidates the remembered draft result.
    await urlField.fill('https://api.groq.com/openai/v3');
    await page.getByTestId('cloud-asr-save-btn').click();
    await expect(page.getByTestId('cloud-asr-editor-modal')).toHaveCount(0);
    await expect(page.getByTestId('asr-readiness-pill')).toHaveText(STATE_UNTESTED_RE);
  });

  test('failed cloud probe surfaces the failed state and a retry can recover', async ({ page }) => {
    await page.goto('/?mockState=failed');
    await page.getByTestId('nav-models').click();
    await page.getByTestId('models-tab-asr').click();
    await page.getByTestId('edit-cloud-groq-whisper').click();

    await page.getByTestId('cloud-asr-test-btn').click();
    await expect(page.getByTestId('cloud-asr-error')).toBeVisible();
    await expect(page.getByTestId('asr-readiness-pill')).toHaveText(STATE_FAILED_RE);
    await expect(page.getByTestId('sidebar-models-badge-label')).toHaveText(BADGE_FAILED_RE);
    await expect(page.getByTestId('cloud-asr-save-btn')).toBeDisabled();

    // Retry keeps the form usable; the failure clears as soon as the draft is edited.
    await page.getByTestId('cloud-asr-name').fill('Groq Retry');
    await expect(page.getByTestId('cloud-asr-error')).toHaveCount(0);
  });

  test('workflow preset ASR node can pin a node-level override and save it', async ({ page }) => {
    await page.goto('/');
    await page.getByTestId('nav-presets').click();
    await expect(page.getByTestId('create-preset-btn')).toBeVisible();

    await page.getByTestId('duplicate-preset-btn').click();
    await page.getByTestId('preset-node-asr').click();

    const override = page.getByTestId('asr-override-select');
    await expect(override).toBeVisible();
    await expect(override).toHaveValue('global');

    await override.selectOption('cloud');
    await expect(page.getByTestId('asr-override-provider')).toBeVisible();
    await page.getByTestId('asr-override-provider').selectOption('groq-whisper');

    await page.getByTestId('save-preset-btn').click();
    await expect(page.locator('[data-testid^="preset-item-"]').first()).toBeVisible();
    await expectNoAxeViolations(page, 'presets-asr-override');
  });
});
