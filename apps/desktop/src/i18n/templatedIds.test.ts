import { describe, expect, it } from 'vitest';
import { ACCENTS, THEMES } from '../appearance';
import { JOB_KINDS } from '../jobs/useJobs';
import {
  CURATOR_STATES,
  HISTORY_FIELD_KEYS,
  HISTORY_REASONS,
  ITEM_STATES,
  OVERVIEW_SUBJECTS,
} from '../knowledge/api';
import { REASONS as SKIP_REASONS } from '../notes/importNotes';
import { NEED_STEPS } from '../onboarding/SetupTile';
import { STEPS } from '../onboarding/steps';
import { CURATOR_TASKS } from '../profile/CuratorWelcome';
import { LEAVES_ITEMS, MODEL_FACTS, MODEL_STATES, RETENTIONS, TASKS } from '../settings/api';
import { createBundle, SUPPORTED_LOCALES } from './catalogs';

/**
 * Message ids the interface builds with a template literal (`t(`job-${kind}`)`) cannot be
 * found by reading the catalogs: this expands each template with the values of the union
 * it is built from and checks the id exists in every language.
 *
 * Not covered here: the settings error, notice and warning codes (`settings-error-<code>`,
 * ...), which come from Rust as strings and are listed in `SettingsScreen.test.tsx`, and
 * ids whose values live in a local array of a component next to its icons
 * (`onboarding-welcome-*`, `onboarding-menubar-*`, `onboarding-check-*`,
 * `curator-welcome-point-*`).
 */
const TEMPLATES: { template: string; values: readonly string[]; suffixes?: string[] }[] = [
  { template: 'settings-theme-$', values: THEMES },
  { template: 'settings-accent-$', values: ACCENTS },
  { template: 'settings-retention-$', values: RETENTIONS, suffixes: ['', '-desc'] },
  { template: 'settings-task-$', values: TASKS, suffixes: ['', '-desc'] },
  { template: 'settings-leaves-$', values: LEAVES_ITEMS, suffixes: ['', '-desc'] },
  { template: 'settings-model-state-$', values: MODEL_STATES },
  { template: 'settings-model-fact-$', values: MODEL_FACTS, suffixes: ['', '-desc'] },
  { template: 'curator-welcome-proposed-$', values: CURATOR_TASKS },
  { template: 'curator-welcome-task-$', values: CURATOR_TASKS },
  { template: 'job-$', values: JOB_KINDS },
  {
    template: 'source-curator-$',
    // `curatorNote` names the other states one by one.
    values: CURATOR_STATES.filter((s) => !['done', 'none', 'stale', 'waitingModel'].includes(s)),
  },
  { template: 'history-field-$', values: HISTORY_FIELD_KEYS },
  { template: 'history-reason-$', values: HISTORY_REASONS },
  { template: 'history-state-$', values: ITEM_STATES },
  { template: 'overview-empty-$', values: OVERVIEW_SUBJECTS },
  { template: 'import-skip-$', values: SKIP_REASONS },
  { template: 'onboarding-$-title', values: STEPS },
  { template: 'onboarding-$-desc', values: STEPS },
  { template: 'onboarding-step-$', values: STEPS },
  { template: 'onboarding-home-$', values: Object.keys(NEED_STEPS) },
];

describe('templated message ids', () => {
  const bundles = SUPPORTED_LOCALES.map((locale) => [locale, createBundle(locale)] as const);

  it.each(bundles)('every expanded id has a message in %s', (_locale, bundle) => {
    const missing: string[] = [];
    for (const { template, values, suffixes = [''] } of TEMPLATES) {
      expect(values.length, template).toBeGreaterThan(0);
      for (const value of values) {
        for (const suffix of suffixes) {
          const id = template.replace('$', value) + suffix;
          if (!bundle.hasMessage(id)) missing.push(id);
        }
      }
    }
    expect(missing).toEqual([]);
  });
});
