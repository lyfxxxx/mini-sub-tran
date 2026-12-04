import type { MediaProbe } from '@/bindings';

export interface ProbeFailure {
  path: string;
  error: unknown;
}

export interface IsolatedProbeResult {
  probes: MediaProbe[];
  failed: ProbeFailure[];
}

/**
 * Probes a batch of media paths without letting one unreadable file block the rest.
 *
 * The batch call is attempted first because it is the fastest path. If it throws, every path is
 * retried individually so the offending files keep their **original** error (CoreClientError with
 * `error_code`, so the banner still offers the "Models & Engines" shortcut). A single path is
 * never probed twice.
 */
export async function probeFilesIsolated(
  probe: (paths: string[]) => Promise<MediaProbe[]>,
  paths: string[],
): Promise<IsolatedProbeResult> {
  if (paths.length === 0) {
    return { probes: [], failed: [] };
  }

  if (paths.length === 1) {
    try {
      return { probes: await probe(paths), failed: [] };
    } catch (error) {
      return { probes: [], failed: [{ path: paths[0], error }] };
    }
  }

  try {
    return { probes: await probe(paths), failed: [] };
  } catch {
    // Fall through to per-file probing for isolation.
  }

  const results = await Promise.allSettled(paths.map((path) => probe([path])));
  const probes: MediaProbe[] = [];
  const failed: ProbeFailure[] = [];

  results.forEach((result, index) => {
    if (result.status === 'fulfilled') {
      probes.push(...result.value);
    } else {
      failed.push({ path: paths[index], error: result.reason });
    }
  });

  return { probes, failed };
}
