import { act, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { useSourceFormat } from './sources';

function Label({ at }: { at: number }) {
  const { when } = useSourceFormat();
  return <span>{when(at)}</span>;
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllEnvs();
});

it('updates a source label when the window stays open past local midnight', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 9, 25, 23, 59, 59));
  const at = new Date(2026, 9, 25, 12).getTime();
  render(
    <I18nProvider locale="en">
      <Label at={at} />
    </I18nProvider>,
  );
  expect(screen.queryByText('yesterday')).toBeNull();
  act(() => vi.advanceTimersByTime(1000));
  expect(screen.getByText('yesterday')).toBeInTheDocument();
});

it('reads the day again within the hour when a timer was held while the Mac slept', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 9, 25, 14));
  const at = new Date(2026, 9, 25, 12).getTime();
  render(
    <I18nProvider locale="en">
      <Label at={at} />
      <Label at={at} />
    </I18nProvider>,
  );
  // One timer for every label on screen.
  expect(vi.getTimerCount()).toBe(1);
  // Asleep from 14:00 to 09:00: the clock moved on, the timers did not run.
  vi.setSystemTime(new Date(2026, 9, 26, 9));
  expect(screen.queryByText('yesterday')).toBeNull();
  act(() => vi.advanceTimersByTime(60 * 60 * 1000));
  expect(screen.getAllByText('yesterday')).toHaveLength(2);
});

it('treats the earliest minute of the previous local date as yesterday', () => {
  vi.stubEnv('TZ', 'Europe/Rome');
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 9, 26, 12));
  const at = new Date(2026, 9, 25, 0, 1).getTime();
  render(
    <I18nProvider locale="en">
      <Label at={at} />
    </I18nProvider>,
  );
  expect(screen.getByText('yesterday')).toBeInTheDocument();
});
