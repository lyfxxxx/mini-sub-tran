import { beforeEach, describe, expect, it } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { isProxy, isReactive } from 'vue';
import { CoreClientError, apiClient, resetApiClient } from '@/api/client';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore } from '@/stores/useTaskStore';

describe('Pinia stores & offline Tauri mock adapter', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('switches active task without retaining previous task cues in store (shallowRef)', async () => {
    const store = useTaskStore();
    await store.selectTask('task-1');
    expect(store.activeProofreadDoc?.task_id).toBe('task-1');
    const firstCuesRef = store.activeProofreadDoc?.doc.cues;
    expect(firstCuesRef?.length).toBeGreaterThan(0);
    expect(isReactive(store.activeProofreadDoc)).toBe(false);
    expect(isProxy(store.activeProofreadDoc?.doc.cues)).toBe(false);

    await store.selectTask('task-2');
    expect(store.activeProofreadDoc?.task_id).toBe('task-2');
    expect(store.activeProofreadDoc?.doc.cues).not.toBe(firstCuesRef);
    expect(isReactive(store.activeProofreadDoc)).toBe(false);
    expect(isProxy(store.activeProofreadDoc?.doc.cues)).toBe(false);

    store.clear();
    expect(store.activeProofreadDoc).toBeNull();
    expect(store.activeTaskDetail).toBeNull();
  });

  it('recomputes pre-run cost dynamically when nodes are toggled or strategy changes', async () => {
    const presets = await apiClient.listWorkflowPresets();
    const defaultPreset = presets.find((p) => p.id === 'preset-default');
    expect(defaultPreset).toBeDefined();

    const fullCost = await apiClient.estimateTaskCost(300_000, {
      preset_id: defaultPreset!.id,
      preset_name: defaultPreset!.name,
      nodes: structuredClone(defaultPreset!.nodes),
    });

    const reducedNodes = structuredClone(defaultPreset!.nodes).map((n) =>
      n.id === 'proofread_source' ? { ...n, enabled: false } : n,
    );
    const reducedCost = await apiClient.estimateTaskCost(300_000, {
      preset_id: defaultPreset!.id,
      preset_name: defaultPreset!.name,
      nodes: reducedNodes,
    });

    expect(reducedCost.totals_by_currency[0].estimated_max).toBeLessThan(
      fullCost.totals_by_currency[0].estimated_max,
    );
  });

  it('enforces proofread overwrite guard on rerunFromStep and cascades cleanly when confirmed', async () => {
    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');
    const originalDoc = structuredClone(taskStore.activeProofreadDoc!.doc);
    originalDoc.cues[0].target_text = '手工修改后的精准译文';

    await taskStore.saveProofread(originalDoc, true);
    expect(taskStore.activeProofreadDoc?.is_manual).toBe(true);
    expect(taskStore.activeTaskDetail?.has_manual_proofread_edits).toBe(true);

    // Must block rerun without explicit confirmation
    await expect(taskStore.rerunFromStep(3, false)).rejects.toMatchObject({
      errorCode: 'proofread_overwrite_requires_confirmation',
    });
    expect(taskStore.activeProofreadDoc?.doc.cues[0].target_text).toBe('手工修改后的精准译文');

    // Confirming overwrite clears dirty flag and cascades rerun cleanly
    await taskStore.rerunFromStep(3, true);
    expect(taskStore.activeTaskDetail?.has_manual_proofread_edits).toBe(false);
    expect(taskStore.activeProofreadDoc?.is_manual).toBe(false);

    const stepDetail = await apiClient.getStepDetail('task-1', 'translate');
    expect(stepDetail.input_doc).not.toBeNull();
    expect(stepDetail.output_doc).not.toBeNull();
    expect(stepDetail.record?.usage?.cached_tokens).toBeGreaterThan(0);
    expect(stepDetail.record?.cost_summary?.cache_hit_rate).toBeGreaterThan(0);
  });

  it('rejects text-only ASR endpoints with unsupported_asr_no_timestamps', async () => {
    await expect(
      apiClient.testProviderConnection({
        kind: 'asr',
        provider_id: null,
        base_url: 'https://api.example.com/v1',
        model: 'FunAudioLLM/SenseVoiceSmall',
        api_key: 'sk-test-123',
        supports_thinking: null,
      }),
    ).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof CoreClientError &&
        err.errorCode === 'unsupported_asr_no_timestamps',
    );

    const ok = await apiClient.testProviderConnection({
      kind: 'asr',
      provider_id: null,
      base_url: 'https://api.groq.com/openai/v1',
      model: 'whisper-large-v3-turbo',
      api_key: 'gsk-test-123',
      supports_thinking: null,
    });
    expect(ok.ok).toBe(true);
    expect(ok.timestamp_granularity).toBe('word');
  });

  it('useConfigStore and useAppStore coordinate settings, theme, locale, and history', async () => {
    const configStore = useConfigStore();
    const appStore = useAppStore();

    await configStore.loadAll();
    await appStore.refreshHistory();

    expect(configStore.workflowPresets).toHaveLength(3);
    expect(configStore.styleTemplates).toHaveLength(4);
    expect(appStore.history.length).toBeGreaterThanOrEqual(2);

    await configStore.saveSettings({
      ...configStore.settings,
      ui_language: 'ja-JP',
      theme_mode: 'dark',
      accent_color: '#FACC15',
    });

    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
    expect(document.documentElement.style.getPropertyValue('--accent-fg')).toBe('#111827');

    appStore.openTask('task-1');
    expect(appStore.activeView).toBe('task-detail');
    expect(appStore.selectedTaskId).toBe('task-1');
  });
});
