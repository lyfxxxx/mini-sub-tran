import type { SubtitleCue } from '@/bindings';

export interface TimelineIssueMarker {
  cueId: number;
  startMs: number;
  severity: 'danger' | 'warning';
}

export interface TimelineJumpMatch {
  index: number;
  cue: SubtitleCue;
  ms: number;
}

/**
 * Resolves effective timeline duration in ms from media probe or subtitle cues without decoding audio.
 */
export function effectiveTimelineDurationMs(
  cues: SubtitleCue[],
  totalDurationMs?: number | null,
): number {
  if (typeof totalDurationMs === 'number' && Number.isFinite(totalDurationMs) && totalDurationMs > 0) {
    return Math.round(totalDurationMs);
  }
  let maxMs = 0;
  for (const cue of cues) {
    if (Number.isFinite(cue.end_ms) && cue.end_ms > maxMs) {
      maxMs = cue.end_ms;
    } else if (Number.isFinite(cue.start_ms) && cue.start_ms > maxMs) {
      maxMs = cue.start_ms;
    }
  }
  return Math.max(1, Math.round(maxMs));
}

/**
 * O(log N) binary search mapping a timeline position (ms) to the best matching cue index.
 */
export function findCueIndexByTimeMs(cues: SubtitleCue[], targetMs: number): number {
  if (cues.length === 0) {
    return -1;
  }
  const safeMs = Number.isFinite(targetMs) ? targetMs : 0;
  if (safeMs <= cues[0].start_ms) {
    return 0;
  }
  const lastIdx = cues.length - 1;
  if (safeMs >= cues[lastIdx].start_ms) {
    return lastIdx;
  }

  let lo = 0;
  let hi = lastIdx;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (cues[mid].start_ms <= safeMs) {
      lo = mid;
    } else {
      hi = mid - 1;
    }
  }

  if (safeMs <= cues[lo].end_ms || lo >= lastIdx) {
    return lo;
  }
  const distPrev = Math.abs(safeMs - cues[lo].end_ms);
  const distNext = Math.abs(cues[lo + 1].start_ms - safeMs);
  return distNext < distPrev ? lo + 1 : lo;
}

/**
 * Formats milliseconds as zero-padded `HH:MM:SS` for timeline indicators and tooltips.
 */
export function formatTimelineHms(ms: number): string {
  const safeMs = Number.isFinite(ms) && ms > 0 ? ms : 0;
  const totalSeconds = Math.floor(safeMs / 1000);
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  return `${String(hours).padStart(2, '0')}:${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}`;
}

/**
 * Parses quick-jump expressions (`#id`, `MM:SS`, `HH:MM:SS`, `750`, `750s`) into a cue target.
 */
export function parseTimelineJumpQuery(
  raw: string,
  cues: SubtitleCue[],
): TimelineJumpMatch | null {
  const trimmed = raw.trim();
  if (!trimmed || cues.length === 0) {
    return null;
  }

  const idMatch = /^#\s*(\d+)$/.exec(trimmed);
  if (idMatch) {
    const targetId = Number.parseInt(idMatch[1], 10);
    const index = cues.findIndex((cue) => cue.id === targetId);
    if (index < 0) {
      return null;
    }
    const cue = cues[index];
    return { index, cue, ms: cue.start_ms };
  }

  const hmsMatch = /^(\d{1,2}):(\d{1,2})(?::(\d{1,2}))?(?:[.,](\d{1,3}))?$/.exec(trimmed);
  if (hmsMatch) {
    const p1 = Number.parseInt(hmsMatch[1], 10);
    const p2 = Number.parseInt(hmsMatch[2], 10);
    const p3 = hmsMatch[3] !== undefined ? Number.parseInt(hmsMatch[3], 10) : null;
    const msPart = hmsMatch[4] ? Number.parseInt(hmsMatch[4].padEnd(3, '0'), 10) : 0;

    let totalSeconds = 0;
    if (p3 !== null) {
      if (p2 >= 60 || p3 >= 60) {
        return null;
      }
      totalSeconds = p1 * 3600 + p2 * 60 + p3;
    } else {
      if (p2 >= 60) {
        return null;
      }
      totalSeconds = p1 * 60 + p2;
    }
    const ms = totalSeconds * 1000 + msPart;
    const index = findCueIndexByTimeMs(cues, ms);
    return index >= 0 ? { index, cue: cues[index], ms } : null;
  }

  const secMatch = /^(\d+(?:\.\d+)?)\s*s?$/i.exec(trimmed);
  if (secMatch) {
    const seconds = Number.parseFloat(secMatch[1]);
    if (!Number.isFinite(seconds) || seconds < 0) {
      return null;
    }
    const ms = Math.round(seconds * 1000);
    const index = findCueIndexByTimeMs(cues, ms);
    return index >= 0 ? { index, cue: cues[index], ms } : null;
  }

  return null;
}

/**
 * Downsamples cues into normalized density bars `[0.08..1.0]` for lightweight timeline display.
 */
export function computeDensityBuckets(
  cues: SubtitleCue[],
  totalDurationMs: number,
  bucketCount: number,
): number[] {
  const count = Math.max(8, Math.round(bucketCount));
  const duration = Math.max(1, totalDurationMs);
  const rawCounts = new Array<number>(count).fill(0);

  for (const cue of cues) {
    const startRatio = Math.max(0, Math.min(1, cue.start_ms / duration));
    const endRatio = Math.max(startRatio, Math.min(1, Math.max(cue.end_ms, cue.start_ms) / duration));
    const startIdx = Math.min(count - 1, Math.floor(startRatio * count));
    const endIdx = Math.min(count - 1, Math.floor(endRatio * (count - 0.0001)));
    for (let i = startIdx; i <= endIdx; i += 1) {
      rawCounts[i] += 1;
    }
  }

  let peak = 0;
  for (const val of rawCounts) {
    if (val > peak) {
      peak = val;
    }
  }
  if (peak <= 0) {
    return rawCounts.map(() => 0.08);
  }
  return rawCounts.map((val) => {
    if (val <= 0) {
      return 0.08;
    }
    return Math.max(0.2, Math.min(1, val / peak));
  });
}

/**
 * Buckets semantic issue markers across at most `maxBuckets` slots so large timelines stay light.
 */
export function clusterIssueMarkers(
  markers: TimelineIssueMarker[],
  totalDurationMs: number,
  maxBuckets = 120,
): Array<TimelineIssueMarker & { leftPercent: number }> {
  if (markers.length === 0) {
    return [];
  }
  const duration = Math.max(1, totalDurationMs);
  const slots = new Map<number, TimelineIssueMarker & { leftPercent: number }>();
  const buckets = Math.max(16, maxBuckets);

  for (const marker of markers) {
    const ratio = Math.max(0, Math.min(1, marker.startMs / duration));
    const bucket = Math.min(buckets - 1, Math.floor(ratio * buckets));
    const leftPercent = Number((ratio * 100).toFixed(3));
    const existing = slots.get(bucket);
    if (!existing) {
      slots.set(bucket, { ...marker, leftPercent });
    } else if (existing.severity !== 'danger' && marker.severity === 'danger') {
      slots.set(bucket, { ...marker, leftPercent });
    }
  }

  return Array.from(slots.values());
}
