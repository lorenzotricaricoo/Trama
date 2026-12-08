import { act, renderHook } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { useNavigation } from './navigation';

describe('navigation after a merge', () => {
  it('does not return to the merged project', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    expect(result.current.projectId).toBe('hosting');
    act(() => result.current.back());
    expect(result.current.screen).toBe('sources');
    expect(result.current.projectId).toBeUndefined();
  });

  it('does not return to the merged person', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('people', 'marco'));
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('people', 'marco'));
    act(() => result.current.mergeTo('people', 'marco', 'giulia'));
    expect(result.current.personId).toBe('giulia');
    act(() => result.current.back());
    expect(result.current.screen).toBe('sources');
    expect(result.current.personId).toBeUndefined();
  });

  it('makes one step of the pages the merged one separated', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    // Home, Sources, (Atlas), Sources, (Atlas): Back goes to Sources once, then Home.
    act(() => result.current.back());
    expect(result.current.screen).toBe('sources');
    act(() => result.current.back());
    expect(result.current.screen).toBe('home');
    expect(result.current.canGoBack).toBe(false);
  });

  it('does not go Back to the target it was merged into from', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('project', 'hosting'));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    expect(result.current.projectId).toBe('hosting');
    act(() => result.current.back());
    expect(result.current.screen).toBe('home');
  });

  it('opens the target after merging the first person of People opened from the sidebar', () => {
    // People with no id shows the first person of the list: the one merged away here.
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('people'));
    act(() => result.current.mergeTo('people', 'marco', 'giulia'));
    expect(result.current.screen).toBe('people');
    expect(result.current.personId).toBe('giulia');
    act(() => result.current.back());
    expect(result.current.screen).toBe('home');
  });

  it('does not go Back to the target at one of its items either', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('project', 'hosting', { itemId: 'i1' }));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    expect(result.current.projectId).toBe('hosting');
    act(() => result.current.back());
    expect(result.current.screen).toBe('home');
  });

  it('keeps two moments of a meeting, and the same page at two places, as two steps', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('meeting', 'm1', 10_000));
    act(() => result.current.navigate('meeting', 'm1', 20_000));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.navigate('meeting', 'm1', 30_000));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    // Home, m1 at 0:10, m1 at 0:20, (Atlas), m1 at 0:30, (Atlas): all the moments stay.
    for (const at of [30_000, 20_000, 10_000]) {
      act(() => result.current.back());
      expect(result.current.meetingAt).toBe(at);
    }
    act(() => result.current.back());
    expect(result.current.screen).toBe('home');
  });

  it('stays on the page the user went to while the merge was running', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.navigate('people', 'giulia'));
    const entry = result.current.entry;
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    expect(result.current.screen).toBe('people');
    expect(result.current.personId).toBe('giulia');
    expect(result.current.entry).toBe(entry);
    // Back skips the page merged away.
    act(() => result.current.back());
    expect(result.current.screen).toBe('sources');
    act(() => result.current.back());
    expect(result.current.screen).toBe('home');
  });

  it('does not show the page on screen twice in a row after the one between is gone', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.navigate('sources'));
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    expect(result.current.screen).toBe('sources');
    act(() => result.current.back());
    expect(result.current.screen).toBe('home');
  });
});

describe('going forward', () => {
  it('returns to the page Back left, and only then', () => {
    const { result } = renderHook(() => useNavigation());
    expect(result.current.canGoForward).toBe(false);
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.back());
    expect(result.current.screen).toBe('sources');
    expect(result.current.canGoForward).toBe(true);
    act(() => result.current.forward());
    expect(result.current.screen).toBe('project');
    expect(result.current.projectId).toBe('atlas');
    expect(result.current.canGoForward).toBe(false);
    // Back again still works, and nothing is ahead of the newest page.
    act(() => result.current.forward());
    expect(result.current.projectId).toBe('atlas');
    act(() => result.current.back());
    act(() => result.current.back());
    expect(result.current.screen).toBe('home');
    act(() => result.current.forward());
    act(() => result.current.forward());
    expect(result.current.projectId).toBe('atlas');
  });

  it('drops the pages ahead when the user goes somewhere new', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('people', 'giulia'));
    act(() => result.current.back());
    expect(result.current.canGoForward).toBe(true);
    act(() => result.current.navigate('projects'));
    expect(result.current.canGoForward).toBe(false);
    act(() => result.current.forward());
    expect(result.current.screen).toBe('projects');
  });

  it('keeps the pages ahead when Settings is opened at the section it is at', () => {
    const { result } = renderHook(() => useNavigation('settings'));
    act(() => result.current.navigate('sources'));
    act(() => result.current.back());
    act(() => result.current.navigate('settings'));
    expect(result.current.canGoForward).toBe(true);
  });

  it('takes a page merged away out of the pages ahead', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.navigate('people', 'giulia'));
    act(() => result.current.back());
    act(() => result.current.back());
    act(() => result.current.back());
    expect(result.current.projectId).toBe('atlas');
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    expect(result.current.projectId).toBe('hosting');
    // Ahead: Sources, the merged project, People. Forward skips the project.
    act(() => result.current.forward());
    expect(result.current.screen).toBe('sources');
    act(() => result.current.forward());
    expect(result.current.screen).toBe('people');
    expect(result.current.canGoForward).toBe(false);
  });

  it('does not show the page on screen twice in a row after the one between is gone', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('sources'));
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.navigate('sources'));
    act(() => result.current.back());
    act(() => result.current.back());
    expect(result.current.screen).toBe('sources');
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    expect(result.current.screen).toBe('sources');
    act(() => result.current.forward());
    expect(result.current.screen).not.toBe('project');
    expect(result.current.canGoForward).toBe(false);
  });

  it('does not go forward to the target a merge opened', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('project', 'atlas'));
    act(() => result.current.navigate('project', 'hosting'));
    act(() => result.current.back());
    expect(result.current.projectId).toBe('atlas');
    act(() => result.current.mergeTo('project', 'atlas', 'hosting'));
    expect(result.current.projectId).toBe('hosting');
    expect(result.current.canGoForward).toBe(false);
  });
});
