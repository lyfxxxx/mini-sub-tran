import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it, beforeEach, vi } from 'vitest';
import {
  ACCENT_PRESETS,
  computeAccessibleAccentText,
  computeAccessibleForeground,
  computeAccentSoft,
  contrastRatio,
  normalizeHexColor,
  useTheme,
} from '@/composables/useTheme';

describe('useTheme & Native Clarity accent contrast', () => {
  beforeEach(() => {
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('exposes the 6 curated Native Clarity accent presets', () => {
    expect(ACCENT_PRESETS).toHaveLength(6);
    expect(ACCENT_PRESETS.map((p) => p.hex)).toEqual([
      '#007AFF',
      '#5856D6',
      '#34C759',
      '#FF9500',
      '#FF2D55',
      '#636366',
    ]);
  });

  it('normalizes 3-digit, 6-digit, and invalid hex strings safely', () => {
    expect(normalizeHexColor('007aff')).toBe('#007AFF');
    expect(normalizeHexColor('#abc')).toBe('#AABBCC');
    expect(normalizeHexColor('  #facc15  ')).toBe('#FACC15');
    expect(normalizeHexColor('not-a-color')).toBe('#007AFF');
  });

  it('test_accent_contrast_switches_fg_for_light_colors', () => {
    expect(computeAccessibleForeground('#007AFF')).toBe('#ffffff');
    expect(computeAccessibleForeground('#FACC15')).toBe('#111827');
    expect(computeAccessibleForeground('#E5E7EB')).toBe('#111827');

    // Bright custom accents must achieve >= 4.5:1 WCAG AA contrast with dark foreground
    for (const bright of ['#FACC15', '#E5E7EB', '#34C759', '#FF9500', '#FFFFFF']) {
      const fg = computeAccessibleForeground(bright);
      expect(fg).toBe('#111827');
      expect(contrastRatio(bright, fg)).toBeGreaterThanOrEqual(4.5);
    }

    // Dark accents must achieve >= 4.5:1 WCAG AA contrast with white foreground
    for (const dark of ['#5856D6', '#636366', '#111827', '#000000']) {
      const fg = computeAccessibleForeground(dark);
      expect(fg).toBe('#ffffff');
      expect(contrastRatio(dark, fg)).toBeGreaterThanOrEqual(4.5);
    }
  });

  it('computes a soft translucent rgba accent tint', () => {
    expect(computeAccentSoft('#007AFF')).toBe('rgba(0, 122, 255, 0.14)');
  });

  it('applyTheme updates CSS custom properties and light/dark classes', () => {
    const { applyTheme, resolvedTheme, accentColor } = useTheme();

    applyTheme('dark', '#FACC15');
    expect(resolvedTheme.value).toBe('dark');
    expect(accentColor.value).toBe('#FACC15');
    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
    expect(document.documentElement.classList.contains('dark')).toBe(true);
    expect(document.documentElement.style.getPropertyValue('--accent')).toBe('#FACC15');
    expect(document.documentElement.style.getPropertyValue('--accent-fg')).toBe('#111827');
    expect(document.documentElement.style.getPropertyValue('--accent-soft')).toContain('rgba(250, 204, 21,');

    applyTheme('light', '#007AFF');
    expect(resolvedTheme.value).toBe('light');
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
    expect(document.documentElement.classList.contains('dark')).toBe(false);
    expect(document.documentElement.style.getPropertyValue('--accent')).toBe('#007AFF');
    expect(document.documentElement.style.getPropertyValue('--accent-fg')).toBe('#ffffff');
  });

  it('follows system color scheme changes when mode is system', () => {
    const captured: { listener: ((ev: MediaQueryListEvent) => void) | null } = {
      listener: null,
    };
    const matchMediaMock = vi.fn().mockImplementation((query: string) => ({
      matches: true,
      media: query,
      addEventListener: (_type: string, cb: (ev: MediaQueryListEvent) => void) => {
        captured.listener = cb;
      },
      removeEventListener: vi.fn(),
    }));
    vi.stubGlobal('matchMedia', matchMediaMock);

    try {
      const { applyTheme, resolvedTheme } = useTheme();
      applyTheme('system', '#5856D6');
      expect(resolvedTheme.value).toBe('dark');
      expect(document.documentElement.classList.contains('dark')).toBe(true);

      captured.listener?.({ matches: false } as MediaQueryListEvent);
      expect(resolvedTheme.value).toBe('light');
      expect(document.documentElement.classList.contains('dark')).toBe(false);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('derives WCAG AA --accent-text (>= 4.5:1) in light and dark modes for all presets and edge colors', () => {
    const colors = [
      ...ACCENT_PRESETS.map((p) => p.hex),
      '#FACC15',
      '#E5E7EB',
      '#FFFFFF',
      '#000000',
    ];

    for (const hex of colors) {
      const lightText = computeAccessibleAccentText(hex, 'light');
      expect(contrastRatio(lightText, '#FFFFFF')).toBeGreaterThanOrEqual(4.5);

      const darkText = computeAccessibleAccentText(hex, 'dark');
      expect(contrastRatio(darkText, '#2C2C2E')).toBeGreaterThanOrEqual(4.5);
    }
  });

  it('applyTheme writes --accent-text, --active-fg, and --active-bg in dark mode without altering --accent', () => {
    const { applyTheme } = useTheme();
    applyTheme('dark', '#FACC15');

    const style = document.documentElement.style;
    expect(style.getPropertyValue('--accent')).toBe('#FACC15');
    expect(style.getPropertyValue('--accent-fg')).toBe('#111827');

    const accentText = style.getPropertyValue('--accent-text');
    const activeFg = style.getPropertyValue('--active-fg');
    expect(accentText).toBe(activeFg);
    expect(contrastRatio(accentText, '#2C2C2E')).toBeGreaterThanOrEqual(4.5);
    expect(style.getPropertyValue('--active-bg')).toBe('rgba(250, 204, 21, 0.2)');
  });

  it('applyTheme writes WCAG AA --accent-text and --active-bg in light mode for bright presets', () => {
    const { applyTheme } = useTheme();
    applyTheme('light', '#34C759');

    const style = document.documentElement.style;
    const accentText = style.getPropertyValue('--accent-text');
    expect(contrastRatio(accentText, '#FFFFFF')).toBeGreaterThanOrEqual(4.5);
    expect(style.getPropertyValue('--active-fg')).toBe(accentText);
    expect(style.getPropertyValue('--active-bg')).toBe('rgba(52, 199, 89, 0.11)');
  });

  it('ships the UX-10 semantic colour and motion duration tokens without touching core tokens', () => {
    const css = readFileSync(resolve(process.cwd(), 'src/styles/theme.css'), 'utf8');

    for (const token of [
      '--color-success',
      '--color-warning',
      '--color-danger',
      '--color-info',
      '--dur-instant',
      '--dur-fast',
      '--dur-normal',
      '--ease-out-expo',
    ]) {
      expect(css, `theme.css must declare ${token}`).toContain(`${token}:`);
    }

    expect(css).toContain('--color-success: #059669');
    expect(css).toContain('--color-warning: #d97706');
    expect(css).toContain('--color-danger: #e11d48');
    expect(css).toContain('--color-info: #0284c7');
    expect(css).toMatch(/--ease-out-expo:\s*cubic-bezier\(0\.22,\s*1,\s*0\.36,\s*1\)/);

    // Core native tokens must survive the incremental additions untouched.
    for (const coreToken of [
      '--bg-app: #ffffff',
      '--bg-sidebar: #f5f5f7',
      '--bg-surface: #ffffff',
      '--accent: #007AFF',
      '--radius-control: 10px',
    ]) {
      expect(css).toContain(coreToken);
    }

    // Dark theme keeps its own semantic palette for readable contrast.
    expect(css).toContain('--color-success: #34d399');
    expect(css).toContain('--color-danger: #fb7185');
  });
});
