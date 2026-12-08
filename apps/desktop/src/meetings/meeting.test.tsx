import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { JobsContext, type Job } from '../jobs/useJobs';
import { OpenSettingsContext } from '../shell/navigation';
import type { Project, SourceKnowledge } from '../knowledge/api';
import type { RecordingNote } from '../recording/api';
import type { KeyPoint, Meeting, Summary } from './api';
import MeetingScreen from './MeetingScreen';
import { changed as notify, commands, fakeCore, listener, unexpected } from '../test/core';

/** A core in memory, behind the same commands as `meetings.rs` and `summary.rs`. */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  meeting: null as Meeting | null,
  summary: null as Summary | null,
  notes: [] as RecordingNote[],
  knowledge: null as SourceKnowledge | null,
  /** `get_source_knowledge` fails while set. */
  knowledgeFails: false,
  /** What `get_meeting` rejects with, when it fails. */
  meetingError: null as string | null,
  /** `cancel_job` fails while set. */
  cancelFails: false,
  /** The code `update_item` is refused with, when set. */
  refuseCorrection: null as string | null,
};

const MEETING_ID = 'meeting-1';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

/**
 * The core commits a change of `kinds`, as a job or the curator does, once the screen listens.
 * The `knowledge` listener is once for the whole window, so it outlives each test.
 */
const changed = async (...kinds: string[]) => {
  await waitFor(() => expect(listener('knowledge')).toBeDefined());
  notify(kinds);
};

fakeCore(core, (cmd, args) => {
  switch (cmd) {
    case 'get_meeting':
      return core.meetingError === null
        ? Promise.resolve(core.meeting)
        : Promise.reject(core.meetingError);
    case 'source_summary':
      return Promise.resolve(core.summary);
    case 'recording_notes':
      return Promise.resolve([...core.notes]);
    case 'library_settings':
      return Promise.resolve({ audioRetention: 'never' });
    case 'set_source_title': {
      const title = String(args.title);
      return Promise.resolve({
        sourceId: MEETING_ID,
        title: title || 'Generated title',
        titleOrigin: title ? 'user' : 'auto',
      });
    }
    case 'edit_summary':
      return Promise.resolve({
        ...core.summary,
        body: args.body,
        keyPoints: (args.keyPoints as KeyPoint[]).filter((point) => point.text.trim()),
        model: 'user',
      });
    case 'retranscribe':
    case 'retry_job':
      return Promise.resolve({ id: 'job-2' });
    case 'cancel_job':
      return core.cancelFails
        ? Promise.reject(new Error('only queued or running jobs can be cancelled'))
        : Promise.resolve({ id: args.id, state: 'cancelled' });
    case 'get_source_knowledge':
      return core.knowledgeFails
        ? Promise.reject(new Error('storage'))
        : Promise.resolve(core.knowledge);
    case 'assign_source_project':
    case 'unassign_source_project':
      return Promise.resolve('change-1');
    case 'set_action_closed':
      return Promise.resolve('change-closed');
    case 'update_item':
      return core.refuseCorrection
        ? Promise.reject(core.refuseCorrection)
        : Promise.resolve('change-fix');
    case 'undo_change':
      return Promise.resolve(null);
    case 'save_meeting_markdown':
      return Promise.resolve('2026-11-28-roadmap-sync.md');
    default:
      return unexpected(cmd);
  }
});

function meeting(overrides: Partial<Meeting> = {}): Meeting {
  return {
    id: MEETING_ID,
    title: 'Roadmap sync',
    occurredAt: new Date(2026, 10, 28, 14, 0).getTime(),
    status: 'ready',
    durationMs: 48 * 60_000,
    errorCode: null,
    language: 'it',
    segments: [
      { id: 1, role: 'others', startMs: 0, endMs: 1_500, text: 'Good morning' },
      { id: 2, role: 'me', startMs: 3_000, endMs: 4_000, text: 'Let us start' },
      { id: 3, role: 'others', startMs: 9_000, endMs: 11_000, text: 'OAuth it is' },
    ],
    audio: [],
    audioDeleted: false,
    // What the core says of it: given by each test that needs another value.
    canRetranscribe: false,
    trashBlocked: null,
    ...overrides,
  };
}

const SUMMARY: Summary = {
  id: 'summary-1',
  title: 'Roadmap sync',
  body: 'We chose OAuth.',
  versionId: 'summary-1-v1',
  keyPoints: [
    { text: 'OAuth with the company provider', atMs: 9_000 },
    { text: 'Roles still open', atMs: null },
  ],
  model: 'some-model',
  language: 'en',
  promptVersion: '1',
  createdAt: 0,
};

function show(jobs: Job[] = []) {
  const user = userEvent.setup();
  const onNotice = vi.fn();
  render(
    <I18nProvider locale="en">
      <MeetingScreen meetingId={MEETING_ID} jobs={jobs} onNotice={onNotice} onTrash={vi.fn()} />
    </I18nProvider>,
  );
  return { user, onNotice };
}

