import { describe, expect, it, vi } from 'vitest';
import type { MediaProbe } from '@/bindings';
import { probeFilesIsolated } from '@/utils/mediaProbe';

function fakeProbe(path: string): MediaProbe {
  return { path } as unknown as MediaProbe;
}

describe('probeFilesIsolated (UX-11)', () => {
  it('returns the batch result untouched when every file is readable', async () => {
    const probe = vi.fn(async (paths: string[]) => paths.map(fakeProbe));

    const result = await probeFilesIsolated(probe, ['/a.mp4', '/b.mp4']);

    expect(probe).toHaveBeenCalledTimes(1);
    expect(result.failed).toEqual([]);
    expect(result.probes.map((p) => p.path)).toEqual(['/a.mp4', '/b.mp4']);
  });

  it('probes a single path exactly once and keeps its original error', async () => {
    const original = new Error('ffmpeg_missing: binary not found');
    const probe = vi.fn().mockRejectedValueOnce(original);

    const result = await probeFilesIsolated(probe, ['/only.mp4']);

    expect(probe).toHaveBeenCalledTimes(1);
    expect(result.probes).toEqual([]);
    expect(result.failed).toHaveLength(1);
    expect(result.failed[0]).toEqual({ path: '/only.mp4', error: original });
  });

  it('isolates a broken file so valid files still enter the queue and keeps its own error', async () => {
    const brokenError = new Error('no_audio_track');
    const probe = vi.fn(async (paths: string[]) => {
      if (paths.length > 1) {
        throw new Error('probe batch rejected');
      }
      if (paths[0] === '/broken.mp4') {
        throw brokenError;
      }
      return paths.map(fakeProbe);
    });

    const result = await probeFilesIsolated(probe, ['/ok-1.mp4', '/broken.mp4', '/ok-2.mp4']);

    expect(probe).toHaveBeenCalledTimes(4); // 1 batch + 3 isolated retries
    expect(result.probes.map((p) => p.path)).toEqual(['/ok-1.mp4', '/ok-2.mp4']);
    expect(result.failed).toHaveLength(1);
    expect(result.failed[0].path).toBe('/broken.mp4');
    expect(result.failed[0].error).toBe(brokenError);
  });

  it('reports every path as failed when nothing is readable and skips empty input', async () => {
    const probe = vi.fn(async () => {
      throw new Error('locked');
    });

    const result = await probeFilesIsolated(probe, ['/x.mkv', '/y.mkv']);
    expect(result.probes).toEqual([]);
    expect(result.failed.map((f) => f.path)).toEqual(['/x.mkv', '/y.mkv']);

    probe.mockClear();
    const empty = await probeFilesIsolated(probe, []);
    expect(empty).toEqual({ probes: [], failed: [] });
    expect(probe).not.toHaveBeenCalled();
  });
});
