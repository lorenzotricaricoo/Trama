import {
  useCallback,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import {
  Autocomplete,
  Button,
  Form,
  Heading,
  Input,
  Label,
  ListBox,
  ListBoxItem,
  MenuItem,
  TextField,
  useFilter,
  type Key,
  type Selection,
} from 'react-aria-components';
import type { CommandError } from '../bindings';
import { useDay } from '../i18n/dates';
import { useI18n } from '../i18n/I18nProvider';
import { errorCode } from '../lib/error';
import type { ShowNotice } from '../shell/Notice';
import { ModalDialog } from '../ui/Dialog';
import {
  CalendarBlankIcon,
  FoldersIcon,
  MagnifyingGlassIcon,
  PencilSimpleIcon,
  UserIcon,
} from '../ui/icons';
import { MenuButton } from '../ui/MenuButton';
import { ReadFailed } from '../ui/ReadFailed';
import {
  listPeople,
  listProjects,
  updateItem,
  type Item,
  type ItemCorrection,
  type ProjectColor,
} from './api';
import { initials, personName } from './format';
import { ProjectIcon, projectColorClass } from './projectIcons';
import { useChangeNotice } from './useChangeNotice';
import { useCoreQuery } from './useCoreQuery';
import './item-edit.css';
import '../settings/settings.css';
import '../ui/controls.css';

/** The fields of an item corrected in a dialog; the text is corrected in place. */
type ItemEditKind = 'owner' | 'due' | 'project';

/**
 * What a row needs to correct its item by hand (#386): each correction is a change by the
 * user, announced with *Undo*, and the curator leaves the field as the user set it.
 */
export interface ItemEdits {
  /** Saves a new text; resolves to whether it was saved (a refusal is announced). */
  saveText: (item: Item, text: string) => Promise<boolean>;
  /** Opens the dialog that corrects one field. */
  open: (item: Item, kind: ItemEditKind) => void;
}

/** The message that explains a refused correction. */
function refusal(code: CommandError) {
  switch (code) {
    case 'empty_text':
      return 'item-edit-empty-text';
    case 'invalid_date':
      return 'item-edit-invalid-date';
    case 'project_archived':
      return 'item-edit-project-archived';
    case 'project_not_found':
      return 'item-edit-project-gone';
    case 'person_not_found':
      return 'item-edit-person-gone';
    case 'item_not_found':
      return 'item-edit-gone';
    default:
      return 'item-edit-failed';
  }
}

/**
 * Gives the focus back to the "…" button of an item's row, once what opened from it (the
 * field in place, a dialog) is gone. A row that moved away (another project, another
 * group of dates) leaves the focus where it is.
 */
export function focusRowMenu(itemId: string) {
  window.setTimeout(() => {
    const button = document.querySelector<HTMLElement>(`[data-item="${itemId}"] .pj-imore`);
    button?.focus();
  }, 0);
}

/**
 * The corrections of the items of a screen: a row saves its text through `edits`, and opens
 * the dialogs of the other fields, which `dialog` renders. One dialog at a time.
 */
export function useItemEdits(onNotice: ShowNotice): { edits: ItemEdits; dialog: ReactNode } {
  const { t } = useI18n();
  const day = useDay();
  const announce = useChangeNotice(onNotice);
  const [editing, setEditing] = useState<{ item: Item; kind: ItemEditKind } | null>(null);

  const correct = useCallback(
    async (item: Item, correction: ItemCorrection, notice: string): Promise<boolean> => {
      try {
        announce(notice, await updateItem(item.id, correction));
        return true;
      } catch (error) {
        const code = errorCode(error);
        // The value was already there: nothing to say, nothing to undo.
        if (code === 'nothing_to_change') return true;
        console.error('Cannot correct the item', code);
        onNotice(t(refusal(code)));
        return false;
      }
    },
    [announce, onNotice, t],
  );

  const edits = useMemo<ItemEdits>(
    () => ({
      saveText: (item, text) => correct(item, { field: 'text', text }, t('item-text-edited')),
      open: (item, kind) => setEditing({ item, kind }),
    }),
    [correct, t],
  );

  const close = () => {
    if (editing) focusRowMenu(editing.item.id);
    setEditing(null);
  };
  /** Saves, and closes the dialog once saved; a refusal keeps it open. */
  const save = (correction: ItemCorrection, notice: string) => {
    if (!editing) return;
    void correct(editing.item, correction, notice).then((saved) => {
      if (saved) close();
    });
  };

  let dialog: ReactNode = null;
  if (editing?.kind === 'due') {
    dialog = (
      <DueDialog
        key={editing.item.id}
        item={editing.item}
        onSave={(date) =>
          save(
            { field: 'dueOn', date },
            date ? t('item-due-set', { date: day(date) }) : t('item-due-cleared'),
          )
        }
        onClose={close}
      />
    );
  } else if (editing) {
    const { kind } = editing;
    dialog = (
      <PickDialog
        key={editing.item.id}
        item={editing.item}
        of={kind === 'owner' ? 'people' : 'projects'}
        onPick={(id, name) =>
          save(
            kind === 'owner' ? { field: 'owner', id } : { field: 'project', id },
            kind === 'owner'
              ? id
                ? t('item-owner-set', { name })
                : t('item-owner-cleared')
              : id
                ? t('item-project-moved', { name })
                : t('item-project-cleared'),
          )
        }
        onClose={close}
      />
    );
  }
  return { edits, dialog };
}

const tidy = (text: string) => text.split(/\s+/).filter(Boolean).join(' ');

/**
 * An item's text in place, to correct: ↵ saves, Esc cancels, and either gives the focus back
 * to the row's "…" button. Leaving the field saves too, as the page title does. A refused
 * text (empty) keeps the field open.
 */
export function ItemTextField({
  item,
  onSave,
  onDone,
}: {
  item: Item;
  onSave: (text: string) => Promise<boolean>;
  /** The field closes; `back` asks for the focus on the row's menu. */
  onDone: (back: boolean) => void;
}) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(item.text);
  const done = useRef(false);
  const finish = (back: boolean) => {
    done.current = true;
    onDone(back);
  };
  const commit = (back: boolean) => {
    if (done.current) return;
    const next = tidy(draft);
    if (next === item.text) {
      finish(back);
      return;
    }
    void onSave(next).then((saved) => {
      if (saved) finish(back);
    });
  };
  const onKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      commit(true);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      finish(true);
    }
  };
  return (
    <input
      className="pj-text-input"
      value={draft}
      aria-label={t('item-text-label')}
      aria-description={t('item-text-hint')}
      maxLength={1000}
      onChange={(event) => setDraft(event.target.value)}
      onKeyDown={onKey}
      onBlur={() => commit(false)}
      autoFocus
    />
  );
}

