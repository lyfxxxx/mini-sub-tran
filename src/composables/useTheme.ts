import { ref } from 'vue';
import type { ThemeMode } from '@/bindings';

export interface AccentPreset {
  id: 'blue' | 'indigo' | 'emerald' | 'amber' | 'rose' | 'graphite';
  nameKey: string;
  hex: string;
}

export const DEFAULT_ACCENT_HEX = '#007AFF';

export const ACCENT_PRESETS: readonly AccentPreset[] = [
  { id: 'blue', nameKey: 'settings.accentPresets.blue', hex: '#007AFF' },
  { id: 'indigo', nameKey: 'settings.accentPresets.indigo', hex: '#5856D6' },
  { id: 'emerald', nameKey: 'settings.accentPresets.emerald', hex: '#34C759' },
  { id: 'amber', nameKey: 'settings.accentPresets.amber', hex: '#FF9500' },
  { id: 'rose', nameKey: 'settings.accentPresets.rose', hex: '#FF2D55' },
  { id: 'graphite', nameKey: 'settings.accentPresets.graphite', hex: '#636366' },
] as const;

export interface RgbColor {
  r: number;
  g: number;
  b: number;
}

/**
 * Normalizes a 3-digit or 6-digit hex color string into `#RRGGBB`, falling back to `#007AFF`.
 */
