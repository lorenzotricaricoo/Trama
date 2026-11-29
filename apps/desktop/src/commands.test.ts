import { describe, expect, it } from 'vitest';
import libRs from '../src-tauri/src/lib.rs?raw';

/**
 * Commands registered in `generate_handler![…]` that the frontend does not call yet.
 * They are wired in a later release; remove each from here when it is.
 */
const NOT_YET_WIRED = ['cancel_job', 'update_recording_note', 'delete_recording_note'];

/** The names in `generate_handler![…]`, without comments or `module::` paths. */
function registeredCommands(source: string): string[] {
  const start = source.indexOf('generate_handler![');
  if (start < 0) throw new Error('generate_handler! not found in lib.rs');
  const body = source.slice(start + 'generate_handler!['.length, source.indexOf(']', start));
  return body
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/\/\/[^\n]*/g, '')
    .split(',')
    .map((entry) => entry.trim().split('::').pop() ?? '')
    .filter((name) => name !== '');
}

/** The command names the frontend invokes, in non-test source files. */
function invokedCommands(): string[] {
  const files = import.meta.glob('./**/*.{ts,tsx}', {
    query: '?raw',
    import: 'default',
    eager: true,
  }) as Record<string, string>;
  const names = new Set<string>();
  for (const [path, text] of Object.entries(files)) {
    if (/\.test\.tsx?$/.test(path)) continue;
    for (const match of text.matchAll(/\binvoke\s*(?:<[\s\S]*?>)?\s*\(\s*'([a-z0-9_]+)'/g)) {
      names.add(match[1] as string);
    }
  }
  return [...names];
}

describe('Tauri commands', () => {
  const registered = registeredCommands(libRs);
  const invoked = invokedCommands();

  it('finds the commands on both sides', () => {
    expect(registered.length).toBeGreaterThan(50);
    expect(invoked.length).toBeGreaterThan(50);
    expect(registered).toContain('app_settings');
    expect(invoked).toContain('app_settings');
  });

  it('registers every command the frontend invokes', () => {
    expect(invoked.filter((name) => !registered.includes(name))).toEqual([]);
  });

  it('is invoked by the frontend for every registered command', () => {
    const unused = registered.filter((name) => !invoked.includes(name));
    expect(unused.sort()).toEqual([...NOT_YET_WIRED].sort());
  });
});
