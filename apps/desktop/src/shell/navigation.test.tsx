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
});
