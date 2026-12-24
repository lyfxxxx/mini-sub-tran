import { describe, expect, it } from 'vitest';
import {
  fileBasename,
  formatQuantizationLabel,
  shouldShowOfficialTier,
  truncateMiddleFilename,
} from '@/utils/format';

describe('truncateMiddleFilename (UX-08)', () => {
  it('keeps short filenames untouched', () => {
    expect(truncateMiddleFilename('clip.mp4')).toBe('clip.mp4');
    expect(truncateMiddleFilename('TED_Talk_Demo.mp4')).toBe('TED_Talk_Demo.mp4');
    expect(truncateMiddleFilename('  spaced.mp4  ')).toBe('spaced.mp4');
  });

  it('preserves the extension and episode suffix when truncating long names', () => {
    const name = '2026_Conference_Keynote_Opening_Session_EP12.mp4';
    const truncated = truncateMiddleFilename(name, 36);

    expect(truncated.length).toBeLessThanOrEqual(36);
    expect(truncated).toContain('…');
    expect(truncated.endsWith('.mp4')).toBe(true);
    expect(truncated).toContain('EP12');
    expect(truncated.startsWith('2026_Conference')).toBe(true);
    expect(name.startsWith(truncated.split('…')[0])).toBe(true);
  });

  it('never exceeds maxChars and degrades gracefully for tiny budgets', () => {
    const name = 'a_very_long_recording_without_extension_name';
    for (const max of [1, 2, 3, 5, 8, 12, 24]) {
      expect(truncateMiddleFilename(name, max).length).toBeLessThanOrEqual(max);
    }
    expect(truncateMiddleFilename(name, 1)).toBe('…');
  });

  it('handles dotfiles and names where the last dot is not an extension', () => {
    expect(truncateMiddleFilename('.gitignore', 36)).toBe('.gitignore');

    const dotted = 'meeting.notes.for.the.whole.quarter.final.very.long.name.mkv';
    const truncated = truncateMiddleFilename(dotted, 24);
    expect(truncated.length).toBeLessThanOrEqual(24);
    expect(truncated.endsWith('.mkv')).toBe(true);
  });

  it('falls back to a plain ellipsis when the extension alone eats the budget', () => {
    const name = 'report.verylonge';
    const truncated = truncateMiddleFilename(name, 10);
    expect(truncated.length).toBeLessThanOrEqual(10);
    expect(truncated.endsWith('…')).toBe(true);
  });

  it('works together with fileBasename for full media paths', () => {
    const path = '/mock/media/2026_Conference_Keynote_Opening_Session_EP12.mp4';
    const display = truncateMiddleFilename(fileBasename(path), 32);
    expect(display.endsWith('.mp4')).toBe(true);
    expect(display).toContain('EP12');
    expect(display.length).toBeLessThanOrEqual(32);
  });
});

describe('formatQuantizationLabel & shouldShowOfficialTier', () => {
  it('normalizes version-encoded GGML ftypes to readable quantization names', () => {
    expect(formatQuantizationLabel('GGML (ftype 2008)')).toBe('Q5_0');
    expect(formatQuantizationLabel('GGML (ftype 2009)')).toBe('Q5_1');
    expect(formatQuantizationLabel('GGML (ftype 2007)')).toBe('Q8_0');
    expect(formatQuantizationLabel('Q5_0')).toBe('Q5_0');
    expect(formatQuantizationLabel('GGML (ftype 2099)')).toBe('GGML (ftype 2099)');
  });

  it('hides official_tier when it duplicates display_name', () => {
    expect(
      shouldShowOfficialTier({ display_name: 'large-v3-turbo', official_tier: 'large-v3-turbo' }),
    ).toBe(false);
    expect(
      shouldShowOfficialTier({ display_name: 'Large v3 Turbo', official_tier: 'large-v3-turbo' }),
    ).toBe(true);
    expect(shouldShowOfficialTier({ display_name: 'medium', official_tier: 'medium' })).toBe(false);
    expect(shouldShowOfficialTier({ display_name: 'Kotoba', official_tier: null })).toBe(false);
  });
});
