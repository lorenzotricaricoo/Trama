import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import ProjectScreen from './ProjectScreen';
import { commands } from '../test/core';
import {
  AT_KICKOFF,
  ATLAS,
  core,
  HOSTING,
  KICKOFF,
  NOV,
  overview,
  page,
  renderProject,
  ROLES,
} from './projects.fixtures';

// Not the shared `eventModule`: here the listener goes away when the screen stops listening,
// and the tests see whether a screen still listens.
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: typeof core.knowledge) => {
    if (name === 'knowledge') core.knowledge = handler;
    return () => {
      if (core.knowledge === handler) core.knowledge = undefined;
    };
  },
}));

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));

beforeEach(() => {
  core.calls = [];
  core.page = page();
  core.pageFails = null;
  core.hold = null;
  core.versions = [];
  core.version = {};
  core.projects = [];
});

describe('Project page', () => {
  it('says so when the page could not be saved as Markdown', async () => {
    const { user, onNotice } = renderProject();
    await user.click(await screen.findByRole('button', { name: 'More actions' }));
    await user.click(screen.getByRole('menuitem', { name: 'Save as Markdown…' }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith(
        'Cannot save the file. Check that you can write in that folder, then try again.',
      ),
    );
    expect(commands('save_project_markdown')[0]?.args).toEqual({
      id: 'atlas',
      title: 'Save as Markdown',
      filter: 'Markdown',
    });
  });

  it('updates the open project when a curator commit arrives without navigation', async () => {
    renderProject();
    await screen.findByText('Atlas kickoff');
    core.page = page({ sources: [{ ...KICKOFF, title: 'After curation' }] });
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items', 'projects'] } }));
    expect(await screen.findByText('After curation')).toBeInTheDocument();
  });

  it('shows a failed read as failed, and reads again with Try again', async () => {
    core.pageFails = 'storage';
    const { user } = renderProject();
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Cannot open this project')).toBeInTheDocument();
    expect(within(alert).getByText(/could not be read just now/)).toBeInTheDocument();
    expect(within(alert).queryByText(/may have been removed/)).not.toBeInTheDocument();
    expect(screen.queryByRole('heading', { level: 1, name: /Atlas/ })).not.toBeInTheDocument();

    core.pageFails = null;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('heading', { level: 1, name: /Atlas/ })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('says a project that is gone may have been removed', async () => {
    core.pageFails = 'project_not_found';
    renderProject();
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText(/may have been removed/)).toBeInTheDocument();
    expect(within(alert).getByRole('button', { name: 'Try again' })).toBeInTheDocument();
  });

  it('shows no old page while a failed read is tried again', async () => {
    const { user } = renderProject();
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    core.pageFails = 'storage';
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items'] } }));
    const alert = await screen.findByRole('alert');
    // The retry waits: nothing of the old page shows meanwhile.
    let release = () => {};
    core.pageFails = null;
    core.hold = new Promise<void>((resolve) => (release = resolve));
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(screen.queryByRole('heading', { level: 1, name: /Atlas/ })).not.toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    act(() => release());
    expect(await screen.findByRole('heading', { level: 1, name: /Atlas/ })).toBeInTheDocument();
  });

  it('reads again only for what the page shows', async () => {
    renderProject();
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    const before = commands('get_project_page').length;
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['trash', 'doubts'] } }));
    await act(async () => {});
    expect(commands('get_project_page')).toHaveLength(before);
  });

  it('shows a reread that fails after a change as failed, not the old page', async () => {
    renderProject();
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    core.pageFails = 'storage';
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items'] } }));
    expect(await screen.findByText('Cannot open this project')).toBeInTheDocument();
  });

  it('does not take the note being written to another project, nor back', async () => {
    const user = userEvent.setup();
    const props = {
      projects: [{ ...ATLAS, decisions: 1, openActions: 1, sources: 2 }, HOSTING],
      onNotice: vi.fn(),
      onOpenCitation: vi.fn(),
      onOpenSource: vi.fn(),
      onOpenProject: vi.fn(),
    };
    const { rerender } = render(
      <I18nProvider locale="en">
        <ProjectScreen projectId="atlas" {...props} />
      </I18nProvider>,
    );
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    await user.click(screen.getByRole('button', { name: 'Write' }));
    await user.type(screen.getByRole('textbox', { name: 'Note for the curator' }), 'Only Atlas');

    const show = async (projectId: string) => {
      const reads = commands('get_project_page').length;
      rerender(
        <I18nProvider locale="en">
          <ProjectScreen projectId={projectId} {...props} />
        </I18nProvider>,
      );
      await waitFor(() => expect(commands('get_project_page').length).toBeGreaterThan(reads));
      expect(commands('get_project_page').at(-1)?.args).toMatchObject({ id: projectId });
      await screen.findByRole('heading', { level: 1 });
    };
    await show('hosting');
    expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).toBeNull();
    await show('atlas');
    expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).toBeNull();
  });

  it('keeps the note being written through a failed reread and Try again', async () => {
    const { user } = renderProject();
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    await user.click(screen.getByRole('button', { name: 'Write' }));
    await user.type(
      screen.getByRole('textbox', { name: 'Note for the curator' }),
      'Ask Giulia about the roles',
    );

    core.pageFails = 'storage';
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items'] } }));
    const alert = await screen.findByRole('alert');
    // The failure takes the page's place, the composer with it.
    expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).toBeNull();

    core.pageFails = null;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('textbox', { name: 'Note for the curator' })).toHaveValue(
      'Ask Giulia about the roles',
    );
  });

  it('shows the items in force with their citations', async () => {
    const { user } = renderProject();
    expect(await screen.findByRole('heading', { level: 1, name: /Atlas/ })).toBeInTheDocument();
    expect(screen.getByText('Customer portal with company SSO.')).toBeInTheDocument();
    expect(screen.getByText('OAuth for the SSO')).toBeInTheDocument();
    expect(screen.getByText('Which roles do we need?')).toBeInTheDocument();
    expect(screen.getByText('1 open · 1 closed')).toBeInTheDocument();
    // The closed action is folded under its row (#356).
    await user.click(screen.getByRole('button', { name: '1 closed' }));
    expect(screen.getByText('closed by the curator')).toBeInTheDocument();
    // The sources, numbered as the citations show them.
    expect(screen.getByText('Atlas kickoff', { selector: '.pj-src-name' })).toBeInTheDocument();
    expect(screen.getByText('Notes on roles', { selector: '.pj-src-name' })).toBeInTheDocument();
    expect(screen.getByText('Giulia Rossi', { selector: '.pj-pers-name' })).toBeInTheDocument();
  });

  it('opens the meeting at the minute when a citation is pressed', async () => {
    const { user, onOpenCitation } = renderProject();
    const chip = await screen.findByRole('button', {
      name: 'Citation 1: Atlas kickoff · opens at 12:44',
    });
    await user.click(chip);
    expect(onOpenCitation).toHaveBeenCalledWith(
      expect.objectContaining({ sourceId: 'kickoff', atMs: 764_000 }),
      KICKOFF,
    );
    const passage = screen.getByRole('button', {
      name: 'Citation 2: Notes on roles · opens the quoted passage',
    });
    await user.click(passage);
    expect(onOpenCitation).toHaveBeenLastCalledWith(
      expect.objectContaining({ sourceId: 'roles', quote: 'groups in the token' }),
      ROLES,
    );
  });

  it('renames the project with an Undo in the notice', async () => {
    const { user, onNotice } = renderProject();
    await user.click(await screen.findByRole('button', { name: 'Atlas' }));
    const field = screen.getByRole('textbox', { name: 'Project name' });
    await user.clear(field);
    await user.type(field, 'Atlas portal{Enter}');
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(commands('update_project_details')[0]?.args).toEqual({
      id: 'atlas',
      name: 'Atlas portal',
      icon: null,
      color: null,
    });
    const [text, action] = onNotice.mock.calls[0] as [string, { label: string; run: () => void }];
    expect(text).toBe('Project renamed “Atlas portal”');
    expect(action.label).toBe('Undo');
    action.run();
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'change-1' }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenLastCalledWith(
        'Change undone',
        expect.objectContaining({ label: 'Redo' }),
      ),
    );
  });

  it('merges the project into another one', async () => {
    const { user, onNotice, onOpenProject } = renderProject();
    await user.click(await screen.findByRole('button', { name: 'More actions' }));
    await user.click(screen.getByRole('menuitem', { name: 'Merge into another project…' }));
    const dialog = screen.getByRole('dialog', { name: 'Merge “Atlas” into another project' });
    const merge = within(dialog).getByRole('button', { name: 'Merge' });
    expect(merge).toBeDisabled();
    await user.click(within(dialog).getByRole('button', { name: /Into/ }));
    await user.click(screen.getByRole('option', { name: 'Hosting move' }));
    await user.click(merge);
    await waitFor(() => expect(onOpenProject).toHaveBeenCalledWith('hosting', 'atlas'));
    expect(commands('merge_projects')[0]?.args).toEqual({ id: 'atlas', into: 'hosting' });
    expect(onNotice.mock.calls[0]?.[0]).toBe('“Atlas” merged into “Hosting move”');
  });

  it('opens the page of a person from the people and the owners', async () => {
    const onOpenPerson = vi.fn();
    const { user } = renderProject({ onOpenPerson });
    const aside = await screen.findByRole('complementary', {
      name: 'People, sources and timeline',
    });
    await user.click(within(aside).getByRole('button', { name: /Giulia Rossi/ }));
    expect(onOpenPerson).toHaveBeenCalledWith('giulia');
    await user.click(screen.getByRole('button', { name: 'Giulia Rossi' }));
    expect(onOpenPerson).toHaveBeenCalledTimes(2);
  });

  it('changes the icon and colour from the big icon, with an Undo in the notice (FE-11)', async () => {
    const { user, onNotice } = renderProject();
    await user.click(
      await screen.findByRole('button', { name: 'Change the icon and colour of Atlas' }),
    );
    await user.click(screen.getByRole('radio', { name: 'Amber' }));
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(commands('update_project_details')[0]?.args).toEqual({
      id: 'atlas',
      name: null,
      icon: null,
      color: 'pc5',
    });
    const [text, action] = onNotice.mock.calls[0] as [string, { label: string; run: () => void }];
    expect(text).toBe('Icon and colour of “Atlas” changed');
    expect(action.label).toBe('Undo');
    action.run();
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'change-1' }));
  });

  it('copies a brief with the citations', async () => {
    const { user, onNotice } = renderProject();
    // After userEvent.setup(), which installs a clipboard of its own.
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    await user.click(await screen.findByRole('button', { name: 'Copy brief' }));
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    const text = (writeText.mock.calls[0] as unknown as [string])[0];
    expect(text).toContain('# Atlas');
    expect(text).toContain('- OAuth for the SSO (Nov 27) [1 · 12:44]');
    expect(text).toContain('- [ ] Send the test keys — Giulia Rossi');
    expect(text).toContain('1. Atlas kickoff — meeting, Nov 12');
  });

  it('shows the overview with numbered citations once the curator writes one', async () => {
    core.page = page({ overview: overview(), overviewStatus: 'ready' });
    const { user, onOpenCitation } = renderProject();
    expect(await screen.findByText('Atlas is the customer portal.')).toBeInTheDocument();
    expect(screen.getByText('The SSO goes through OAuth.')).toBeInTheDocument();
    // The description gives way to the overview.
    expect(screen.queryByText('Customer portal with company SSO.')).not.toBeInTheDocument();
    const overviewRegion = screen.getByRole('region', { name: 'Overview' });
    expect(
      within(overviewRegion).getByText('written by the curator from 2 sources · updated Nov 27'),
    ).toBeInTheDocument();
    await user.click(
      within(overviewRegion).getByRole('button', {
        name: 'Citation 2: Notes on roles · opens the quoted passage',
      }),
    );
    expect(onOpenCitation).toHaveBeenCalledWith(expect.objectContaining({ charStart: 10 }), ROLES);
  });

  it('reads the past versions of the overview from its history', async () => {
    const current = overview();
    const first = overview({
      versionId: 'v1',
      number: 1,
      writtenAt: NOV(20),
      sections: [{ key: 'goal', sentences: [{ text: 'Atlas starts.', citations: [AT_KICKOFF] }] }],
    });
    core.page = page({ overview: current, overviewStatus: 'ready' });
    core.versions = [
      { id: 'v2', number: 2, writtenAt: NOV(27), model: 'strong', language: 'en', sentences: 2 },
      { id: 'v1', number: 1, writtenAt: NOV(20), model: 'strong', language: 'en', sentences: 1 },
    ];
    core.version = {
      v2: { overview: current, sources: [KICKOFF, ROLES] },
      v1: { overview: first, sources: [KICKOFF] },
    };
    const { user, onOpenCitation } = renderProject();
    await user.click(await screen.findByRole('button', { name: '2 versions' }));
    const dialog = await screen.findByRole('dialog', {
      name: 'Versions of the overview of Atlas',
    });
    const versions = within(dialog).getByRole('listbox', { name: 'Versions' });
    await waitFor(() =>
      expect(within(versions).getByRole('option', { name: /Version 2/ })).toHaveAttribute(
        'aria-selected',
        'true',
      ),
    );
    expect(await within(dialog).findByText('The SSO goes through OAuth.')).toBeInTheDocument();

    // The keyboard moves to the older version, and shows it as it was written.
    await user.keyboard('{ArrowDown}');
    expect(await within(dialog).findByText('Atlas starts.')).toBeInTheDocument();
    expect(commands('get_page_version').map((call) => call.args.versionId)).toEqual(['v2', 'v1']);

    // A citation of a past version opens its source, and the history closes.
    await user.click(
      within(dialog).getByRole('button', { name: 'Citation 1: Atlas kickoff · opens at 03:20' }),
    );
    expect(onOpenCitation).toHaveBeenCalledWith(AT_KICKOFF, KICKOFF);
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('says why there is no overview yet', async () => {
    renderProject();
    expect(
      await screen.findByText(/No overview yet: choose a model for Pages in Settings/),
    ).toBeInTheDocument();
    // Until then the description stands in.
    expect(screen.getByText('Customer portal with company SSO.')).toBeInTheDocument();
  });

  it('keeps saying "no overview yet" for a page that never had a version', async () => {
    core.page = page({ overviewStatus: 'empty', overviewVersions: null });
    renderProject();
    expect(await screen.findByText(/No overview yet: the curator writes one/)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /version/ })).not.toBeInTheDocument();
  });

  it('reaches the earlier versions of a page with nothing left to say', async () => {
    const first = overview({
      versionId: 'v1',
      number: 1,
      writtenAt: NOV(20),
      sections: [{ key: 'goal', sentences: [{ text: 'Atlas starts.', citations: [AT_KICKOFF] }] }],
    });
    const emptied = overview({ versionId: 'v2', number: 2, sections: [] });
    core.page = page({
      overviewStatus: 'empty',
      overviewVersions: { pageId: 'page-atlas', versionId: 'v2', versions: 2 },
    });
    core.versions = [
      { id: 'v2', number: 2, writtenAt: NOV(27), model: 'strong', language: 'en', sentences: 0 },
      { id: 'v1', number: 1, writtenAt: NOV(20), model: 'strong', language: 'en', sentences: 1 },
    ];
    core.version = {
      v2: { overview: emptied, sources: [] },
      v1: { overview: first, sources: [KICKOFF] },
    };
    const { user } = renderProject();
    expect(await screen.findByText(/Nothing left to say for now/)).toBeInTheDocument();
    expect(screen.queryByText(/No overview yet/)).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: '2 versions' }));
    const dialog = await screen.findByRole('dialog', {
      name: 'Versions of the overview of Atlas',
    });
    // The empty version opens as an empty state, not as sources in the trash.
    expect(
      await within(dialog).findByText('Nothing was left to say when this version was written.'),
    ).toBeInTheDocument();
    expect(within(dialog).queryByRole('alert')).not.toBeInTheDocument();
    expect(within(dialog).queryByText(/is in the trash/)).not.toBeInTheDocument();
    // An older version still reads.
    await user.keyboard('{ArrowDown}');
    expect(await within(dialog).findByText('Atlas starts.')).toBeInTheDocument();
  });

  it('labels a version whose sources are all in the trash differently', async () => {
    const gone = overview({ versionId: 'v2', number: 2, sections: [] });
    core.page = page({
      overviewStatus: 'empty',
      overviewVersions: { pageId: 'page-atlas', versionId: 'v2', versions: 1 },
    });
    core.versions = [
      { id: 'v2', number: 2, writtenAt: NOV(27), model: 'strong', language: 'en', sentences: 3 },
    ];
    core.version = { v2: { overview: gone, sources: [] } };
    const { user } = renderProject();
    await user.click(await screen.findByRole('button', { name: '1 version' }));
    expect(
      await screen.findByText('Every source this version cited is in the trash.'),
    ).toBeInTheDocument();
  });

  it('corrects a decision, a requirement or a question from its menu (#386)', async () => {
    core.projects = [ATLAS, HOSTING];
    const { user, onNotice } = renderProject();
    const decision = (await screen.findByText('OAuth for the SSO')).closest('li')!;
    const menu = within(decision).getByRole('button', { name: 'More on “OAuth for the SSO”' });
    await user.click(menu);
    // A text and a project; no owner nor due date for a decision.
    expect(screen.getAllByRole('menuitem').map((item) => item.textContent)).toEqual([
      'Edit text',
      'Move to project…',
    ]);
    await user.click(screen.getByRole('menuitem', { name: 'Edit text' }));
    const field = within(decision).getByRole('textbox', { name: 'Text of the item' });
    await user.clear(field);
    await user.type(field, 'OAuth with PKCE for the SSO{Enter}');
    await waitFor(() =>
      expect(commands('update_item')[0]?.args).toEqual({
        id: 'd1',
        correction: { field: 'text', text: 'OAuth with PKCE for the SSO' },
      }),
    );
    expect(onNotice).toHaveBeenCalledWith(
      'Text changed',
      expect.objectContaining({ label: 'Undo' }),
    );
    await waitFor(() => expect(menu).toHaveFocus());

    const question = screen.getByText('Which roles do we need?').closest('li')!;
    await user.click(
      within(question).getByRole('button', { name: 'More on “Which roles do we need?”' }),
    );
    await user.click(screen.getByRole('menuitem', { name: 'Move to project…' }));
    await user.click(await screen.findByRole('option', { name: 'Hosting move' }));
    await waitFor(() =>
      expect(commands('update_item')[1]?.args).toEqual({
        id: 'q1',
        correction: { field: 'project', id: 'hosting' },
      }),
    );
    expect(onNotice).toHaveBeenCalledWith(
      'Moved to Hosting move',
      expect.objectContaining({ label: 'Undo' }),
    );
  });

  it('says when the curator is writing the overview, in Italian too', async () => {
    core.page = page({ overviewStatus: 'writing' });
    render(
      <I18nProvider locale="it">
        <ProjectScreen
          projectId="atlas"
          projects={[]}
          onNotice={vi.fn()}
          onOpenCitation={vi.fn()}
          onOpenSource={vi.fn()}
          onOpenProject={vi.fn()}
        />
      </I18nProvider>,
    );
    expect(
      await screen.findByText('Il curatore sta scrivendo la panoramica dalle ultime fonti.'),
    ).toBeInTheDocument();
  });
});
