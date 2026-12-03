import { invoke } from '@tauri-apps/api/core';
import type { Person } from '../knowledge/api';

/**
 * The user's profile and the phase 2 welcome (see `src-tauri/src/profile.rs`). Every
 * failure rejects with an error code to translate.
 */

/** What the user says about themselves: the person with `isMe`. */
export interface Profile {
  name: string;
  role: string;
  /** A short name, a nickname or another spelling. */
  aliases: string[];
}

export const EMPTY_PROFILE: Profile = { name: '', role: '', aliases: [] };

export function profileOf(person: Person): Profile {
  return { name: person.name, role: person.role, aliases: person.aliases };
}

/**
 * The profile as the form shows it once saved, and compares it: names on one line, no
 * blank or repeated other names. Only for the form: what is stored is cleaned by the core
 * (`trama_core::knowledge::edits::update_profile`), which also caps the lengths.
 */
export function cleanProfile(profile: Profile): Profile {
  const line = (text: string) => text.split(/\s+/).filter(Boolean).join(' ');
  const name = line(profile.name);
  const seen = new Set([name.toLowerCase()]);
  const aliases: string[] = [];
  for (const alias of profile.aliases.map(line)) {
    if (alias === '' || seen.has(alias.toLowerCase())) continue;
    seen.add(alias.toLowerCase());
    aliases.push(alias);
  }
  return { name, role: line(profile.role), aliases };
}

/** Whether two profiles save the same values (other names in any order). */
export function sameProfile(a: Profile, b: Profile): boolean {
  const x = cleanProfile(a);
  const y = cleanProfile(b);
  const sorted = (list: string[]) =>
    [...list].map((alias) => alias.toLowerCase()).sort((p, q) => p.localeCompare(q));
  return (
    x.name === y.name &&
    x.role === y.role &&
    JSON.stringify(sorted(x.aliases)) === JSON.stringify(sorted(y.aliases))
  );
}

export interface CuratorWelcome {
  /** A library upgraded from 0.1.0 that has not answered the welcome yet. */
  needed: boolean;
}

export const profileApi = {
  get: () => invoke<Person>('get_profile'),
  /**
   * Saves the profile as typed; the core cleans it. Resolves with the change to undo, or
   * `null` when nothing changed.
   */
  update: ({ name, role, aliases }: Profile) =>
    invoke<string | null>('update_profile_details', { name, role, aliases }),
  welcome: () => invoke<CuratorWelcome>('curator_welcome_state'),
  /** The welcome was answered or skipped: not shown again; the backlog may start. */
  finishWelcome: () => invoke<void>('finish_curator_welcome'),
};
