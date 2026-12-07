import { describe, expect, it } from 'vitest';
import { createBundle, SUPPORTED_LOCALES } from '../i18n/catalogs';
import { describeFailure, FIX_LABELS, fixSection, type FailedWork } from './failures';

describe('describeFailure (#353)', () => {
  it.each([
    ['no_model_for_task', 'failure-summary-no-model', 'providers'],
    ['missing_key', 'failure-summary-provider', 'providers'],
    ['auth_failed', 'failure-summary-provider', 'providers'],
    ['key_required_for_new_url', 'failure-summary-provider', 'providers'],
    ['limits_unknown', 'failure-summary-provider', 'providers'],
    ['price_missing', 'failure-summary-provider', 'providers'],
    ['not_found', 'failure-summary-provider', 'providers'],
    ['budget_exceeded', 'failure-summary-budget', 'budget'],
    // The transcription model is not one a summary uses.
    ['model_missing', 'meeting-summary-failed', 'retry'],
    ['network', 'meeting-summary-failed', 'retry'],
    ['interrupted', 'meeting-summary-failed', 'retry'],
    ['something_new', 'meeting-summary-failed', 'retry'],
    [null, 'meeting-summary-failed', 'retry'],
  ])('names a summary that failed with %s', (code, message, fix) => {
    expect(describeFailure('summary', code)).toEqual({ message, fix });
  });

  it.each([
    ['no_model_for_task', 'failure-curator-no-model', 'providers'],
    ['auth_failed', 'failure-curator-provider', 'providers'],
    ['budget_exceeded', 'failure-curator-budget', 'budget'],
    ['schema_mismatch', 'source-curator-failed', 'retry'],
    [null, 'source-curator-failed', 'retry'],
  ])("names the curator's reading that failed with %s", (code, message, fix) => {
    expect(describeFailure('curator', code)).toEqual({ message, fix });
  });

  it.each([
    ['model_missing', 'meeting-error-model-missing', 'transcription-model'],
    ['model_corrupt', 'meeting-error-model-missing', 'transcription-model'],
    ['audio_missing', 'meeting-error-audio-missing', 'retry'],
    // Provider codes are for language models, not the transcription.
    ['no_model_for_task', 'meeting-error-generic', 'retry'],
    ['something_new', 'meeting-error-generic', 'retry'],
  ])('names a transcription that failed with %s', (code, message, fix) => {
    expect(describeFailure('transcription', code)).toEqual({ message, fix });
  });

  it('opens the section of Settings that fixes it', () => {
    expect(fixSection('providers')).toBe('providers');
    expect(fixSection('budget')).toBe('providers');
    expect(fixSection('transcription-model')).toBe('transcription');
    expect(fixSection('retry')).toBeNull();
  });

  it.each(SUPPORTED_LOCALES)('has every message and label in %s', (locale) => {
    const bundle = createBundle(locale);
    const works: FailedWork[] = ['summary', 'curator', 'transcription'];
    const codes = [null, 'no_model_for_task', 'auth_failed', 'budget_exceeded', 'model_missing'];
    const ids = [
      ...works.flatMap((work) => codes.map((code) => describeFailure(work, code).message)),
      ...Object.values(FIX_LABELS),
      'failure-code',
    ];
    expect(ids.filter((id) => !bundle.hasMessage(id))).toEqual([]);
  });
});
