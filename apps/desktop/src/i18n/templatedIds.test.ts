import { describe, expect, it } from 'vitest';
import { ACCENTS, THEMES } from '../appearance';
import { CANCELLABLE_KINDS, JOB_KINDS } from '../jobs/useJobs';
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
import {
  BACKUP_REASONS,
  LEAVES_ITEMS,
  MODEL_FACTS,
  MODEL_STATES,
  RETENTIONS,
  START_OVER_BUSY,
  TASKS,
} from '../settings/api';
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
const TEMPLATES: {
  id: (value: string) => string;
  values: readonly string[];
  suffixes?: string[];
}[] = [
  { id: (value) => `settings-theme-${value}`, values: THEMES },
  { id: (value) => `settings-accent-${value}`, values: ACCENTS },
  { id: (value) => `settings-retention-${value}`, values: RETENTIONS, suffixes: ['', '-desc'] },
  { id: (value) => `settings-task-${value}`, values: TASKS, suffixes: ['', '-desc'] },
  { id: (value) => `settings-leaves-${value}`, values: LEAVES_ITEMS, suffixes: ['', '-desc'] },
  { id: (value) => `settings-model-state-${value}`, values: MODEL_STATES },
  {
    id: (value) => `settings-start-over-${value.replace(/_/g, '-')}`,
    values: START_OVER_BUSY,
  },
  {
    id: (value) => `settings-backups-reason-${value.replace(/_/g, '-')}`,
    values: BACKUP_REASONS,
  },
  { id: (value) => `settings-model-fact-${value}`, values: MODEL_FACTS, suffixes: ['', '-desc'] },
  { id: (value) => `curator-welcome-proposed-${value}`, values: CURATOR_TASKS },
  { id: (value) => `curator-welcome-task-${value}`, values: CURATOR_TASKS },
  { id: (value) => `job-${value}`, values: JOB_KINDS },
  { id: (value) => `job-${value}-label`, values: ['cancel', 'retry'] },
  { id: (value) => `activity-task-${value}`, values: CANCELLABLE_KINDS },
  {
    id: (value) => `source-curator-${value}`,
    // `curatorNote` names the other states one by one.
    values: CURATOR_STATES.filter((s) => !['done', 'none', 'stale', 'waitingModel'].includes(s)),
  },
  { id: (value) => `history-field-${value}`, values: HISTORY_FIELD_KEYS },
  { id: (value) => `history-reason-${value}`, values: HISTORY_REASONS },
  { id: (value) => `history-state-${value}`, values: ITEM_STATES },
  { id: (value) => `overview-empty-${value}`, values: OVERVIEW_SUBJECTS },
  { id: (value) => `import-skip-${value}`, values: SKIP_REASONS },
  { id: (value) => `onboarding-${value}-title`, values: STEPS },
  { id: (value) => `onboarding-${value}-desc`, values: STEPS },
  { id: (value) => `onboarding-step-${value}`, values: STEPS },
  { id: (value) => `onboarding-home-${value}`, values: Object.keys(NEED_STEPS) },
];

describe('templated message ids', () => {
  const bundles = SUPPORTED_LOCALES.map((locale) => [locale, createBundle(locale)] as const);

  it.each(bundles)('every expanded id has a message in %s', (_locale, bundle) => {
    const missing: string[] = [];
    for (const { id: idOf, values, suffixes = [''] } of TEMPLATES) {
      expect(values.length, idOf('$')).toBeGreaterThan(0);
      for (const value of values) {
        for (const suffix of suffixes) {
          const id = idOf(value) + suffix;
          if (!bundle.hasMessage(id)) missing.push(id);
        }
      }
    }
    expect(missing).toEqual([]);
  });
});
