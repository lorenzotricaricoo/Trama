import { EditorView } from '@codemirror/view';
import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { Project, SourceKnowledge } from '../knowledge/api';
import type { Note } from './api';
import NoteScreen from './NoteScreen';
import { changed, commands, fakeCore, unexpected } from '../test/core';

/** A core in memory, behind the commands of `notes.rs` and `source_knowledge.rs`. */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  body: '',
  knowledge: null as SourceKnowledge | null,
  /** What the curator says once the note is saved again: an edit after it read it. */
  afterSave: null as SourceKnowledge | null,
  /** The note cannot be read. */
  noteFails: false,
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
};

const NOTE_ID = 'note-1';

const BODY = [
  '# Roles for Atlas',
  '',
  'No local passwords: everything goes through the company SSO.',
  '',
  '- [ ] Ask Giulia for the list of groups',
].join('\n');

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

fakeCore(
  core,
  (cmd, args) => {
    switch (cmd) {
      case 'get_note':
        if (core.noteFails) return Promise.reject(new Error('disk busy'));
        return Promise.resolve({
          id: NOTE_ID,
          title: 'Roles',
          body: core.body,
          versionNumber: 2,
          occurredAt: new Date(2026, 10, 27, 9, 40).getTime(),
          createdAt: 0,
          updatedAt: 0,
          name: 'Roles',
        } satisfies Note);
      case 'save_note':
        core.body = String(args.body);
        if (core.afterSave) core.knowledge = core.afterSave;
        return Promise.resolve({ versionNumber: 3, savedAt: 0 });
      case 'get_source_knowledge':
        return core.knowledge
          ? Promise.resolve(core.knowledge)
          : Promise.reject(new Error('no knowledge'));
      case 'assign_source_project':
      case 'unassign_source_project':
        return Promise.resolve('change-1');
      case 'update_item':
        return Promise.resolve('change-fix');
      default:
        return unexpected(cmd);
    }
  },
  { listeners: core.handlers },
);

/** Announces a change of the knowledge, as the core does after a write. */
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

const HOSTING: Project = { ...ATLAS, id: 'p2', name: 'Hosting', icon: 'cloud-arrow-up' };

const QUOTE = 'No local passwords: everything goes through the company SSO.';

function knowledge(overrides: Partial<SourceKnowledge> = {}): SourceKnowledge {
  const start = BODY.indexOf(QUOTE);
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
        kind: 'decision',
        text: 'Sign-in only through the company SSO',
        state: 'open',
        projectId: 'p1',
        ownerId: null,
        dueOn: null,
        decidedOn: null,
        closedBy: null,
        confident: true,
        createdAt: 0,
        citations: [
          {
            sourceId: NOTE_ID,
            role: 'opened',
            atMs: null,
            quote: QUOTE,
            charStart: start,
            charEnd: start + QUOTE.length,
            page: null,
          },
        ],
      },
    ],
    ...overrides,
  };
}

function show() {
  const user = userEvent.setup();
  const props = {
    onNotice: vi.fn(),
    onCreated: vi.fn(),
    onOpenProject: vi.fn(),
    onOpenPerson: vi.fn(),
    onTrash: vi.fn(),
  };
  render(
    <I18nProvider locale="en">
      <NoteScreen noteId={NOTE_ID} entry={1} jobs={[]} projects={[ATLAS, HOSTING]} {...props} />
    </I18nProvider>,
  );
  return { user, ...props };
}

const aside = () => screen.findByRole('complementary', { name: /curator.s work/ });

async function editorView(): Promise<EditorView> {
  const content = await screen.findByRole('textbox', { name: 'Note text', hidden: true });
  const view = EditorView.findFromDOM(content);
  if (!view) throw new Error('no editor view');
  return view;
}

beforeAll(async () => {
  // jsdom has no layout: CodeMirror measures ranges to scroll a selection into view.
  const empty = () => ({ x: 0, y: 0, width: 0, height: 0, top: 0, left: 0, right: 0, bottom: 0 });
  Range.prototype.getClientRects ??= () => Object.assign([], { item: () => null }) as never;
  Range.prototype.getBoundingClientRect ??= () => ({ ...empty(), toJSON: empty }) as DOMRect;
  await import('./NoteScreen');
}, 30_000);

beforeEach(() => {
  core.calls.length = 0;
  core.body = BODY;
  core.knowledge = null;
  core.afterSave = null;
  core.noteFails = false;
  localStorage.clear();
});