/** The entries of the "…" menu of a row that correct its item: [`onEditMenu`] runs them. */
export function EditMenuItems({ item }: { item: Item }) {
  const { t } = useI18n();
  const action = item.kind === 'action';
  return (
    <>
      <MenuItem id="edit-text" className="set-option pj-menu-item">
        <PencilSimpleIcon aria-hidden />
        {t('item-edit-text')}
      </MenuItem>
      {action && (
        <MenuItem id="edit-owner" className="set-option pj-menu-item">
          <UserIcon aria-hidden />
          {t('item-edit-owner')}
        </MenuItem>
      )}
      {action && (
        <MenuItem id="edit-due" className="set-option pj-menu-item">
          <CalendarBlankIcon aria-hidden />
          {t('item-edit-due')}
        </MenuItem>
      )}
      <MenuItem id="edit-project" className="set-option pj-menu-item">
        <FoldersIcon aria-hidden />
        {t('item-edit-project')}
      </MenuItem>
    </>
  );
}

/**
 * What a key of [`EditMenuItems`] does: the text is corrected in place (`onEditText`), the
 * other fields in their dialog. Returns whether the key was one of them.
 */
export function onEditMenu(
  key: Key,
  item: Item,
  edits: ItemEdits,
  onEditText: () => void,
): boolean {
  if (key === 'edit-text') onEditText();
  else if (key === 'edit-owner') edits.open(item, 'owner');
  else if (key === 'edit-due') edits.open(item, 'due');
  else if (key === 'edit-project') edits.open(item, 'project');
  else return false;
  return true;
}