beforeEach(() => {
  core.calls.length = 0;
  core.meeting = meeting();
  core.summary = SUMMARY;
  core.notes = [];
  core.knowledge = null;
  core.knowledgeFails = false;
  core.refuseCorrection = null;
  core.meetingError = null;
  core.cancelFails = false;
  HTMLMediaElement.prototype.play = vi.fn(() => Promise.resolve());
  HTMLMediaElement.prototype.pause = vi.fn();
});

describe('Meeting page (flow F4)', () => {
  it('shows the date, length and language', async () => {
    show();
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Roadmap sync' }),
    ).toBeInTheDocument();
    expect(screen.getByText(/48 minutes · Italian$/)).toBeInTheDocument();
  });

  it('renames the meeting, and an empty title gives it back to the summary', async () => {
    const { user } = show();
    await user.click(await screen.findByRole('button', { name: 'Roadmap sync' }));
    const field = screen.getByRole('textbox', { name: 'Meeting title' });
    await user.clear(field);
    await user.type(field, '  Kick-off   Q1 {Enter}');
    expect(commands('set_source_title').at(-1)?.args).toEqual({
      sourceId: MEETING_ID,
      title: 'Kick-off Q1',
    });
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Kick-off Q1' }),
    ).toBeInTheDocument();

    // Escape leaves the title as it was.
    await user.click(screen.getByRole('button', { name: 'Kick-off Q1' }));
    await user.type(screen.getByRole('textbox', { name: 'Meeting title' }), 'zzz{Escape}');
    expect(commands('set_source_title')).toHaveLength(1);

    await user.click(screen.getByRole('button', { name: 'Kick-off Q1' }));
    await user.clear(screen.getByRole('textbox', { name: 'Meeting title' }));
    await user.keyboard('{Enter}');
    expect(commands('set_source_title').at(-1)?.args).toEqual({ sourceId: MEETING_ID, title: '' });
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Generated title' }),
    ).toBeInTheDocument();
  });

  it('edits the summary and its key points', async () => {
    const { user } = show();
    expect(await screen.findByText('generated · editable')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Edit' }));
    const body = screen.getByRole('textbox', { name: 'Summary text' });
    await user.clear(body);
    await user.type(body, 'We chose OAuth, SAML as fallback.');
    await user.click(screen.getAllByRole('button', { name: 'Remove the key point' })[1]!);
    await user.click(screen.getByRole('button', { name: 'Add a key point' }));
    await user.type(screen.getByRole('textbox', { name: 'Key point 2' }), 'Credentials by Friday');
    await user.click(screen.getByRole('button', { name: 'Save' }));

    expect(commands('edit_summary')).toEqual([
      {
        cmd: 'edit_summary',
        args: {
          sourceId: MEETING_ID,
          body: 'We chose OAuth, SAML as fallback.',
          keyPoints: [
            { text: 'OAuth with the company provider', atMs: 9_000 },
            { text: 'Credentials by Friday', atMs: null },
          ],
        },
      },
    ]);
    expect(await screen.findByText('edited by you')).toBeInTheDocument();
    expect(screen.getByText('We chose OAuth, SAML as fallback.')).toBeInTheDocument();
    const points = within(screen.getByRole('list', { name: 'Key points' })).getAllByRole(
      'listitem',
    );
    expect(points.map((point) => point.textContent)).toEqual([
      'OAuth with the company provider00:09',
      'Credentials by Friday',
    ]);
  });

  it('cancels an edit without saving', async () => {
    const { user } = show();
    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    await user.type(screen.getByRole('textbox', { name: 'Summary text' }), ' more');
    await user.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(commands('edit_summary')).toHaveLength(0);
    expect(screen.getByText('We chose OAuth.')).toBeInTheDocument();
  });

  it('plays the two tracks together and jumps to a key point', async () => {
    core.meeting = meeting({
      audio: [
        { role: 'me', path: '/lib/audio/m/me.wav' },
        { role: 'others', path: '/lib/audio/m/others.wav' },
      ],
    });
    const { user } = show();
    const player = await screen.findByRole('group', { name: 'Meeting audio' });
    const tracks = document.querySelectorAll('audio');
    expect([...tracks].map((track) => track.getAttribute('src'))).toEqual([
      'asset://localhost/lib/audio/m/me.wav',
      'asset://localhost/lib/audio/m/others.wav',
    ]);

    await user.click(within(player).getByRole('button', { name: 'Play' }));
    expect(HTMLMediaElement.prototype.play).toHaveBeenCalledTimes(2);

    const keyPoints = screen.getByRole('list', { name: 'Key points' });
    await user.click(within(keyPoints).getByRole('button', { name: 'Go to 00:09' }));
    expect([...tracks].map((track) => track.currentTime)).toEqual([9, 9]);
    const line = screen.getByText('OAuth it is').closest('li');
    expect(line).toHaveAttribute('data-flash');
    expect(within(player).getByText('00:09 / 48:00')).toBeInTheDocument();

    // The transcript timestamps move the player too.
    await user.click(screen.getByRole('button', { name: 'Go to 00:03' }));
    expect(tracks[1]?.currentTime).toBe(3);
  });

  it('has no player once the audio is gone, and says why', async () => {
    core.meeting = meeting({ audioDeleted: true });
    show();
    expect(await screen.findByText('audio not kept · setting “Never”')).toBeInTheDocument();
    expect(screen.queryByRole('group', { name: 'Meeting audio' })).not.toBeInTheDocument();
    // Without audio the timestamps of the transcript are plain text.
    expect(screen.queryByRole('button', { name: 'Go to 00:03' })).not.toBeInTheDocument();
  });

  it('transcribes again a meeting that failed without a job to retry', async () => {
    core.summary = null;
    core.meeting = meeting({
      status: 'failed',
      errorCode: 'recording_interrupted',
      segments: [],
      audio: [{ role: 'me', path: '/lib/audio/m/me.wav' }],
      canRetranscribe: true,
    });
    const { user } = show();
    expect(await screen.findByRole('alert')).toHaveTextContent('The app closed while recording');
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(commands('retranscribe')).toEqual([{ cmd: 'retranscribe', args: { id: MEETING_ID } }]);
  });

  it('says a recording cut short by a crash is transcribed as far as it went', async () => {
    core.meeting = meeting({ status: 'ready', errorCode: 'recording_interrupted' });
    show();
    expect(
      await screen.findByText('This recording was interrupted: what was captured is transcribed.'),
    ).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('says a recording cut short before it saved enough audio has nothing to transcribe', async () => {
    core.summary = null;
    core.meeting = meeting({
      status: 'failed',
      errorCode: 'recording_interrupted_no_audio',
      segments: [],
    });
    show();
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The app closed while recording, before it saved enough audio to transcribe.',
    );
  });

  it('says the recording was not saved, and transcribes its audio again', async () => {
    core.summary = null;
    core.meeting = meeting({
      status: 'failed',
      errorCode: 'storage_failed',
      segments: [],
      audio: [{ role: 'me', path: '/lib/audio/m/me.wav' }],
      canRetranscribe: true,
    });
    const { user } = show();
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The recording could not be saved in the library. Its audio is kept: try again.',
    );
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(commands('retranscribe')).toEqual([{ cmd: 'retranscribe', args: { id: MEETING_ID } }]);
  });

  it('promises no audio for a recording that could not be saved without any', async () => {
    // Its tracks were never registered (the start failed on the library): nothing to retry.
    core.summary = null;
    core.meeting = meeting({ status: 'failed', errorCode: 'storage_failed', segments: [] });
    show();
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('The recording could not be saved in the library.');
    expect(alert).not.toHaveTextContent('audio is kept');
    expect(screen.queryByRole('button', { name: 'Try again' })).not.toBeInTheDocument();
  });

  it('retries the failed job when there is one, and nothing without audio', async () => {
    core.summary = null;
    core.meeting = meeting({ status: 'failed', errorCode: 'model_missing', segments: [] });
    const failed: Job = {
      id: 'job-1',
      kind: 'transcribe',
      targetId: MEETING_ID,
      state: 'failed',
      attempts: 5,
      maxAttempts: 5,
      errorCode: 'model_missing',
      progress: null,
    };
    const { user } = show([failed]);
    await user.click(await screen.findByRole('button', { name: 'Try again' }));
    expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'job-1' } }]);
    expect(commands('retranscribe')).toHaveLength(0);
  });

  it('offers to transcribe again only when the core says the audio allows it', async () => {
    core.summary = null;
    // Audio on disk, but the core says no: no Try again.
    core.meeting = meeting({
      status: 'failed',
      errorCode: 'storage_failed',
      segments: [],
      audio: [{ role: 'me', path: '/lib/audio/m/me.wav' }],
      canRetranscribe: false,
    });
    show();
    expect(await screen.findByRole('alert')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Try again' })).not.toBeInTheDocument();
  });

  it('offers no retry once the audio is missing', async () => {
    core.summary = null;
    core.meeting = meeting({ status: 'failed', errorCode: 'audio_missing', segments: [] });
    show();
    expect(await screen.findByRole('alert')).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.queryByRole('button', { name: 'Try again' })).not.toBeInTheDocument(),
    );
  });

  it('copies the summary as text', async () => {
    const { user, onNotice } = show();
    const writeText = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
    await user.click(await screen.findByRole('button', { name: 'Copy summary' }));
    expect(writeText).toHaveBeenCalledWith(
      'Roadmap sync\n\nWe chose OAuth.\n\n- OAuth with the company provider (00:09)\n- Roles still open',
    );
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith('Summary copied.'));
  });

  it('saves the meeting as Markdown from its menu, the transcript labelled as on the page', async () => {
    const { user, onNotice } = show();
    await user.click(await screen.findByRole('button', { name: 'More actions' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Save as Markdown…' }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith('Saved as 2026-11-28-roadmap-sync.md.'),
    );
    expect(commands('save_meeting_markdown')).toEqual([
      {
        cmd: 'save_meeting_markdown',
        args: {
          id: MEETING_ID,
          labels: { me: 'Me', others: 'Others', note: 'Note' },
          title: 'Save as Markdown',
          filter: 'Markdown',
        },
      },
    ]);
  });
});

