import { useEffect, useMemo, useState, type ReactNode } from 'react';
import {
  Button,
  Dialog,
  Heading,
  Modal,
  ModalOverlay,
  ToggleButton,
  ToggleButtonGroup,
  type Key,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { Translate } from '../i18n/catalogs';
import { formatClock } from '../recording/format';
import { useSourceFormat } from '../screens/sources';
import { Hint } from '../ui/Hint';
import { ArrowRightIcon, InfoIcon, SparkleIcon, XIcon } from '../ui/icons';
import {
  getPersonHistory,
  getProjectHistory,
  type HistoryEntry,
  type HistoryField,
  type ProjectColor,
} from './api';
import type { OpenCitation } from './Citations';
import { initials, useDay } from './format';
import './history.css';
import { COLOR_LABELS, PROJECT_ICONS } from './projectIcons';
import { useBusyRows } from './useBusyRows';

type Filter = 'all' | 'curator' | 'mine';

interface HistoryDrawerProps {
  isOpen: boolean;
  onClose: () => void;
  /** Whose history: a project page or a person page. */
  page: { kind: 'project' | 'person'; id: string; name: string };
  /** The square of the project, or the avatar of the person, next to the title. */
  icon: ReactNode;
  /** Changes when the knowledge changes: the history reads again. */
  revision: number;
  onUndo: (changeId: string) => Promise<void>;
  onRedo: (changeId: string) => Promise<void>;
  onOpenCitation: OpenCitation;
}

/**
 * The history of a page (ADR 0009): every change to the page and its items, the newest
 * first, by the curator with the source it read it in, or by the user. Each can be undone,
 * and an undone one redone; undoing also undoes what depends on it.
 */
export function HistoryDrawer({
  isOpen,
  onClose,
  page,
  icon,
  revision,
  onUndo,
  onRedo,
  onOpenCitation,
}: HistoryDrawerProps) {
  const { t } = useI18n();
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [filter, setFilter] = useState<Filter>('all');
  const { busy, run: runRow } = useBusyRows();

  useEffect(() => {
    if (!isOpen) return;
    let active = true;
    const read = page.kind === 'project' ? getProjectHistory : getPersonHistory;
    read(page.id)
      .then((rows) => {
        if (!active) return;
        setEntries(rows);
        setFailed(false);
      })
      .catch((error: unknown) => {
        console.error('Cannot read the history', error);
        if (active) setFailed(true);
      });
    return () => {
      active = false;
    };
  }, [isOpen, page.kind, page.id, revision]);

  const all = entries ?? [];
  const mine = all.filter((entry) => entry.actor === 'user').length;
  const shown = all.filter(
    (entry) =>
      filter === 'all' ||
      (filter === 'curator' ? entry.actor === 'curator' : entry.actor === 'user'),
  );
  const filters: { id: Filter; label: string; count: number }[] = [
    { id: 'all', label: t('history-filter-all'), count: all.length },
    { id: 'curator', label: t('history-filter-curator'), count: all.length - mine },
    { id: 'mine', label: t('history-filter-mine'), count: mine },
  ];

  const toggle = (entry: HistoryEntry) => {
    const run = entry.state === 'applied' ? onUndo : onRedo;
    runRow(entry.id, () => run(entry.id));
  };

  return (
    <ModalOverlay
      className="hd-overlay"
      isOpen={isOpen}
      isDismissable
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <Modal className="hd-modal">
        <Dialog className="hd-drawer" aria-label={t('history-title')}>
          <header className="hd-head">
            {icon}
            <div className="hd-ht">
              <Heading slot="title" className="hd-title">
                {t('history-title')}
              </Heading>
              <p className="hd-sub">
                {t('history-subtitle', { name: page.name, count: all.length, mine })}
              </p>
            </div>
            <Hint label={t('history-close')} placement="bottom">
              <Button className="icon-btn" aria-label={t('history-close')} onPress={onClose}>
                <XIcon aria-hidden />
              </Button>
            </Hint>
          </header>
          <div className="hd-filters">
            <ToggleButtonGroup
              className="seg"
              aria-label={t('history-filter')}
              selectionMode="single"
              disallowEmptySelection
              selectedKeys={[filter]}
              onSelectionChange={(keys) => {
                const [picked] = [...keys] as Key[];
                if (picked) setFilter(picked as Filter);
              }}
            >
              {filters.map((option) => (
                <ToggleButton key={option.id} id={option.id} className="seg-item">
                  {option.label}
                  <span className="seg-count">{option.count}</span>
                </ToggleButton>
              ))}
            </ToggleButtonGroup>
          </div>
          <div className="hd-list">
            {failed ? (
              <p className="hd-empty" role="alert">
                {t('history-load-failed')}
              </p>
            ) : entries === null ? null : shown.length === 0 ? (
              <div className="hd-empty">
                <p className="hd-empty-title">{t('history-empty-title')}</p>
                <p>{t('history-empty-body')}</p>
              </div>
            ) : (
              <HistoryRows
                entries={shown}
                busy={busy}
                onToggle={toggle}
                onOpenCitation={onOpenCitation}
              />
            )}
          </div>
          <footer className="hd-foot">
            <InfoIcon aria-hidden />
            <span>{t('history-footer')}</span>
          </footer>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** The rows grouped by day: today, yesterday, then dates. */
function HistoryRows({
  entries,
  busy,
  onToggle,
  onOpenCitation,
}: {
  entries: readonly HistoryEntry[];
  busy: ReadonlySet<string>;
  onToggle: (entry: HistoryEntry) => void;
  onOpenCitation: OpenCitation;
}) {
  const { t, locale } = useI18n();
  const day = useDay();
  const label = useMemo(() => {
    const todayDate = new Date();
    todayDate.setHours(0, 0, 0, 0);
    const today = todayDate.getTime();
    const yesterdayDate = new Date(todayDate);
    yesterdayDate.setDate(yesterdayDate.getDate() - 1);
    const yesterday = yesterdayDate.getTime();
    return (at: number) => {
      const start = new Date(at).setHours(0, 0, 0, 0);
      if (start === today) return t('history-today');
      if (start === yesterday) return t('history-yesterday');
      return day(at);
    };
  }, [t, day]);
  const time = useMemo(
    () => new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' }),
    [locale],
  );

  const groups: { day: string; entries: HistoryEntry[] }[] = [];
  for (const entry of entries) {
    const name = label(entry.at);
    const last = groups[groups.length - 1];
    if (last?.day === name) last.entries.push(entry);
    else groups.push({ day: name, entries: [entry] });
  }

  return (
    <>
      {groups.map((group) => (
        <section key={group.day} aria-label={group.day}>
          <h3 className="hd-day">{group.day}</h3>
          <ul className="hd-rows">
            {group.entries.map((entry) => (
              <HistoryRow
                key={entry.id}
                entry={entry}
                time={time.format(entry.at)}
                busy={busy.has(entry.id)}
                onToggle={() => onToggle(entry)}
                onOpenCitation={onOpenCitation}
              />
            ))}
          </ul>
        </section>
      ))}
    </>
  );
}

/** The chip of a row: what kind of change it is. */
export function historyTag(t: Translate, entry: HistoryEntry): string {
  const kind = entry.itemKind ?? 'other';
  switch (entry.targetKind) {
    case 'curatorNote':
      if (entry.operation === 'remove') return t('history-tag-note-removed');
      if (entry.operation === 'update') return t('history-tag-note-edited');
      return t('history-tag-note');
    case 'assignment':
      return entry.operation === 'unassign' || entry.operation === 'remove'
        ? t('history-tag-unassigned')
        : t('history-tag-assigned');
    case 'project':
      if (entry.operation === 'create') return t('history-tag-project-created');
      if (entry.operation === 'merge') return t('history-tag-merged');
      if (entry.operation === 'remove') return t('history-tag-removed', { kind: 'other' });
      if (entry.fields.length === 1 && entry.fields[0]?.key === 'name')
        return t('history-tag-project-renamed');
      return t('history-tag-project-changed');
    case 'person':
      if (entry.operation === 'create') return t('history-tag-person-added');
      if (entry.operation === 'merge') return t('history-tag-merged');
      if (entry.operation === 'remove') return t('history-tag-removed', { kind: 'other' });
      return t('history-tag-person-changed');
    case 'item':
      if (entry.operation === 'create') return t('history-tag-added', { kind });
      if (entry.operation === 'close') return t('history-tag-closed');
      if (entry.operation === 'merge') return t('history-tag-merged');
      if (entry.operation === 'remove') return t('history-tag-removed', { kind });
      if (entry.fields.some((field) => field.key === 'state' && field.after === 'open'))
        return t('history-tag-reopened');
      return t('history-tag-updated', { kind });
  }
}

/**
 * Why the curator made a change that no reading of a source explains: "source in the
 * trash: Kickoff". `null` for a change without a reason.
 */
export function historyReason(t: Translate, entry: HistoryEntry): string | null {
  if (!entry.reason) return null;
  const reason = t(`history-reason-${entry.reason}`);
  return entry.reasonSource
    ? t('history-reason-with-source', { reason, source: entry.reasonSource })
    : reason;
}

/** The fields a row lists with their old and new value; the tag already says the rest. */
function shownFields(entry: HistoryEntry): HistoryField[] {
  if (entry.operation === 'close') return [];
  if (entry.fields.some((field) => field.key === 'state' && field.after === 'open')) return [];
  return entry.fields.filter((field) => field.key !== 'closedBy');
}

function HistoryRow({
  entry,
  time,
  busy,
  onToggle,
  onOpenCitation,
}: {
  entry: HistoryEntry;
  time: string;
  busy: boolean;
  onToggle: () => void;
  onOpenCitation: OpenCitation;
}) {
  const { t } = useI18n();
  const day = useDay();
  const format = useSourceFormat();
  const undone = entry.state === 'undone';
  const tag = historyTag(t, entry);
  const value = (field: HistoryField, raw: string | null): string => {
    if (raw === null || raw === '') return t('history-none');
    switch (field.key) {
      case 'state':
        return t(`history-state-${raw}`);
      case 'dueOn':
      case 'decidedOn':
        return day(raw);
      case 'color':
        return raw in COLOR_LABELS ? t(COLOR_LABELS[raw as ProjectColor]) : raw;
      case 'icon': {
        const known = PROJECT_ICONS.find((entry) => entry.name === raw);
        return known ? t(known.label) : raw;
      }
      case 'closedBy':
        return raw === 'user' ? t('history-closed-by-user') : t('history-closed-by-curator');
      default:
        return raw;
    }
  };
  const fields = shownFields(entry);
  const subject = entry.subject;
  const what = subject ? `${tag} · ${subject}` : tag;

  const source = entry.source;
  const citation = entry.citation;
  const sourceName = source ? format.name(source) : '';
  const at =
    source?.kind === 'meeting' && citation?.atMs !== null && citation?.atMs !== undefined
      ? formatClock(citation.atMs)
      : null;

  return (
    <li className="hd-row" data-undone={undone || undefined}>
      <span
        className={`hd-who ${entry.actor === 'curator' ? 'hd-who-cur' : 'hd-who-me'}`}
        aria-hidden
      >
        {entry.actor === 'curator' ? <SparkleIcon /> : initials(t('person-me'))}
      </span>
      <div className="hd-main">
        <p className="hd-rt">
          <span className="chip hd-tag">{tag}</span>
          <span className="hd-time">{time}</span>
          {undone && <span className="chip hd-off">{t('history-undone')}</span>}
        </p>
        {subject && <p className="hd-rd">{subject}</p>}
        {entry.about && (
          <p className="hd-about">{t('history-note-about', { text: entry.about })}</p>
        )}
        {fields.map((field) =>
          field.key === 'text' ? (
            field.before && (
              <p key={field.key} className="hd-rp">
                <span className="hd-was">{field.before}</span>
              </p>
            )
          ) : (
            <p key={field.key} className="hd-rp">
              <span className="hd-fk">{t(`history-field-${field.key}`)}</span>
              {field.before !== null && (
                <>
                  <span className="hd-was">{value(field, field.before)}</span>
                  <ArrowRightIcon aria-hidden />
                </>
              )}
              <span>{value(field, field.after)}</span>
            </p>
          ),
        )}
        <p className="hd-rw">
          {entry.actor === 'curator' ? (
            <>
              <span>{t('history-by-curator')}</span>
              {entry.reason ? (
                <>
                  <span aria-hidden>·</span>
                  <span className="hd-reason">{historyReason(t, entry)}</span>
                </>
              ) : (
                source && (
                  <>
                    <span aria-hidden>·</span>
                    <Button
                      className="hd-src"
                      aria-label={
                        at
                          ? t('history-open-source-at', { source: sourceName, at })
                          : t('history-open-source', { source: sourceName })
                      }
                      onPress={() =>
                        onOpenCitation(
                          citation ?? {
                            sourceId: source.id,
                            role: 'mentioned',
                            atMs: null,
                            quote: '',
                            charStart: null,
                            charEnd: null,
                          },
                          source,
                        )
                      }
                    >
                      <span className="hd-src-name">{sourceName}</span>
                      {at && <span className="hd-ts">{at}</span>}
                      {!at && source.kind === 'note' && citation && (
                        <span className="hd-ts">{t('history-passage')}</span>
                      )}
                    </Button>
                  </>
                )
              )}
            </>
          ) : (
            <span className="hd-byme">
              {entry.fromDoubt ? t('history-by-you-doubt') : t('history-by-you')}
            </span>
          )}
        </p>
      </div>
      <Button
        className="hd-ubtn"
        data-redo={undone || undefined}
        isDisabled={busy}
        aria-label={undone ? t('history-redo-label', { what }) : t('history-undo-label', { what })}
        onPress={onToggle}
      >
        {undone ? t('history-redo') : t('history-undo')}
      </Button>
    </li>
  );
}
