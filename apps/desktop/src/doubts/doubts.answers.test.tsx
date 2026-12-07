import { act, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { commands } from '../test/core';
import {
  core,
  SYNC,
  doubt,
  NEW_PROJECT,
  SAME_PERSON,
  PEOPLE,
  PROJECTS,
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

describe('Doubts (flow F5)', () => {
  it('shows one card: the source, the question, the quotes and the answers', async () => {
    const { user, onOpenCitation, onOpenSource } = renderScreen();
    const card = (await heading('Create the project “Contract renewals”?')).closest('article');
    expect(card).not.toBeNull();
    const top = within(card as HTMLElement);
    expect(screen.getByText('1 of 2')).toBeInTheDocument();
    expect(top.getByText('Contract renewals')).toBeInTheDocument();
    expect(top.getByText('we have to look at the contracts again in January')).toBeInTheDocument();
    const create = top.getByRole('button', { name: /Yes, create the project/ });
    expect(create).toHaveTextContent('my proposal');
    expect(top.getByRole('button', { name: /Yes, but change the name/ })).toBeInTheDocument();
    expect(top.getByRole('button', { name: /No, it isn't a project/ })).toBeInTheDocument();
    // The card below is seen, not reached.
    expect(screen.getByText(/“Marco B.” and “Marco Bassi”/).closest('article')).toHaveAttribute(
      'aria-hidden',
      'true',
    );

    await user.click(top.getByRole('button', { name: 'Open Weekly sync at 11:30' }));
    expect(onOpenCitation).toHaveBeenCalledWith(NEW_PROJECT.quotes[0], SYNC);
    await user.click(top.getByRole('link', { name: 'Weekly sync' }));
    expect(onOpenSource).toHaveBeenCalledWith(SYNC);
  });

  it('accepts the proposal with →, then the next card comes up', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading('Are “Marco B.” and “Marco Bassi” the same person?')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd1',
      option: 'yes',
      project: null,
      other: null,
    });
    expect(screen.getByRole('status')).toHaveTextContent('Answered: Yes, create the project');
    expect(screen.getByText('2 of 2')).toBeInTheDocument();
  });

  it('answers with the number keys', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('3');
    await heading(/Marco B./);
    await user.keyboard('1');
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.option)).toEqual([
      'no',
      'person:marco',
    ]);
    expect(screen.getByText('2 of 2 resolved')).toBeInTheDocument();
  });

  it('skips with ←, and Z brings the card back', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await heading(/Marco B./);
    await waitFor(() => expect(commands('skip_doubt')[0]?.args).toEqual({ id: 'd1' }));

    await user.keyboard('z');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await waitFor(() => expect(commands('reopen_doubt')[0]?.args).toEqual({ id: 'd1' }));
  });

  it('takes an answer back with Undo', async () => {
    const { user } = renderScreen();
    await user.click(await screen.findByRole('button', { name: /Accept the proposal/ }));
    await heading(/Marco B./);
    await user.click(screen.getByRole('button', { name: /^Undo/ }));
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd1' }));
    expect(screen.getByRole('status')).toHaveTextContent('Choice undone');
  });

  it('settles the same new project proposed for another source with one answer', async () => {
    const other = doubt({
      ...NEW_PROJECT,
      id: 'd3',
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'contract  RENEWALS', description: '', icon: null, color: null },
      },
    });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, other, SAME_PERSON];
    core.together.set('d1', ['d3']);
    const { user } = renderScreen();
    await heading(/Create the project/);
    expect(screen.getByText('1 of 3')).toBeInTheDocument();
    const sibling = /contract\s+RENEWALS/;
    expect(screen.queryAllByText(sibling)).not.toHaveLength(0);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(screen.queryAllByText(sibling)).toHaveLength(0));
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));

    // Undo brings both back, the one answered first on top.
    await user.keyboard('z');
    expect(await heading('Create the project “Contract renewals”?')).toBeInTheDocument();
    expect(await screen.findAllByText(sibling)).not.toHaveLength(0);
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd1' }));

    await user.keyboard('3');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd1']);
  });

  it('leaves a card the core did not answer with the one answered, whatever its name', async () => {
    // The same name, but the core answers only the card answered: the other stays.
    const other = doubt({
      ...NEW_PROJECT,
      id: 'd3',
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'contract  RENEWALS', description: '', icon: null, color: null },
      },
    });
    core.doubts = [NEW_PROJECT, SAME_PERSON, other];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    expect(await heading(/contract\s+RENEWALS/)).toBeInTheDocument();
  });

  it('sets aside the cards an answer settles while it is on its way', async () => {
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, SAME_PERSON, sibling];
    core.together.set('d1', ['d3']);
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // The first answer is held: the sibling is not the next card, so it can't be answered.
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(screen.queryByRole('heading', { name: /Marco B./ })).toBeNull());
    expect(screen.queryByRole('heading', { name: /Create the project/ })).toBeNull();
    act(() => core.held.splice(0).forEach((release) => release()));
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    act(() => core.held.splice(0).forEach((release) => release()));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd2']);
    expect(screen.queryByText(/doubt changed/)).toBeNull();
  });

  it('brings back a card set aside that the core did not answer, where it was', async () => {
    // d3 comes before d2: answered alone, d1 gives it back its place, ahead of d2.
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, sibling, SAME_PERSON];
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // While the answer waits, d3 is not counted as done.
    const bar = screen.getByRole('progressbar', { name: 'Progress' });
    expect(bar.querySelectorAll('[data-step="done"]')).toHaveLength(1);
    core.holding = false;
    act(() => core.held.splice(0).forEach((release) => release()));
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd3']);
  });

  it('focuses a card that comes back into an empty queue', async () => {
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, sibling];
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // The queue is empty for a while: it says so, and the card that left is gone. Its exit
    // takes animation frames after the one in which the answer moved the focus, so that
    // move is over too, and nothing left will move the focus when the card comes back.
    // The focus is not on the stage: the answer focused the leaving card's question, and
    // it went with the card.
    await waitFor(() => {
      expect(document.querySelector('.ds-empty')).not.toBeNull();
      expect(screen.queryByRole('heading', { name: /Create the project/ })).toBeNull();
      expect(document.body).toHaveFocus();
    });
    act(() => core.held.splice(0).forEach((release) => release()));
    const back = await heading(/Create the project/);
    await waitFor(() => expect(back).toHaveFocus());
  });

  it('focuses a card that comes back into an empty queue when the frame comes first', async () => {
    // On a busy machine the frame the refocus waits for can come before the render that
    // brings the card back. Here the frame is taken as soon as the answer asks for it,
    // which is before any render it causes.
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, sibling];
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    await waitFor(() => {
      expect(document.querySelector('.ds-empty')).not.toBeNull();
      expect(screen.queryByRole('heading', { name: /Create the project/ })).toBeNull();
      expect(document.body).toHaveFocus();
    });
    const frame = vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
      queueMicrotask(() => callback(performance.now()));
      return 0;
    });
    try {
      act(() => core.held.splice(0).forEach((release) => release()));
      const back = await heading(/Create the project/);
      await waitFor(() => expect(back).toHaveFocus());
    } finally {
      frame.mockRestore();
    }
  });

  it('puts the cards set aside back in place when the answer fails', async () => {
    // d5 was skipped, d3 still to do: both settle with d1, whose answer fails.
    const skippedSibling = doubt({ ...NEW_PROJECT, id: 'd5', together: ['d1', 'd3'] });
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1', 'd5'] });
    core.doubts = [
      skippedSibling,
      { ...NEW_PROJECT, together: ['d3', 'd5'] },
      SAME_PERSON,
      sibling,
    ];
    core.failing.add('answer_doubt');
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // d1 is back on top, d3 right after it, then d2; d5 is skipped again.
    expect(await heading(/Create the project/)).toBeInTheDocument();
    const bar = screen.getByRole('progressbar', { name: 'Progress' });
    await waitFor(() => expect(bar.querySelectorAll('[data-step="skip"]')).toHaveLength(1));
    core.failing.clear();
    await user.keyboard('{ArrowLeft}');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await user.keyboard('{ArrowLeft}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(3));
    expect(commands('skip_doubt').map((call) => call.args.id)).toEqual(['d5', 'd1', 'd3']);
  });

  it('leaves a card set aside by an answer when its skip fails meanwhile', async () => {
    // d3 is skipped, then d1 answered at once: the skip fails while the answer waits.
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [sibling, { ...NEW_PROJECT, together: ['d3'] }, SAME_PERSON];
    core.together.set('d1', ['d3']);
    core.skipFailsLater = true;
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    // The skip fails while d1's answer is still on its way: d3 stays aside, d2 on top.
    act(() => core.held.splice(0).forEach((release) => release()));
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    core.holding = false;
    act(() => core.held.splice(0).forEach((release) => release()));
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd2']);
  });

  it('undoes an answer whose cards were set aside, all of them back on top', async () => {
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, SAME_PERSON, sibling];
    core.together.set('d1', ['d3']);
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    // Undo while the answer waits: d1 is back at once, d3 with it once the core says.
    await user.keyboard('z');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    core.holding = false;
    act(() => core.held.splice(0).forEach((release) => release()));
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd1' }));
    await user.keyboard('{ArrowLeft}');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await user.keyboard('{ArrowLeft}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(2));
    expect(commands('skip_doubt').map((call) => call.args.id)).toEqual(['d1', 'd3']);
  });

  it('drops the skip of a card the core answered with another', async () => {
    const sibling = doubt({ ...NEW_PROJECT, id: 'd5', together: ['d1'] });
    core.doubts = [sibling, { ...NEW_PROJECT, together: ['d5'] }, SAME_PERSON];
    core.together.set('d1', ['d5']);
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // Answered with d1, d5 is no longer skipped: Undo takes back the answer, then nothing.
    await user.keyboard('z');
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd1' }));
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole('button', { name: /^Undo/ })).toBeDisabled());
    expect(commands('reopen_doubt')).toHaveLength(0);
  });

  it('creates a new project with another name, icon and colour', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('2');
    const editor = await screen.findByRole('group', { name: /New project with name/ });
    const name = within(editor).getByRole('textbox', { name: 'Project name' });
    expect(name).toHaveFocus();
    await user.clear(name);
    await user.type(name, 'Renewals 2027');
    await user.click(within(editor).getByRole('radio', { name: 'Rocket' }));
    await user.click(within(editor).getByRole('radio', { name: 'Coral' }));
    expect(within(editor).getByRole('button', { name: /Create “Renewals 2027”/ })).toBeEnabled();
    await user.click(name);
    await user.keyboard('{Enter}');
    await heading(/Marco B./);
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd1',
      option: 'yes',
      project: { name: 'Renewals 2027', icon: 'rocket-launch', color: 'pc1' },
      other: null,
    });
  });

  it('goes back from the editor with Escape, without answering', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.click(screen.getByRole('button', { name: /Yes, but change the name/ }));
    const name = await screen.findByRole('textbox', { name: 'Project name' });
    await user.clear(name);
    expect(screen.getByRole('button', { name: /Create “untitled”/ })).toBeDisabled();
    await user.keyboard('{Escape}');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    expect(commands('answer_doubt')).toHaveLength(0);
  });

  it('offers the skipped doubts again when the queue is done', async () => {
    core.doubts = [{ ...NEW_PROJECT, state: 'skipped' }, SAME_PERSON];
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('{ArrowLeft}');
    expect(await heading("That's all for now")).toBeInTheDocument();
    expect(screen.getByText(/You skipped 2 doubts/)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Go back to the 2 skipped' }));
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await waitFor(() =>
      expect(commands('reopen_doubt').map((call) => call.args.id)).toEqual(['d1', 'd2']),
    );
  });

  it('says when an answer cannot be saved, and keeps the card', async () => {
    const { invoke } = await import('@tauri-apps/api/core');
    vi.mocked(invoke).mockImplementationOnce(() => Promise.resolve(core.doubts));
    vi.mocked(invoke).mockImplementationOnce(() => Promise.reject(new Error('storage')));
    const { user, onNotice } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    expect(await heading(/Create the project/)).toBeInTheDocument();
  });
});
