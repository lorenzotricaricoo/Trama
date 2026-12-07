import { screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { choices } from './choices';
import { commands } from '../test/core';
import {
  core,
  SUBJECT,
  t,
  doubt,
  NEW_PROJECT,
  SAME_PERSON,
  PEOPLE,
  PROJECTS,
  SOMEONE,
  renderScreen,
  heading,
} from './fixtures';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

beforeEach(() => {
  core.calls = [];
  core.doubts = [NEW_PROJECT, SAME_PERSON];
  core.tauri = false;
  core.failing = new Set();
  core.holding = false;
  core.held = [];
  core.skipFailsLater = false;
  core.people = PEOPLE;
  core.projects = PROJECTS;
  core.codes = new Map();
  core.together = new Map();
});

describe('Another person or project (#148)', () => {
  const picker = (name: string | RegExp) => screen.findByRole('group', { name });
  const options = (list: HTMLElement) =>
    within(list)
      .getAllByRole('option')
      .map((option) => option.querySelector('.ds-pick-name')?.textContent);

  beforeEach(() => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
  });

  it('offers a third answer to a same-person doubt, and in Italian', () => {
    expect(choices(t, SAME_PERSON).at(-1)).toMatchObject({
      option: 'other',
      label: "It's someone else…",
      pick: true,
    });
    const tIt = createTranslate(createBundle('it'));
    expect(choices(tIt, SAME_PERSON).at(-1)?.label).toBe('È un’altra persona…');
    expect(choices(tIt, NEW_PROJECT).at(-1)?.label).toBe('Un altro progetto…');
  });

  it('answers with another person found by a search', async () => {
    core.doubts = [SOMEONE];
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    const group = await picker('Who is “Marco B.”?');
    const search = within(group).getByLabelText('Search people');
    await waitFor(() => expect(search).toHaveFocus());
    const list = within(group).getByRole('listbox', { name: 'People' });
    // The people the doubt is about are not offered again.
    await waitFor(() => expect(options(list)).toEqual(['Anna Rossi', 'Luca Verdi']));

    // An alias finds the person too.
    await user.keyboard('annina');
    await waitFor(() => expect(options(list)).toEqual(['Anna Rossi']));
    await user.keyboard('{ArrowDown}{Enter}');

    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd2',
      option: 'other',
      project: null,
      other: { ids: ['anna'], newName: null },
    });
    expect(screen.getByRole('status')).toHaveTextContent('Answered: Anna Rossi');
    await user.click(screen.getByRole('button', { name: /^Undo/ }));
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd2' }));
  });

  it('adds someone new with the name typed', async () => {
    core.doubts = [SOMEONE];
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.click(screen.getByRole('button', { name: /It's someone else/ }));
    const group = await picker('Who is “Marco B.”?');
    const list = within(group).getByRole('listbox', { name: 'People' });
    await waitFor(() => expect(options(list)).toHaveLength(2));
    await user.keyboard('Marco  Bellini');
    await waitFor(() => expect(options(list)).toEqual(['Add “Marco Bellini” as a new person']));
    // A name somebody already goes by is that person, not a new one.
    await user.clear(within(group).getByLabelText(/^Search/));
    await user.keyboard('annina');
    await waitFor(() => expect(options(list)).toEqual(['Anna Rossi']));
    await user.clear(within(group).getByLabelText(/^Search/));
    await user.keyboard('Marco Bellini');
    await user.click(await within(list).findByRole('option', { name: /Marco Bellini/ }));

    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args.other).toEqual({ ids: [], newName: 'Marco Bellini' });
  });

  it('goes back with Escape, without answering, to the option it came from', async () => {
    core.doubts = [SOMEONE];
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    await picker('Who is “Marco B.”?');
    await user.keyboard('{Escape}');
    const back = await screen.findByRole('button', { name: /It's someone else/ });
    await waitFor(() => expect(back).toHaveFocus());
    expect(commands('answer_doubt')).toHaveLength(0);
    expect(screen.queryByRole('group', { name: 'Who is “Marco B.”?' })).not.toBeInTheDocument();
  });

  it('ticks two projects, one of them new, and confirms with ⌘↵', async () => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    const list = within(group).getByRole('listbox', { name: 'Projects' });
    // An archived project is not offered.
    await waitFor(() => expect(options(list)).toEqual(['Orsa', 'Website', 'Legal review']));
    expect(within(group).getByRole('button', { name: /Choose a project/ })).toBeDisabled();

    await user.keyboard('web{Enter}');
    await user.clear(within(group).getByLabelText(/^Search/));
    await user.keyboard('Contracts 2027');
    await user.click(await within(list).findByRole('option', { name: /Contracts 2027/ }));
    const chosen = within(group).getByRole('group', { name: 'Chosen' });
    expect(within(chosen).getByRole('button', { name: 'Remove Website' })).toBeInTheDocument();
    expect(
      within(chosen).getByRole('button', { name: 'Remove Contracts 2027' }),
    ).toBeInTheDocument();

    await user.keyboard('{Meta>}{Enter}{/Meta}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd1',
      option: 'other',
      project: null,
      other: { ids: ['website'], newName: 'Contracts 2027' },
    });
  });

  it.each(['Meta', 'Control'])('confirms the ticked projects with %s+Enter', async (key) => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    await picker('Which projects does this source belong to?');
    await user.keyboard('web{Enter}');
    await user.keyboard(`{${key}>}{Enter}{/${key}}`);
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args.other).toEqual({ ids: ['website'], newName: null });
  });

  it('brings back the cards set aside when another project settles nothing else', async () => {
    // Moved to an existing project, d1 answers no new project: the core settles d1 alone.
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, sibling, SAME_PERSON];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    await user.keyboard('web{Enter}');
    await user.keyboard('{Meta>}{Enter}{/Meta}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args.other).toEqual({ ids: ['website'], newName: null });
    // d3 is back in its place, before d2: the next answer is d3's.
    await waitFor(() => expect(group).not.toBeInTheDocument());
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd3']);
  });

  it('takes a project out again with its chip', async () => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    const list = within(group).getByRole('listbox', { name: 'Projects' });
    await user.click(await within(list).findByRole('option', { name: /Orsa/ }));
    await user.click(within(list).getByRole('option', { name: /Legal review/ }));
    await user.click(within(group).getByRole('button', { name: 'Remove Orsa' }));
    await user.click(within(group).getByRole('button', { name: /Assign to 1 project/ }));
    await waitFor(() =>
      expect(commands('answer_doubt')[0]?.args.other).toEqual({ ids: ['legal'], newName: null }),
    );
  });

  it('says when the people cannot be read, and reads them again', async () => {
    core.doubts = [SOMEONE];
    core.failing.add('list_people');
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    const group = await picker('Who is “Marco B.”?');
    expect(await within(group).findByText('Couldn’t read the people.')).toBeInTheDocument();
    // Never an empty list.
    expect(within(group).queryByRole('listbox')).not.toBeInTheDocument();

    core.failing.delete('list_people');
    await user.click(within(group).getByRole('button', { name: 'Try again' }));
    const list = await within(group).findByRole('listbox', { name: 'People' });
    await waitFor(() => expect(options(list)).toEqual(['Anna Rossi', 'Luca Verdi']));
  });

  it('says so when the library has nobody else', async () => {
    core.doubts = [SOMEONE];
    core.people = PEOPLE.slice(0, 2);
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    const group = await picker('Who is “Marco B.”?');
    expect(
      await within(group).findByText('No other people yet. Type a name to add one.'),
    ).toBeInTheDocument();
    await user.keyboard('zzz');
    expect(await within(group).findByText(/Add “zzz” as a new person/)).toBeInTheDocument();
  });

  it('keeps the choice when the answer cannot be saved', async () => {
    core.doubts = [SOMEONE];
    core.failing.add('answer_doubt');
    const { user, onNotice } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    let group = await picker('Who is “Marco B.”?');
    await user.click(await within(group).findByRole('option', { name: /Luca Verdi/ }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );

    group = await picker('Who is “Marco B.”?');
    expect(within(group).getByRole('alert')).toHaveTextContent('Couldn’t save this answer.');
    const again = within(group).getByRole('button', { name: "It's Luca Verdi" });
    core.failing.delete('answer_doubt');
    await user.click(again);
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt')[1]?.args.other).toEqual({ ids: ['luca'], newName: null });
  });

  it('gives the chosen person again with ↵ after an answer that failed', async () => {
    core.doubts = [SOMEONE];
    core.failing.add('answer_doubt');
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    await picker('Who is “Marco B.”?');
    await user.keyboard('luca{Enter}');
    const group = await picker('Who is “Marco B.”?');
    await within(group).findByRole('alert');
    core.failing.delete('answer_doubt');
    // The row chosen before is still chosen: ↵ on it answers, it does not let it go.
    await user.clear(within(group).getByLabelText('Search people'));
    await user.keyboard('luca{Enter}');
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt')[1]?.args.other).toEqual({ ids: ['luca'], newName: null });
  });

  it('lets the failed choice go when the picker is left with Esc', async () => {
    core.doubts = [SOMEONE];
    core.failing.add('answer_doubt');
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    let group = await picker('Who is “Marco B.”?');
    await user.click(await within(group).findByRole('option', { name: /Luca Verdi/ }));
    group = await picker('Who is “Marco B.”?');
    expect(await within(group).findByRole('alert')).toBeInTheDocument();
    await user.keyboard('{Escape}');
    await user.click(await screen.findByRole('button', { name: /It's someone else/ }));
    group = await picker('Who is “Marco B.”?');
    expect(within(group).queryByRole('alert')).not.toBeInTheDocument();
  });

  it('starts an assignment with its proposed project ticked, so both can be chosen', async () => {
    const assignment = doubt({
      id: 'd6',
      kind: 'assignment',
      subject: {
        ...SUBJECT,
        project: { name: 'Orsa', description: '', icon: 'cube', color: 'pc5' },
        preselected: ['orsa'],
      },
    });
    core.doubts = [assignment];
    const { user } = renderScreen();
    await heading('Does this source belong to “Orsa”?');
    await user.click(screen.getByRole('button', { name: /Another project/ }));
    const group = await picker('Which projects does this source belong to?');
    const list = within(group).getByRole('listbox', { name: 'Projects' });
    expect(await within(list).findByRole('option', { name: /^Orsa/ })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await user.click(within(list).getByRole('option', { name: /Website/ }));
    await user.click(within(group).getByRole('button', { name: /Assign to 2 projects/ }));
    await waitFor(() =>
      expect(commands('answer_doubt')[0]?.args.other).toEqual({
        ids: ['orsa', 'website'],
        newName: null,
      }),
    );
  });

  it('says a name belongs to an archived project rather than make it again', async () => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    await within(group).findByRole('option', { name: /Website/ });
    await user.keyboard('old intranet');
    expect(
      await within(group).findByText(
        '“Old intranet” is an archived project. Take it out of the archive to choose it.',
      ),
    ).toBeInTheDocument();
    expect(within(group).queryByRole('option', { name: /Create the project/ })).toBeNull();
  });

  it('says that a second new project takes the place of the first', async () => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    const list = within(group).getByRole('listbox', { name: 'Projects' });
    await within(list).findByRole('option', { name: /Website/ });
    await user.keyboard('Alpha');
    await user.click(
      await within(list).findByRole('option', { name: /Create the project “Alpha”/ }),
    );
    await user.clear(within(group).getByLabelText(/^Search/));
    await user.keyboard('Beta');
    expect(
      await within(list).findByRole('option', {
        name: /Create the project “Beta”.*Instead of “Alpha”: one new project at a time\./,
      }),
    ).toBeInTheDocument();
  });

  it('reads the doubts again when one changed meanwhile, instead of asking to try again', async () => {
    core.doubts = [SOMEONE];
    core.codes.set('answer_doubt', 'doubt_changed');
    const { user, onNotice } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    const group = await picker('Who is “Marco B.”?');
    await user.click(await within(group).findByRole('option', { name: /Luca Verdi/ }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith('This doubt changed meanwhile, so I read it again.'),
    );
    expect(onNotice).not.toHaveBeenCalledWith("Couldn't save the answer. Try again.");
    await waitFor(() => expect(commands('list_doubts').length).toBeGreaterThan(1));
    expect(screen.queryByRole('group', { name: 'Who is “Marco B.”?' })).not.toBeInTheDocument();
  });

  it('says in the picker that the new name is someone’s', async () => {
    core.doubts = [SOMEONE];
    core.codes.set('answer_doubt', 'name_taken');
    const { user, onNotice } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    let group = await picker('Who is “Marco B.”?');
    await within(group).findByRole('option', { name: /Luca Verdi/ });
    await user.keyboard('Giulia Neri');
    await user.click(await within(group).findByRole('option', { name: /Giulia Neri/ }));
    group = await picker('Who is “Marco B.”?');
    expect(await within(group).findByRole('alert')).toHaveTextContent(
      '“Giulia Neri” is already a name in the library: choose it from the list.',
    );
    expect(onNotice).not.toHaveBeenCalled();
  });
});
