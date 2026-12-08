import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { WindowBar, WindowControls } from './WindowControls';

/** The window the buttons talk to: what they asked of it, and whether it is maximized. */
const fake = vi.hoisted(() => ({
  tauri: true,
  maximized: false,
  refuses: false,
  asked: [] as string[],
  resized: undefined as (() => void) | undefined,
}));

vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => fake.tauri }));
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    isMaximized: () => Promise.resolve(fake.maximized),
    onResized: (handler: () => void) => {
      fake.resized = handler;
      return Promise.resolve(() => {
        fake.resized = undefined;
      });
    },
    minimize: () =>
      fake.refuses
        ? Promise.reject(new Error('refused'))
        : Promise.resolve(void fake.asked.push('minimize')),
    toggleMaximize: () => Promise.resolve(void fake.asked.push('toggleMaximize')),
    close: () => Promise.resolve(void fake.asked.push('close')),
  }),
}));

function onWindows() {
  Object.defineProperty(navigator, 'platform', { configurable: true, value: 'Win32' });
}

function renderControls(locale: 'en' | 'it' = 'en') {
  return render(
    <I18nProvider locale={locale}>
      <WindowControls />
    </I18nProvider>,
  );
}

beforeEach(() => {
  fake.tauri = true;
  fake.maximized = false;
  fake.refuses = false;
  fake.asked = [];
  fake.resized = undefined;
});

afterEach(() => vi.restoreAllMocks());

describe('WindowControls', () => {
  it('draws nothing on macOS, where the system draws the traffic lights', () => {
    const { container } = renderControls();
    expect(container).toBeEmptyDOMElement();
  });

  it('draws nothing on Linux, where the window keeps the title bar of the system', () => {
    Object.defineProperty(navigator, 'platform', { configurable: true, value: 'Linux x86_64' });
    const { container } = renderControls();
    expect(container).toBeEmptyDOMElement();
  });

  it('minimizes, maximizes and closes the window on Windows', async () => {
    onWindows();
    renderControls();
    fireEvent.click(screen.getByRole('button', { name: 'Minimize' }));
    fireEvent.click(screen.getByRole('button', { name: 'Maximize' }));
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(fake.asked).toEqual(['minimize', 'toggleMaximize', 'close']));
  });

  it('offers to restore a maximized window, and follows the window as it is resized', async () => {
    onWindows();
    fake.maximized = true;
    const { container } = renderControls();
    expect(await screen.findByRole('button', { name: 'Restore down' })).toBeInTheDocument();
    expect(container.querySelector('.winctl')).toHaveAttribute('data-maximized');

    // Restored by the system (a double click on the bar, Win+Down, a drag away from the edge).
    fake.maximized = false;
    act(() => fake.resized?.());
    expect(await screen.findByRole('button', { name: 'Maximize' })).toBeInTheDocument();
    expect(container.querySelector('.winctl')).not.toHaveAttribute('data-maximized');
  });

  it('stops following the window when it goes away', async () => {
    onWindows();
    const { unmount } = renderControls();
    await waitFor(() => expect(fake.resized).toBeDefined());
    unmount();
    await waitFor(() => expect(fake.resized).toBeUndefined());
  });

  it('keeps the buttons out of the Tab order, as the ones of the system are', () => {
    onWindows();
    renderControls();
    for (const button of screen.getAllByRole('button')) {
      expect(button).toHaveAttribute('tabindex', '-1');
    }
  });

  it('names the buttons in Italian as Windows does', () => {
    onWindows();
    renderControls('it');
    expect(
      screen.getAllByRole('button').map((button) => button.getAttribute('aria-label')),
    ).toEqual(['Riduci a icona', 'Ingrandisci', 'Chiudi']);
  });

  it('asks nothing of a window that is not there (the page in a browser)', async () => {
    onWindows();
    fake.tauri = false;
    renderControls();
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await Promise.resolve();
    expect(fake.asked).toEqual([]);
    expect(fake.resized).toBeUndefined();
  });

  it('says so in the log when the window refuses', async () => {
    onWindows();
    const logged = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    fake.refuses = true;
    renderControls();
    fireEvent.click(screen.getByRole('button', { name: 'Minimize' }));
    await waitFor(() =>
      expect(logged).toHaveBeenCalledWith('Cannot minimize the window', expect.any(Error)),
    );
  });
});

describe('WindowBar', () => {
  it('is a strip that moves the window and carries its buttons, on Windows only', () => {
    const mac = render(
      <I18nProvider locale="en">
        <WindowBar />
      </I18nProvider>,
    );
    expect(mac.container).toBeEmptyDOMElement();
    mac.unmount();

    onWindows();
    const windows = render(
      <I18nProvider locale="en">
        <WindowBar />
      </I18nProvider>,
    );
    const bar = windows.container.querySelector('.winbar');
    expect(bar).toHaveAttribute('data-tauri-drag-region');
    expect(screen.getByRole('button', { name: 'Close' })).toBeInTheDocument();
  });
});
