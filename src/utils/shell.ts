/**
 * Quotes a path for POSIX shells using single quotes, escaping embedded `'` as `'\''`.
 * Double quotes are unsafe here: `$`, backticks and `\` would still be expanded by the shell.
 */
export function shellQuotePosix(value: string): string {
  return `'${value.split("'").join("'\\''")}'`;
}

/**
 * Extracts a filesystem path from an error message when the caller cannot supply one
 * (e.g. a backend error that only mentions the offending executable).
 */
export function extractPathFromError(message: string): string | null {
  const quoted = message.match(/["'`]([^"'`\s]+)["'`]/);
  if (quoted?.[1] && /[\\/]/.test(quoted[1])) {
    return quoted[1];
  }
  const absolute = message.match(/(\/[^\s,;:]+|[A-Za-z]:\\[^\s,;:]+)/);
  return absolute?.[1] ?? null;
}
