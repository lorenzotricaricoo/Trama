import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { Person } from '../knowledge/api';
import { ProfileSection } from './ProfileSection';

/** A core in memory, behind the profile commands of `profile.rs`. */
const core = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  person: null as Person | null,
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
}));

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => true,
  invoke: vi.fn((cmd: string, args: Record<string, unknown> = {}) => {
    core.calls.push({ cmd, args });
    switch (cmd) {
      case 'get_profile':
        return core.person ? Promise.resolve(core.person) : Promise.reject(new Error('no profile'));
      default:
        return Promise.reject(new Error(`unexpected command ${cmd}`));
    }
  }),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn((name: string, handler: (event: { payload: unknown }) => void) => {
    core.handlers.set(name, handler);
    return Promise.resolve(() => {});
  }),
}));

const commands = (cmd: string) => core.calls.filter((call) => call.cmd === cmd);

let revision = 0;
function changed(kinds: string[]) {
  revision += 1;
  act(() => core.handlers.get('knowledge')?.({ payload: { revision, kinds } }));
}

// Invented people: nothing here is real.
const GIULIA: Person = {
  id: 'me',
  name: 'Giulia Conti',
  role: 'Product lead',
  isMe: true,
  aliases: ['Giuli'],
};

function renderSection() {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <ProfileSection />
    </I18nProvider>,
  );
  return user;
}

beforeEach(() => {
  core.calls = [];
  core.person = GIULIA;
});

describe('ProfileSection reads (#198)', () => {
  it('takes a rename made elsewhere while nothing is being edited', async () => {
    renderSection();
    const name = await screen.findByRole('textbox', { name: 'Name' });
    expect(name).toHaveValue('Giulia Conti');
    core.person = { ...GIULIA, name: 'Giulia Conti Rossi' };
    changed(['people']);
    await waitFor(() => expect(name).toHaveValue('Giulia Conti Rossi'));
  });

  it('keeps what the user is typing when the profile is read again', async () => {
    const user = renderSection();
    const role = await screen.findByRole('textbox', { name: 'Role' });
    await user.clear(role);
    await user.type(role, 'Head of');
    const read = commands('get_profile').length;
    core.person = { ...GIULIA, name: 'Giulia C.' };
    changed(['people']);
    await waitFor(() => expect(commands('get_profile')).toHaveLength(read + 1));
    expect(role).toHaveValue('Head of');
    expect(role).toHaveFocus();
    await user.type(role, ' product');
    expect(role).toHaveValue('Head of product');
  });

  it('does not read the profile again for a change elsewhere', async () => {
    renderSection();
    await screen.findByRole('textbox', { name: 'Name' });
    const read = commands('get_profile').length;
    changed(['sources', 'items']);
    await waitFor(() => expect(commands('get_profile')).toHaveLength(read));
  });

  it('says the profile could not be read, with Retry, and no empty form', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.person = null;
    const user = renderSection();
    const alert = await screen.findByRole('alert');
    expect(screen.queryByRole('textbox', { name: 'Name' })).toBeNull();
    core.person = GIULIA;
    await user.click(within(alert.parentElement!).getByRole('button', { name: /Try again/ }));
    expect(await screen.findByRole('textbox', { name: 'Name' })).toHaveValue('Giulia Conti');
  });

  it('says a read again failed, keeping what the user is typing, and reads with Try again', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const user = renderSection();
    const role = await screen.findByRole('textbox', { name: 'Role' });
    await user.clear(role);
    await user.type(role, 'Head of');

    core.person = null;
    changed(['people']);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(
      'Couldn’t read your profile again: what you type here is kept.',
    );
    expect(screen.getByRole('textbox', { name: 'Role' })).toHaveValue('Head of');

    core.person = { ...GIULIA, name: 'Giulia C.' };
    const read = commands('get_profile').length;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(commands('get_profile')).toHaveLength(read + 1));
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
    expect(screen.getByRole('textbox', { name: 'Role' })).toHaveValue('Head of');
  });
});
