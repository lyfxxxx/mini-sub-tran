import { describe, expect, it } from 'vitest';
import { errorDetailText, redactSecrets } from '@/utils/redact';

describe('redactSecrets', () => {
  it('masks well-known provider key formats', () => {
    const text = redactSecrets('sk-abcdef123456 gsk_xyz987654321 AIzaSyA1234567890abcdef');
    expect(text).not.toContain('sk-abcdef123456');
    expect(text).not.toContain('gsk_xyz987654321');
    expect(text).not.toContain('AIzaSyA1234567890abcdef');
    expect(text).toContain('sk-***');
    expect(text).toContain('gsk_***');
    expect(text).toContain('AIza***');
  });

  it('masks bearer tokens and query credentials but keeps the surrounding text', () => {
    const text = redactSecrets('request failed (Authorization: Bearer eyJhbGciOi.payload) api_key=abc123');
    expect(text).not.toContain('eyJhbGciOi.payload');
    expect(text).not.toContain('abc123');
    expect(text).toContain('request failed');
  });

  it('masks credentials embedded in URLs', () => {
    const text = redactSecrets('proxy http://alice:s3cret@127.0.0.1:7890 refused');
    expect(text).not.toContain('s3cret');
    expect(text).toContain('127.0.0.1:7890');
  });

  it('leaves harmless text untouched', () => {
    const text = 'storage: disk full (C:)';
    expect(redactSecrets(text)).toBe(text);
  });
});

describe('errorDetailText', () => {
  it('prefers Error.message and redacts it', () => {
    expect(errorDetailText(new Error('bad key sk-live-000011112222'))).toBe('bad key sk-***');
  });

  it('stringifies plain objects instead of yielding [object Object]', () => {
    expect(errorDetailText({ message: 'boom' })).toContain('"message":"boom"');
  });

  it('handles primitives', () => {
    expect(errorDetailText('plain string')).toBe('plain string');
    expect(errorDetailText(42)).toBe('42');
  });
});
