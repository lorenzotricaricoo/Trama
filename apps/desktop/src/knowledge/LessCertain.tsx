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
 * Which lists of a page show their less certain items: folded by default, for this visit
 * only. The list holding a less certain item the command bar found is open, so the item
 * can be shown, until the user folds it again.
 */
export function useFolds<K extends string>(
  focusItemId: string | undefined,
  unsure: Partial<Record<K, readonly Pick<Item, 'id'>[]>>,
) {
  // What the user chose for each list; a list they did not touch follows the search.
  const [chosen, setChosen] = useState<Partial<Record<K, boolean>>>({});
  const found = focusItemId
    ? (Object.keys(unsure) as K[]).find((key) =>
        unsure[key]?.some((item) => item.id === focusItemId),
      )
    : undefined;
  // Another item found opens its list again, whatever was chosen before.
  const [seen, setSeen] = useState(focusItemId);
  if (seen !== focusItemId) {
    setSeen(focusItemId);
    setChosen({});
  }
  const isOpen = (key: K) => chosen[key] ?? key === found;
  return {
    isOpen,
    toggle: (key: K) => setChosen((current) => ({ ...current, [key]: !isOpen(key) })),
  };
}

/**
 * The quiet row under the confident items of a list that folds the less certain ones:
 * "12 more, less certain", or "6 less certain" when the list has nothing else. Open, it
 * heads them. No badge, no percentage: the curator's numbers stay in the core.
 */
export function LessCertainRow({
  count,
  alone,
  open,
  onToggle,
  check = false,
}: {
  count: number;
  /** The list has no confident item. */
  alone: boolean;
  open: boolean;
  onToggle: () => void;
  /** The list has a check column (actions): the chevron sits in it. */
  check?: boolean;
}) {
  const { t } = useI18n();
  if (count === 0) return null;
  const label = open
    ? t('less-certain-open', { count })
    : alone
      ? t('less-certain-only', { count })
      : t('less-certain-more', { count });
  return (
    <li className="pj-row pj-fold-row" data-check={check || undefined}>
      <Button className="pj-fold" aria-expanded={open} onPress={onToggle}>
        <CaretRightIcon className="pj-fold-ic" data-open={open || undefined} aria-hidden />
        <span>{label}</span>
      </Button>
    </li>
  );
}