const ATLAS: Project = {
  id: 'p1',
  name: 'Atlas',
  description: '',
  icon: 'globe-hemisphere-west',
  color: 'pc1',
  aliases: [],
  archived: false,
  createdAt: 0,
  updatedAt: 0,
};

const HOSTING: Project = {
  ...ATLAS,
  id: 'p2',
  name: 'Hosting',
  color: 'pc4',
  icon: 'cloud-arrow-up',
};

function knowledge(overrides: Partial<SourceKnowledge> = {}): SourceKnowledge {
  return {
    curator: 'done',
    curatorJobId: null,
    curatorErrorCode: null,
    summaryErrorCode: null,
    projects: [{ ...ATLAS, by: 'curator' }],
    people: [{ id: 'u1', name: 'Giulia Rossi', role: '', isMe: false, aliases: [] }],
    items: [
      {
        id: 'i1',
        kind: 'action',
        text: 'Send the test keys by Friday',
        state: 'open',
        projectId: 'p1',
        ownerId: 'u1',
        dueOn: null,
        decidedOn: null,
        closedBy: null,
        confident: true,
        createdAt: 0,
        citations: [
          {
            sourceId: MEETING_ID,
            role: 'opened',
            atMs: 9_000,
            quote: 'OAuth it is',
            charStart: null,
            charEnd: null,
            page: null,
          },
        ],
      },
    ],
    ...overrides,
  };
}

