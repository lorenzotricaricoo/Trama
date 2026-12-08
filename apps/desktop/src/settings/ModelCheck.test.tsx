import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { commands, emit, fakeCore, type CoreState } from '../test/core';
import type { ModelCheckPayload, Task } from './api';
import { ModelCheck } from './ModelCheck';
import { resetModelChecks } from './modelCheckStore';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

const MODEL = 'cheap-model';
const KEY = `provider-1\n${MODEL}`;

/** A check that found everything, at the first format. */
const good: ModelCheckPayload = {
  task: 'extraction',
  modelId: MODEL,
  verdict: 'good',
  reasons: [],
  steps: [
    { step: 'assignment', calls: 3, replies: 3, failedCalls: 0, format: 'json_schema' },
    { step: 'extraction', calls: 3, replies: 3, failedCalls: 0, format: 'json_schema' },
    { step: 'filter', calls: 3, replies: 3, failedCalls: 0, format: 'json_schema' },
    { step: 'linking', calls: 1, replies: 1, failedCalls: 0, format: 'json_schema' },
  ],
  quotes: { found: 14, of: 14 },
  citations: null,
  facts: { found: 23, of: 23 },
  confidences: {
    items: 10,
    minPercent: 90,
    medianPercent: 95,
    maxPercent: 95,
    confident: 10,
    thresholdPercent: 90,
  },
  requests: 10,
  inputTokens: 4000,
  outputTokens: 800,
  costMicros: 8000,
  elapsedMs: 12_400,
};

/** Answers the commands of a check; `check` settles the check itself. */
function core(check: () => Promise<unknown>) {
  return fakeCore<CoreState>({ calls: [] }, (cmd) => {
    switch (cmd) {
      case 'model_check_estimate':
        return Promise.resolve({
          requests: 10,
          inputTokens: 14_000,
          outputTokens: 5_700,
          costMicros: 42_000,
        });
      case 'check_model':
        return check();
      case 'cancel_model_check':
        return Promise.resolve(null);
      default:
        return Promise.reject(new Error(`unexpected command ${cmd}`));
    }
  });
}

function renderCheck(task: Task = 'extraction', modelKey = KEY) {
  const user = userEvent.setup();
  const view = render(
    <I18nProvider locale="en">
      <ModelCheck task={task} modelKey={modelKey} modelId={MODEL} currency="USD" />
    </I18nProvider>,
  );
  return { user, ...view };
}

/** Opens the check and confirms it. */
async function runCheck(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole('button', { name: 'Check this model' }));
  await user.click(await screen.findByRole('button', { name: 'Start the check' }));
}

afterEach(() => {
  cleanup();
  resetModelChecks();
});

