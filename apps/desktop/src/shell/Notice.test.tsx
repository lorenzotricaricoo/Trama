import { act, fireEvent, render, screen } from '@testing-library/react';
import { MotionGlobalConfig } from 'motion/react';
import { useEffect } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { Notice, useNotice, type ShowNotice } from './Notice';

const api: { show: ShowNotice } = { show: () => {} };
const show: ShowNotice = (...args) => api.show(...args);

function Harness() {
  const notice = useNotice();
  useEffect(() => {
    api.show = notice.show;
  }, [notice.show]);
  return <Notice notice={notice.notice} onDismiss={notice.dismiss} onHold={notice.hold} />;
}

function renderNotice() {
  render(
    <I18nProvider locale="en">
      <Harness />
    </I18nProvider>,
  );
}

const INFO_MS = 4200;

/** Lets the time pass, and the exit animation of a notice end. */
const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const EXIT_MS = 1000;

beforeEach(() => {
  vi.useFakeTimers();
  MotionGlobalConfig.skipAnimations = true;
});

afterEach(() => {
  vi.useRealTimers();
  MotionGlobalConfig.skipAnimations = false;
});

describe('Notice', () => {
  it('shows an info message politely and removes it by itself', async () => {
    renderNotice();
    act(() => show('Saved.'));
    expect(screen.getByRole('status')).toHaveTextContent('Saved.');
    expect(screen.queryByRole('alert')).toBeNull();
    await wait(INFO_MS + 50);
    await wait(EXIT_MS);
    expect(screen.queryByText('Saved.')).not.toBeInTheDocument();
  });

  it('waits while an info message is hovered, then goes away', async () => {
    renderNotice();
    act(() => show('Saved.'));
    fireEvent.mouseEnter(screen.getByText('Saved.'));
    await wait(INFO_MS * 3);
    expect(screen.getByText('Saved.')).toBeInTheDocument();

    fireEvent.mouseLeave(screen.getByText('Saved.'));
    await wait(INFO_MS + 50);
    await wait(EXIT_MS);
    expect(screen.queryByText('Saved.')).not.toBeInTheDocument();
  });

  it('waits while the focus is inside an info message, then goes away', async () => {
    renderNotice();
    act(() => show('Saved.', { label: 'Undo', run: vi.fn() }));
    act(() => screen.getByRole('button', { name: 'Undo' }).focus());
    await wait(20_000);
    expect(screen.getByText('Saved.')).toBeInTheDocument();

    act(() => screen.getByRole('button', { name: 'Undo' }).blur());
    await wait(20_000);
    await wait(EXIT_MS);
    expect(screen.queryByText('Saved.')).not.toBeInTheDocument();
  });

  it('keeps an error, announced at once, until it is dismissed', async () => {
    renderNotice();
    act(() => show('Cannot record.', undefined, 'error'));
    expect(screen.getByRole('alert')).toHaveTextContent('Cannot record.');
    expect(screen.getByRole('status')).toBeEmptyDOMElement();
    await wait(60_000);
    expect(screen.getByRole('alert')).toHaveTextContent('Cannot record.');

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await wait(EXIT_MS);
    expect(screen.queryByText('Cannot record.')).not.toBeInTheDocument();
  });

  it('dismisses an error with Escape', async () => {
    renderNotice();
    act(() => show('Cannot record.', undefined, 'error'));
    expect(screen.getByRole('alert')).toHaveTextContent('Cannot record.');
    fireEvent.keyDown(document.body, { key: 'Escape' });
    await wait(EXIT_MS);
    expect(screen.queryByText('Cannot record.')).not.toBeInTheDocument();
  });

  it('runs the action of an error, and closes it', async () => {
    const run = vi.fn();
    renderNotice();
    act(() => show('Cannot record.', { label: 'Open Settings', run }, 'error'));
    fireEvent.click(screen.getByRole('button', { name: 'Open Settings' }));
    expect(run).toHaveBeenCalledTimes(1);
    await wait(EXIT_MS);
    expect(screen.queryByText('Cannot record.')).not.toBeInTheDocument();
  });
});
