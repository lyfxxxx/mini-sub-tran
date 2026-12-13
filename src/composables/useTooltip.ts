import { reactive, readonly } from 'vue';

export type TooltipPlacement = 'top' | 'bottom' | 'left' | 'right';

export interface TooltipRect {
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface TooltipOptions {
  placement?: TooltipPlacement;
  instant?: boolean;
  maxWidth?: number;
  detail?: string | null;
}

export interface TooltipState {
  visible: boolean;
  text: string;
  detail: string | null;
  anchorRect: TooltipRect | null;
  placement: TooltipPlacement;
  maxWidth: number;
  instant: boolean;
}

const SHOW_DELAY_MS = 280;
const HIDE_DELAY_MS = 80;
const DEFAULT_MAX_WIDTH = 280;

const state = reactive<TooltipState>({
  visible: false,
  text: '',
  detail: null,
  anchorRect: null,
  placement: 'top',
  maxWidth: DEFAULT_MAX_WIDTH,
  instant: false,
});

let showTimer: ReturnType<typeof setTimeout> | null = null;
let hideTimer: ReturnType<typeof setTimeout> | null = null;

/** Anchor currently carrying `aria-describedby="app-tooltip"`, plus its prior value to restore. */
let activeAnchorEl: HTMLElement | null = null;
let priorDescribedBy: string | null = null;

function detachAnchor(): void {
  const el = activeAnchorEl;
  if (!el) {
    return;
  }
  if (priorDescribedBy === null) {
    el.removeAttribute('aria-describedby');
  } else {
    el.setAttribute('aria-describedby', priorDescribedBy);
  }
  activeAnchorEl = null;
  priorDescribedBy = null;
}

function attachAnchor(el: HTMLElement): void {
  if (activeAnchorEl === el) {
    return;
  }
  detachAnchor();
  activeAnchorEl = el;
  priorDescribedBy = el.getAttribute('aria-describedby');
  el.setAttribute('aria-describedby', 'app-tooltip');
}

function clearTimers(): void {
  if (showTimer !== null) {
    clearTimeout(showTimer);
    showTimer = null;
  }
  if (hideTimer !== null) {
    clearTimeout(hideTimer);
    hideTimer = null;
  }
}

function resolveAnchorRect(target: HTMLElement | TooltipRect): TooltipRect {
  if ('getBoundingClientRect' in target && typeof target.getBoundingClientRect === 'function') {
    const r = target.getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, height: r.height };
  }
  const rect = target as TooltipRect;
  return {
    left: rect.left,
    top: rect.top,
    width: rect.width,
    height: rect.height,
  };
}

/**
 * Computes floating tooltip coordinates with automatic edge flipping and viewport clamping.
 */
export function computeTooltipPosition(
  anchor: TooltipRect,
  tooltipSize: { width: number; height: number },
  viewport: { width: number; height: number },
  preferred: TooltipPlacement = 'top',
  gap = 8,
  padding = 8,
): { left: number; top: number; placement: TooltipPlacement } {
  const tw = Math.max(1, tooltipSize.width);
  const th = Math.max(1, tooltipSize.height);
  const vw = Math.max(padding * 2 + tw, viewport.width);
  const vh = Math.max(padding * 2 + th, viewport.height);

  let placement: TooltipPlacement = preferred;
  const anchorRight = anchor.left + anchor.width;
  const anchorBottom = anchor.top + anchor.height;

  const spaceTop = anchor.top - padding;
  const spaceBottom = vh - padding - anchorBottom;
  const spaceLeft = anchor.left - padding;
  const spaceRight = vw - padding - anchorRight;

  if (placement === 'top' && spaceTop < th + gap && spaceBottom > spaceTop) {
    placement = 'bottom';
  } else if (placement === 'bottom' && spaceBottom < th + gap && spaceTop > spaceBottom) {
    placement = 'top';
  } else if (placement === 'left' && spaceLeft < tw + gap && spaceRight > spaceLeft) {
    placement = 'right';
  } else if (placement === 'right' && spaceRight < tw + gap && spaceLeft > spaceRight) {
    placement = 'left';
  }

  let left = 0;
  let top = 0;

  if (placement === 'top') {
    left = anchor.left + anchor.width / 2 - tw / 2;
    top = anchor.top - th - gap;
  } else if (placement === 'bottom') {
    left = anchor.left + anchor.width / 2 - tw / 2;
    top = anchorBottom + gap;
  } else if (placement === 'left') {
    left = anchor.left - tw - gap;
    top = anchor.top + anchor.height / 2 - th / 2;
  } else {
    left = anchorRight + gap;
    top = anchor.top + anchor.height / 2 - th / 2;
  }

  const maxLeft = Math.max(padding, vw - tw - padding);
  const maxTop = Math.max(padding, vh - th - padding);

  return {
    left: Math.round(Math.min(Math.max(padding, left), maxLeft)),
    top: Math.round(Math.min(Math.max(padding, top), maxTop)),
    placement,
  };
}

