import { act, render, renderHook, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { Sidebar } from '../shell/Sidebar';
import { ProjectsScreen } from './ProjectsScreen';
import { useProjects } from './useProjects';
import { core, HOSTING, page } from './projects.fixtures';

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

describe('Projects list', () => {
  it('shows a card for each project with its counts, and opens it', async () => {
    const onOpenProject = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <ProjectsScreen projects={[HOSTING]} onOpenProject={onOpenProject} />
      </I18nProvider>,
    );
    const card = screen.getByRole('row', { name: 'Hosting move' });
    expect(within(card).getByText('decision')).toBeInTheDocument();
    expect(within(card).getByText('sources')).toBeInTheDocument();
    await user.click(card);
    expect(onOpenProject).toHaveBeenCalledWith('hosting');
  });

  it('counts the less certain items beside a card count, only when there are some (#336)', () => {
    render(
      <I18nProvider locale="en">
        <ProjectsScreen
          projects={[
            {
              ...HOSTING,
              decisions: 0,
              openActions: 0,
              lessCertainDecisions: 14,
              lessCertainOpenActions: 1,
            },
            { ...HOSTING, id: 'quiet', name: 'Quiet one' },
          ]}
          onOpenProject={vi.fn()}
        />
      </I18nProvider>,
    );
    const card = screen.getByRole('row', { name: 'Hosting move' });
    // Only the number shows, right after the count; the words are its name and tooltip.
    const decisions = within(card).getByRole('img', { name: '+14 less certain' });
    expect(decisions).toHaveTextContent('+14');
    expect(decisions).toHaveAttribute('title', '+14 less certain');
    expect(within(card).getByRole('img', { name: '+1 less certain' })).toHaveTextContent('+1');
    expect(within(card).queryByText(/less certain/)).toBeNull();
    expect(within(screen.getByRole('row', { name: 'Quiet one' })).queryByRole('img')).toBeNull();
  });

  it('counts the less certain items in Italian, feminine for decisions and actions (#336)', () => {
    render(
      <I18nProvider locale="it">
        <ProjectsScreen
          projects={[{ ...HOSTING, lessCertainDecisions: 3 }]}
          onOpenProject={vi.fn()}
        />
      </I18nProvider>,
    );
    expect(screen.getByRole('img', { name: '+3 meno certe' })).toHaveTextContent('+3');
  });

  it('agrees the singular on a card too: "+1 meno certa" (#336)', () => {
    render(
      <I18nProvider locale="it">
        <ProjectsScreen
          projects={[{ ...HOSTING, lessCertainDecisions: 1 }]}
          onOpenProject={vi.fn()}
        />
      </I18nProvider>,
    );
    const mark = screen.getByRole('img', { name: '+1 meno certa' });
    expect(mark).toHaveTextContent('+1');
    expect(mark).toHaveAttribute('title', '+1 meno certa');
  });

  it('explains where projects come from when there are none', () => {
    render(
      <I18nProvider locale="it">
        <ProjectsScreen projects={[]} onOpenProject={vi.fn()} />
      </I18nProvider>,
    );
    expect(screen.getByRole('heading', { name: 'Ancora nessun progetto' })).toBeInTheDocument();
  });

  it('says the projects could not be read, never that there are none (FE-08)', async () => {
    const onRetry = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <ProjectsScreen projects={null} failed onRetry={onRetry} onOpenProject={vi.fn()} />
      </I18nProvider>,
    );
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t read the projects.');
    expect(screen.queryByRole('heading', { name: 'No projects yet' })).toBeNull();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it('keeps the projects read before when a read again fails, with a line above', async () => {
    const onRetry = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <ProjectsScreen projects={[HOSTING]} failed onRetry={onRetry} onOpenProject={vi.fn()} />
      </I18nProvider>,
    );
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent(
      'Couldn’t read the projects again: this list may be out of date.',
    );
    expect(screen.getByRole('row', { name: 'Hosting move' })).toBeInTheDocument();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });
});