describe('ModelCheck', () => {
  it('says what it sends and costs, shows the step, then the verdict and the detail', async () => {
    let finish: (result: ModelCheckPayload) => void = () => {};
    const state = core(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    const { user } = renderCheck();

    await user.click(screen.getByRole('button', { name: 'Check this model' }));
    expect(
      await screen.findByText(
        'The check calls cheap-model about 10 times with 3 short invented texts through the real steps of this task: about 19,700 tokens, about $0.042. It counts against the monthly budget.',
      ),
    ).toBeVisible();
    // Nothing is sent before the user confirms.
    expect(commands('check_model')).toHaveLength(0);
    await user.click(screen.getByRole('button', { name: 'Start the check' }));
    expect(await screen.findByText('Starting the check…')).toBeVisible();
    expect(commands('check_model')[0]?.args).toEqual({ task: 'extraction' });

    emit('model_check', { task: 'extraction', step: 'filter', source: 2, sources: 3 });
    expect(screen.getByText('Checking: filter, text 2 of 3…')).toBeVisible();
    // The step of another task's check is not this one's.
    emit('model_check', { task: 'summary', step: 'summary', source: 1, sources: 1 });
    expect(screen.getByText('Checking: filter, text 2 of 3…')).toBeVisible();

    finish(good);
    expect(await screen.findByText('Good for this task')).toBeVisible();
    expect(
      screen.getByText(
        'Format: json_schema · Quotes found: 14 of 14 · Facts found: 23 of 23 · Confidence 90–95%, median 95%: 10 of 10 at 90% or more · 12 s, 10 calls, 4,800 tokens · $0.008',
      ),
    ).toBeVisible();
    expect(screen.getByRole('button', { name: 'Check again' })).toBeVisible();
    expect(state.calls.map((c) => c.cmd)).toEqual(['model_check_estimate', 'check_model']);
  });

  it('can be put off, and says when the model has no price', async () => {
    fakeCore<CoreState>({ calls: [] }, (cmd) =>
      cmd === 'model_check_estimate'
        ? Promise.resolve({ requests: 1, inputTokens: 900, outputTokens: 400, costMicros: null })
        : Promise.reject(new Error(cmd)),
    );
    const { user } = renderCheck('summary');
    await user.click(screen.getByRole('button', { name: 'Check this model' }));
    expect(
      await screen.findByText(
        'The check calls cheap-model once with a short invented text through the real steps of this task: about 1,300 tokens. The model has no price, so its cost is not known.',
      ),
    ).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Not now' }));
    expect(screen.getByRole('button', { name: 'Check this model' })).toBeVisible();
    expect(commands('check_model')).toHaveLength(0);
  });

  it('gives the reasons of a model usable with a warning', async () => {
    core(() =>
      Promise.resolve({
        ...good,
        verdict: 'warning',
        reasons: [
          {
            code: 'fallback_format',
            step: null,
            format: 'json_object',
            count: null,
            thresholdPercent: null,
          },
          {
            code: 'facts_missed',
            step: null,
            format: null,
            count: { found: 21, of: 23 },
            thresholdPercent: null,
          },
          {
            code: 'nothing_confident',
            step: null,
            format: null,
            count: null,
            thresholdPercent: 90,
          },
        ],
      } satisfies ModelCheckPayload),
    );
    const { user } = renderCheck();
    await runCheck(user);
    expect(await screen.findByText('Usable, with a warning')).toBeVisible();
    for (const reason of [
      'It answers in the structure asked for only when the structure is spelled out in the request (json_object), which may be less reliable.',
      'It found 21 of the 23 facts the texts hold.',
      'No item reached the 90% confidence the curator acts on: every change would wait for your review.',
    ]) {
      expect(screen.getByText(reason)).toBeVisible();
    }
  });

  it('gives the reasons of a model not usable', async () => {
    core(() =>
      Promise.resolve({
        ...good,
        verdict: 'not_usable',
        reasons: [
          {
            code: 'no_structure',
            step: 'assignment',
            format: null,
            count: null,
            thresholdPercent: null,
          },
          {
            code: 'quotes_not_found',
            step: null,
            format: null,
            count: { found: 0, of: 14 },
            thresholdPercent: null,
          },
        ],
        steps: [{ step: 'assignment', calls: 1, replies: 3, failedCalls: 1, format: null }],
        confidences: null,
      } satisfies ModelCheckPayload),
    );
    const { user } = renderCheck();
    await runCheck(user);
    expect(await screen.findByText('Not usable for this task')).toBeVisible();
    expect(
      screen.getByText('The projects step never got its answer in the structure asked for.'),
    ).toBeVisible();
    expect(
      screen.getByText(
        'Only 0 of 14 quotes were found word for word in the text: what it finds could not be shown where it was said.',
      ),
    ).toBeVisible();
  });

  it('can be cancelled', async () => {
    let fail: (reason: unknown) => void = () => {};
    core(
      () =>
        new Promise((_, reject) => {
          fail = reject;
        }),
    );
    const { user } = renderCheck();
    await runCheck(user);
    await user.click(await screen.findByRole('button', { name: 'Cancel the check' }));
    expect(commands('cancel_model_check')[0]?.args).toEqual({ task: 'extraction' });
    // The shell rejects the check once it stops.
    fail('cancelled');
    expect(
      await screen.findByText('Check cancelled. The calls already made count against the budget.'),
    ).toBeVisible();
  });

  it("says why it could not check, in the provider's words", async () => {
    core(() => Promise.reject('budget_exceeded'));
    const { user } = renderCheck();
    await runCheck(user);
    expect(await screen.findByRole('alert')).toHaveTextContent(/budget/i);
    expect(screen.queryByText('Good for this task')).toBeNull();
  });

  it('keeps the last result while the app runs, for the model it checked', async () => {
    core(() => Promise.resolve(good));
    const first = renderCheck();
    await runCheck(first.user);
    expect(await screen.findByText('Good for this task')).toBeVisible();
    first.unmount();

    // Back in Settings: the result is still there.
    renderCheck();
    expect(screen.getByText('Good for this task')).toBeVisible();
    cleanup();

    // Another model for the task: the result says nothing about it.
    renderCheck('extraction', 'provider-1\nother-model');
    expect(screen.queryByText('Good for this task')).toBeNull();
    expect(screen.getByRole('button', { name: 'Check this model' })).toBeVisible();
  });
});
