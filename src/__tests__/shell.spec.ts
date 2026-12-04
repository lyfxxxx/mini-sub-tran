import { describe, expect, it } from 'vitest';
import { extractPathFromError, shellQuotePosix } from '@/utils/shell';

describe('shellQuotePosix (permission fix command safety)', () => {
  it('wraps plain paths in single quotes', () => {
    expect(shellQuotePosix('/opt/whisper-cli')).toBe("'/opt/whisper-cli'");
  });

  it('keeps $, backticks and spaces literal by using single quotes', () => {
    expect(shellQuotePosix('/tmp/a $HOME `id` b')).toBe("'/tmp/a $HOME `id` b'");
  });

  it('escapes embedded single quotes so the shell cannot break out', () => {
    expect(shellQuotePosix("/tmp/it's here")).toBe("'/tmp/it'\\''s here'");
  });
});

describe('extractPathFromError', () => {
  it('prefers a quoted path from the error message', () => {
    expect(extractPathFromError('failed to open "/opt/whisper-cli": EACCES')).toBe(
      '/opt/whisper-cli',
    );
  });

  it('falls back to a bare unix path', () => {
    expect(extractPathFromError('EACCES: /usr/local/bin/ffmpeg is not executable')).toBe(
      '/usr/local/bin/ffmpeg',
    );
  });

  it('falls back to a bare windows path', () => {
    const message = String.raw`Access is denied: C:\tools\ffmpeg.exe`;
    expect(extractPathFromError(message)).toBe(String.raw`C:\tools\ffmpeg.exe`);
  });

  it('returns null when no path is present', () => {
    expect(extractPathFromError('permission denied')).toBeNull();
  });
});