function isElementTarget(target: HTMLElement | TooltipRect): target is HTMLElement {
  return typeof HTMLElement !== 'undefined' && target instanceof HTMLElement;
}

function applyTooltipState(
  target: HTMLElement | TooltipRect,
  anchorRect: TooltipRect,
  text: string,
  opts?: TooltipOptions,
): void {
  state.text = text;
  state.detail = opts?.detail ?? null;
  state.anchorRect = anchorRect;
  state.placement = opts?.placement ?? 'top';
  state.maxWidth = opts?.maxWidth ?? DEFAULT_MAX_WIDTH;
  state.instant = Boolean(opts?.instant);
  state.visible = true;
  if (isElementTarget(target)) {
    attachAnchor(target);
  } else {
    detachAnchor();
  }
}

export function showTooltip(
  target: HTMLElement | TooltipRect,
  text: string,
  opts?: TooltipOptions,
): void {
  clearTimers();
  if (!text.trim()) {
    state.visible = false;
    state.text = '';
    state.detail = null;
    detachAnchor();
    return;
  }
  const rect = resolveAnchorRect(target);
  if (opts?.instant || state.visible) {
    applyTooltipState(target, rect, text, opts);
    return;
  }
  showTimer = setTimeout(() => {
    showTimer = null;
    applyTooltipState(target, rect, text, opts);
  }, SHOW_DELAY_MS);
}

export function updateTooltip(
  target: HTMLElement | TooltipRect,
  text: string,
  opts?: TooltipOptions,
): void {
  clearTimers();
  if (!text.trim()) {
    state.visible = false;
    state.text = '';
    state.detail = null;
    detachAnchor();
    return;
  }
  const rect = resolveAnchorRect(target);
  applyTooltipState(target, rect, text, { ...opts, instant: true });
}

export function hideTooltip(immediate = false): void {
  if (showTimer !== null) {
    clearTimeout(showTimer);
    showTimer = null;
  }
  if (hideTimer !== null) {
    clearTimeout(hideTimer);
    hideTimer = null;
  }
  if (!state.visible) {
    detachAnchor();
    return;
  }
  if (immediate || state.instant) {
    state.visible = false;
    state.text = '';
    state.detail = null;
    detachAnchor();
    return;
  }
  hideTimer = setTimeout(() => {
    hideTimer = null;
    state.visible = false;
    state.text = '';
    state.detail = null;
    detachAnchor();
  }, HIDE_DELAY_MS);
}

export function resetTooltipForTests(): void {
  clearTimers();
  detachAnchor();
  state.visible = false;
  state.text = '';
  state.detail = null;
  state.anchorRect = null;
  state.placement = 'top';
  state.maxWidth = DEFAULT_MAX_WIDTH;
  state.instant = false;
}

export function useTooltip() {
  return {
    state: readonly(state),
    showTooltip,
    updateTooltip,
    hideTooltip,
  };
}
