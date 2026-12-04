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
    expect(result.failedPaths).toEqual([]);
    expect(result.probes.map((p) => p.path)).toEqual(['/a.mp4', '/b.mp4']);
  });

  it('isolates a broken file so valid files still enter the queue', async () => {
    const probe = vi.fn(async (paths: string[]) => {
      if (paths.length > 1) {
        throw new Error('probe batch rejected: no audio track');
      }
      if (paths[0] === '/broken.mp4') {
        throw new Error('corrupted_media');
      }
      return paths.map(fakeProbe);
    });

    const result = await probeFilesIsolated(probe, ['/ok-1.mp4', '/broken.mp4', '/ok-2.mp4']);

    expect(probe).toHaveBeenCalledTimes(4); // 1 batch + 3 isolated retries
    expect(result.probes.map((p) => p.path)).toEqual(['/ok-1.mp4', '/ok-2.mp4']);
    expect(result.failedPaths).toEqual(['/broken.mp4']);
  });

  it('reports every path as failed when nothing is readable and skips empty input', async () => {
    const probe = vi.fn(async () => {
      throw new Error('locked');
    });

    const result = await probeFilesIsolated(probe, ['/x.mkv']);
    expect(result.probes).toEqual([]);
    expect(result.failedPaths).toEqual(['/x.mkv']);

    probe.mockClear();
    const empty = await probeFilesIsolated(probe, []);
    expect(empty).toEqual({ probes: [], failedPaths: [] });
    expect(probe).not.toHaveBeenCalled();
  });
});
