import type {
  LlmNodeConfig,
  PipelineNode,
  WorkflowPreset,
  WorkflowSnapshot,
} from '@/bindings';

export function cloneData<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

export function cloneWorkflowSnapshotFromPreset(preset: WorkflowPreset): WorkflowSnapshot {
  return {
    preset_id: preset.id,
    preset_name: preset.name,
    nodes: cloneData(preset.nodes),
  };
}

export function createDefaultSkeletonNodes(): PipelineNode[] {
  return [
    {
      id: 'extract_audio',
      name: 'Extract Audio',
      i18n_key: 'workflow.node.extract_audio',
      kind: 'extract_audio',
      enabled: true,
      llm_config: null,
    },
    {
      id: 'asr',
      name: 'Speech Recognition',
      i18n_key: 'workflow.node.asr',
      kind: 'asr',
      enabled: true,
      llm_config: null,
    },
    createCustomLlmNode([], 'Translate'),
  ];
}

export function createSmartSplitNode(): PipelineNode {
  return {
    id: 'smart_split',
    name: 'Smart Split',
    i18n_key: 'workflow.node.smart_split',
    kind: 'smart_split',
    enabled: true,
    llm_config: {
      io_mode: 'source_to_source',
      strategy: 'single_pass',
      prompt_template:
        'Split long transcripts into natural, readable subtitle segments along punctuation and semantic boundaries without altering words. {{context}}',
      model_override_id: null,
      temperature: 0.1,
      batch_size: 30,
      concurrency: 3,
      max_line_chars: 42,
      thinking_enabled: false,
    },
  };
}

export function createCustomLlmNode(existingNodes: PipelineNode[], name = 'Custom Step'): PipelineNode {
  const existingIds = new Set(existingNodes.map((n) => n.id));
  const baseSlug =
    name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '_')
      .replace(/^_+|_+$/g, '') || 'custom_llm';
  let candidate = baseSlug;
  let counter = 2;
  while (existingIds.has(candidate)) {
    candidate = `${baseSlug}_${counter++}`;
  }
  const llmConfig: LlmNodeConfig = {
    io_mode: 'source_to_target',
    strategy: 'single_pass',
    prompt_template: 'Refine or translate each subtitle cue into {{target_language}}. {{context}}',
    model_override_id: null,
    temperature: 0.3,
    batch_size: 20,
    concurrency: 3,
    max_line_chars: null,
    thinking_enabled: false,
  };
  return {
    id: candidate,
    name,
    i18n_key: null,
    kind: 'llm_transform',
    enabled: true,
    llm_config: llmConfig,
  };
}

/**
 * Checks whether moving `nodes[index]` by `direction` preserves core structural ordering:
 * `extract_audio` -> `asr` -> optional `smart_split` -> `llm_transform*`.
 */
export function canMoveWorkflowNode(
  nodes: PipelineNode[],
  index: number,
  direction: -1 | 1,
): boolean {
  const target = index + direction;
  if (index < 0 || index >= nodes.length || target < 0 || target >= nodes.length) {
    return false;
  }
  const current = nodes[index];
  const neighbor = nodes[target];
  if (current.kind !== 'llm_transform' || neighbor.kind !== 'llm_transform') {
    return false;
  }
  return true;
}

/**
 * Validates linear workflow node invariants matching `mini-sub-core` rules.
 */
export function validateWorkflowNodes(nodes: PipelineNode[]): string | null {
  if (!nodes.length) {
    return 'Workflow must contain at least one node';
  }
  const seenIds = new Set<string>();
  let seenAsr = false;
  let seenSmartSplit = false;
  let seenLlmTransform = false;
  let extractCount = 0;
  let asrCount = 0;
  let smartSplitCount = 0;

  for (const node of nodes) {
    if (!node.id.trim()) {
      return 'Pipeline node ID cannot be empty';
    }
    if (seenIds.has(node.id)) {
      return `Duplicate pipeline node ID: ${node.id}`;
    }
    seenIds.add(node.id);

    if (node.kind === 'extract_audio') {
      extractCount++;
      if (extractCount > 1 || seenAsr || seenSmartSplit || seenLlmTransform) {
        return 'extract_audio must appear once before asr and LLM steps';
      }
    } else if (node.kind === 'asr') {
      asrCount++;
      seenAsr = true;
      if (asrCount > 1 || seenSmartSplit || seenLlmTransform) {
        return 'asr must appear once before smart_split and llm_transform steps';
      }
    } else if (node.kind === 'smart_split') {
      smartSplitCount++;
      if (smartSplitCount > 1) {
        return 'Workflow can contain at most one smart_split node';
      }
      if (seenLlmTransform) {
        return 'smart_split must be placed before all llm_transform nodes';
      }
      if (!node.llm_config) {
        return 'smart_split node requires llm_config';
      }
      const cfgErr = validateLlmConfigBounds(node.name || node.id, node.llm_config);
      if (cfgErr) {
        return cfgErr;
      }
      seenSmartSplit = true;
    } else if (node.kind === 'llm_transform') {
      if (!node.llm_config) {
        return `llm_transform node '${node.id}' requires llm_config`;
      }
      const cfgErr = validateLlmConfigBounds(node.name || node.id, node.llm_config);
      if (cfgErr) {
        return cfgErr;
      }
      seenLlmTransform = true;
    }
  }

  if (seenSmartSplit && !seenAsr) {
    return 'smart_split requires an upstream asr node';
  }
  return null;
}

function validateLlmConfigBounds(label: string, cfg: LlmNodeConfig): string | null {
  if (!Number.isFinite(cfg.temperature) || cfg.temperature < 0 || cfg.temperature > 2) {
    return `${label}: temperature must be between 0.0 and 2.0`;
  }
  if (!Number.isFinite(cfg.batch_size) || cfg.batch_size < 1) {
    return `${label}: batch size must be >= 1`;
  }
  if (!Number.isFinite(cfg.concurrency) || cfg.concurrency < 1) {
    return `${label}: concurrency must be >= 1`;
  }
  if (cfg.max_line_chars !== null && cfg.max_line_chars < 1) {
    return `${label}: max line chars must be >= 1 when set`;
  }
  return null;
}
