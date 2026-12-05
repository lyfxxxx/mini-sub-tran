import { onBeforeUnmount, ref, type Ref } from 'vue';

export interface UseResizableDockOptions {
  /** `localStorage` key that persists the user's preferred width. */
  storageKey: string;
  /** Default width restored on double click / first render. */
  defaultWidth?: number;
  minWidth?: number;
  maxWidth?: number;
  /** Fired after every applied width change (drag, keyboard, reset). */
  onWidthChange?: (width: number) => void;
}

const DEFAULT_WIDTH = 390;
const DEFAULT_MIN_WIDTH = 300;
const DEFAULT_MAX_WIDTH = 580;
/** Never let the dock eat more than 42% of the viewport (1024x680 narrow window guard). */
const VIEWPORT_RATIO = 0.42;
const KEYBOARD_STEP = 16;

function readStoredWidth(storageKey: string): number | null {
  if (typeof window === 'undefined' || !window.localStorage) {
    return null;
  }
  try {
    const raw = window.localStorage.getItem(storageKey);
    if (!raw) {
      return null;
    }
    const parsed = Number.parseInt(raw, 10);
    return Number.isFinite(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

function persistWidth(storageKey: string, width: number): void {
  if (typeof window === 'undefined' || !window.localStorage) {
    return;
  }
  try {
    window.localStorage.setItem(storageKey, String(width));
  } catch {
    /* storage may be unavailable (private mode / quota); width just stays in memory. */
  }
}

/**
 * Width state machine for `ResizableRightDock`.
 *
 * Clamps the dock to `[minWidth, min(maxWidth, floor(viewportW * 0.42))]` so the middle
 * column can never be squeezed into a horizontal overflow on a 1024x680 window, and
 * persists the chosen width per view.
 */
export function useResizableDock(options: UseResizableDockOptions) {
  const defaultWidth = options.defaultWidth ?? DEFAULT_WIDTH;
  const minWidth = options.minWidth ?? DEFAULT_MIN_WIDTH;
  const maxWidth = options.maxWidth ?? DEFAULT_MAX_WIDTH;

  function viewportCap(): number {
    if (typeof window === 'undefined' || !Number.isFinite(window.innerWidth)) {
      return maxWidth;
    }
    return Math.floor(window.innerWidth * VIEWPORT_RATIO);
  }

  function clamp(value: number): number {
    const upper = Math.max(minWidth, Math.min(maxWidth, viewportCap()));
    const normalized = Number.isFinite(value) ? Math.round(value) : defaultWidth;
    return Math.min(upper, Math.max(minWidth, normalized));
  }

  const width = ref<number>(clamp(readStoredWidth(options.storageKey) ?? defaultWidth));
  const isResizing = ref(false);
  let dragStartX = 0;
  let dragStartWidth = width.value;

  function applyWidth(next: number, persist = true): void {
    const clamped = clamp(next);
    if (clamped === width.value) {
      return;
    }
    width.value = clamped;
    if (persist) {
      persistWidth(options.storageKey, clamped);
    }
    options.onWidthChange?.(clamped);
  }

  function stopResize(): void {
    if (!isResizing.value) {
      return;
    }
    isResizing.value = false;
    if (typeof document !== 'undefined') {
      document.body.classList.remove('is-resizing');
    }
    if (typeof window !== 'undefined') {
      window.removeEventListener('pointermove', handlePointerMove);
      window.removeEventListener('pointerup', stopResize);
      window.removeEventListener('pointercancel', stopResize);
    }
  }

  function handlePointerMove(event: PointerEvent): void {
    if (!isResizing.value) {
      return;
    }
    // Dragging the divider to the left grows the dock.
    applyWidth(dragStartWidth + (dragStartX - event.clientX));
  }

  function startResize(event: PointerEvent | MouseEvent): void {
    if (event.button !== undefined && event.button !== 0) {
      return;
    }
    event.preventDefault();
    isResizing.value = true;
    dragStartX = event.clientX;
    dragStartWidth = width.value;
    if (typeof document !== 'undefined') {
      document.body.classList.add('is-resizing');
    }
    if (typeof window !== 'undefined') {
      window.addEventListener('pointermove', handlePointerMove);
      window.addEventListener('pointerup', stopResize);
      window.addEventListener('pointercancel', stopResize);
    }
  }

  function handleKeydown(event: KeyboardEvent): void {
    let next: number | null = null;
    if (event.key === 'ArrowLeft') {
      next = width.value + KEYBOARD_STEP;
    } else if (event.key === 'ArrowRight') {
      next = width.value - KEYBOARD_STEP;
    } else if (event.key === 'Home') {
      next = minWidth;
    } else if (event.key === 'End') {
      next = clamp(maxWidth);
    }
    if (next === null) {
      return;
    }
    event.preventDefault();
    applyWidth(next);
  }

  function resetWidth(): void {
    applyWidth(defaultWidth);
  }

  /** Re-clamps after a window resize so a wide window setting cannot overflow a narrow one. */
  function handleViewportResize(): void {
    const clamped = clamp(width.value);
    if (clamped !== width.value) {
      applyWidth(clamped);
    }
  }

  if (typeof window !== 'undefined') {
    window.addEventListener('resize', handleViewportResize);
  }

  onBeforeUnmount(() => {
    stopResize();
    if (typeof window !== 'undefined') {
      window.removeEventListener('resize', handleViewportResize);
    }
  });

  return {
    width: width as Ref<number>,
    isResizing,
    startResize,
    stopResize,
    handleKeydown,
    resetWidth,
    applyWidth,
    clamp,
    minWidth,
    maxWidth,
    defaultWidth,
  };
}
