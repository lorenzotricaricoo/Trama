import { useMemo, useState, type KeyboardEvent } from 'react';
import {
  Autocomplete,
  Button,
  Input,
  ListBox,
  ListBoxItem,
  TextField,
  useFilter,
  type Key,
  type Selection,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { listPeople, listProjects, type ProjectColor } from '../knowledge/api';
import { initials, personName } from '../knowledge/format';
import { ProjectIcon, projectColorClass } from '../knowledge/projectIcons';
import { useCoreQuery } from '../knowledge/useCoreQuery';
import { KEY_SYMBOLS, modPressed, modShortcut } from '../shell/shortcuts';
import { MagnifyingGlassIcon, PlusIcon, WarningIcon, XIcon } from '../ui/icons';
import { ReadFailed } from '../ui/ReadFailed';
import type { DoubtCard, OtherAnswer, PickRetry } from './api';
import { folded, type PickKind } from './choices';
import '../knowledge/knowledge.css';

/** The row that creates a record with the name typed. */
const NEW_KEY = '\u0000new';

/** A person or a project the picker offers. */
interface PickRecord {
  id: string;
  name: string;
  /** A role, or a project's description. */
  detail: string;
  aliases: string[];
  /** For the user: the "you" tag. */
  isMe: boolean;
  /** For a project. */
  icon: string | null;
  color: ProjectColor | null;
  archived: boolean;
}

/** The records to choose among, as the core lists them. */
async function readRecords(kind: PickKind['records']): Promise<PickRecord[]> {
  if (kind === 'person') {
    return (await listPeople()).map((person) => ({
      id: person.id,
      name: person.name,
      detail: person.role,
      aliases: person.aliases,
      isMe: person.isMe,
      icon: null,
      color: null,
      archived: false,
    }));
  }
  return (await listProjects()).map((project) => ({
    id: project.id,
    name: project.name,
    detail: project.description,
    aliases: project.aliases,
    isMe: false,
    icon: project.icon,
    color: project.color,
    archived: project.archived,
  }));
}

interface RecordPickerProps {
  card: DoubtCard;
  kind: PickKind;
  /** The choice of an answer that could not be saved, to give again. */
  initial: PickRetry | null;
  onBack: () => void;
  /** Answers with the records chosen; `label` says what was chosen. */
  onConfirm: (answer: OtherAnswer, label: string) => void;
}

/**
 * "It's someone else…", "Another project…" (#148): a searchable list of the people or
 * projects of the library, inside the card like the editor of a new project. ↑↓ move, ↵
 * chooses (ticks, when several can be chosen; ⌘↵ then confirms), Esc goes back to the
 * card. A name nobody has can be created.
 */
export function RecordPicker({ card, kind, initial, onBack, onConfirm }: RecordPickerProps) {
  const { t } = useI18n();
  const { contains } = useFilter({ sensitivity: 'base' });
  const people = kind.records === 'person';
  const query = useCoreQuery(() => readRecords(kind.records), [kind.records], {
    kinds: [people ? 'people' : 'projects'],
  });
  const [input, setInput] = useState('');
  // An assignment starts with its proposed project ticked: "both" is one more tick.
  const [ids, setIds] = useState<string[]>(
    initial?.answer.ids ?? (kind.multiple ? card.subject.preselected : []),
  );
  const [newName, setNewName] = useState<string | null>(initial?.answer.newName ?? null);

  const all = useMemo(() => query.data ?? [], [query.data]);
  const excluded = useMemo(() => new Set(card.subject.excluded), [card.subject.excluded]);
  // An archived project is not offered: the curator no longer assigns sources to it.
  const offered = useMemo(
    () => all.filter((record) => !excluded.has(record.id) && !record.archived),
    [all, excluded],
  );
  const byId = useMemo(() => new Map(all.map((record) => [record.id, record])), [all]);
  const nameOf = (record: PickRecord) => (people ? personName(t, record) : record.name);

  const typed = input.trim().replace(/\s+/g, ' ');
  // A name typed that nobody has can be created; one somebody has is that record, and an
  // archived project's name says so rather than make a second one.
  const owner =
    typed === ''
      ? undefined
      : all.find(
          (record) =>
            folded(record.name) === folded(typed) ||
            record.aliases.some((alias) => folded(alias) === folded(typed)),
        );
  const createRow = typed !== '' && owner === undefined && query.status === 'ready';
  const archivedOwner = owner?.archived ? owner : undefined;
  const newSelected = newName !== null && folded(newName) === folded(typed);
  // One new project at a time: another name typed takes the place of the one ticked.
  const replacing = kind.multiple && newName !== null && !newSelected ? newName : null;
  const notice =
    initial === null
      ? null
      : initial.reason === 'nameTaken'
        ? t('doubts-pick-name-taken', { name: initial.answer.newName ?? '' })
        : t('doubts-pick-answer-failed');

  // What is chosen, each with how to take it out again.
  const chosen = [
    ...ids.map((id) => {
      const record = byId.get(id);
      return {
        key: id,
        label: record ? nameOf(record) : '',
        remove: () => {
          setIds((current) => current.filter((other) => other !== id));
        },
      };
    }),
    ...(newName === null
      ? []
      : [
          {
            key: NEW_KEY,
            label: newName,
            remove: () => {
              setNewName(null);
            },
          },
        ]),
  ].filter((entry) => entry.label !== '');
  const chosenLabels = chosen.map((entry) => entry.label);
  const count = ids.length + (newName === null ? 0 : 1);

  const confirm = (answer: OtherAnswer) => {
    const labels = [
      ...answer.ids.map((id) => {
        const record = byId.get(id);
        return record ? nameOf(record) : '';
      }),
      ...(answer.newName === null ? [] : [answer.newName]),
    ].filter((label) => label !== '');
    onConfirm(answer, labels.join(', '));
  };

  const confirmChosen = () => {
    if (count > 0) confirm({ ids, newName });
  };

  const onSelectionChange = (keys: Selection) => {
    if (keys === 'all') return;
    const next = new Set<Key>(keys);
    if (!kind.multiple) {
      const [key] = [...next];
      // ↵ on the row already chosen (after an answer that failed) gives it again.
      if (key === undefined) {
        confirmChosen();
        return;
      }
      const answer =
        key === NEW_KEY ? { ids: [], newName: typed } : { ids: [String(key)], newName: null };
      setIds(answer.ids);
      setNewName(answer.newName);
      confirm(answer);
      return;
    }
    setIds((current) => {
      const kept = current.filter((id) => next.has(id) || !offered.some((r) => r.id === id));
      const added = [...next].map(String).filter((id) => id !== NEW_KEY && !current.includes(id));
      return [...kept, ...added];
    });
    if (next.has(NEW_KEY) && !newSelected) setNewName(typed);
    else if (!next.has(NEW_KEY) && newSelected) setNewName(null);
  };

  const selectedKeys = new Set<Key>([...ids, ...(newSelected ? [NEW_KEY] : [])]);

  // Esc goes back and ⌘↵ confirms before the list or the field take the key.
  const onKeyDownCapture = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onBack();
    } else if (event.key === 'Enter' && modPressed(event) && kind.multiple) {
      event.preventDefault();
      event.stopPropagation();
      confirmChosen();
    }
  };

  const subjectName = card.subject.text ?? '';
  const title = people
    ? t('doubts-pick-person-title', { name: subjectName })
    : kind.multiple
      ? t('doubts-pick-projects-title')
      : t('doubts-pick-project-title', { name: subjectName });
  const note = people
    ? t('doubts-pick-person-note', { name: subjectName })
    : kind.multiple
      ? t('doubts-pick-projects-note')
      : t('doubts-pick-project-note', { name: subjectName });
  const primary = kind.multiple
    ? t('doubts-pick-assign', { count })
    : people
      ? t('doubts-pick-is', { name: chosenLabels[0] ?? '' })
      : t('doubts-pick-merge-into', { name: chosenLabels[0] ?? '' });

  return (
    <div
      className="ds-edit ds-pick"
      role="group"
      aria-label={title}
      onKeyDownCapture={onKeyDownCapture}
    >
      <h2 className="ds-q">{title}</h2>
      <p className="ds-pick-note">{note}</p>
      {notice && (
        <p className="ds-pick-failed" role="alert">
          <WarningIcon aria-hidden />
          {notice}
        </p>
      )}
      {query.status === 'failed' ? (
        <ReadFailed
          className="ds-pick-read"
          title={t(people ? 'doubts-pick-failed-people' : 'doubts-pick-failed-projects')}
          onRetry={query.retry}
        />
      ) : (
        <Autocomplete
          inputValue={input}
          onInputChange={setInput}
          filter={(text, typedText, node) => node.key === NEW_KEY || contains(text, typedText)}
        >
          <TextField
            className="ds-name ds-search"
            aria-label={t(people ? 'doubts-pick-search-people' : 'doubts-pick-search-projects')}
            autoFocus
          >
            <MagnifyingGlassIcon className="ds-search-ic" aria-hidden />
            <Input
              className="ds-input"
              placeholder={t(people ? 'doubts-pick-search-people' : 'doubts-pick-search-projects')}
            />
          </TextField>
          {kind.multiple && count > 0 && (
            <div className="ds-chosen" aria-label={t('doubts-pick-chosen')} role="group">
              {chosen.map((entry) => (
                <Button
                  key={entry.key}
                  className="ds-chip"
                  data-new={entry.key === NEW_KEY || undefined}
                  aria-label={t('doubts-pick-unchoose', { name: entry.label })}
                  onPress={entry.remove}
                >
                  {entry.key === NEW_KEY && <PlusIcon aria-hidden />}
                  {entry.label}
                  <XIcon aria-hidden />
                </Button>
              ))}
            </div>
          )}
          {archivedOwner && (
            <p className="ds-pick-note ds-pick-archived" role="status">
              {t('doubts-pick-archived', { name: archivedOwner.name })}
            </p>
          )}
          <ListBox
            className="ds-pick-list"
            aria-label={t(people ? 'doubts-pick-list-people' : 'doubts-pick-list-projects')}
            aria-busy={query.status === 'loading' || undefined}
            selectionMode={kind.multiple ? 'multiple' : 'single'}
            selectedKeys={selectedKeys}
            onSelectionChange={onSelectionChange}
            renderEmptyState={() =>
              query.status === 'ready' && !archivedOwner ? (
                <div className="ds-pick-empty">
                  {typed === ''
                    ? t(people ? 'doubts-pick-empty-people' : 'doubts-pick-empty-projects')
                    : t('doubts-pick-no-match', { query: typed })}
                </div>
              ) : null
            }
          >
            {offered.map((record) => {
              const name = nameOf(record);
              return (
                <ListBoxItem
                  key={record.id}
                  id={record.id}
                  className="ds-pick-item"
                  textValue={[name, ...record.aliases].join(', ')}
                >
                  {people ? (
                    <span className="pj-av" aria-hidden>
                      {initials(name)}
                    </span>
                  ) : (
                    <span className={`pj-big ${projectColorClass(record.color)}`} aria-hidden>
                      <ProjectIcon name={record.icon} />
                    </span>
                  )}
                  <span className="ds-pick-text">
                    <span className="ds-pick-name">
                      {name}
                      {record.isMe && <span className="pp-you">{t('person-you-tag')}</span>}
                    </span>
                    {(record.detail || record.aliases.length > 0) && (
                      <span className="ds-pick-detail">
                        {record.detail || record.aliases.join(', ')}
                      </span>
                    )}
                  </span>
                </ListBoxItem>
              );
            })}
            {createRow && (
              <ListBoxItem
                key={NEW_KEY}
                id={NEW_KEY}
                className="ds-pick-item ds-pick-new"
                textValue={typed}
              >
                <span className="ds-pick-plus" aria-hidden>
                  <PlusIcon />
                </span>
                <span className="ds-pick-text">
                  <span className="ds-pick-name">
                    {t(people ? 'doubts-pick-create-person' : 'doubts-pick-create-project', {
                      name: typed,
                    })}
                  </span>
                  {replacing !== null && (
                    <span className="ds-pick-detail">
                      {t('doubts-pick-create-instead', { name: replacing })}
                    </span>
                  )}
                </span>
              </ListBoxItem>
            )}
          </ListBox>
        </Autocomplete>
      )}
      <div className="ds-eacts">
        <Button className="btn" onPress={onBack}>
          <kbd className="kbd" aria-hidden>
            {t('key-escape')}
          </kbd>
          {t('doubts-edit-back')}
        </Button>
        {query.status !== 'failed' && (
          <span className="ds-hint">
            {t(kind.multiple ? 'doubts-pick-hint-multiple' : 'doubts-pick-hint-single')}
          </span>
        )}
        {(kind.multiple || initial) && (
          <Button className="btn pj-primary" isDisabled={count === 0} onPress={confirmChosen}>
            {primary}
            {kind.multiple && (
              <kbd className="kbd ds-kbd-pri" aria-hidden>
                {modShortcut(KEY_SYMBOLS.return)}
              </kbd>
            )}
          </Button>
        )}
      </div>
    </div>
  );
}