describe('Note page: the curator (phase 2)', () => {
  it('lists what the curator extracted, and a passage is selected in the editor', async () => {
    core.knowledge = knowledge();
    const { user } = show();
    const column = await aside();
    const extracted = within(column).getByRole('region', { name: 'Extracted by the curator' });
    expect(within(extracted).getByText('Decision')).toBeInTheDocument();
    expect(within(extracted).getByText(/Sign-in only through the company SSO/)).toBeInTheDocument();
    // The note opens as it reads; the passage brings the text back, selected.
    expect(screen.getByRole('radio', { name: 'Preview' })).toBeChecked();
    await user.click(
      within(extracted).getByRole('button', { name: `Open the passage “${QUOTE}”` }),
    );
    expect(screen.getByRole('radio', { name: 'Write' })).toBeChecked();
    const view = await editorView();
    await waitFor(() => {
      const { from, to } = view.state.selection.main;
      expect(view.state.sliceDoc(from, to)).toBe(QUOTE);
    });
    expect(view.hasFocus).toBe(true);
  });

  it('corrects a decision from the tile’s menu, and keeps its passage', async () => {
    core.knowledge = knowledge();
    const { user, onNotice } = show();
    const column = await aside();
    const extracted = within(column).getByRole('region', { name: 'Extracted by the curator' });
    await user.click(
      within(extracted).getByRole('button', {
        name: 'More on “Sign-in only through the company SSO”',
      }),
    );
    await user.click(screen.getByRole('menuitem', { name: 'Edit text' }));
    const field = screen.getByRole('textbox', { name: 'Text of the item' });
    await user.clear(field);
    await user.type(field, 'Sign-in through the SSO{Enter}');
    await waitFor(() =>
      expect(commands('update_item')[0]?.args).toEqual({
        id: 'i1',
        correction: { field: 'text', text: 'Sign-in through the SSO' },
      }),
    );
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith('Text changed', expect.anything()));
    expect(
      within(extracted).getByRole('button', { name: `Open the passage “${QUOTE}”` }),
    ).toBeInTheDocument();
  });

  it('selects the passage of a note imported with Windows line ends', async () => {
    // The core counts the `\r` of each line end; the editor turns `\r\n` into `\n`.
    core.body = BODY.replaceAll('\n', '\r\n');
    const stale = 'what the curator read once';
    const start = Array.from(core.body).length - 'Ask Giulia for the list of groups'.length;
    const end = start + 'Ask Giulia'.length;
    const item = knowledge().items[0];
    core.knowledge = knowledge({
      curator: 'stale',
      items: [
        {
          ...item!,
          citations: [
            {
              sourceId: NOTE_ID,
              role: 'opened',
              atMs: null,
              quote: stale,
              charStart: start,
              charEnd: end,
              page: null,
            },
          ],
        },
      ],
    });
    const { user } = show();
    const column = await aside();
    await user.click(within(column).getByRole('button', { name: `Open the passage “${stale}”` }));
    const view = await editorView();
    await waitFor(() => {
      const { from, to } = view.state.selection.main;
      expect(view.state.sliceDoc(from, to)).toBe('Ask Giulia');
    });
  });

  it('names the passage for a screen reader with spaces, not the separator shown', async () => {
    const quote = '## Roles for Atlas\n- [ ] Ask Giulia';
    const item = knowledge().items[0];
    core.knowledge = knowledge({
      items: [
        {
          ...item!,
          citations: [
            {
              sourceId: NOTE_ID,
              role: 'opened',
              atMs: null,
              quote,
              charStart: 0,
              charEnd: 1,
              page: null,
            },
          ],
        },
      ],
    });
    show();
    const column = await aside();
    expect(
      within(column).getByRole('button', { name: 'Open the passage “Roles for Atlas Ask Giulia”' }),
    ).toBeInTheDocument();
  });

  it('finds the passage where it moved, and says so when it is gone', async () => {
    // Text written above the passage since the curator read it.
    core.body = `A new first line.\n\n${BODY}`;
    core.knowledge = knowledge({ curator: 'stale' });
    const { user, onNotice } = show();
    const column = await aside();
    expect(within(column).getByText(/earlier version of the note/)).toBeInTheDocument();
    const passage = within(column).getByRole('button', { name: /Open the passage/ });
    await user.click(passage);
    const view = await editorView();
    await waitFor(() => {
      const { from, to } = view.state.selection.main;
      expect(view.state.sliceDoc(from, to)).toBe(QUOTE);
    });

    act(() => view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: 'Gone' } }));
    await user.click(passage);
    expect(onNotice).toHaveBeenCalledWith('This passage is no longer in the note.');
  });

  it('says kindly that the curator has not read the note yet', async () => {
    core.knowledge = knowledge({ curator: 'none', items: [], projects: [], people: [] });
    show();
    const column = await aside();
    expect(
      within(column).getByText(/the curator reads a note once you've let it rest/),
    ).toHaveAttribute('role', 'status');
    expect(within(column).getByText('Nobody mentioned.')).toBeInTheDocument();
  });

  it('reads the column again after an edit: it belongs to an earlier version', async () => {
    core.knowledge = knowledge();
    core.afterSave = knowledge({ curator: 'stale' });
    show();
    const column = await aside();
    expect(within(column).queryByText(/earlier version/)).not.toBeInTheDocument();
    const view = await editorView();
    act(() => view.dispatch({ changes: { from: view.state.doc.length, insert: '\nMore.' } }));
    await waitFor(() => expect(commands('save_note')).toHaveLength(1));
    expect(await within(column).findByText(/earlier version of the note/)).toBeInTheDocument();
    // The items found in the earlier version still show.
    expect(within(column).getByText(/Sign-in only through the company SSO/)).toBeInTheDocument();
  });

  it('shows the projects under the title, and links the note to another', async () => {
    core.knowledge = knowledge();
    const { user, onOpenProject, onNotice } = show();
    const column = await aside();
    const chips = screen.getAllByRole('button', { name: 'Atlas' });
    // One under the title, one in the column.
    expect(chips).toHaveLength(2);
    await user.click(chips[0]!);
    expect(onOpenProject).toHaveBeenCalledWith('p1');

    const links = within(column).getByRole('region', { name: 'Linked to' });
    await user.click(within(links).getByRole('button', { name: 'Add to a project' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Hosting' }));
    await waitFor(() =>
      expect(commands('assign_source_project')[0]?.args).toEqual({
        sourceId: NOTE_ID,
        projectId: 'p2',
      }),
    );
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith('Added to Hosting.', expect.anything()),
    );
  });

  it('reads the column once after a save, not after every autosave (FE-19)', async () => {
    core.knowledge = knowledge();
    core.afterSave = knowledge({ curator: 'stale' });
    show();
    await aside();
    expect(commands('get_source_knowledge')).toHaveLength(1);
    const view = await editorView();
    // Each save writes a version: the core announces a change of the sources, as it does.
    const save = async (text: string, saves: number) => {
      act(() => view.dispatch({ changes: { from: view.state.doc.length, insert: text } }));
      await waitFor(() => expect(commands('save_note')).toHaveLength(saves));
      // The save is over: whether to read the column again was decided.
      await waitFor(() =>
        expect(document.querySelector('.note-status')).toHaveAttribute('data-status', 'saved'),
      );
      changed(['sources']);
    };
    await save('\nMore.', 1);
    await waitFor(() => expect(commands('get_source_knowledge')).toHaveLength(2));

    // The column now says it belongs to an earlier version: more saves don't read it again.
    await save('\nAgain.', 2);
    await save('\nOnce more.', 3);
    // A read the last announcement started would be queued by now: let it run first.
    await act(async () => {});
    expect(commands('get_source_knowledge')).toHaveLength(2);
  });

  it('says when the curator column cannot be read, never that it is empty (FE-08)', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.knowledge = null;
    const { user } = show();
    const column = await aside();
    const alert = await within(column).findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t read what the curator extracted.');
    expect(within(column).queryByText('Nobody mentioned.')).not.toBeInTheDocument();

    core.knowledge = knowledge();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(
      await within(await aside()).findByText(/Sign-in only through the company SSO/),
    ).toBeInTheDocument();
  });

  it('refreshes the column when the curator finishes, leaving the text being written alone', async () => {
    core.knowledge = knowledge({ curator: 'none', items: [], projects: [], people: [] });
    const { user } = show();
    const column = await aside();
    await user.click(screen.getByRole('radio', { name: 'Write' }));
    const view = await editorView();
    act(() => view.dispatch({ changes: { from: view.state.doc.length, insert: '\nTyping' } }));

    core.knowledge = knowledge();
    changed(['items']);
    expect(
      await within(column).findByText(/Sign-in only through the company SSO/),
    ).toBeInTheDocument();
    expect(view.state.doc.toString()).toBe(`${BODY}\nTyping`);
    // The note itself is not read again: its text belongs to the editor.
    expect(commands('get_note')).toHaveLength(1);
  });

  it('says the note could not be read, never an empty note (FE-08)', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.noteFails = true;
    core.knowledge = knowledge();
    const { user } = show();
    const title = await screen.findByRole('heading', {
      level: 1,
      name: /This note can.t be opened/,
    });
    const alert = title.closest<HTMLElement>('[role="alert"]')!;
    expect(alert).toHaveTextContent('It could not be read just now.');
    expect(screen.queryByRole('textbox', { name: 'Note text', hidden: true })).toBeNull();

    core.noteFails = false;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('heading', { level: 1, name: /Roles/ })).toBeInTheDocument();
  });

  it('closes the column for the editor, and remembers it', async () => {
    core.knowledge = knowledge();
    const { user } = show();
    await aside();
    const toggle = screen.getByRole('button', { name: "The curator's work" });
    expect(toggle).toHaveAttribute('aria-pressed', 'true');
    await user.click(toggle);
    expect(screen.queryByRole('complementary')).not.toBeInTheDocument();
    expect(toggle).toHaveAttribute('aria-pressed', 'false');
    expect(localStorage.getItem('trama.note.curator')).toBe('closed');
    // From the keyboard too.
    toggle.focus();
    await user.keyboard(' ');
    expect(await aside()).toBeInTheDocument();
    expect(localStorage.getItem('trama.note.curator')).toBe('open');
  });
});
