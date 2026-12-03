import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { ActivityList } from './ActivityList';
import type { JobTarget } from './api';
import type { Job } from './useJobs';

const core = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  /** `cancel_job` fails while set. */
  cancelFails: false,
  /** `job_targets` fails while set. */
  targetsFail: false,
}));

const TARGETS: JobTarget[] = [
  {
    id: 'meeting-1',
    source: {
      id: 'meeting-1',
      kind: 'meeting',
      title: 'Design review',
      occurredAt: 0,
      updatedAt: 0,
      preview: null,
      status: 'processing',
      durationMs: null,
      trashBlocked: 'transcribing',
    },
    page: null,
  },
  {
    id: 'note-1',
    source: {
      id: 'note-1',
      kind: 'note',
      title: '',
      occurredAt: 0,
      updatedAt: 0,
      preview: 'Sprint planning',
      status: null,
      durationMs: null,
      trashBlocked: null,
    },
    page: null,
  },
  {
    id: 'page-1',
    source: null,
    page: { subject: 'project', subjectId: 'project-1', name: 'Atlas' },
  },
];

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => true,
  invoke: vi.fn((cmd: string, args: Record<string, unknown> = {}) => {
    core.calls.push({ cmd, args });
    switch (cmd) {
      case 'job_targets':
        if (core.targetsFail) return Promise.reject(new Error('database is locked'));
        return Promise.resolve(
          TARGETS.filter((target) => (args.ids as string[]).includes(target.id)),
        );
      case 'cancel_job':
        return core.cancelFails
          ? Promise.reject(new Error('only queued or running jobs can be cancelled'))
          : Promise.resolve({ id: args.id, state: 'cancelled' });
      default:
        return Promise.reject(new Error(`unexpected command ${cmd}`));
    }
  }),
}));

function job(id: string, overrides: Partial<Job> = {}): Job {
  return {
    id,
    kind: 'transcribe',
    targetId: 'meeting-1',
    state: 'running',
    attempts: 1,
    maxAttempts: 5,
    errorCode: null,
    progress: null,
    ...overrides,
  };
}

const JOBS: Job[] = [
  job('queued-page', { kind: 'write_page', targetId: 'page-1', state: 'queued', attempts: 0 }),
  job('running', { progress: 0.42 }),
  job('queued-note', { kind: 'curate', targetId: 'note-1', state: 'queued', attempts: 0 }),
];

function show(jobs: Job[], hideWhenEmpty = false, locale: 'en' | 'it' = 'en') {
  const user = userEvent.setup();
  const list = (current: Job[]) => (
    <I18nProvider locale={locale}>
      <ActivityList jobs={current} hideWhenEmpty={hideWhenEmpty} />
    </I18nProvider>
  );
  const { rerender } = render(list(jobs));
  return { user, update: (current: Job[]) => rerender(list(current)) };
}

const rows = () =>
  within(screen.getByRole('list'))
    .getAllByRole('listitem')
    .map((row) => row.textContent);

beforeEach(() => {
  core.calls.length = 0;
  core.cancelFails = false;
  core.targetsFail = false;
});