export function normalizeHexColor(input: string): string {
  const cleaned = input.trim().replace(/^#/, '');
  if (/^[0-9a-fA-F]{3}$/.test(cleaned)) {
    const expanded = cleaned
      .split('')
      .map((ch) => ch + ch)
      .join('')
      .toUpperCase();
    return `#${expanded}`;
  }
  if (/^[0-9a-fA-F]{6}$/.test(cleaned)) {
    return `#${cleaned.toUpperCase()}`;
  }
  return DEFAULT_ACCENT_HEX;
}

export function hexToRgb(hex: string): RgbColor {
  const normalized = normalizeHexColor(hex).slice(1);
  return {
    r: Number.parseInt(normalized.slice(0, 2), 16),
    g: Number.parseInt(normalized.slice(2, 4), 16),
    b: Number.parseInt(normalized.slice(4, 6), 16),
  };
}

function linearizeChannel(channel255: number): number {
  const srgb = channel255 / 255;
  return srgb <= 0.04045 ? srgb / 12.92 : ((srgb + 0.055) / 1.055) ** 2.4;
}

/**
 * Computes WCAG 2.1 relative luminance in the `[0, 1]` range.
 */
export function relativeLuminance(hex: string): number {
  const { r, g, b } = hexToRgb(hex);
  return (
    0.2126 * linearizeChannel(r) +
    0.7152 * linearizeChannel(g) +
    0.0722 * linearizeChannel(b)
  );
}

/**
 * Computes WCAG 2.1 contrast ratio between two hex colors (`1` to `21`).
 */
export function contrastRatio(hexA: string, hexB: string): number {
  const lumA = relativeLuminance(hexA);
  const lumB = relativeLuminance(hexB);
  const lighter = Math.max(lumA, lumB);
  const darker = Math.min(lumA, lumB);
  return (lighter + 0.05) / (darker + 0.05);
}

/**
 * Selects `#ffffff` or `#111827` for accent button foregrounds using WCAG 2.1 contrast (`>= 4.5:1` threshold).
 */
export function computeAccessibleForeground(hex: string): '#ffffff' | '#111827' {
  const normalized = normalizeHexColor(hex);
  const whiteContrast = contrastRatio(normalized, '#ffffff');
  if (whiteContrast >= 4.5) {
    return '#ffffff';
  }
  const darkContrast = contrastRatio(normalized, '#111827');
  if (darkContrast >= 4.5) {
    return '#111827';
  }
  return whiteContrast >= 3.0 ? '#ffffff' : '#111827';
}

export function computeAccentSoft(hex: string, alpha = 0.14): string {
  const { r, g, b } = hexToRgb(hex);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

const LIGHT_SURFACE_HEX = '#FFFFFF';
const DARK_CARD_HEX = '#2C2C2E';

function mixRgbToHex(from: RgbColor, to: RgbColor, t: number): string {
  const r = Math.round(from.r + (to.r - from.r) * t)
    .toString(16)
    .padStart(2, '0');
  const g = Math.round(from.g + (to.g - from.g) * t)
    .toString(16)
    .padStart(2, '0');
  const b = Math.round(from.b + (to.b - from.b) * t)
    .toString(16)
    .padStart(2, '0');
  return `#${r}${g}${b}`.toUpperCase();
}

/**
 * Derives an accent text hex that meets WCAG 2.1 AA (`>= 4.5:1`) against `#FFFFFF` (light)
 * or `#2C2C2E` (dark) while preserving the accent hue as closely as possible.
 */
export function computeAccessibleAccentText(hex: string, resolved: 'light' | 'dark'): string {
  const normalized = normalizeHexColor(hex);
  const bgHex = resolved === 'light' ? LIGHT_SURFACE_HEX : DARK_CARD_HEX;
  const bgLum = relativeLuminance(bgHex);

  if (
    contrastRatio(normalized, bgHex) >= 4.5 &&
    (resolved === 'light' || relativeLuminance(normalized) > bgLum)
  ) {
    return normalized;
  }

  const srcRgb = hexToRgb(normalized);
  const targetRgb: RgbColor =
    resolved === 'light' ? { r: 0, g: 0, b: 0 } : { r: 255, g: 255, b: 255 };
  let best = resolved === 'light' ? '#000000' : '#FFFFFF';

  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 24; i += 1) {
    const mid = (lo + hi) / 2;
    const candidate = mixRgbToHex(srcRgb, targetRgb, mid);
    const lumOk = resolved === 'light' || relativeLuminance(candidate) > bgLum;
    if (lumOk && contrastRatio(candidate, bgHex) >= 4.5) {
      best = candidate;
      hi = mid;
    } else {
      lo = mid;
    }
  }

  return best;
}

const themeMode = ref<ThemeMode>('system');
const resolvedTheme = ref<'light' | 'dark'>('light');
const accentColor = ref<string>(DEFAULT_ACCENT_HEX);
const accentForeground = ref<'#ffffff' | '#111827'>('#ffffff');
const accentText = ref<string>('#0066D6');

let mediaQueryList: MediaQueryList | null = null;
let mediaListener: ((ev: MediaQueryListEvent) => void) | null = null;

function detachMediaListener(): void {
  if (mediaQueryList && mediaListener) {
    mediaQueryList.removeEventListener('change', mediaListener);
  }
  mediaQueryList = null;
  mediaListener = null;
}

function resolveEffectiveTheme(mode: ThemeMode): 'light' | 'dark' {
  if (mode === 'light' || mode === 'dark') {
    return mode;
  }
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  return 'light';
}

function writeThemeToDom(resolved: 'light' | 'dark', accentHex: string): void {
  const normalized = normalizeHexColor(accentHex);
  const fg = computeAccessibleForeground(normalized);
  const soft = computeAccentSoft(normalized, resolved === 'dark' ? 0.2 : 0.14);
  const textHex = computeAccessibleAccentText(normalized, resolved);
  const activeBg = computeAccentSoft(normalized, resolved === 'dark' ? 0.2 : 0.11);
  const accentRing = computeAccentSoft(normalized, resolved === 'dark' ? 0.36 : 0.28);

  resolvedTheme.value = resolved;
  accentColor.value = normalized;
  accentForeground.value = fg;
  accentText.value = textHex;

  if (typeof document === 'undefined') {
    return;
  }
  const root = document.documentElement;
  root.setAttribute('data-theme', resolved);
  root.classList.toggle('dark', resolved === 'dark');
  root.style.setProperty('--accent', normalized);
  root.style.setProperty('--accent-soft', soft);
  root.style.setProperty('--accent-fg', fg);
  root.style.setProperty('--accent-text', textHex);
  root.style.setProperty('--accent-ring', accentRing);
  root.style.setProperty('--active-bg', activeBg);
  root.style.setProperty('--active-fg', textHex);
}

/**
 * Shared Native Clarity theme composable driving light/dark appearance and accessible accent tokens.
 */
export function useTheme() {
  function applyTheme(mode: ThemeMode, accentHex: string): void {
    themeMode.value = mode;
    detachMediaListener();

    if (
      mode === 'system' &&
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function'
    ) {
      const mql = window.matchMedia('(prefers-color-scheme: dark)');
      mediaQueryList = mql;
      mediaListener = (ev: MediaQueryListEvent) => {
        writeThemeToDom(ev.matches ? 'dark' : 'light', accentColor.value);
      };
      mql.addEventListener('change', mediaListener);
      writeThemeToDom(mql.matches ? 'dark' : 'light', accentHex);
      return;
    }

    writeThemeToDom(resolveEffectiveTheme(mode), accentHex);
  }

  return {
    themeMode,
    resolvedTheme,
    accentColor,
    accentForeground,
    accentText,
    applyTheme,
  };
}
