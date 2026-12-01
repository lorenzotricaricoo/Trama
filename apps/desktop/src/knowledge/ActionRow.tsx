import type { ReactNode } from 'react';
import { Button, Checkbox, Menu, MenuItem, MenuTrigger, Popover } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { SourceRow } from '../notes/api';
import { formatClock } from '../recording/format';
import { useSourceFormat } from '../screens/sources';
import {
  ArrowCounterClockwiseIcon,
  ArrowSquareOutIcon,
  ChatTeardropTextIcon,
  CheckIcon,
  DotsThreeIcon,
} from '../ui/icons';
import type { ShowNotice } from '../shell/Notice';
import { setActionClosed, type Item, type Person } from './api';
import type { OpenCitation } from './Citations';
import { initials, personName, useDay } from './format';
import { useChangeNotice } from './useChangeNotice';
import './history.css';

/** What the user can do on an action (ADR 0009): close it by hand, write the curator a
 * note about it, open the source it comes from. */
export interface ActionHandlers {
  /** Closes the action by hand (`closed by you`), or opens it again. */
  onToggle: (item: Item, closed: boolean) => void;
  /** Opens the composer of a note for the curator about the action. */
  onNote: (item: Item) => void;
  sources: readonly SourceRow[];
  onOpenCitation: OpenCitation;
}

/**
 * The handlers of the actions of a page: closing by hand announces the change with *Undo*,
 * a note opens the page's composer on the action.
 */
export function useActionHandlers({
  onNotice,
  onChanged,
  onNote,
  sources,
  onOpenCitation,
}: {
  onNotice: ShowNotice;
  onChanged: () => void;
  onNote: (item: Item) => void;
  sources: readonly SourceRow[];
  onOpenCitation: OpenCitation;
}): ActionHandlers {
  const { t } = useI18n();
  const announce = useChangeNotice(onNotice, onChanged);
  return {
    onToggle: (item, closed) => {
      setActionClosed(item.id, closed)
        .then((change) =>
          announce(closed ? t('action-closed-notice') : t('action-reopened-notice'), change),
        )
        .catch((error: unknown) => {
          console.error('Cannot change the action', error);
          onNotice(t('action-edit-failed'));
        });
    },
    onNote,
    sources,
    onOpenCitation,
  };
}

/** An action: whether it is closed and by whom, who owns it, when it is due. */
export function ActionRow({
  item,
  owner,
  cites,
  onOpenPerson,
  extra,
  hasNote = false,
  handlers,
  unsure = false,
}: {
  item: Item;
  owner?: Person;
  cites: ReactNode;
  onOpenPerson?: (personId: string) => void;
  /** Something more to show, such as the project of the action on a person's page. */
  extra?: ReactNode;
  /** The action has a note for the curator. */
  hasNote?: boolean;
  /** Without them, the action is read only. */
  handlers?: ActionHandlers;
  /** A less certain action, shown under the confident ones (ADR 0010): a quieter row. */
  unsure?: boolean;
}) {
  const { t } = useI18n();
  const day = useDay();
  const closed = item.state !== 'open';
  const status =
    item.state === 'open'
      ? t('action-open')
      : item.state === 'dropped'
        ? t('action-dropped')
        : item.closedBy === 'user'
          ? t('action-closed-by-you')
          : t('action-closed-by-curator');
  const ownerName = owner ? personName(t, owner) : '';
  const check = (
    <span className="pj-check" aria-hidden>
      <CheckIcon />
    </span>
  );
  return (
    <li
      className="pj-row pj-act"
      data-item={item.id}
      data-closed={closed || undefined}
      data-unsure={unsure || undefined}
    >
      {handlers ? (
        <Checkbox
          className="pj-check-box"
          isSelected={closed}
          onChange={(selected) => handlers.onToggle(item, selected)}
          aria-label={t('action-check-label', { text: item.text })}
        >
          {check}
        </Checkbox>
      ) : (
        check
      )}
      <span className="pj-text">
        <span className="pj-act-text">{item.text}</span>
        {hasNote && (
          <ChatTeardropTextIcon className="pj-nind" role="img" aria-label={t('action-has-note')} />
        )}
        {cites}
        {item.dueOn && <span className="pj-due">{t('action-due', { date: day(item.dueOn) })}</span>}
      </span>
      {extra}
      {owner &&
        (onOpenPerson ? (
          <Button className="chip pj-chip-btn" onPress={() => onOpenPerson(owner.id)}>
            <span className="pj-av pj-av-sm" aria-hidden>
              {initials(ownerName)}
            </span>
            {ownerName}
          </Button>
        ) : (
          <span className="chip">
            <span className="pj-av pj-av-sm" aria-hidden>
              {initials(ownerName)}
            </span>
            {ownerName}
          </span>
        ))}
      <span className="chip pj-status" data-open={item.state === 'open' || undefined}>
        {status}
      </span>
      {handlers && <ActionMenu item={item} handlers={handlers} />}
    </li>
  );
}

/** The "…" menu of an action. */
function ActionMenu({ item, handlers }: { item: Item; handlers: ActionHandlers }) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const closed = item.state !== 'open';
  const citation = item.citations[0];
  const source = citation
    ? handlers.sources.find((candidate) => candidate.id === citation.sourceId)
    : undefined;
  const at =
    source?.kind === 'meeting' && citation?.atMs !== null && citation?.atMs !== undefined
      ? formatClock(citation.atMs)
      : null;
  return (
    <MenuTrigger>
      <Button className="icon-btn pj-imore" aria-label={t('action-menu')}>
        <DotsThreeIcon aria-hidden />
      </Button>
      <Popover className="set-popover pj-menu-pop" placement="bottom end">
        <Menu
          className="set-listbox"
          aria-label={t('action-menu')}
          onAction={(key) => {
            if (key === 'toggle') handlers.onToggle(item, !closed);
            if (key === 'note') handlers.onNote(item);
            if (key === 'source' && citation && source) handlers.onOpenCitation(citation, source);
          }}
          disabledKeys={source ? [] : ['source']}
        >
          <MenuItem id="toggle" className="set-option pj-menu-item">
            {closed ? <ArrowCounterClockwiseIcon aria-hidden /> : <CheckIcon aria-hidden />}
            {closed ? t('action-reopen') : t('action-close')}
          </MenuItem>
          <MenuItem id="note" className="set-option pj-menu-item">
            <ChatTeardropTextIcon aria-hidden />
            {t('action-note')}
          </MenuItem>
          <MenuItem
            id="source"
            className="set-option pj-menu-item"
            textValue={t('action-open-source')}
          >
            <ArrowSquareOutIcon aria-hidden />
            <span className="pj-menu-text">{t('action-open-source')}</span>
            {source && <span className="pj-menu-meta">{at ?? format.name(source)}</span>}
          </MenuItem>
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}
