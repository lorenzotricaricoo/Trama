import { motion, type Variants } from 'motion/react';
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import {
  Button,
  GridList,
  GridListItem,
  Input,
  ListBox,
  ListBoxItem,
  Popover,
  SearchField,
  Select,
  SelectValue,
  ToggleButton,
  ToggleButtonGroup,
  type Key,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { Job } from '../jobs/useJobs';
import type { Project } from '../knowledge/api';
import { ProjectIcon, projectColorClass } from '../knowledge/projectIcons';
import { useCoreQuery, useKeptWhileLoading, useLastRead } from '../knowledge/useCoreQuery';
import type { KnowledgeKind } from '../knowledge/useKnowledgeRevision';
import { duration, ease } from '../motion';
import {
  listSources,
  searchSources,
  sourceCounts,
  type ProjectFilter,
  type SearchResult,
  type SourceCounts,
  type SourceCursor,
  type SourceRow,
} from '../notes/api';
import { SHORTCUTS } from '../shell/shortcuts';
import type { ShowNotice } from '../shell/Notice';
import { SourceContextMenu, rowOfEvent, type ContextMenuAt } from '../trash/SourceContextMenu';
import { TrashList } from '../trash/TrashList';
import type { MoveToTrash } from '../trash/useTrash';
import {
  CaretDownIcon,
  MagnifyingGlassIcon,
  NotePencilIcon,
  StackIcon,
  TrashIcon,
  XIcon,
} from '../ui/icons';
import { sourceIcon } from '../ui/sourceIcon';
import { EmptyState } from '../ui/EmptyState';
import { ProjectChips } from '../ui/ProjectChip';
import { ReadFailed } from '../ui/ReadFailed';
import { Highlighted, plainExcerpt, useSourceFormat } from './sources';
import { formatClock } from '../i18n/dates';
import '../ui/controls.css';

interface SourcesScreenProps {
  /** The kind of source to open on, from Home's count of the week's meetings (#387). */
  kind?: SourceRow['kind'];
  /** The jobs at work: the progress bar of a meeting being transcribed. */
  jobs: readonly Job[];
  onOpenNote: (noteId: string) => void;
  /** Opens a meeting, at a moment when a search hit points to one. */
  onOpenMeeting: (meetingId: string, atMs?: number) => void;
  onOpenDocument: (documentId: string) => void;
  onNewNote: () => void;
  /** The projects, for the column and the filter; null while they are read. */
  projects?: readonly Project[] | null;
  /** Moves a source to the trash, with *Undo* (context menu and ⌫ on a row). */
  onTrash: MoveToTrash;
  onNotice?: ShowNotice;
}

/** A read of the list: the pages shown, and where the next one starts. */
interface SourcePage {
  rows: SourceRow[];
  next: SourceCursor | null;
}

/**
 * What the list and the search show: the sources, their states, titles, texts and
 * projects (an assignment counts as a source change). A job's progress is not a knowledge
 * change: the bar follows the jobs, and the meeting's status follows its own write.
 */
const LISTED: readonly KnowledgeKind[] = ['sources'];
/** The counts of the filters, the trash's among them. */
const COUNTED: readonly KnowledgeKind[] = ['sources', 'trash'];
/** A search that found nothing, or failed. */
const NO_RESULTS: readonly SearchResult[] = [];

/** The segments: every source, one kind, the sources without a project, or the trash. */
type Filter = 'all' | SourceRow['kind'] | 'without' | 'trash';

/** Key of the project picker's first option: every project. */
const ANY_PROJECT = 'any';
/** Sources read per page of the list. */
const PAGE = 100;
/** Pause after typing before searching. */
const SEARCH_DELAY_MS = 180;

const list: Variants = { show: { transition: { staggerChildren: 0.045, delayChildren: 0.03 } } };
const rise: Variants = {
  hide: { opacity: 0, y: 10 },
  show: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
};

/** The progress of the job working on a meeting, from 0 to 1, when one is. */
function progressOf(jobs: readonly Job[], id: string): number | null {
  const job = jobs.find(
    (candidate) =>
      candidate.targetId === id && (candidate.state === 'running' || candidate.state === 'queued'),
  );
  return job ? (job.progress ?? 0) : null;
}

/** A meeting's state, when it is not simply ready. */
function StatusChip({ row }: { row: SourceRow }) {
  const { t } = useI18n();
  if (row.status === 'recording')
    return <span className="chip chip-live">{t('source-status-recording')}</span>;
  if (row.status === 'processing')
    return <span className="chip chip-busy">{t('source-status-processing')}</span>;
  if (row.status === 'failed')
    return <span className="chip chip-danger">{t('source-status-failed')}</span>;
  return null;
}

/**
 * Sources (flow F4): meetings and notes, newest first, with their projects, filters by kind,
 * by project and for the sources without one, and a full-text search. A search hit in a
 * meeting opens it at the minute the words were said.
 */
export function SourcesScreen({
  kind: openOn,
  jobs,
  onOpenNote,
  onOpenMeeting,
  onOpenDocument,
  onNewNote,
  projects = null,
  onTrash,
  onNotice,
}: SourcesScreenProps) {
  const { t } = useI18n();
  const format = useSourceFormat();
  // The screen mounts anew on each visit: the kind it was opened on is where it starts.
  const [filter, setFilter] = useState<Filter>(openOn ?? 'all');
  // The project picked; null for every project.
  const [pickedProject, setProjectId] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [menu, setMenu] = useState<ContextMenuAt | null>(null);
  const trash = filter === 'trash';
  // The search finds sources out of the trash: the Trash filter lists them all.
  const words = trash ? '' : query.trim();
  // What was searched for, a pause after typing; clearing the field applies at once.
  const [typed, setTyped] = useState('');
  // A cleared field forgets the words, so the next ones don't search the old ones first.
  if (!words && typed) setTyped('');
  useEffect(() => {
    if (!words) return;
    const timer = window.setTimeout(() => setTyped(words), SEARCH_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [words]);
  const term = words ? typed : '';

  const kind =
    filter === 'meeting' || filter === 'note' || filter === 'document' ? filter : undefined;
  const without = filter === 'without';
  const projectMap = useMemo(
    () => new Map((projects ?? []).map((project) => [project.id, project])),
    [projects],
  );
  // A project removed or merged since it was picked no longer filters.
  const projectId =
    pickedProject !== null && (projects === null || projectMap.has(pickedProject))
      ? pickedProject
      : null;
  const byProject: ProjectFilter | undefined = without
    ? 'without'
    : projectId !== null
      ? { project: projectId }
      : undefined;

  // The pages of the list shown, for this filter: a read again reads them all, so a
  // change does not shrink the list back to its first page. A ref, so *Show more* reads
  // again without dropping what is shown.
  const filterKey = `${kind ?? ''}|${without}|${projectId ?? ''}`;
  const pages = useRef({ of: filterKey, count: 1 });
  const listQuery = useCoreQuery<SourcePage | null>(
    async () => {
      if (trash) return null;
      if (pages.current.of !== filterKey) pages.current = { of: filterKey, count: 1 };
      const rows: SourceRow[] = [];
      let next: SourceCursor | null = null;
      for (let n = 0; n < pages.current.count; n += 1) {
        const got = await listSources({
          kind,
          project: byProject,
          before: next ?? undefined,
          limit: PAGE,
        });
        rows.push(...got.sources);
        next = got.next;
        if (!next) break;
      }
      return { rows, next };
    },
    [filterKey, trash],
    { kinds: LISTED, fallback: () => ({ rows: [], next: null }) },
  );
  // The counts of the filters, the trash's too.
  const countsQuery = useCoreQuery(() => sourceCounts(projectId ?? undefined), [projectId], {
    kinds: COUNTED,
    fallback: null,
  });
  // The search reads every kind: the filter and its counts work on the results.
  const searchQuery = useCoreQuery(
    async () => (term ? { words: term, ...(await searchSources(term)) } : null),
    [term],
    { kinds: LISTED, fallback: null },
  );
  // Another filter or other words keep the table until their first read arrives, so
  // typing or picking does not blank it.
  const kept = useKeptWhileLoading(listQuery);
  const lastPage = useLastRead(listQuery, filterKey);
  // *Show more* asked, for this filter, after the page read then: it is pending until a
  // new read of the list arrives, and a failure of it keeps the pages already shown.
  const [more, setMore] = useState<{ of: string; after: SourcePage | null } | null>(null);
  if (
    more !== null &&
    (more.of !== filterKey || (listQuery.data !== undefined && listQuery.data !== more.after))
  ) {
    setMore(null);
  }
  const moreFailed = more !== null && listQuery.status === 'failed';
  const loadingMore = more !== null && listQuery.status === 'loading';
  // While *Show more* is pending (failed, or read again after it failed), the pages read
  // before stay on screen.
  const page = more !== null ? (kept ?? lastPage) : kept;
  const counts = useKeptWhileLoading(countsQuery) ?? null;
  const found = useKeptWhileLoading(searchQuery);
  const rows = page?.rows ?? null;
  const next = page?.next ?? null;
  const listFailed =
    (listQuery.status === 'failed' && !moreFailed) || countsQuery.status === 'failed';
  const searchFailed = words.length > 0 && searchQuery.status === 'failed';
  const searching = words.length > 0 && (found != null || searchFailed);
  const results = searching ? (found?.results ?? NO_RESULTS) : null;
  const retryList = () => {
    listQuery.retry();
    countsQuery.retry();
  };

  const loadMore = () => {
    if (!next || loadingMore || !page) return;
    setMore({ of: filterKey, after: page });
    pages.current = { of: filterKey, count: pages.current.count + 1 };
    listQuery.retry();
  };

  // Search results are filtered here, by kind and by project.
  const inProject = useCallback(
    (row: SourceRow) => projectId === null || (row.projectIds ?? []).includes(projectId),
    [projectId],
  );
  const shown = useMemo(
    () =>
      (results ?? []).filter((result) => {
        const row = result.source;
        if (without) return (row.projectIds ?? []).length === 0;
        return (!kind || row.kind === kind) && inProject(row);
      }),
    [results, kind, without, inProject],
  );
  // No source had every word, so the core searched again with any of them (#369): the
  // results shown have only some of the words, and the screen says so.
  const someWords = searching && !searchFailed && found?.matched === 'some' && shown.length > 0;

  const tally = useMemo<
    (Omit<SourceCounts, 'trash' | 'trashRetentionDays'> & { trash?: number }) | null
  >(() => {
    if (!results) return counts;
    const rows = results.map((result) => result.source);
    const ofProject = rows.filter(inProject);
    return {
      meetings: ofProject.filter((row) => row.kind === 'meeting').length,
      notes: ofProject.filter((row) => row.kind === 'note').length,
      documents: ofProject.filter((row) => row.kind === 'document').length,
      withoutProject: rows.filter((row) => (row.projectIds ?? []).length === 0).length,
      trash: counts?.trash,
    };
  }, [counts, results, inProject]);

  // A failed search counts nothing: no badge rather than zeros it did not find.
  const counted = searchFailed ? null : tally;
  const filters: { id: Filter; label: string; count: number | undefined }[] = [
    {
      id: 'all',
      label: t('sources-filter-all'),
      count: counted ? counted.meetings + counted.notes + counted.documents : undefined,
    },
    { id: 'meeting', label: t('sources-filter-meetings'), count: counted?.meetings },
    { id: 'note', label: t('sources-filter-notes'), count: counted?.notes },
    { id: 'document', label: t('sources-filter-documents'), count: counted?.documents },
    { id: 'without', label: t('sources-filter-without-project'), count: counted?.withoutProject },
    { id: 'trash', label: t('sources-filter-trash'), count: counts?.trash },
  ];
  const visible = results ? shown.length : (rows?.length ?? null);
  const total = trash
    ? (tally?.trash ?? null)
    : searchFailed || (!searching && listFailed)
      ? null
      : searching
        ? visible
        : tally &&
          (without
            ? tally.withoutProject
            : kind === 'meeting'
              ? tally.meetings
              : kind === 'note'
                ? tally.notes
                : kind === 'document'
                  ? tally.documents
                  : tally.meetings + tally.notes + tally.documents);

  const searchField = useRef<HTMLDivElement>(null);
  const filterGroup = useRef<HTMLDivElement>(null);
  const pickFilter = (next: Filter) => {
    if (next === 'trash') {
      // The search does not apply to the trash: the field empties and is disabled, and
      // the focus it had goes to the Trash filter rather than to nothing.
      if (searchField.current?.contains(document.activeElement)) {
        filterGroup.current?.querySelector<HTMLElement>('[data-trash]')?.focus();
      }
      setQuery('');
    }
    setFilter(next);
    // The sources without a project belong to none, and the trash lists every project:
    // the project picked no longer applies.
    if (next === 'without' || next === 'trash') setProjectId(null);
  };
  const pickProject = (next: string | null) => {
    setProjectId(next);
    if (next !== null && (filter === 'without' || filter === 'trash')) setFilter('all');
  };
  const reset = () => {
    setQuery('');
    setFilter('all');
    setProjectId(null);
  };
  const projectOptions = [
    { id: ANY_PROJECT, name: t('sources-project-any'), project: null },
    ...(projects ?? []).map((project) => ({ id: project.id, name: project.name, project })),
  ];

  const open = (row: SourceRow, atMs?: number) => {
    if (row.kind === 'meeting') onOpenMeeting(row.id, atMs);
    else if (row.kind === 'document') onOpenDocument(row.id);
    else onOpenNote(row.id);
  };

  // Rows in the table now, for the context menu and ⌫.
  const listed: SourceRow[] = results ? shown.map((result) => result.source) : (rows ?? []);
  const toTrash = (row: SourceRow) =>
    void onTrash({ id: row.id, kind: row.kind, name: format.name(row) });
  const rowKeys = (event: KeyboardEvent<HTMLDivElement>) => {
    const row = rowOfEvent(event.target, listed);
    if (!row) return;
    if (event.key === 'Backspace' || event.key === 'Delete') {
      event.preventDefault();
      toTrash(row);
    } else if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      event.preventDefault();
      const box = (event.target as Element).getBoundingClientRect();
      setMenu({ row, x: box.left + 40, y: box.top + box.height / 2 });
    }
  };

  const library =
    !trash &&
    projectId === null &&
    rows !== null &&
    counts !== null &&
    counts.meetings + counts.notes + counts.documents === 0 &&
    !counts.trash;

  return (
    <motion.div className="screen" variants={list} initial="hide" animate="show">
      <motion.header className="screen-top screen-top-row" variants={rise}>
        <div>
          <h1 className="screen-title">{t('nav-sources')}</h1>
          <p className="screen-desc">{t('sources-description')}</p>
        </div>
        <div className="src-actions">
          <SearchField
            ref={searchField}
            className="src-find"
            aria-label={t('sources-search')}
            value={query}
            onChange={setQuery}
            isDisabled={trash}
          >
            <MagnifyingGlassIcon className="src-find-ic" aria-hidden />
            <Input className="src-find-input" placeholder={t('sources-search')} />
            <Button className="src-find-clear" aria-label={t('sources-search-clear')}>
              <XIcon aria-hidden />
            </Button>
          </SearchField>
          <Button className="btn" onPress={onNewNote}>
            <NotePencilIcon aria-hidden />
            {t('note-new')}
            <kbd className="kbd" aria-hidden>
              {SHORTCUTS.newNote.label}
            </kbd>
          </Button>
        </div>
      </motion.header>

      {library ? (
        <EmptyState
          variants={rise}
          label={t('sources-empty-title')}
          icon={<StackIcon />}
          title={t('sources-empty-title')}
          body={t('sources-empty-body')}
        />
      ) : (
        <motion.div className="src" variants={rise}>
          <div className="src-frow">
            <ToggleButtonGroup
              ref={filterGroup}
              className="seg"
              aria-label={t('sources-filter')}
              selectionMode="single"
              disallowEmptySelection
              selectedKeys={[filter]}
              onSelectionChange={(keys) => {
                const [choice] = [...keys] as Key[];
                if (choice) pickFilter(choice as Filter);
              }}
            >
              {filters.map((option) => (
                <ToggleButton
                  key={option.id}
                  id={option.id}
                  className="seg-item"
                  data-trash={option.id === 'trash' || undefined}
                >
                  {option.id === 'trash' && <TrashIcon aria-hidden />}
                  {option.label}
                  {option.count !== undefined && <span className="seg-count">{option.count}</span>}
                </ToggleButton>
              ))}
            </ToggleButtonGroup>
            {projects !== null && projects.length > 0 && !trash && (
              <Select
                className="src-proj"
                aria-label={t('sources-project-filter')}
                selectedKey={projectId ?? ANY_PROJECT}
                onSelectionChange={(key) => {
                  if (key === null) return;
                  pickProject(key === ANY_PROJECT ? null : String(key));
                }}
              >
                <Button className="src-proj-btn" data-active={projectId !== null || undefined}>
                  <SelectValue className="src-proj-value" />
                  <CaretDownIcon className="src-proj-caret" aria-hidden />
                </Button>
                <Popover className="set-popover src-proj-pop" placement="bottom start">
                  <ListBox className="set-listbox" items={projectOptions}>
                    {(option) => (
                      <ListBoxItem
                        id={option.id}
                        className="set-option src-proj-option"
                        textValue={option.name}
                      >
                        {option.project && (
                          <span
                            className={`src-pic ${projectColorClass(option.project.color)}`}
                            aria-hidden
                          >
                            <ProjectIcon name={option.project.icon} />
                          </span>
                        )}
                        <span className="src-pname">{option.name}</span>
                      </ListBoxItem>
                    )}
                  </ListBox>
                </Popover>
              </Select>
            )}
            <span className="src-frow-fill" />
            {total !== null && total !== undefined && (
              <span className="src-meta" aria-live="polite">
                {searching
                  ? t('sources-results', { count: total })
                  : t('sources-count', { count: total })}
              </span>
            )}
          </div>

          {trash ? (
            <div className="src-table">
              <TrashList
                onNotice={onNotice ?? (() => undefined)}
                retentionDays={counts?.trashRetentionDays}
              />
            </div>
          ) : (
            <div
              className="src-table"
              onContextMenu={(event) => {
                const row = rowOfEvent(event.target, listed);
                if (!row) return;
                event.preventDefault();
                setMenu({ row, x: event.clientX, y: event.clientY });
              }}
              onKeyDown={rowKeys}
            >
              <div className="src-head" aria-hidden>
                <span />
                <span>{t('sources-column-title')}</span>
                <span>{t('sources-column-projects')}</span>
                <span>{t('sources-column-when')}</span>
                <span className="src-r">{t('sources-column-length')}</span>
              </div>
              {searchFailed ? (
                <ReadFailed
                  icon={<MagnifyingGlassIcon />}
                  title={t('sources-search-failed')}
                  onRetry={searchQuery.retry}
                />
              ) : results ? (
                <>
                  {someWords && (
                    <p className="src-some" role="status">
                      {t('sources-some-words')}
                    </p>
                  )}
                  <GridList
                    className="src-list"
                    aria-label={t('sources-results-label')}
                    items={shown.map((result) => ({ ...result, id: result.source.id }))}
                    dependencies={[format.when]}
                    onAction={(key) => {
                      const result = shown.find((candidate) => candidate.source.id === key);
                      if (!result) return;
                      const moment =
                        result.hits.find((hit) => hit.atMs !== null)?.atMs ?? undefined;
                      open(result.source, moment);
                    }}
                    renderEmptyState={() => (
                      <EmptyState
                        variant="block"
                        icon={<MagnifyingGlassIcon />}
                        title={t('sources-no-results', { query: found?.words ?? words })}
                        body={t('sources-no-results-body')}
                      >
                        <Button className="btn" onPress={reset}>
                          {t('sources-reset')}
                        </Button>
                      </EmptyState>
                    )}
                  >
                    {(result) => {
                      const row = result.source;
                      const meeting = row.kind === 'meeting';
                      const Icon = sourceIcon(row.kind);
                      const title = result.hits.find((hit) => hit.kind === 'title');
                      const passages = result.hits.filter((hit) => hit.kind !== 'title');
                      const name = format.name(row);
                      return (
                        <GridListItem
                          id={row.id}
                          className="src-row src-hit"
                          textValue={name}
                          data-source-id={row.id}
                        >
                          <Icon className="src-ic" aria-hidden />
                          <span className="src-main">
                            <span className="src-name">
                              <span className="src-title">
                                {title ? <Highlighted text={title.excerpt} /> : name}
                              </span>
                              <StatusChip row={row} />
                            </span>
                            {passages.map((hit, index) => (
                              <span className="src-passage" key={index}>
                                {hit.atMs !== null && meeting ? (
                                  <Button
                                    className="src-at"
                                    aria-label={t('sources-open-at', {
                                      time: formatClock(hit.atMs),
                                      text: plainExcerpt(hit.excerpt),
                                    })}
                                    onPress={() => open(row, hit.atMs ?? undefined)}
                                  >
                                    {formatClock(hit.atMs)}
                                  </Button>
                                ) : null}
                                <span className="src-excerpt">
                                  {hit.kind === 'summary' && (
                                    <span className="hit-in">{t('sources-hit-summary')}</span>
                                  )}
                                  <Highlighted text={hit.excerpt} />
                                </span>
                              </span>
                            ))}
                          </span>
                          <ProjectChips ids={row.projectIds} projects={projectMap} />
                          <time
                            className="src-date"
                            dateTime={new Date(row.occurredAt).toISOString()}
                          >
                            {format.when(row.occurredAt)}
                          </time>
                          <span className="src-len">{format.length(row)}</span>
                        </GridListItem>
                      );
                    }}
                  </GridList>
                </>
              ) : listFailed ? (
                <ReadFailed
                  icon={<StackIcon />}
                  title={t('sources-load-failed')}
                  onRetry={retryList}
                />
              ) : (
                rows !== null && (
                  <GridList
                    className="src-list"
                    aria-label={t('sources-list-label')}
                    items={rows}
                    dependencies={[format.when]}
                    onAction={(key) => {
                      const row = rows.find((candidate) => candidate.id === key);
                      if (row) open(row);
                    }}
                    renderEmptyState={() => (
                      <EmptyState
                        variant="block"
                        title={
                          without
                            ? t('sources-none-without-project')
                            : projectId !== null
                              ? t('sources-none-in-project')
                              : t('sources-none-of-kind')
                        }
                      >
                        {(without || projectId !== null) && (
                          <Button className="btn" onPress={reset}>
                            {t('sources-reset')}
                          </Button>
                        )}
                      </EmptyState>
                    )}
                  >
                    {(row) => {
                      const meeting = row.kind === 'meeting';
                      const Icon = sourceIcon(row.kind);
                      const name = format.name(row);
                      const progress = meeting ? progressOf(jobs, row.id) : null;
                      return (
                        <GridListItem
                          id={row.id}
                          className="src-row"
                          textValue={name}
                          data-source-id={row.id}
                        >
                          <Icon className="src-ic" aria-hidden />
                          <span className="src-name" data-untitled={!row.title && !row.preview}>
                            <span className="src-title">{name}</span>
                            <StatusChip row={row} />
                          </span>
                          <ProjectChips ids={row.projectIds} projects={projectMap} />
                          <time
                            className="src-date"
                            dateTime={new Date(row.occurredAt).toISOString()}
                          >
                            {format.when(row.occurredAt)}
                          </time>
                          <span className="src-len">{format.length(row)}</span>
                          {progress !== null && (
                            <span className="src-progress bar-live" aria-hidden>
                              <span
                                className="bar-fill"
                                style={{ transform: `scaleX(${Math.max(progress, 0.04)})` }}
                              />
                            </span>
                          )}
                        </GridListItem>
                      );
                    }}
                  </GridList>
                )
              )}
            </div>
          )}
          {!trash && !searching && moreFailed && (
            <ReadFailed variant="line" title={t('sources-more-failed')} onRetry={listQuery.retry} />
          )}
          {!trash && !searching && !listFailed && !moreFailed && next && (
            <div className="src-more">
              <Button className="btn" isDisabled={loadingMore} onPress={loadMore}>
                {t('sources-more')}
              </Button>
            </div>
          )}
        </motion.div>
      )}
      <SourceContextMenu
        at={menu}
        onClose={() => setMenu(null)}
        onOpen={(row) => open(row)}
        onTrash={toTrash}
      />
    </motion.div>
  );
}
