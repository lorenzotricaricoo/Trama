import { render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { Sidebar } from '../shell/Sidebar';
import type { DoubtCard } from './api';
import { choices, dragOutcome, question } from './choices';
import { commands } from '../test/core';
import {
  core,
  t,
  SYNC,
  doubt,
  NEW_PROJECT,
  SAME_PERSON,
  BRIEF,
  quote,
  SAME_PROJECT,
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

describe('Doubts of the maintenance pass', () => {
  it('shows two projects side by side, each with its own quote', async () => {
    core.doubts = [SAME_PROJECT];
    const { user, onOpenCitation } = renderScreen();
    const card = (await heading('Are “Orsa app” and “Orsa” the same project?')).closest('article');
    const top = within(card as HTMLElement);
    expect(top.getByText('Orsa app')).toBeInTheDocument();
    expect(top.getByText('No description')).toBeInTheDocument();
    expect(top.getByText('The loyalty app for the bakeries')).toBeInTheDocument();
    expect(top.getByText('Stays')).toBeInTheDocument();
    expect(top.queryByText('Why I have a doubt')).not.toBeInTheDocument();
    // The quotes come from two sources: the card names none of them.
    expect(top.getByText('Asked by the curator')).toBeInTheDocument();
    expect(top.getByRole('button', { name: /Yes, merge into “Orsa”/ })).toHaveTextContent(
      'my proposal',
    );
    expect(top.getByRole('button', { name: /No, they're two projects/ })).toBeInTheDocument();

    // Each quote opens its own source.
    await user.click(top.getByRole('button', { name: 'Open Orsa brief at the passage' }));
    expect(onOpenCitation).toHaveBeenCalledWith(SAME_PROJECT.quotes[1], BRIEF);
    await user.click(top.getByRole('button', { name: 'Open Weekly sync at 02:05' }));
    expect(onOpenCitation).toHaveBeenCalledWith(SAME_PROJECT.quotes[0], SYNC);

    await user.keyboard('1');
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd3',
      option: 'project:orsa',
      project: null,
      other: null,
    });
  });

  it('shows a quote without its Markdown marks', async () => {
    core.doubts = [
      doubt({
        ...STALE_ACTION,
        quotes: [quote('brief', '- **Anna Rossi**: finish the [analysis](https://x.test/a)', null)],
      }),
    ];
    const { user, onOpenCitation } = renderScreen();
    const card = (await heading('Is “Prepare the press kit” still open?')).closest('article');
    const top = within(card as HTMLElement);
    expect(top.getByText('Anna Rossi: finish the analysis')).toBeInTheDocument();
    // Opening the passage still uses the stored quote, not the displayed one.
    await user.click(top.getByRole('button', { name: /passage/i }));
    expect(onOpenCitation).toHaveBeenCalledWith(
      expect.objectContaining({
        quote: '- **Anna Rossi**: finish the [analysis](https://x.test/a)',
      }),
      BRIEF,
    );
  });

  it('shows a quote from a meeting as it was said', async () => {
    const speech = 'we said 2 * 3 * 4, snake_case_name, # 5, [sic], a > b\n- one\n1. two';
    core.doubts = [
      doubt({
        ...STALE_ACTION,
        source: SYNC,
        sources: [SYNC],
        quotes: [quote('sync', speech, 5_000)],
      }),
    ];
    renderScreen();
    const card = (await heading('Is “Prepare the press kit” still open?')).closest('article');
    expect(
      within(card as HTMLElement).getByText(
        (_, el) => el?.tagName === 'Q' && el.textContent === speech,
      ),
    ).toBeInTheDocument();
  });

  it('asks whether a forgotten action is still open', async () => {
    core.doubts = [STALE_ACTION];
    const { user } = renderScreen();
    const card = (await heading('Is “Prepare the press kit” still open?')).closest('article');
    const top = within(card as HTMLElement);
    expect(top.getByText('Nobody has mentioned it for 44 days')).toBeInTheDocument();
    expect(top.getByText("I'll prepare the press kit")).toBeInTheDocument();
    const labels = top
      .getAllByRole('button')
      .filter((button) => button.classList.contains('ds-opt'))
      .map((button) => button.querySelector('.ds-ol')?.textContent);
    expect(labels).toEqual(['Yes, still open', "No, it's done", 'No, it was dropped']);
    expect(top.getByRole('button', { name: /No, it's done/ })).toHaveTextContent('my proposal');

    await user.keyboard('3');
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')[0]?.args.option).toBe('dropped'));
  });

  it('read the same in Italian', () => {
    const tIt = createTranslate(createBundle('it'));
    expect(question(tIt, SAME_PROJECT)).toBe('«Orsa app» e «Orsa» sono lo stesso progetto?');
    expect(choices(tIt, SAME_PROJECT).map((choice) => choice.label)).toEqual([
      'Sì, uniscilo a «Orsa»',
      'No, sono due progetti',
      'Un altro progetto…',
    ]);
    expect(question(tIt, STALE_ACTION)).toBe('«Prepare the press kit» è ancora aperta?');
    expect(choices(tIt, STALE_ACTION).map((choice) => choice.label)).toEqual([
      'Sì, è ancora aperta',
      'No, è fatta',
      'No, è stata abbandonata',
    ]);
  });

  it('keep the old wording for an action a source says is done', () => {
    const closed = doubt({ ...STALE_ACTION, subject: { ...STALE_ACTION.subject, stale: false } });
    expect(question(t, closed)).toBe('Is the action “Prepare the press kit” done?');
  });
});

describe('Doubt cards', () => {
  it('ask about items, updates, closed actions and replaced decisions', () => {
    const item = (subject: Partial<DoubtCard['subject']>, kind: DoubtCard['kind'] = 'item') =>
      doubt({
        id: 'x',
        kind,
        subject: { ...NEW_PROJECT.subject, project: null, ...subject },
      });
    expect(question(t, item({ text: 'Send the keys', itemKind: 'action' }))).toBe(
      'Add the action “Send the keys”?',
    );
    expect(
      question(
        t,
        item({ text: 'Release in February', other: 'Release in January', updates: true }),
      ),
    ).toBe('Does “Release in February” update “Release in January”?');
    expect(question(t, item({ text: 'Send the keys' }, 'closeAction'))).toBe(
      'Is the action “Send the keys” done?',
    );
    expect(question(t, item({ text: 'February', other: 'January' }, 'replaceDecision'))).toBe(
      'Does “February” replace “January”?',
    );
    expect(question(t, item({}, 'assignment'))).toBe("The curator isn't sure about this change.");
  });

  it('name each known person when there are several', () => {
    const many = doubt({
      ...SAME_PERSON,
      options: [
        { key: 'person:a', person: 'Marco Bassi', project: null },
        { key: 'person:b', person: 'Marco Bianchi', project: null },
        { key: 'no', person: null, project: null },
      ],
    });
    expect(question(t, many)).toBe('Is “Marco B.” someone you already know?');
    expect(choices(t, many).map((choice) => choice.label)).toEqual([
      "Yes, it's Marco Bassi",
      "Yes, it's Marco Bianchi",
      'No, someone new',
      "It's someone else…",
    ]);
  });

  it('count a drag as an answer when it goes far or fast enough', () => {
    expect(dragOutcome(120, 0)).toBe('accept');
    expect(dragOutcome(40, 800)).toBe('accept');
    expect(dragOutcome(20, 800)).toBe('stay');
    expect(dragOutcome(-115, 0)).toBe('skip');
    expect(dragOutcome(-40, -700)).toBe('skip');
    expect(dragOutcome(80, 100)).toBe('stay');
  });
});

describe('Doubts progress with many doubts', () => {
  const many = (count: number) =>
    Array.from({ length: count }, (_, index) =>
      doubt({ id: `m${index}`, kind: 'samePerson', ...{ proposal: 'no' } }),
    );

  it('keeps one step per doubt and the counter for few doubts', async () => {
    core.doubts = many(3);
    renderScreen();
    const bar = await screen.findByRole('progressbar', { name: 'Progress' });
    expect(bar).toHaveAttribute('aria-valuetext', '1 of 3');
    expect(bar).not.toHaveAttribute('data-compact');
    expect(bar.querySelectorAll('.ds-step')).toHaveLength(3);
    expect(screen.getByText('1 of 3')).toBeInTheDocument();
  });

  it('turns into a compact bar past 20 doubts, with the counter and what is done', async () => {
    core.doubts = many(91);
    const { user } = renderScreen();
    const bar = await screen.findByRole('progressbar', { name: 'Progress' });
    expect(bar).toHaveAttribute('data-compact', 'true');
    expect(bar).toHaveAttribute('aria-valuemax', '91');
    expect(bar).toHaveAttribute('aria-valuetext', '1 of 91');
    expect(screen.getByText('1 of 91')).toBeInTheDocument();
    await user.keyboard('{ArrowRight}');
    await waitFor(() => {
      expect(screen.getByText('2 of 91')).toBeInTheDocument();
    });
    expect(bar).toHaveAttribute('aria-valuenow', '1');
    expect(bar.querySelectorAll('[data-step="done"]')).toHaveLength(1);
  });
});

describe('Doubts in the sidebar', () => {
  it('shows how many are waiting', () => {
    render(
      <I18nProvider locale="en">
        <Sidebar
          active="home"
          collapsed={false}
          counts={{ doubts: 3 }}
          onNavigate={vi.fn()}
          onToggle={vi.fn()}
          onRecord={vi.fn()}
          onCommandBar={vi.fn()}
        />
      </I18nProvider>,
    );
    const link = screen.getByRole('link', { name: 'Doubts, 3 waiting' });
    expect(link).toHaveTextContent('3');
  });
});
