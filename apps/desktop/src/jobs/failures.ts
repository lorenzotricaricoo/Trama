import { meetingErrorMessage } from '../meetings/errors';
import type { SettingsSection } from '../shell/navigation';

/**
 * What the user can do about a failure (#353): try again, or fix it in Settings first —
 * choose a model or check the provider, download the transcription model, raise the budget.
 */
export type FailureFix = 'retry' | 'providers' | 'transcription-model' | 'budget';

/** The work that failed, which names it in the message. */
export type FailedWork = 'summary' | 'curator' | 'transcription';

/** A failure as the interface shows it: the message id and the button that fixes it. */
export interface Failure {
  message: string;
  fix: FailureFix;
}

/** Codes from the core (jobs, providers, transcription) fixed somewhere other than *Try again*. */
const FIXES: Readonly<Record<string, FailureFix>> = {
  // `JOB_ERROR_NO_MODEL` and the provider codes (`providers/error.rs`) the user fixes in
  // Providers and models: a model, its key, its address, its context size, its price.
  no_model_for_task: 'providers',
  missing_key: 'providers',
  auth_failed: 'providers',
  key_required_for_new_url: 'providers',
  limits_unknown: 'providers',
  price_missing: 'providers',
  not_found: 'providers',
  // `JOB_ERROR_BUDGET_EXCEEDED`: the monthly budget, also in Providers and models.
  budget_exceeded: 'budget',
  // The transcription model (`transcription/mod.rs`), downloaded in Transcription.
  model_missing: 'transcription-model',
  model_corrupt: 'transcription-model',
};

/** The messages of a summary and of the curator's reading, by what fixes them. */
const MESSAGES: Record<
  Exclude<FailedWork, 'transcription'>,
  Record<Exclude<FailureFix, 'transcription-model'>, string>
> = {
  summary: {
    retry: 'meeting-summary-failed',
    providers: 'failure-summary-provider',
    budget: 'failure-summary-budget',
  },
  curator: {
    retry: 'source-curator-failed',
    providers: 'failure-curator-provider',
    budget: 'failure-curator-budget',
  },
};

/** Without a model the message says so, rather than blaming the provider. */
const NO_MODEL: Record<Exclude<FailedWork, 'transcription'>, string> = {
  summary: 'failure-summary-no-model',
  curator: 'failure-curator-no-model',
};

/** The label of the button of each fix. */
export const FIX_LABELS: Record<FailureFix, string> = {
  retry: 'job-retry-label',
  providers: 'failure-fix-providers',
  'transcription-model': 'failure-fix-transcription-model',
  budget: 'failure-fix-budget',
};

/** The section of Settings that fixes it; none for *Try again*. */
export function fixSection(fix: FailureFix): SettingsSection | null {
  switch (fix) {
    case 'providers':
    case 'budget':
      return 'providers';
    case 'transcription-model':
      return 'transcription';
    case 'retry':
      return null;
  }
}

/**
 * Why `work` failed with `code`, and what to do. An unknown code (or none) says that it
 * failed and offers *Try again*. `retryable`: a meeting that failed can be transcribed
 * again (see `meetingErrorMessage`).
 */
export function describeFailure(work: FailedWork, code: string | null, retryable = true): Failure {
  const known = code === null ? undefined : FIXES[code];
  if (work === 'transcription') {
    // A transcription needs only its model; the provider codes are for language models.
    const fix = known === 'transcription-model' ? known : 'retry';
    return { message: meetingErrorMessage(code, retryable), fix };
  }
  const fix = known === undefined || known === 'transcription-model' ? 'retry' : known;
  if (code === 'no_model_for_task') return { message: NO_MODEL[work], fix };
  return { message: MESSAGES[work][fix], fix };
}