function showLinked() {
  const user = userEvent.setup();
  const props = {
    onNotice: vi.fn(),
    onOpenProject: vi.fn(),
    onOpenPerson: vi.fn(),
    onTrash: vi.fn(),
  };
  render(
    <I18nProvider locale="en">
      <MeetingScreen meetingId={MEETING_ID} jobs={[]} projects={[ATLAS, HOSTING]} {...props} />
    </I18nProvider>,
  );
  return { user, ...props };
}

describe('Meeting page: when it cannot be read', () => {
  const transcribing = (state: Job['state']): Job => ({
    id: 'job-1',
    kind: 'transcribe',
    targetId: MEETING_ID,
    state,
    attempts: 1,
    maxAttempts: 3,
    errorCode: null,
    progress: null,
  });

  function showWithJobs(jobs: Job[]) {
    const user = userEvent.setup();
    const onNotice = vi.fn();
    const view = (next: Job[]) => (
      <I18nProvider locale="en">
        <MeetingScreen meetingId={MEETING_ID} jobs={next} onNotice={onNotice} onTrash={vi.fn()} />
      </I18nProvider>
    );
    const { rerender } = render(view(jobs));
    return { user, onNotice, rerender: (next: Job[]) => rerender(view(next)) };
  }

  beforeEach(() => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
  });

  it('says the meeting is missing only when the core does not find it', async () => {
    core.meetingError = 'not_found';
    show();
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Meeting not found' }),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Try again' })).not.toBeInTheDocument();
  });

  it('offers to try again when reading fails, and shows the meeting once it works', async () => {
    core.meetingError = 'storage';
    const { user } = show();
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Cannot open this meeting')).toBeInTheDocument();
    expect(screen.queryByText('Meeting not found')).not.toBeInTheDocument();

    core.meetingError = null;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Roadmap sync' }),
    ).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('keeps the page when a read after a change fails, with a notice to try again', async () => {
    const { onNotice } = showWithJobs([transcribing('running')]);
    await screen.findByRole('heading', { level: 1, name: 'Roadmap sync' });

    core.meetingError = 'storage';
    await changed('sources');
    await waitFor(() =>
      expect(onNotice).toHaveBeenLastCalledWith('Cannot read the meeting again.', {
        label: 'Try again',
        run: expect.any(Function) as () => void,
      }),
    );
    expect(screen.getByRole('heading', { level: 1, name: 'Roadmap sync' })).toBeInTheDocument();
    expect(screen.queryByText('Meeting not found')).not.toBeInTheDocument();

    core.meetingError = null;
    core.meeting = meeting({ title: 'Roadmap sync, final' });
    const [, action] = onNotice.mock.lastCall as [string, { run: () => void }];
    act(() => action.run());
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Roadmap sync, final' }),
    ).toBeInTheDocument();
  });

  it('goes back to the meeting when a read finds it again after it was missing', async () => {
    core.meetingError = 'not_found';
    showWithJobs([transcribing('queued')]);
    await screen.findByRole('heading', { level: 1, name: 'Meeting not found' });

    // Restored from the trash elsewhere.
    core.meetingError = null;
    await changed('sources', 'trash');
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Roadmap sync' }),
    ).toBeInTheDocument();
  });

  it('reads the meeting again when its transcript or summary changes, not on other kinds', async () => {
    show();
    await screen.findByRole('heading', { level: 1, name: 'Roadmap sync' });
    const reads = commands('get_meeting').length;
    await changed('people', 'doubts');
    await changed('sources');
    await waitFor(() => expect(commands('get_meeting')).toHaveLength(reads + 1));
  });

  it('keeps the summary being edited when the meeting is read again', async () => {
    const { user } = show();
    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const body = screen.getByRole('textbox', { name: 'Summary text' });
    await user.clear(body);
    await user.type(body, 'Half typed');

    core.summary = { ...SUMMARY, body: 'Written again by the model.' };
    await changed('sources');
    await waitFor(() => expect(commands('source_summary').length).toBeGreaterThan(1));
    expect(screen.getByRole('textbox', { name: 'Summary text' })).toHaveValue('Half typed');
  });

  it('says when what the curator extracted cannot be read, with Try again (FE-08)', async () => {
    core.knowledgeFails = true;
    const { user } = showLinked();
    const aside = await screen.findByRole('complementary', { name: /curator.s work/ });
    const alert = await within(aside).findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t read what the curator extracted.');

    core.knowledgeFails = false;
    core.knowledge = knowledge();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await within(aside).findByText(/Send the test keys by Friday/)).toBeInTheDocument();
  });
});

