import { useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { CaretRightIcon } from '../ui/icons';
import type { Item } from './api';
import './knowledge.css';

/** The confident items of a list, and the others (ADR 0010). */
export interface Split<T extends Pick<Item, 'confident'>> {
  sure: T[];
  unsure: T[];
}

/** Splits a list into its confident items and the less certain ones, keeping the order. */
export function splitByConfidence<T extends Pick<Item, 'confident'>>(
  items: readonly T[],
): Split<T> {
  return {
    sure: items.filter((item) => item.confident),
    unsure: items.filter((item) => !item.confident),
  };
}

/**
 * Which lists of a page show their less certain items, for this visit only. They are
 * folded under the confident ones, except in a list with no confident item (#336): it
 * starts open, or the page would read as empty. Whether a list started that way is decided
 * once, the first time it is seen with items: working through it (an edit makes an item
 * confident) does not fold it under the user. The list holding a less certain item the
 * command bar found is open too, so the item can be shown. The user can fold any of them.
 * `scope` says which page the lists are of: another page starts again. With `openAlone`
 * false, a list with nothing above its fold starts folded too (the closed actions, #356).
 */
export function useFolds<K extends string>(
  focusItemId: string | undefined,
  lists: Partial<Record<K, { sure: readonly unknown[]; unsure: readonly Pick<Item, 'id'>[] }>>,
  scope?: string,
  { openAlone = true }: { openAlone?: boolean } = {},
) {
  // What the user chose for each list; a list they did not touch follows the search.
  const [chosen, setChosen] = useState<Partial<Record<K, boolean>>>({});
  // Which lists started with no confident item, decided when each first has items.
  const [started, setStarted] = useState<{ scope?: string; alone: Partial<Record<K, boolean>> }>({
    scope,
    alone: {},
  });
  let alone: Partial<Record<K, boolean>> = started.scope === scope ? started.alone : {};
  const decided: Partial<Record<K, boolean>> = {};
  for (const key of Object.keys(lists) as K[]) {
    const list = lists[key];
    if (alone[key] === undefined && list && list.sure.length + list.unsure.length > 0) {
      decided[key] = openAlone && list.sure.length === 0;
    }
  }
  if (started.scope !== scope || Object.keys(decided).length > 0) {
    alone = { ...alone, ...decided };
    setStarted({ scope, alone });
    if (started.scope !== scope) setChosen({});
  }
  const found = focusItemId
    ? (Object.keys(lists) as K[]).find((key) =>
        lists[key]?.unsure.some((item) => item.id === focusItemId),
      )
    : undefined;
  // Another item found opens its list again, whatever was chosen before.
  const [seen, setSeen] = useState(focusItemId);
  if (seen !== focusItemId) {
    setSeen(focusItemId);
    setChosen({});
  }
  const isOpen = (key: K) => chosen[key] ?? (key === found || alone[key] === true);
  return {
    isOpen,
    toggle: (key: K) => setChosen((current) => ({ ...current, [key]: !isOpen(key) })),
  };
}

/**
 * The words of the row, by what it folds: items (masculine in Italian, "Altri 12, meno
 * certi"), the curator's changes on Home (feminine, "Altre 12, meno certe"), or the closed
 * actions of a list ("12 closed", #356), which read the same with or without open ones.
 */
const WORDS = {
  items: {
    open: 'less-certain-open',
    only: 'less-certain-only',
    more: 'less-certain-more',
  },
  changes: {
    open: 'home-less-certain-open',
    only: 'home-less-certain-only',
    more: 'home-less-certain-more',
  },
  closed: {
    open: 'actions-closed-open',
    only: 'actions-closed',
    more: 'actions-closed',
  },
} as const;

/**
 * The quiet row under the confident items of a list that folds the less certain ones:
 * "12 more, less certain", or "6 less certain" when the list has nothing else. Open, it
 * heads them. No badge, no percentage: the curator's numbers stay in the core. The closed
 * actions of a list fold under the same row, in their own words (`of="closed"`).
 */
export function LessCertainRow({
  count,
  alone,
  open,
  onToggle,
  check = false,
  of = 'items',
}: {
  count: number;
  /** The list has no confident item. */
  alone: boolean;
  open: boolean;
  onToggle: () => void;
  /** The list has a check column (actions): the chevron sits in it. */
  check?: boolean;
  /** What the row folds, for the words. */
  of?: keyof typeof WORDS;
}) {
  const { t } = useI18n();
  if (count === 0) return null;
  const words = WORDS[of];
  const label = open
    ? t(words.open, { count })
    : alone
      ? t(words.only, { count })
      : t(words.more, { count });
  return (
    <li className="pj-row pj-fold-row" data-check={check || undefined}>
      <Button className="pj-fold" aria-expanded={open} onPress={onToggle}>
        <CaretRightIcon className="pj-fold-ic" data-open={open || undefined} aria-hidden />
        <span>{label}</span>
      </Button>
    </li>
  );
}