/**
 * A decision, a requirement or an open question on a project page, with the "…" menu that
 * corrects its text and moves it to another project (#386).
 */
export function ItemRow({
  item,
  strong = false,
  meta,
  cites,
  edits,
  lead,
}: {
  item: Item;
  /** A decision's text stands out. */
  strong?: boolean;
  /** The date beside it; a source's page shows none. */
  meta?: ReactNode;
  cites: ReactNode;
  /** Without them, the row is read only. */
  edits?: ItemEdits;
  /** A line above the text, such as the kind of item on a source's page. */
  lead?: ReactNode;
}) {
  const { t } = useI18n();
  const [editing, setEditing] = useState(false);
  const label = item.text.trim()
    ? t('action-menu', { text: item.text })
    : t('action-menu-untitled');
  return (
    <li
      className="pj-row pj-dec"
      data-item={item.id}
      data-unsure={!item.confident || undefined}
      data-editable={edits ? true : undefined}
    >
      <span className={strong ? 'pj-text pj-strong' : 'pj-text'}>
        {lead}
        {editing && edits ? (
          <ItemTextField
            item={item}
            onSave={(text) => edits.saveText(item, text)}
            onDone={(back) => {
              setEditing(false);
              if (back) focusRowMenu(item.id);
            }}
          />
        ) : (
          item.text
        )}
        {cites}
      </span>
      {meta !== undefined && <span className="pj-meta">{meta}</span>}
      {edits && (
        <MenuButton
          ariaLabel={label}
          buttonClassName="icon-btn pj-imore"
          popoverClassName="pj-menu-pop"
          menuProps={{
            'aria-label': label,
            onAction: (key) => onEditMenu(key, item, edits, () => setEditing(true)),
          }}
        >
          <EditMenuItems item={item} />
        </MenuButton>
      )}
    </li>
  );
}

/** A person or a project to choose. */
interface Choice {
  id: string;
  name: string;
  /** The other names it is found by. */
  aliases: string[];
  detail: string;
  icon: string | null;
  color: ProjectColor | null;
}

/** The row that takes the field away: no one, no project. */
const NONE = '\u0000none';

/**
 * The owner of an action, or the project of an item, chosen in a searchable list (↑↓ move,
 * ↵ chooses, Esc closes): "No one" / "No project" first, the current one ticked. An
 * archived project is not offered. Choosing saves at once.
 */
