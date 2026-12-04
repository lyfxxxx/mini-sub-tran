import type { MediaProbe } from '@/bindings';

export interface IsolatedProbeResult {
  probes: MediaProbe[];
  failedPaths: string[];
}

/**
 * Probes a batch of media paths without letting one unreadable file block the rest.
 *
 * The batch call is attempted first because it is the fastest path; when it throws, each
 * path is retried individually so the offending files can be reported by name while every
 * valid file still enters the task queue.
 */
export async function probeFilesIsolated(
  probe: (paths: string[]) => Promise<MediaProbe[]>,
  paths: string[],
): Promise<IsolatedProbeResult> {
  if (paths.length === 0) {
    return { probes: [], failedPaths: [] };
  }

  try {
    return { probes: await probe(paths), failedPaths: [] };
  } catch {
    // Fall through to per-file probing for isolation.
  }

  const results = await Promise.allSettled(paths.map((path) => probe([path])));
  const probes: MediaProbe[] = [];
  const failedPaths: string[] = [];

  results.forEach((result, index) => {
    if (result.status === 'fulfilled') {
      probes.push(...result.value);
    } else {
      failedPaths.push(paths[index]);
    }
  });

  return { probes, failedPaths };
}
