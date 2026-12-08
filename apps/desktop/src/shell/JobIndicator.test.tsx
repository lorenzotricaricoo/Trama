import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { JobTarget } from '../jobs/api';
import type { CuratorBacklog } from '../jobs/useCuratorBacklog';
import type { Job } from '../jobs/useJobs';
import { commands, fakeCore, unexpected, type Call } from '../test/core';
import { sourceRow } from '../test/fixtures';
import { JobIndicator } from './JobIndicator';
import { OpenSettingsContext, type SettingsSection } from './navigation';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));

const TARGETS: JobTarget[] = [
  {
    id: 'meeting-1',
    source: sourceRow(0, { id: 'meeting-1', kind: 'meeting', title: 'Design review' }),
    page: null,
  },
  {
    id: 'note-1',
    source: sourceRow(0, { id: 'note-1', kind: 'note', preview: 'Sprint planning' }),
    page: null,
  },
];

const core = fakeCore({ calls: [] as Call[] }, (cmd, args) => {
  switch (cmd) {
    case 'job_targets':
      return Promise.resolve(
        TARGETS.filter((target) => (args.ids as string[]).includes(target.id)),
      );
    case 'retry_job':
      return Promise.resolve({ id: args.id, state: 'queued' });
    default:
      return unexpected(cmd);
  }
});

beforeEach(() => {
  core.calls.length = 0;
});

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
  it('is hidden while nothing runs, waits or failed', () => {
    renderWith([job('a', { state: 'cancelled' })]);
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
    expect(screen.getByRole('status')).toHaveTextContent('Curator paused: no model chosen');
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
      expect(screen.getByRole('status')).toHaveTextContent('Curator paused: no model chosen');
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

  describe('as the one place for background work (#353)', () => {
    function renderPill(
      jobs: Job[],
      openSettings: ((section: SettingsSection) => void) | null = null,
    ) {
      const onOpenTarget = vi.fn();
      const user = userEvent.setup();
      render(
        <I18nProvider locale="en">
          <OpenSettingsContext.Provider value={openSettings}>
            <JobIndicator jobs={jobs} onOpenTarget={onOpenTarget} />
          </OpenSettingsContext.Provider>
        </I18nProvider>,
      );
      return { user, onOpenTarget };
    }

    const pill = () => within(screen.getByRole('status')).getByRole('button');

    it('stays, with a warning, while something failed, also before a restart (#380)', () => {
      renderPill([job('a', { state: 'failed', errorCode: 'auth_failed' })]);
      expect(pill()).toHaveTextContent('One task failed');
      expect(pill()).toHaveAttribute('data-failed');
    });

    it('says that something failed beside the work still running', () => {
      renderPill([job('a', { progress: 0.5 }), job('b', { state: 'failed', kind: 'summarize' })]);
      expect(pill()).toHaveTextContent('Transcribing');
      expect(pill()).toHaveTextContent('One task failed');
    });

    it('lists what runs and what failed: a row opens its source, a failed one is tried again', async () => {
      const { user, onOpenTarget } = renderPill([
        job('a', { targetId: 'meeting-1', progress: 0.4 }),
        job('b', { state: 'failed', kind: 'summarize', targetId: 'note-1' }),
      ]);
      await user.click(pill());
      const dialog = await screen.findByRole('dialog', { name: 'Background work' });
      const running = within(dialog).getByRole('region', { name: 'Activity' });
      const failed = within(dialog).getByRole('region', { name: 'Failed' });
      expect(
        await within(running).findByRole('button', { name: 'Transcribing · Design review' }),
      ).toBeInTheDocument();

      await user.click(
        await within(failed).findByRole('button', {
          name: 'Try again, Summarizing · Sprint planning',
        }),
      );
      expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'b' } }]);

      await user.click(
        within(failed).getByRole('button', { name: 'Summarizing · Sprint planning' }),
      );
      expect(onOpenTarget).toHaveBeenCalledWith(TARGETS[1]);
      await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    });

    it('opens from the keyboard, closes with Escape and gives the focus back', async () => {
      const { user } = renderPill([job('a', { progress: 0.4 })]);
      await user.tab();
      expect(pill()).toHaveFocus();
      await user.keyboard('{Enter}');
      expect(await screen.findByRole('dialog', { name: 'Background work' })).toBeInTheDocument();
      await user.keyboard('{Escape}');
      await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
      // The focus comes back a moment after the dialog is gone.
      await waitFor(() => expect(pill()).toHaveFocus());
      await user.keyboard(' ');
      expect(await screen.findByRole('dialog', { name: 'Background work' })).toBeInTheDocument();
    });

    it('opens Providers and models while the curator waits for a model', async () => {
      const openSettings = vi.fn();
      const { user } = renderPill(
        [job('a', { state: 'queued', kind: 'curate', errorCode: 'no_model_for_task' })],
        openSettings,
      );
      await user.click(pill());
      expect(openSettings).toHaveBeenCalledWith('providers');
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
  });
});
