const REDACTIONS: Array<{ pattern: RegExp; replacement: string }> = [
  // OpenAI / DeepSeek style keys
  { pattern: /sk-[A-Za-z0-9_-]{8,}/g, replacement: 'sk-***' },
  // Groq keys
  { pattern: /gsk_[A-Za-z0-9_-]{8,}/g, replacement: 'gsk_***' },
  // Google API keys
  { pattern: /AIza[0-9A-Za-z_-]{10,}/g, replacement: 'AIza***' },
  // Bearer / basic authorization headers
  { pattern: /(Bearer\s+)[A-Za-z0-9._~+/-]+=*/gi, replacement: '$1***' },
  { pattern: /(Basic\s+)[A-Za-z0-9+/=]{6,}/gi, replacement: '$1***' },
  // api_key=..., access_token=..., authorization=...
  {
    pattern: /((?:api[_-]?key|access[_-]?token|authorization|token)=)[^&\s"'`]+/gi,
    replacement: '$1***',
  },
  // Credentials embedded in URLs: https://user:pass@host
  {
    pattern: /(\b[a-z][a-z0-9+.-]*:\/\/)[^/\s:@]+:[^/\s@]+@/gi,
    replacement: '$1***:***@',
  },
];

/**
 * Masks credentials in free-form text before it reaches an error banner or log line.
 * The Rust side already sanitizes `CoreError` payloads; this guards plain JS `Error`s,
 * strings and third-party messages that never pass through the core error type.
 */
export function redactSecrets(text: string): string {
  let output = text;
  for (const { pattern, replacement } of REDACTIONS) {
    output = output.replace(pattern, replacement);
  }
  return output;
}

/** Converts an arbitrary thrown value into a readable, redacted detail string. */
export function errorDetailText(error: unknown): string {
  if (error instanceof Error) {
    return redactSecrets(error.message || error.name);
  }
  if (typeof error === 'string') {
    return redactSecrets(error);
  }
  if (error && typeof error === 'object') {
    try {
      return redactSecrets(JSON.stringify(error));
    } catch {
      return redactSecrets(String(error));
    }
  }
  return redactSecrets(String(error));
}
