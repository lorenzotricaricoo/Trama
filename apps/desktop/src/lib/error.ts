import type { CommandError } from '../bindings';

/**
 * A rejected command or event as a stable error code, or `internal` when it isn't one.
 *
 * The core rejects with a short code (`[a-z0-9_]+`); anything else — a free-form string
 * (which should not be shown as such), an `Error` or a missing value — is not a code and
 * becomes `internal`, reported to the log. The codes are the generated union
 * (`CommandError`, see `src-tauri/src/bindings.rs`), so a comparison with a code the shell
 * never sends does not compile.
 */
export function errorCode(error: unknown): CommandError {
  if (typeof error === 'string' && /^[a-z0-9_]+$/.test(error)) return error as CommandError;
  console.error('Settings command failed', error);
  return 'internal';
}