describe('Meeting page: the curator (phase 2)', () => {
  it('lists what the curator extracted, and a minute jumps to the transcript', async () => {
    core.knowledge = knowledge();
    const { user } = showLinked();
    const aside = await screen.findByRole('complementary', { name: /curator.s work/ });
    const extracted = within(aside).getByRole('region', { name: 'Extracted by the curator' });
    expect(within(extracted).getByText('Action')).toBeInTheDocument();
    expect(within(extracted).getByText('Giulia Rossi')).toBeInTheDocument();
    expect(within(extracted).getByText(/Send the test keys by Friday/)).toBeInTheDocument();
    await user.click(within(extracted).getByRole('button', { name: 'Go to 00:09' }));
    const line = screen.getByText('OAuth it is', { selector: '.mt-text' }).closest('li');
    expect(line).toHaveAttribute('data-flash');
  });

  it('closes an action from the tile, with Undo, and opens it again', async () => {
    core.knowledge = knowledge();
    const { user, onNotice } = showLinked();
    const extracted = await screen.findByRole('region', { name: 'Extracted by the curator' });
    const box = await within(extracted).findByRole('checkbox', {
      name: 'Closed: Send the test keys by Friday',
    });
    await user.click(box);
    await waitFor(() =>
      expect(commands('set_action_closed')[0]?.args).toEqual({ id: 'i1', closed: true }),
    );
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith('Action closed by you', expect.anything()),
    );
    const [, undo] = onNotice.mock.calls.at(-1) as [string, { run: () => void }];
    undo.run();
    await waitFor(() =>
      expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'change-closed' }),
    );
  });

  it('corrects an item from its menu, with Undo, and shows a refusal', async () => {
    core.knowledge = knowledge({
      items: [
        ...knowledge().items,
        {
          ...knowledge().items[0]!,
          id: 'i2',
          kind: 'decision',
          text: 'Use OAuth with the company provider',
          ownerId: null,
        },
      ],
    });
    const { user, onNotice } = showLinked();
    const extracted = await screen.findByRole('region', { name: 'Extracted by the curator' });
    // A decision has the menu too, without the owner and the due date of an action.
    await user.click(
      await within(extracted).findByRole('button', {
        name: 'More on “Use OAuth with the company provider”',
      }),
    );
    expect(screen.getAllByRole('menuitem').map((entry) => entry.textContent)).toEqual([
      'Edit text',
      'Move to project…',
    ]);
    await user.keyboard('{Escape}');

    await user.click(
      within(extracted).getByRole('button', { name: 'More on “Send the test keys by Friday”' }),
    );
    await user.click(screen.getByRole('menuitem', { name: 'Edit text' }));
    const field = screen.getByRole('textbox', { name: 'Text of the item' });
    await user.clear(field);
    await user.type(field, 'Send the keys on Monday{Enter}');
    await waitFor(() =>
      expect(commands('update_item')[0]?.args).toEqual({
        id: 'i1',
        correction: { field: 'text', text: 'Send the keys on Monday' },
      }),
    );
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith('Text changed', expect.anything()));
    const [, undo] = onNotice.mock.calls.at(-1) as [string, { run: () => void }];
    undo.run();
    await waitFor(() =>
      expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'change-fix' }),
    );

    core.refuseCorrection = 'item_not_found';
    await user.click(
      within(extracted).getByRole('button', { name: 'More on “Send the test keys by Friday”' }),
    );
    await user.click(screen.getByRole('menuitem', { name: 'Edit text' }));
    const again = screen.getByRole('textbox', { name: 'Text of the item' });
    await user.clear(again);
    await user.type(again, 'Another text{Enter}');
    await waitFor(() => expect(onNotice).toHaveBeenLastCalledWith('This item is no longer there.'));
  });

  it('keeps a closed action and a less certain one as the project page shows them', async () => {
    const [first] = knowledge().items;
    core.knowledge = knowledge({
      items: [
        { ...first!, state: 'done', closedBy: 'user' },
        { ...first!, id: 'i3', text: 'Maybe call the vendor', confident: false },
      ],
    });
    showLinked();
    const extracted = await screen.findByRole('region', { name: 'Extracted by the curator' });
    const closed = (await within(extracted).findByText('Send the test keys by Friday')).closest(
      'li',
    );
    expect(closed).toHaveAttribute('data-closed');
    expect(within(closed!).getByText('closed by you')).toBeInTheDocument();
    const unsure = within(extracted).getByText('Maybe call the vendor').closest('li');
    expect(unsure).toHaveAttribute('data-unsure');
  });

  it('says quietly that the curator waits for a model', async () => {
    core.knowledge = knowledge({ curator: 'waitingModel', items: [], projects: [], people: [] });
    showLinked();
    expect(await screen.findByText(/Waiting for a model/)).toBeInTheDocument();
    expect(screen.getByText('Nobody mentioned.')).toBeInTheDocument();
  });

  it('opens a project and a person, and adds or removes a project with Undo', async () => {
    core.knowledge = knowledge();
    const { user, onOpenProject, onOpenPerson, onNotice } = showLinked();
    const links = await screen.findByRole('region', { name: 'Linked to' });
    await user.click(within(links).getByRole('button', { name: 'Atlas' }));
    expect(onOpenProject).toHaveBeenCalledWith('p1');
    await user.click(within(links).getByRole('button', { name: 'Giulia Rossi' }));
    expect(onOpenPerson).toHaveBeenCalledWith('u1');

    await user.click(within(links).getByRole('button', { name: 'Add to a project' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Hosting' }));
    await waitFor(() =>
      expect(commands('assign_source_project')[0]?.args).toEqual({
        sourceId: MEETING_ID,
        projectId: 'p2',
      }),
    );
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith('Added to Hosting.', expect.anything()),
    );
    const [, action] = onNotice.mock.calls[0] as [string, { run: () => void }];
    action.run();
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'change-1' }));

    await user.click(within(links).getByRole('button', { name: 'Remove from Atlas' }));
    await waitFor(() =>
      expect(commands('unassign_source_project')[0]?.args).toEqual({
        sourceId: MEETING_ID,
        projectId: 'p1',
      }),
    );
  });
});

