import { act, render } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { resetRecordShortcut, setRecordShortcut } from './recordShortcut';
import { Sidebar } from './Sidebar';

function renderSidebar() {
  return render(
    <I18nProvider locale="en">
      <Sidebar
        active="home"
        collapsed={false}
        onNavigate={vi.fn()}
        onToggle={vi.fn()}
        onRecord={vi.fn()}
        onCommandBar={vi.fn()}
      />
    </I18nProvider>,
  );
}

const hint = (container: HTMLElement) => container.querySelector('.side-rec .side-kbd');

afterEach(resetRecordShortcut);

describe('Sidebar record hint', () => {
  it('shows the default shortcut until the stored one is known', () => {
    const { container } = renderSidebar();
    expect(hint(container)).toHaveTextContent('⌥⌘R');
  });

  it('shows the shortcut the user chose, and follows a change', () => {
    const { container } = renderSidebar();
    act(() => setRecordShortcut('Control+Shift+Digit1'));
    expect(hint(container)).toHaveTextContent('⌃⇧1');
    act(() => setRecordShortcut('Alt+Super+KeyM'));
    expect(hint(container)).toHaveTextContent('⌥⌘M');
  });

  it('writes the stored shortcut with the keys of the platform', () => {
    Object.defineProperty(navigator, 'platform', { configurable: true, value: 'Win32' });
    const { container } = renderSidebar();
    expect(hint(container)).toHaveTextContent('Ctrl+Alt+R');
    act(() => setRecordShortcut('Control+Alt+KeyM'));
    expect(hint(container)).toHaveTextContent('Ctrl+Alt+M');
  });

  it('shows no hint without a global shortcut', () => {
    const { container } = renderSidebar();
    act(() => setRecordShortcut(''));
    expect(hint(container)).not.toBeInTheDocument();
  });
});