describe('ActivityList (#200)', () => {
  it('lists the jobs the user can stop, running first, each with what it works on', async () => {
    show([
      ...JOBS,
      job('failed', { state: 'failed' }),
      job('cancelled', { state: 'cancelled' }),
      job('audio', { kind: 'delete_audio', state: 'running' }),
      job('maintain', { kind: 'maintain', targetId: null }),
    ]);
    expect(screen.getByRole('region', { name: 'Activity' })).toBeInTheDocument();
    await waitFor(() =>
      expect(rows()).toEqual([
        'Transcribing · Design review42%Cancel',
        'Writing page · AtlasQueuedCancel',
        'Curator reading · Sprint planningQueuedCancel',
      ]),
    );
    expect(
      screen.getByRole('button', { name: 'Cancel, Transcribing · Design review' }),
    ).toBeInTheDocument();
  });

  it('cancels a job, then gives the focus to the row that takes its place', async () => {
    const { user, update } = show(JOBS);
    const first = await screen.findByRole('button', {
      name: 'Cancel, Transcribing · Design review',
    });
    first.focus();
    await user.keyboard('{Enter}');
    expect(core.calls.filter((call) => call.cmd === 'cancel_job')).toEqual([
      { cmd: 'cancel_job', args: { id: 'running' } },
    ]);
    // The core says the job is cancelled: its row goes.
    update(JOBS.filter((candidate) => candidate.id !== 'running'));
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Cancel, Writing page · Atlas' })).toHaveFocus(),
    );

    // The last row: the focus goes to the row above.
    await user.click(
      screen.getByRole('button', { name: 'Cancel, Curator reading · Sprint planning' }),
    );
    update(JOBS.filter((candidate) => candidate.id === 'queued-page'));
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Cancel, Writing page · Atlas' })).toHaveFocus(),
    );
  });

  it('stays, empty, with the focus on its heading once the user stopped the last job', async () => {
    const { user, update } = show([JOBS[1] as Job], true);
    await user.click(
      await screen.findByRole('button', { name: 'Cancel, Transcribing · Design review' }),
    );
    update([job('running', { state: 'cancelled' })]);
    expect(await screen.findByText('Nothing is running in the background.')).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Activity' })).toHaveFocus());
  });

  it('is not shown on Home while nothing runs', () => {
    show([job('done', { state: 'cancelled' })], true);
    expect(screen.queryByRole('region', { name: 'Activity' })).not.toBeInTheDocument();
  });

  it('says when a cancel failed, and keeps the row, its button and the focus', async () => {
    core.cancelFails = true;
    const { user } = show(JOBS);
    const cancel = await screen.findByRole('button', {
      name: 'Cancel, Transcribing · Design review',
    });
    await user.click(cancel);
    expect(await screen.findByRole('alert')).toHaveTextContent('Couldn’t cancel.');
    expect(cancel).toHaveFocus();
    expect(rows()).toHaveLength(3);
  });

  it('speaks Italian', async () => {
    show(JOBS, false, 'it');
    expect(screen.getByRole('region', { name: 'Attività' })).toBeInTheDocument();
    expect(
      await screen.findByRole('button', { name: 'Annulla, Trascrizione · Design review' }),
    ).toBeInTheDocument();
    expect(screen.getAllByText('In coda')).toHaveLength(2);
  });

  it('hides again once another job came and went after the user emptied it', async () => {
    const { user, update } = show([JOBS[1] as Job], true);
    await user.click(
      await screen.findByRole('button', { name: 'Cancel, Transcribing · Design review' }),
    );
    update([job('running', { state: 'cancelled' })]);
    expect(await screen.findByText('Nothing is running in the background.')).toBeInTheDocument();
    update([job('next', { state: 'queued', attempts: 0 })]);
    expect(
      await screen.findByRole('button', { name: /^Cancel, Transcribing/ }),
    ).toBeInTheDocument();
    update([]);
    await waitFor(() =>
      expect(screen.queryByRole('region', { name: 'Activity' })).not.toBeInTheDocument(),
    );
  });

  it('hides again once the focus leaves the list the user emptied', async () => {
    const { user, update } = show([JOBS[1] as Job], true);
    await user.click(
      await screen.findByRole('button', { name: 'Cancel, Transcribing · Design review' }),
    );
    update([]);
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Activity' })).toHaveFocus());
    // Something else on the page to go to.
    const elsewhere = document.createElement('button');
    document.body.append(elsewhere);
    await user.tab();
    expect(elsewhere).toHaveFocus();
    await waitFor(() =>
      expect(screen.queryByRole('region', { name: 'Activity' })).not.toBeInTheDocument(),
    );
    elsewhere.remove();
  });

  it('keeps the focus in the list when a cancel is refused because the job just finished', async () => {
    core.cancelFails = true;
    const { user, update } = show(JOBS);
    await user.click(
      await screen.findByRole('button', { name: 'Cancel, Transcribing · Design review' }),
    );
    expect(await screen.findByRole('alert')).toHaveTextContent('Couldn’t cancel.');
    // It had finished: its row goes all the same.
    update(JOBS.filter((candidate) => candidate.id !== 'running'));
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Cancel, Writing page · Atlas' })).toHaveFocus(),
    );
  });

  it('says when what the jobs work on could not be read, and keeps its rows', async () => {
    core.targetsFail = true;
    const { user } = show(JOBS);
    expect(await screen.findByRole('alert')).toHaveTextContent('Couldn’t read what is running.');
    // The jobs are known: each row stays, named by its task, and can be cancelled.
    expect(rows()).toEqual([
      'Transcribing42%Cancel',
      'Writing pageQueuedCancel',
      'Curator readingQueuedCancel',
    ]);
    await user.click(screen.getByRole('button', { name: 'Cancel, Transcribing' }));
    expect(core.calls.filter((call) => call.cmd === 'cancel_job')).toHaveLength(1);

    core.targetsFail = false;
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(rows()[0]).toBe('Transcribing · Design review42%Cancel'));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('never gives the focus to a row that came after the cancel', async () => {
    const summary = job('summary', { kind: 'summarize', progress: null });
    const { user, update } = show([summary]);
    const cancel = await screen.findByRole('button', {
      name: 'Cancel, Summarizing · Design review',
    });
    cancel.focus();
    await user.keyboard('{Enter}');
    // The cancelled summary lets the curator read the meeting: a new row, in its place.
    update([job('curate', { kind: 'curate', state: 'queued', attempts: 0 })]);
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Activity' })).toHaveFocus());
    expect(
      screen.getByRole('button', { name: 'Cancel, Curator reading · Design review' }),
    ).not.toHaveFocus();
  });

  it('stays when the removed button blurs with nowhere to go', async () => {
    const { user, update } = show([JOBS[1] as Job], true);
    const cancel = await screen.findByRole('button', {
      name: 'Cancel, Transcribing · Design review',
    });
    await user.click(cancel);
    // As WebKit may: the focused button blurs, to nothing, as its row goes.
    fireEvent.blur(cancel, { relatedTarget: null });
    update([]);
    expect(await screen.findByText('Nothing is running in the background.')).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Activity' })).toHaveFocus());
  });
});
