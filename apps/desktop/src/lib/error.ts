/**
 * A rejected command or event as a stable error code, or `internal` when it isn't one.
 *
 * The core rejects with a short code (`[a-z0-9_]+`); anything else — a free-form string
 * (which should not be shown as such), an `Error` or a missing value — is not a code and
 * becomes `internal`, reported to the log.
 */
export function errorCode(error: unknown): string {
  if (typeof error === 'string' && /^[a-z0-9_]+$/.test(error)) return error;
  console.error('Settings command failed', error);
  return 'internal';
}