describe('Projects in the sidebar', () => {
  it('lists the projects and changes their icon and colour', async () => {
    const onOpenProject = vi.fn();
    const onProjectStyle = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <Sidebar
          active="projects"
          activeProjectId="hosting"
          collapsed={false}
          onNavigate={vi.fn()}
          onToggle={vi.fn()}
          onRecord={vi.fn()}
          onCommandBar={vi.fn()}
          projects={[HOSTING]}
          onOpenProject={onOpenProject}
          onProjectStyle={onProjectStyle}
        />
      </I18nProvider>,
    );
    const nav = screen.getByRole('navigation', { name: 'Main' });
    const item = within(nav).getByRole('link', { name: 'Hosting move' });
    // The project's page is open: its item is the current one, not Projects.
    expect(item).toHaveAttribute('aria-current', 'page');
    expect(within(nav).getByRole('link', { name: 'Projects' })).not.toHaveAttribute('aria-current');
    await user.click(item);
    expect(onOpenProject).toHaveBeenCalledWith('hosting');

    await user.click(
      screen.getByRole('button', { name: 'Change the icon and colour of Hosting move' }),
    );
    const picker = screen.getByRole('dialog', { name: 'Icon and colour · Hosting move' });
    expect(within(picker).getByRole('radio', { name: 'Cloud' })).toBeChecked();
    await user.click(within(picker).getByRole('radio', { name: 'Rocket' }));
    expect(onProjectStyle).toHaveBeenCalledWith('hosting', { icon: 'rocket-launch' });
  });

  it('says the projects could not be read, with Retry, instead of none (FE-08)', async () => {
    const onRetryProjects = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <Sidebar
          active="home"
          collapsed={false}
          onNavigate={vi.fn()}
          onToggle={vi.fn()}
          onRecord={vi.fn()}
          onCommandBar={vi.fn()}
          projects={[]}
          projectsFailed
          onRetryProjects={onRetryProjects}
          onOpenProject={vi.fn()}
          onProjectStyle={vi.fn()}
        />
      </I18nProvider>,
    );
    await user.click(
      screen.getByRole('button', { name: /Couldn’t read the projects\. Try again/ }),
    );
    expect(onRetryProjects).toHaveBeenCalledTimes(1);
  });

  it('keeps the projects read before above the failure, under one heading', () => {
    render(
      <I18nProvider locale="en">
        <Sidebar
          active="home"
          collapsed={false}
          onNavigate={vi.fn()}
          onToggle={vi.fn()}
          onRecord={vi.fn()}
          onCommandBar={vi.fn()}
          projects={[HOSTING]}
          projectsFailed
          onRetryProjects={vi.fn()}
          onOpenProject={vi.fn()}
          onProjectStyle={vi.fn()}
        />
      </I18nProvider>,
    );
    const nav = screen.getByRole('navigation', { name: 'Main' });
    const project = within(nav).getByRole('link', { name: 'Hosting move' });
    const failed = within(nav).getByRole('button', {
      name: /Couldn’t read the projects\. Try again/,
    });
    expect(project.compareDocumentPosition(failed) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(nav.querySelectorAll('.side-slabel')).toHaveLength(1);
  });
});

describe('useProjects', () => {
  it('keeps the last list when a read again fails, says so, and reads with retry', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.projects = [HOSTING];
    const { result } = renderHook(() => useProjects());
    await waitFor(() => expect(result.current.list).toEqual([HOSTING]));
    expect(result.current.failed).toBe(false);

    core.projects = null;
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['projects'] } }));
    await waitFor(() => expect(result.current.failed).toBe(true));
    expect(result.current.list).toEqual([HOSTING]);

    const vega = { ...HOSTING, id: 'vega', name: 'Vega' };
    core.projects = [HOSTING, vega];
    act(() => result.current.retry());
    await waitFor(() => expect(result.current.list).toEqual([HOSTING, vega]));
    expect(result.current.failed).toBe(false);
  });

  it('has no list when the first read fails', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.projects = null;
    const { result } = renderHook(() => useProjects());
    await waitFor(() => expect(result.current.failed).toBe(true));
    expect(result.current.list).toBeNull();
  });
});
