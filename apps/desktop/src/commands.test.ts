import { describe, expect, it } from 'vitest';
import { commands } from './bindings';

/**
 * Commands of the shell that the frontend does not call yet. They are wired in a later
 * release; remove each from here when it is.
 */
const NOT_YET_WIRED: string[] = [
  // The toggle "Let agents read this library" in Settings (#285).
  'setAgentsReadLibrary',
];

/**
 * The commands the frontend calls, in non-test source files. A command can only be called
 * through its generated wrapper (`src/bindings.ts`), which comes from the same list the
 * shell registers (`commands!` in `src-tauri/src/lib.rs`): a call to a command that is not
 * registered does not compile. What is left to check is the other way round.
 */
function calledCommands(): string[] {
  const files = import.meta.glob('./**/*.{ts,tsx}', {
    query: '?raw',
    import: 'default',
    eager: true,
  }) as Record<string, string>;
  const names = new Set<string>();
  for (const [path, text] of Object.entries(files)) {
    if (/\.test\.tsx?$/.test(path) || path === './bindings.ts') continue;
    for (const match of text.matchAll(/\bcommands\s*\.\s*([A-Za-z0-9]+)\b/g)) {
      names.add(match[1] as string);
    }
  }
  return [...names];
}

describe('Tauri commands', () => {
  const generated = Object.keys(commands);
  const called = calledCommands();

  it('finds the commands on both sides', () => {
    expect(generated.length).toBeGreaterThan(50);
    expect(called.length).toBeGreaterThan(50);
    expect(generated).toContain('appSettings');
    expect(called).toContain('appSettings');
  });

  it('is called by the frontend for every registered command', () => {
    const unused = generated.filter((name) => !called.includes(name));
    expect(unused.sort()).toEqual([...NOT_YET_WIRED].sort());
  });
});
