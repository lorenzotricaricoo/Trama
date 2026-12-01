import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { CuratorBacklog } from '../jobs/useCuratorBacklog';
import type { Job } from '../jobs/useJobs';
import { JobIndicator } from './JobIndicator';

function job(id: string, change: Partial<Job>): Job {
  return {
    id,
    kind: 'transcribe',
    targetId: 'source',
    state: 'running',
    attempts: 1,
    maxAttempts: 3,
    errorCode: null,
    progress: null,
    ...change,
  };
}

function backlog(change: Partial<CuratorBacklog> = {}): CuratorBacklog {
  return {
    started: true,
    total: 120,
    done: 33,
    failed: 1,
    remaining: 86,
    jobId: 'backlog-job',
    paused: null,
    resumesAt: null,
    ...change,
  };
}

function renderWith(
  jobs: Job[],
  reading: CuratorBacklog | null = null,
  locale: 'en' | 'it' = 'en',
) {
  return render(
    <I18nProvider locale={locale}>
      <JobIndicator jobs={jobs} backlog={reading} />
    </I18nProvider>,
  );
}

describe('JobIndicator', () => {
  it('is hidden without active jobs', () => {
    renderWith([job('a', { state: 'failed' })]);
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });

  it('shows the running job, its progress and how many others wait', () => {
    renderWith([
      job('a', { state: 'queued', kind: 'summarize' }),
      job('b', { progress: 0.62 }),
      job('c', { state: 'queued' }),
    ]);
    const status = screen.getByRole('status');
    expect(status).toHaveTextContent('Transcribing');
    expect(status).toHaveTextContent('62%');
    expect(status).toHaveTextContent('+2');
  });

  it('shows the maintenance pass, which works on no source', () => {
    renderWith([job('a', { kind: 'maintain', targetId: null })]);
    expect(screen.getByRole('status')).toHaveTextContent('The curator is tidying up');
  });

  it('shows a queued job as waiting', () => {
    renderWith([job('a', { state: 'queued' })]);
    expect(screen.getByRole('status')).toHaveTextContent('Waiting');
  });

  it('says when the curator waits for a model to be chosen', () => {
    renderWith([job('a', { state: 'queued', kind: 'curate', errorCode: 'no_model_for_task' })]);
    expect(screen.getByRole('status')).toHaveTextContent('Choose a model for the curator');
  });

  describe('with the backlog of earlier sources', () => {
    it('counts the sources read instead of showing each one', () => {
      renderWith([job('backlog-job', { kind: 'curate', progress: 0.4 })], backlog());
      const status = screen.getByRole('status');
      expect(status).toHaveTextContent('Reading earlier sources: 34 of 120');
      expect(status).not.toHaveTextContent('40%');
    });

    it('stays visible between two of its sources', () => {
      renderWith([], backlog());
      expect(screen.getByRole('status')).toHaveTextContent('Reading earlier sources: 34 of 120');
    });

    it('lets new work go first', () => {
      renderWith(
        [
          job('backlog-job', { kind: 'curate', state: 'queued' }),
          job('new', { kind: 'summarize', progress: 0.5 }),
        ],
        backlog(),
      );
      const status = screen.getByRole('status');
      expect(status).toHaveTextContent('Summarizing');
      expect(status).toHaveTextContent('+1');
    });

    it('says when it is paused at the budget limit', () => {
      renderWith(
        [job('backlog-job', { kind: 'curate', state: 'queued', errorCode: 'budget_exceeded' })],
        backlog({ paused: 'budget', resumesAt: 1_801_000_000_000 }),
      );
      expect(screen.getByRole('status')).toHaveTextContent(
        'Budget reached: earlier sources paused at 34 of 120',
      );
    });

    it("says when it waits for the curator's model", () => {
      renderWith(
        [job('backlog-job', { kind: 'curate', state: 'queued', errorCode: 'no_model_for_task' })],
        backlog({ paused: 'model' }),
      );
      expect(screen.getByRole('status')).toHaveTextContent('Choose a model for the curator');
    });

    it('is hidden before the welcome is answered and once it is over', () => {
      const { unmount } = renderWith([], backlog({ started: false }));
      expect(screen.queryByRole('status')).not.toBeInTheDocument();
      unmount();
      renderWith([], backlog({ done: 119, remaining: 0 }));
      expect(screen.queryByRole('status')).not.toBeInTheDocument();
    });

    it('speaks Italian', () => {
      renderWith([], backlog(), 'it');
      expect(screen.getByRole('status')).toHaveTextContent(
        'Lettura delle fonti precedenti: 34 di 120',
      );
    });

    it('says when its progress could not be read, with Retry (FE-08)', async () => {
      const onRetryBacklog = vi.fn();
      const user = userEvent.setup();
      render(
        <I18nProvider locale="en">
          <JobIndicator jobs={[]} backlog={null} backlogFailed onRetryBacklog={onRetryBacklog} />
        </I18nProvider>,
      );
      const alert = screen.getByRole('alert');
      expect(alert).toHaveTextContent('Couldn’t read the curator’s progress');
      await user.click(within(alert).getByRole('button', { name: 'Try again' }));
      expect(onRetryBacklog).toHaveBeenCalledTimes(1);
    });
  });
});
