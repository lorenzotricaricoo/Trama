import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { useNavigation, type Navigation } from '../shell/navigation';
import { Screen } from './screens';

// The pages as they answer a merge: the page kept, and the one merged into it.
vi.mock('../knowledge/ProjectScreen', () => ({
  default: ({ onOpenProject }: { onOpenProject: (id: string, mergedId?: string) => void }) => (
    <>
      <button onClick={() => onOpenProject('hosting', 'atlas')}>Merge Atlas into Hosting</button>
      <button onClick={() => onOpenProject('hosting')}>Open Hosting</button>
    </>
  ),
}));

vi.mock('../knowledge/PeopleScreen', () => ({
  default: ({ onOpenPerson }: { onOpenPerson: (id: string, mergedId?: string) => void }) => (
    <>
      <button onClick={() => onOpenPerson('giulia', 'marco')}>Merge Marco into Giulia</button>
      <button onClick={() => onOpenPerson('giulia')}>Open Giulia</button>
    </>
  ),
}));

function nav(overrides: Partial<Navigation>): Navigation {
  return {
    screen: 'home',
    noteId: undefined,
    meetingId: undefined,
    meetingAt: undefined,
    notePassage: undefined,
    documentId: undefined,
    documentPassage: undefined,
    projectId: undefined,
    personId: undefined,
    focusItemId: undefined,
    settingsSection: undefined,
    actionsWhose: undefined,
    sourcesKind: undefined,
    entry: 1,
    direction: 'down',
    canGoBack: true,
    canGoForward: false,
    navigate: vi.fn(),
    mergeTo: vi.fn(),
    back: vi.fn(),
    forward: vi.fn(),
    setSettingsSection: vi.fn(),
    setNoteId: vi.fn(),
    ...overrides,
  };
}

function show(id: 'project' | 'people', navigation: Navigation) {
  render(
    <Screen
      id={id}
      nav={navigation}
      jobs={[]}
      onNotice={vi.fn()}
      onRecord={vi.fn()}
      recording={false}
      projects={{ list: [], failed: false, retry: vi.fn() }}
      onTrash={vi.fn()}
    />,
  );
}

/** The app's navigation and screen, with the person shown written out. */
function App() {
  const navigation = useNavigation('people');
  return (
    <>
      <output aria-label="person">{navigation.personId ?? 'first'}</output>
      <Screen
        id={navigation.screen}
        nav={navigation}
        jobs={[]}
        onNotice={vi.fn()}
        onRecord={vi.fn()}
        recording={false}
        projects={{ list: [], failed: false, retry: vi.fn() }}
        onTrash={vi.fn()}
      />
    </>
  );
}

describe('Screen: a merge leaves the page merged away', () => {
  it('shows the person merged into, from People opened on its first person', async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(screen.getByRole('status', { name: 'person' })).toHaveTextContent('first');
    await user.click(await screen.findByRole('button', { name: 'Merge Marco into Giulia' }));
    expect(screen.getByRole('status', { name: 'person' })).toHaveTextContent('giulia');
  });

  it('from a project page', async () => {
    const user = userEvent.setup();
    const navigation = nav({ screen: 'project', projectId: 'atlas' });
    show('project', navigation);
    await user.click(await screen.findByRole('button', { name: 'Merge Atlas into Hosting' }));
    expect(navigation.mergeTo).toHaveBeenCalledWith('project', 'atlas', 'hosting');
    expect(navigation.navigate).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Open Hosting' }));
    expect(navigation.navigate).toHaveBeenCalledWith('project', 'hosting');
  });

  it.each([
    ['a person page', 'marco'],
    ['People opened from the sidebar (the first person)', undefined],
  ])('from %s', async (_, personId) => {
    const user = userEvent.setup();
    const navigation = nav({ screen: 'people', personId });
    show('people', navigation);
    await user.click(await screen.findByRole('button', { name: 'Merge Marco into Giulia' }));
    expect(navigation.mergeTo).toHaveBeenCalledWith('people', 'marco', 'giulia');
    expect(navigation.navigate).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Open Giulia' }));
    expect(navigation.navigate).toHaveBeenCalledWith('people', 'giulia');
  });
});