function PickDialog({
  item,
  of,
  onPick,
  onClose,
}: {
  item: Item;
  of: 'people' | 'projects';
  onPick: (id: string | null, name: string) => void;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const { contains } = useFilter({ sensitivity: 'base' });
  const people = of === 'people';
  const query = useCoreQuery<Choice[]>(
    async () =>
      people
        ? (await listPeople()).map((person) => ({
            id: person.id,
            name: personName(t, person),
            aliases: person.aliases,
            detail: person.role,
            icon: null,
            color: null,
          }))
        : (await listProjects())
            .filter((project) => !project.archived)
            .map((project) => ({
              id: project.id,
              name: project.name,
              aliases: project.aliases,
              detail: '',
              icon: project.icon,
              color: project.color,
            })),
    [people, t],
    { kinds: [of] },
  );
  const [input, setInput] = useState('');
  const current = (people ? item.ownerId : item.projectId) ?? NONE;
  const choices = query.data ?? [];
  const noneLabel = people ? t('item-owner-none') : t('item-project-none');
  const search = people ? t('item-owner-search') : t('item-project-search');

  const onSelectionChange = (keys: Selection) => {
    if (keys === 'all') return;
    const [key] = [...keys];
    // The current one chosen again: nothing to change.
    if (key === undefined || key === current) {
      onClose();
      return;
    }
    if (key === NONE) {
      onPick(null, '');
      return;
    }
    const choice = choices.find((candidate) => candidate.id === key);
    if (choice) onPick(choice.id, choice.name);
  };

  return (
    <ModalDialog onClose={onClose}>
      <Heading slot="title" className="set-dialog-title">
        {people
          ? t('item-owner-title', { text: item.text })
          : t('item-project-title', { text: item.text })}
      </Heading>
      {query.status === 'failed' ? (
        <ReadFailed
          title={people ? t('item-owner-failed') : t('item-project-failed')}
          onRetry={query.retry}
        />
      ) : (
        <Autocomplete
          inputValue={input}
          onInputChange={setInput}
          // "No one" / "No project" while nothing is typed: a search looks for someone.
          filter={(text, typed, node) =>
            node.key === NONE ? typed.trim() === '' : contains(text, typed)
          }
        >
          <TextField className="set-field ie-search" aria-label={search} autoFocus>
            <MagnifyingGlassIcon className="ie-search-ic" aria-hidden />
            <Input className="set-input" placeholder={search} />
          </TextField>
          <ListBox
            className="ie-list"
            aria-label={people ? t('item-owner-list') : t('item-project-list')}
            aria-busy={query.status === 'loading' || undefined}
            selectionMode="single"
            selectedKeys={[current]}
            onSelectionChange={onSelectionChange}
          >
            <ListBoxItem id={NONE} className="ie-option" textValue={noneLabel}>
              <span className="ie-none">{noneLabel}</span>
            </ListBoxItem>
            {choices.map((choice) => (
              <ListBoxItem
                key={choice.id}
                id={choice.id}
                className="ie-option"
                textValue={[choice.name, ...choice.aliases].join(', ')}
              >
                {people ? (
                  <span className="pj-av pj-av-sm" aria-hidden>
                    {initials(choice.name)}
                  </span>
                ) : (
                  <span className={`pj-big ie-icon ${projectColorClass(choice.color)}`} aria-hidden>
                    <ProjectIcon name={choice.icon} />
                  </span>
                )}
                <span className="ie-name">{choice.name}</span>
                {choice.detail && <span className="ie-detail">{choice.detail}</span>}
              </ListBoxItem>
            ))}
          </ListBox>
        </Autocomplete>
      )}
      <div className="set-dialog-actions">
        <Button className="set-btn" onPress={onClose}>
          {t('item-edit-cancel')}
        </Button>
      </div>
    </ModalDialog>
  );
}

/**
 * An action's due date: a date field (the calendar of the system), *No date* to clear it.
 * The dialog stays open until the date is saved; a refused one keeps it.
 */
function DueDialog({
  item,
  onSave,
  onClose,
}: {
  item: Item;
  onSave: (date: string | null) => void;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const [date, setDate] = useState(item.dueOn ?? '');
  const changed = date !== '' && date !== item.dueOn;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (changed) onSave(date);
  };
  return (
    <ModalDialog onClose={onClose}>
      <Form className="pp-form" onSubmit={submit}>
        <Heading slot="title" className="set-dialog-title">
          {t('item-due-title', { text: item.text })}
        </Heading>
        <TextField className="set-field" value={date} onChange={setDate} autoFocus>
          <Label className="set-field-label">{t('item-due-label')}</Label>
          <Input className="set-input" type="date" />
        </TextField>
        <div className="set-dialog-actions">
          <Button className="set-btn" isDisabled={!item.dueOn} onPress={() => onSave(null)}>
            {t('item-due-none')}
          </Button>
          <Button className="set-btn" onPress={onClose}>
            {t('item-edit-cancel')}
          </Button>
          <Button className="set-btn" data-variant="primary" type="submit" isDisabled={!changed}>
            {t('item-due-save')}
          </Button>
        </div>
      </Form>
    </ModalDialog>
  );
}
