import { useState, type ReactNode } from 'react';
import { Button, Checkbox, MenuItem } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { SourceRow } from '../notes/api';
import { useSourceFormat } from '../screens/sources';
import {
  ArrowCounterClockwiseIcon,
  ArrowSquareOutIcon,
  ChatTeardropTextIcon,
  CheckIcon,
} from '../ui/icons';
import { MenuButton } from '../ui/MenuButton';
import type { ShowNotice } from '../shell/Notice';
import { setActionClosed, type Item, type Person } from './api';
import type { OpenCitation } from './Citations';
import { EditMenuItems, focusRowMenu, ItemTextField, onEditMenu, type ItemEdits } from './ItemEdit';
import { citationPage, initials, personName } from './format';
import { useChangeNotice } from './useChangeNotice';
import './history.css';
import { formatClock, useDay, useLocalDay } from '../i18n/dates';
import { dueState } from './due';
import './knowledge.css';
import '../ui/controls.css';

/** What the user can do on an action (ADR 0009): close it by hand, correct it (#386),
 * write the curator a note about it, open the source it comes from. */
export interface ActionHandlers {
  /** Closes the action by hand (`closed by you`), or opens it again. */
  onToggle: (item: Item, closed: boolean) => void;
  /** Opens the composer of a note for the curator about the action; without it the menu has
   * no such entry (a meeting's tile has no composer). */
  onNote?: (item: Item) => void;
  /** Corrects its text, owner, due date and project; without them the menu has no such entry. */
  edits?: ItemEdits;
  sources: readonly SourceRow[];
  /** Opens the source of the action; without it the menu has no such entry (the source
   * is the page itself, and the row has its own jump to the quote). */
  onOpenCitation?: OpenCitation;
}

/**
 * The handlers of the actions of a page: closing by hand announces the change with *Undo*,
 * a note opens the page's composer on the action.
 */
export function useActionHandlers({
  onNotice,
  onNote,
  edits,
  sources,
  onOpenCitation,
}: {
  onNotice: ShowNotice;
  onNote?: (item: Item) => void;
  edits?: ItemEdits;
  sources: readonly SourceRow[];
  onOpenCitation?: OpenCitation;
}): ActionHandlers {
  const { t } = useI18n();
  const announce = useChangeNotice(onNotice);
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
    edits,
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
  compact = false,
  lead,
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
  /** A row of Home's "Needs you" band (#387): closed from its check alone, with no state
   * chip and no "…" menu. */
  compact?: boolean;
  /** A line above the text, such as the kind of item on a source's page. */
  lead?: ReactNode;
}) {
  const { t } = useI18n();
  const day = useDay();
  const today = useLocalDay();
  // The text corrected in place, from the "…" menu (#386).
  const [editing, setEditing] = useState(false);
  const closed = item.state !== 'open';
  // An open action past its date, or due today, says so (#356); a closed one keeps its date.
  const due = item.dueOn && !closed ? dueState(item.dueOn, today) : 'later';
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
        {lead}
        {editing && handlers?.edits ? (
          <ItemTextField
            item={item}
            onSave={(text) => handlers.edits?.saveText(item, text) ?? Promise.resolve(false)}
            onDone={(back) => {
              setEditing(false);
              if (back) focusRowMenu(item.id);
            }}
          />
        ) : (
          <span className="pj-act-text">{item.text}</span>
        )}
        {hasNote && (
          <ChatTeardropTextIcon className="pj-nind" role="img" aria-label={t('action-has-note')} />
        )}
        {cites}
        {item.dueOn && (
          <span className="pj-due" data-due={due === 'later' ? undefined : due}>
            {due === 'overdue'
              ? t('action-overdue', { date: day(item.dueOn) })
              : due === 'today'
                ? t('action-due-today')
                : t('action-due', { date: day(item.dueOn) })}
          </span>
        )}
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
      {!compact && (
        <span className="chip pj-status" data-open={item.state === 'open' || undefined}>
          {status}
        </span>
      )}
      {handlers && !compact && (
        <ActionMenu item={item} handlers={handlers} onEditText={() => setEditing(true)} />
      )}
    </li>
  );
}

/** The "…" menu of an action. */
function ActionMenu({
  item,
  handlers,
  onEditText,
}: {
  item: Item;
  handlers: ActionHandlers;
  onEditText: () => void;
}) {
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
  // An action without text (never expected) keeps a name.
  const label = item.text.trim()
    ? t('action-menu', { text: item.text })
    : t('action-menu-untitled');
  return (
    <MenuButton
      ariaLabel={label}
      buttonClassName="icon-btn pj-imore"
      popoverClassName="pj-menu-pop"
      menuProps={{
        'aria-label': label,
        disabledKeys: source && handlers.onOpenCitation ? [] : ['source'],
        onAction: (key) => {
          if (key === 'toggle') handlers.onToggle(item, !closed);
          if (key === 'note') handlers.onNote?.(item);
          if (key === 'source' && citation && source) handlers.onOpenCitation?.(citation, source);
          if (handlers.edits) onEditMenu(key, item, handlers.edits, onEditText);
        },
      }}
    >
      <MenuItem id="toggle" className="set-option pj-menu-item">
        {closed ? <ArrowCounterClockwiseIcon aria-hidden /> : <CheckIcon aria-hidden />}
        {closed ? t('action-reopen') : t('action-close')}
      </MenuItem>
      {handlers.edits && <EditMenuItems item={item} />}
      {handlers.onNote && (
        <MenuItem id="note" className="set-option pj-menu-item">
          <ChatTeardropTextIcon aria-hidden />
          {t('action-note')}
        </MenuItem>
      )}
      {handlers.onOpenCitation && (
        <MenuItem
          id="source"
          className="set-option pj-menu-item"
          textValue={t('action-open-source')}
        >
          <ArrowSquareOutIcon aria-hidden />
          <span className="pj-menu-text">{t('action-open-source')}</span>
          {source && (
            <span className="pj-menu-meta">
              {at ??
                [format.name(source), citation && citationPage(t, citation)]
                  .filter(Boolean)
                  .join(' · ')}
            </span>
          )}
        </MenuItem>
      )}
    </MenuButton>
  );
}
