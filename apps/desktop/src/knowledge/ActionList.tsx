import type { ReactNode } from 'react';
import type { Item } from './api';
import { orderActions } from './due';
import { LessCertainRow, useFolds } from './LessCertain';

/** Whether the two folds of a list of actions are open, and how to fold them. */
export interface ActionFolds {
  lessCertain: { open: boolean; toggle: () => void };
  closed: { open: boolean; toggle: () => void };
}

/**
 * The folds of a page's actions, kept by the page while it is open (a tile folded and
 * unfolded finds them as they were): the less certain ones (ADR 0010), and the closed ones
 * (#356), folded under "12 closed" even when nothing is open. The command bar's item opens
 * the fold that holds it. `sure` and `unsure` are the whole lists, before any filter.
 */
export function useActionFolds(
  focusItemId: string | undefined,
  sure: readonly Item[],
  unsure: readonly Item[],
  scope: string | undefined,
): ActionFolds {
  const lessCertain = useFolds(focusItemId, { actions: { sure, unsure } }, scope);
  const { open, closed } = orderActions(sure);
  const closedFolds = useFolds(focusItemId, { closed: { sure: open, unsure: closed } }, scope, {
    openAlone: false,
  });
  return {
    lessCertain: {
      open: lessCertain.isOpen('actions'),
      toggle: () => lessCertain.toggle('actions'),
    },
    closed: { open: closedFolds.isOpen('closed'), toggle: () => closedFolds.toggle('closed') },
  };
}

/**
 * The actions of a page (#356): the open ones by due date, then the less certain ones
 * folded, then the closed ones folded under "12 closed". `keep` filters them; the folds
 * count what it keeps. With no action at all the list shows `empty`; with none kept,
 * `filtered`.
 */
export function ActionList({
  sure,
  unsure,
  keep,
  folds,
  row,
  empty,
  filtered,
}: {
  sure: readonly Item[];
  unsure: readonly Item[];
  keep?: (item: Item) => boolean;
  folds: ActionFolds;
  row: (item: Item) => ReactNode;
  empty: ReactNode;
  filtered?: ReactNode;
}) {
  if (sure.length === 0 && unsure.length === 0) return empty;
  const shownSure = keep ? sure.filter(keep) : sure;
  const shownUnsure = keep ? unsure.filter(keep) : unsure;
  if (shownSure.length === 0 && shownUnsure.length === 0) return filtered ?? empty;
  const { open, closed } = orderActions(shownSure);
  const lessCertain = orderActions(shownUnsure);
  const unsureRows = [...lessCertain.open, ...lessCertain.closed];
  return (
    <ul className="pj-rows">
      {open.map(row)}
      <LessCertainRow
        count={unsureRows.length}
        alone={shownSure.length === 0}
        open={folds.lessCertain.open}
        onToggle={folds.lessCertain.toggle}
        check
      />
      {folds.lessCertain.open && unsureRows.map(row)}
      <LessCertainRow
        of="closed"
        count={closed.length}
        alone={open.length === 0}
        open={folds.closed.open}
        onToggle={folds.closed.toggle}
        check
      />
      {folds.closed.open && closed.map(row)}
    </ul>
  );
}
