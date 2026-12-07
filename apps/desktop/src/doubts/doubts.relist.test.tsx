import { act, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { changed, commands } from '../test/core';
import {
  core,
  doubtsChanged,
  listening,
  doubt,
  NEW_PROJECT,
  SAME_PERSON,
  STALE_ACTION,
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

describe('Doubts listed again, and answers that fail', () => {
  const undoButton = () => screen.getByRole('button', { name: /^Undo/ });

  beforeEach(() => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
  });

  it('does not bring back a card answered a moment ago when the doubts are listed again', async () => {
    core.tauri = true;
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();
    await user.keyboard('{ArrowRight}');
    await heading(/Marco B./);
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));

    // The curator ends a run while the answer is still on its way.
    doubtsChanged();
    act(() => core.held.shift()?.());
    await waitFor(() => expect(commands('list_doubts')).toHaveLength(2));

    core.holding = false;
    await user.keyboard('{ArrowRight}');
    expect(await heading('All clear')).toBeInTheDocument();
    expect(screen.getByText('2 of 2 resolved')).toBeInTheDocument();
  });

  it('adds the new doubts and drops the ones the core withdrew', async () => {
    core.tauri = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();
    expect(screen.getByText('1 of 2')).toBeInTheDocument();

    // The maintenance pass settled “Marco B.” and asked about the press kit.
    core.doubts = [NEW_PROJECT, STALE_ACTION];
    doubtsChanged();
    await waitFor(() => expect(commands('list_doubts')).toHaveLength(2));
    await waitFor(() => expect(screen.queryByText(/Marco B./)).not.toBeInTheDocument());
    expect(screen.getByText('1 of 2')).toBeInTheDocument();

    await user.keyboard('{ArrowRight}');
    expect(await heading(/press kit/)).toBeInTheDocument();
    await user.keyboard('{ArrowRight}');
    expect(await heading('All clear')).toBeInTheDocument();
  });

  it('refreshes the open card when the knowledge behind it changes (B16)', async () => {
    core.tauri = true;
    renderScreen();
    await heading('Create the project “Contract renewals”?');
    await listening();
    // The project's name changes elsewhere: the card that asks about it follows.
    const renamed = doubt({
      ...NEW_PROJECT,
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'Renewals', description: '', icon: 'book-open', color: 'pc4' },
      },
    });
    core.doubts = [renamed, SAME_PERSON];
    changed(['projects']);
    expect(await heading('Create the project “Renewals”?')).toBeInTheDocument();
    expect(screen.getByText('1 of 2')).toBeInTheDocument();
  });

  it('moves a card between the queue and the skipped ones on a re-list (B16)', async () => {
    core.tauri = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();

    // Skipped elsewhere (another window): it leaves the queue for the skipped ones.
    core.doubts = [{ ...NEW_PROJECT, state: 'skipped' }, SAME_PERSON];
    doubtsChanged();
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await user.keyboard('{ArrowLeft}');
    expect(await heading("That's all for now")).toBeInTheDocument();
    expect(screen.getByText(/You skipped 2 doubts/)).toBeInTheDocument();

    // Opened again elsewhere: back in the queue.
    core.doubts = [NEW_PROJECT, { ...SAME_PERSON, state: 'skipped' }];
    doubtsChanged();
    expect(await heading(/Create the project/)).toBeInTheDocument();
  });

  it('keeps the card being edited when the doubts are listed again', async () => {
    core.tauri = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();
    await user.keyboard('2');
    const name = await screen.findByRole('textbox', { name: 'Project name' });
    await user.clear(name);
    await user.type(name, 'Renewals 2027');

    // The card being edited is gone from the core's list (answered in another window):
    // without the protection the re-list would withdraw it under the user's hands.
    core.doubts = [SAME_PERSON];
    doubtsChanged();
    await waitFor(() => expect(commands('list_doubts')).toHaveLength(2));
    // Let the merge run.
    await act(async () => {});
    expect(screen.getByRole('textbox', { name: 'Project name' })).toHaveValue('Renewals 2027');
    expect(screen.getByRole('textbox', { name: 'Project name' })).toHaveFocus();

    // Another version of it, while it is still being edited: the user's text stays too.
    const renamed = doubt({
      ...NEW_PROJECT,
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'Something else', description: '', icon: null, color: null },
      },
    });
    core.doubts = [renamed, SAME_PERSON];
    doubtsChanged();
    await waitFor(() => expect(commands('list_doubts')).toHaveLength(3));
    await act(async () => {});
    expect(screen.getByRole('textbox', { name: 'Project name' })).toHaveValue('Renewals 2027');
  });

  it('says when the doubts cannot be listed again, and keeps the cards', async () => {
    core.tauri = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();

    core.failing.add('list_doubts');
    doubtsChanged();
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Couldn’t read the doubts again: these cards may be out of date.',
    );
    expect(screen.getByRole('heading', { level: 2, name: /Create the project/ })).toBeVisible();

    core.failing.delete('list_doubts');
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());
  });

  it('says when the doubts cannot be read, never that there are none', async () => {
    core.failing.add('list_doubts');
    const { user } = renderScreen();
    expect(await heading('Couldn’t read the doubts.')).toBeInTheDocument();
    expect(screen.queryByText('All clear')).not.toBeInTheDocument();

    core.failing.delete('list_doubts');
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await heading(/Create the project/)).toBeInTheDocument();
  });

  it('puts a skip back as it was when it cannot be saved', async () => {
    core.failing.add('skip_doubt');
    const { user, onNotice } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    expect(await heading(/Create the project/)).toBeInTheDocument();
    // Nothing to take back: the skip never happened.
    expect(undoButton()).toBeDisabled();
  });

  it('leaves the other cards where they were when the answer fails', async () => {
    const sibling = doubt({
      ...NEW_PROJECT,
      id: 'd5',
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'contract  RENEWALS', description: '', icon: null, color: null },
      },
    });
    core.doubts = [sibling, NEW_PROJECT, SAME_PERSON];
    const { user, onNotice } = renderScreen();
    await heading(/contract\s+RENEWALS/);
    await user.keyboard('{ArrowLeft}');
    await heading('Create the project “Contract renewals”?');
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(1));

    core.failing.add('answer_doubt');
    await user.keyboard('{ArrowRight}');
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    expect(await heading('Create the project “Contract renewals”?')).toBeInTheDocument();

    // The sibling is skipped again, and its skip can still be taken back.
    expect(undoButton()).toBeEnabled();
    await user.keyboard('z');
    expect(await heading(/contract\s+RENEWALS/)).toBeInTheDocument();
    await waitFor(() => expect(commands('reopen_doubt')[0]?.args).toEqual({ id: 'd5' }));
  });

  it('keeps an answer when taking it back cannot be saved', async () => {
    core.failing.add('unanswer_doubt');
    const { user, onNotice } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    await heading(/Marco B./);
    await user.keyboard('z');
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    expect(await heading(/Marco B./)).toBeInTheDocument();
    // The answer stands, so it can be taken back again.
    expect(undoButton()).toBeEnabled();
    await user.keyboard('z');
    await waitFor(() => expect(commands('unanswer_doubt')).toHaveLength(2));
  });

  it('keeps aside the skipped doubts that cannot be opened again', async () => {
    core.doubts = [{ ...NEW_PROJECT, state: 'skipped' }, SAME_PERSON];
    core.failing.add('reopen_doubt:d1');
    const { user, onNotice } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('{ArrowLeft}');
    await user.click(await screen.findByRole('button', { name: 'Go back to the 2 skipped' }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    // “Marco B.” is open again; the new project is still skipped.
    await waitFor(() => expect(screen.queryByText(/Create the project/)).not.toBeInTheDocument());
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await user.keyboard('{ArrowLeft}');
    expect(await heading("That's all for now")).toBeInTheDocument();
    expect(screen.getByText(/You skipped 2 doubts/)).toBeInTheDocument();
  });
});