describe('Meeting page: cancelling a job (#200)', () => {
  const AUDIO = [
    { role: 'me' as const, path: '/lib/audio/m/me.wav' },
    { role: 'others' as const, path: '/lib/audio/m/others.wav' },
  ];

  function job(overrides: Partial<Job> = {}): Job {
    return {
      id: 'job-1',
      kind: 'transcribe',
      targetId: MEETING_ID,
      state: 'running',
      attempts: 1,
      maxAttempts: 5,
      errorCode: null,
      progress: 0.42,
      ...overrides,
    };
  }

  function showJobs(jobs: Job[]) {
    const user = userEvent.setup();
    const page = (list: Job[]) => (
      <I18nProvider locale="en">
        <MeetingScreen meetingId={MEETING_ID} jobs={list} onNotice={vi.fn()} onTrash={vi.fn()} />
      </I18nProvider>
    );
    const { rerender } = render(page(jobs));
    return { user, update: (list: Job[]) => rerender(page(list)) };
  }

  it('cancels the transcription beside its progress, then offers Try again in its place', async () => {
    core.summary = null;
    core.meeting = meeting({
      status: 'processing',
      segments: [],
      audio: AUDIO,
      trashBlocked: 'transcribing',
    });
    const { user, update } = showJobs([job()]);
    expect(await screen.findByText('42%')).toBeInTheDocument();
    const cancel = screen.getByRole('button', { name: 'Cancel, Transcribing' });
    await user.click(cancel);
    expect(commands('cancel_job')).toEqual([{ cmd: 'cancel_job', args: { id: 'job-1' } }]);

    // The core marks the meeting and says the job is cancelled.
    core.meeting = meeting({
      status: 'failed',
      errorCode: 'transcription_cancelled',
      segments: [],
      audio: AUDIO,
    });
    update([job({ state: 'cancelled', progress: null })]);
    await changed('sources');
    const again = await screen.findByRole('button', {
      name: 'Try again, Transcription cancelled',
    });
    expect(screen.getByText('Transcription cancelled')).toBeInTheDocument();
    expect(screen.getByText('Recording audio saved.')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^Cancel/ })).not.toBeInTheDocument();
    // The focus moves from Cancel to Try again.
    await waitFor(() => expect(again).toHaveFocus());
    // Not busy any more: it can go to the trash.
    expect(screen.queryByText(/being transcribed/)).not.toBeInTheDocument();

    await user.click(again);
    expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'job-1' } }]);
    // Queued again: the page follows the job before the core marks the meeting.
    update([job({ state: 'queued', attempts: 0, progress: null })]);
    expect(await screen.findByText('Waiting for transcription')).toBeInTheDocument();
    expect(
      screen.getByRole('button', { name: 'Cancel, Waiting for transcription' }),
    ).toBeInTheDocument();
  });

  it('says when the cancel failed, and keeps Cancel and its focus to try again', async () => {
    core.summary = null;
    core.cancelFails = true;
    core.meeting = meeting({
      status: 'processing',
      segments: [],
      audio: AUDIO,
      trashBlocked: 'transcribing',
    });
    const { user } = showJobs([job()]);
    const cancel = await screen.findByRole('button', { name: 'Cancel, Transcribing' });
    await user.click(cancel);
    expect(await screen.findByRole('alert')).toHaveTextContent('Couldn’t cancel.');
    expect(cancel).toHaveFocus();
    expect(cancel).toHaveAccessibleDescription('Couldn’t cancel.');

    core.cancelFails = false;
    await user.keyboard('{Enter}');
    expect(commands('cancel_job')).toHaveLength(2);
    await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());
  });

  it('transcribes again a meeting cancelled before this launch, from its audio', async () => {
    core.summary = null;
    core.meeting = meeting({
      status: 'failed',
      errorCode: 'transcription_cancelled',
      segments: [],
      audio: AUDIO,
      canRetranscribe: true,
    });
    const { user } = showJobs([]);
    await user.click(
      await screen.findByRole('button', { name: 'Try again, Transcription cancelled' }),
    );
    expect(commands('retranscribe')).toEqual([{ cmd: 'retranscribe', args: { id: MEETING_ID } }]);
  });

  it('cancels a summary written again over the one shown, which stays', async () => {
    const summary = job({ id: 'job-5', kind: 'summarize', progress: null });
    const { user } = showJobs([summary]);
    const cancel = await screen.findByRole('button', { name: 'Cancel, Summarizing' });
    expect(screen.getByRole('button', { name: 'Edit' })).toBeInTheDocument();
    await user.click(cancel);
    expect(commands('cancel_job')).toEqual([{ cmd: 'cancel_job', args: { id: 'job-5' } }]);
  });

  it('cancels the summary being written, and offers to write it again', async () => {
    core.summary = null;
    const summary = job({ id: 'job-3', kind: 'summarize', progress: null });
    const { user, update } = showJobs([summary]);
    const cancel = await screen.findByRole('button', { name: 'Cancel, Summarizing' });
    await user.click(cancel);
    expect(commands('cancel_job')).toEqual([{ cmd: 'cancel_job', args: { id: 'job-3' } }]);
    update([{ ...summary, state: 'cancelled' }]);
    const again = await screen.findByRole('button', { name: 'Try again, Summary cancelled' });
    await waitFor(() => expect(again).toHaveFocus());
    await user.click(again);
    expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'job-3' } }]);
  });

  it('cancels the curator reading the meeting, and offers to read it again', async () => {
    core.knowledge = knowledge({
      curator: 'running',
      curatorJobId: 'job-4',
      items: [],
      projects: [],
      people: [],
    });
    const curate = job({ id: 'job-4', kind: 'curate', progress: 0.1 });
    const { user, update } = showJobs([curate]);
    const cancel = await screen.findByRole('button', {
      name: 'Cancel, The curator is reading this…',
    });
    await user.click(cancel);
    expect(commands('cancel_job')).toEqual([{ cmd: 'cancel_job', args: { id: 'job-4' } }]);

    core.knowledge = knowledge({
      curator: 'cancelled',
      curatorJobId: 'job-4',
      items: [],
      projects: [],
      people: [],
    });
    update([{ ...curate, state: 'cancelled' }]);
    const again = await screen.findByRole('button', {
      name: 'Try again, Curator reading cancelled.',
    });
    await waitFor(() => expect(again).toHaveFocus());
    await user.click(again);
    expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'job-4' } }]);
  });
});

describe('Meeting page: a failure offers what to do next (#353)', () => {
  function failedJob(overrides: Partial<Job>): Job {
    return {
      id: 'job-1',
      kind: 'summarize',
      targetId: MEETING_ID,
      state: 'failed',
      attempts: 1,
      maxAttempts: 3,
      errorCode: null,
      progress: null,
      ...overrides,
    };
  }

  /** The page in the shell, which opens Settings and keeps the jobs of this session. */
  function showInShell(jobs: Job[]) {
    const user = userEvent.setup();
    const openSettings = vi.fn();
    render(
      <I18nProvider locale="en">
        <JobsContext.Provider value={jobs}>
          <OpenSettingsContext.Provider value={openSettings}>
            <MeetingScreen
              meetingId={MEETING_ID}
              jobs={jobs}
              onNotice={vi.fn()}
              onTrash={vi.fn()}
            />
          </OpenSettingsContext.Provider>
        </JobsContext.Provider>
      </I18nProvider>,
    );
    return { user, openSettings };
  }

  it('says the budget stopped the summary, and opens where it is raised', async () => {
    core.summary = null;
    const { user, openSettings } = showInShell([failedJob({ errorCode: 'budget_exceeded' })]);
    const summary = await screen.findByRole('region', { name: 'Summary' });
    expect(within(summary).getByText(/budget is used up/)).toBeInTheDocument();
    // The code is a quiet line of its own, not part of the sentence.
    expect(within(summary).getByText('Code: budget_exceeded')).toBeInTheDocument();
    await user.click(within(summary).getByRole('button', { name: 'Raise the budget' }));
    expect(openSettings).toHaveBeenCalledWith('providers');
    await user.click(within(summary).getByRole('button', { name: 'Try again' }));
    expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'job-1' } }]);
  });

  it('keeps the generic message and Try again for a code it does not know', async () => {
    core.summary = null;
    showInShell([failedJob({ errorCode: 'something_new' })]);
    const summary = await screen.findByRole('region', { name: 'Summary' });
    expect(within(summary).getByText(/The summary failed/)).toBeInTheDocument();
    expect(within(summary).getByRole('button', { name: 'Try again' })).toBeInTheDocument();
    expect(within(summary).queryByRole('button', { name: /Open|Raise|Download/ })).toBeNull();
  });

  it('offers to choose a model while the summary waits for one', async () => {
    core.summary = null;
    const { user, openSettings } = showInShell([
      failedJob({ state: 'queued', errorCode: 'no_model_for_task' }),
    ]);
    const summary = await screen.findByRole('region', { name: 'Summary' });
    expect(within(summary).getByText(/No model is chosen for summaries/)).toBeInTheDocument();
    await user.click(within(summary).getByRole('button', { name: 'Open Providers and models' }));
    expect(openSettings).toHaveBeenCalledWith('providers');
  });

  it('offers to download the transcription model, and Try again', async () => {
    core.summary = null;
    core.meeting = meeting({ status: 'failed', errorCode: 'model_missing', segments: [] });
    const { user, openSettings } = showInShell([
      failedJob({ kind: 'transcribe', errorCode: 'model_missing' }),
    ]);
    await user.click(await screen.findByRole('button', { name: 'Download the model' }));
    expect(openSettings).toHaveBeenCalledWith('transcription');
    expect(screen.getByRole('button', { name: 'Try again' })).toBeInTheDocument();
    expect(screen.getByText('Code: model_missing')).toBeInTheDocument();
  });

  it("tries the curator's failed reading again, and names why it failed", async () => {
    core.knowledge = knowledge({
      curator: 'failed',
      curatorJobId: 'job-4',
      items: [],
      projects: [],
      people: [],
    });
    const { user, openSettings } = showInShell([
      failedJob({ id: 'job-4', kind: 'curate', errorCode: 'auth_failed' }),
    ]);
    const aside = await screen.findByRole('complementary', { name: /curator.s work/ });
    expect(await within(aside).findByText(/refused the curator/)).toBeInTheDocument();
    await user.click(within(aside).getByRole('button', { name: 'Open Providers and models' }));
    expect(openSettings).toHaveBeenCalledWith('providers');
    await user.click(within(aside).getByRole('button', { name: /^Try again/ }));
    expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'job-4' } }]);
  });

  it("names why the curator's reading failed after a restart, from what the core stored", async () => {
    // #380: the job is not in this session's list; the read model keeps its code.
    core.knowledge = knowledge({
      curator: 'failed',
      curatorJobId: 'job-4',
      curatorErrorCode: 'auth_failed',
      items: [],
      projects: [],
      people: [],
    });
    const { user, openSettings } = showInShell([]);
    const aside = await screen.findByRole('complementary', { name: /curator.s work/ });
    expect(await within(aside).findByText(/refused the curator/)).toBeInTheDocument();
    expect(within(aside).getByText('Code: auth_failed')).toBeInTheDocument();
    await user.click(within(aside).getByRole('button', { name: 'Open Providers and models' }));
    expect(openSettings).toHaveBeenCalledWith('providers');
    await user.click(within(aside).getByRole('button', { name: /^Try again/ }));
    expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'job-4' } }]);
  });

  it('says why the summary failed after a restart, from the failures the core still offers', async () => {
    // #380: the list read at start holds the failure of an earlier run.
    core.summary = null;
    const { user } = showInShell([failedJob({ id: 'job-9', errorCode: 'auth_failed' })]);
    const summary = await screen.findByRole('region', { name: 'Summary' });
    expect(within(summary).getByText('Code: auth_failed')).toBeInTheDocument();
    await user.click(within(summary).getByRole('button', { name: 'Try again' }));
    expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'job-9' } }]);
  });

  it("tries the curator's failed reading again without a stored reason, with the generic message", async () => {
    core.knowledge = knowledge({
      curator: 'failed',
      curatorJobId: 'job-4',
      items: [],
      projects: [],
      people: [],
    });
    const { user } = showInShell([]);
    const aside = await screen.findByRole('complementary', { name: /curator.s work/ });
    expect(await within(aside).findByText(/couldn't read this source/)).toBeInTheDocument();
    await user.click(within(aside).getByRole('button', { name: /^Try again/ }));
    expect(commands('retry_job')).toEqual([{ cmd: 'retry_job', args: { id: 'job-4' } }]);
  });
});
