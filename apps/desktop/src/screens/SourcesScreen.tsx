import { isTauri } from '@tauri-apps/api/core';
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
import { formatClock } from '../recording/format';
import { SHORTCUTS } from '../shell/shortcuts';
import type { ShowNotice } from '../shell/Notice';
import { SourceContextMenu, rowOfEvent, type ContextMenuAt } from '../trash/SourceContextMenu';
import { TrashList } from '../trash/TrashList';
import type { MoveToTrash } from '../trash/useTrash';
import {
  CaretDownIcon,
  MagnifyingGlassIcon,
  NoteIcon,
  NotePencilIcon,
  StackIcon,
  TrashIcon,
  WaveformIcon,
  XIcon,
} from '../ui/icons';
import { Highlighted, plainExcerpt, useSourceFormat } from './sources';

interface SourcesScreenProps {
  jobs: readonly Job[];
  /** Changes when sources arrive from outside the screen (an import): read them again. */
  revision?: number;
  onOpenNote: (noteId: string) => void;
  /** Opens a meeting, at a moment when a search hit points to one. */
  onOpenMeeting: (meetingId: string, atMs?: number) => void;
  onNewNote: () => void;
  /** The projects, for the column and the filter; null while they are read. */
  projects?: readonly Project[] | null;
  /** Moves a source to the trash, with *Undo* (context menu and ⌫ on a row). */
  onTrash?: MoveToTrash;
  /** The trash changed here (restore, delete for good): the lists read again. */
  onSourcesChanged?: () => void;
  onNotice?: ShowNotice;
}

/** The segments: every source, one kind, the sources without a project, or the trash. */
type Filter = 'all' | SourceRow['kind'] | 'without' | 'trash';

/** Key of the project picker's first option: every project. */
const ANY_PROJECT = 'any';
/** Project chips shown in a row before "+N". */
const MAX_CHIPS = 2;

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

/** The projects of a source as chips (icon in the project's colour, name), or "no project". */
export function ProjectChips({
  ids,
  projects,
  max = MAX_CHIPS,
}: {
  ids: readonly string[] | undefined;
  projects: ReadonlyMap<string, Project>;
  /** Chips shown before "+N". */
  max?: number;
}) {
  const { t } = useI18n();
  // Unknown until the list says; a project not read yet is left out.
  if (ids === undefined) return <span className="src-projects" />;
  const known = ids.flatMap((id) => projects.get(id) ?? []);
  if (known.length === 0) {
    return (
      <span className="src-projects">
        <span className="chip src-pchip src-pchip-none">
          <span className="src-pdot" aria-hidden />
          {t('sources-no-project')}
        </span>
      </span>
    );
  }
  const shown = known.slice(0, max);
  const more = known.length - shown.length;
  return (
    <span className="src-projects">
      {shown.map((project) => (
        <span key={project.id} className="chip src-pchip">
          <span className={`src-pic ${projectColorClass(project.color)}`} aria-hidden>
            <ProjectIcon name={project.icon} />
          </span>
          <span className="src-pname">{project.name}</span>
        </span>
      ))}
      {more > 0 && (
        <span
          className="chip src-pchip src-pmore"
          title={known
            .slice(max)
            .map((project) => project.name)
            .join(', ')}
        >
          {t('sources-projects-more', { count: more })}
        </span>
      )}
    </span>
  );
}

/**
 * Sources (flow F4): meetings and notes, newest first, with their projects, filters by kind,
 * by project and for the sources without one, and a full-text search. A search hit in a
 * meeting opens it at the minute the words were said.
 */
export function SourcesScreen({
  jobs,
  revision = 0,
  onOpenNote,
  onOpenMeeting,
  onNewNote,
  projects = null,
  onTrash,
  onSourcesChanged,
  onNotice,
}: SourcesScreenProps) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const [filter, setFilter] = useState<Filter>('all');
  // The project picked; null for every project.
  const [pickedProject, setProjectId] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [counts, setCounts] = useState<SourceCounts | null>(null);
  // Outside the app (a plain browser) there is no core to ask.
  const [rows, setRows] = useState<SourceRow[] | null>(() => (isTauri() ? null : []));
  const [next, setNext] = useState<SourceCursor | null>(null);
  const listGeneration = useRef(0);
  const [loadingMore, setLoadingMore] = useState(false);
  // The last search done, with what it searched for; kept while the next one runs.
  const [found, setFound] = useState<{ words: string; results: SearchResult[] } | null>(null);
  const [menu, setMenu] = useState<ContextMenuAt | null>(null);
  const trash = filter === 'trash';
  // The search finds sources out of the trash: the Trash filter lists them all.
  const words = trash ? '' : query.trim();
  // The list stays until the first results arrive, so typing does not blank the table.
  const searching = words.length > 0 && found !== null;
  const results = searching ? found.results : null;

  // A job that starts or ends changes a meeting's status: read the list again.
  const jobsKey = jobs.map((job) => `${job.id}:${job.state}`).join(',');
  const kind = filter === 'meeting' || filter === 'note' ? filter : undefined;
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

  useEffect(() => {
    listGeneration.current += 1;
    // The prior page request was invalidated by this filter change.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setLoadingMore(false);
    setNext(null);
    if (!isTauri() || trash) return;
    let active = true;
    const project = without ? 'without' : projectId !== null ? { project: projectId } : undefined;
    Promise.all([listSources({ kind, project, limit: PAGE }), sourceCounts(projectId ?? undefined)])
      .then(([page, total]) => {
        if (!active) return;
        setRows(page.sources);
        setNext(page.next);
        setCounts(total);
      })
      .catch((error: unknown) => {
        console.error('Cannot list the sources', error);
        if (active) setRows([]);
      });
    return () => {
      active = false;
    };
  }, [kind, without, projectId, jobsKey, revision, trash]);

  // The Trash filter counts what is in the trash.
  useEffect(() => {
    if (!isTauri() || !trash) return;
    let active = true;
    sourceCounts(projectId ?? undefined)
      .then((total) => {
        if (active) setCounts(total);
      })
      .catch((error: unknown) => console.error('Cannot count the sources', error));
    return () => {
      active = false;
    };
  }, [trash, projectId, revision]);

  // The search reads every kind: the filter and its counts work on the results.
  useEffect(() => {
    if (!words || !isTauri()) return;
    let active = true;
    const timer = window.setTimeout(() => {
      searchSources(words)
        .then((results) => {
          if (active) setFound({ words, results });
        })
        .catch((error: unknown) => {
          console.error('Cannot search the sources', error);
          if (active) setFound({ words, results: [] });
        });
    }, SEARCH_DELAY_MS);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [words, jobsKey, revision]);

  const loadMore = () => {
    if (!next || loadingMore) return;
    const generation = listGeneration.current;
    setLoadingMore(true);
    listSources({ kind, project: byProject, before: next, limit: PAGE })
      .then((page) => {
        if (generation !== listGeneration.current) return;
        setRows((current) => [...(current ?? []), ...page.sources]);
        setNext(page.next);
      })
      .catch((error: unknown) => console.error('Cannot list more sources', error))
      .finally(() => {
        if (generation === listGeneration.current) setLoadingMore(false);
      });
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

  const tally = useMemo<SourceCounts | null>(() => {
    if (!results) return counts;
    const rows = results.map((result) => result.source);
    const ofProject = rows.filter(inProject);
    return {
      meetings: ofProject.filter((row) => row.kind === 'meeting').length,
      notes: ofProject.filter((row) => row.kind === 'note').length,
      withoutProject: rows.filter((row) => (row.projectIds ?? []).length === 0).length,
      trash: counts?.trash,
    };
  }, [counts, results, inProject]);

  const filters: { id: Filter; label: string; count: number | undefined }[] = [
    {
      id: 'all',
      label: t('sources-filter-all'),
      count: tally ? tally.meetings + tally.notes : undefined,
    },
    { id: 'meeting', label: t('sources-filter-meetings'), count: tally?.meetings },
    { id: 'note', label: t('sources-filter-notes'), count: tally?.notes },
    { id: 'without', label: t('sources-filter-without-project'), count: tally?.withoutProject },
    { id: 'trash', label: t('sources-filter-trash'), count: tally?.trash },
  ];
  const visible = results ? shown.length : (rows?.length ?? null);
  const total = trash
    ? (tally?.trash ?? null)
    : searching
      ? visible
      : tally &&
        (without
          ? tally.withoutProject
          : kind === 'meeting'
            ? tally.meetings
            : kind === 'note'
              ? tally.notes
              : tally.meetings + tally.notes);

  const pickFilter = (next: Filter) => {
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
    else onOpenNote(row.id);
  };

  // Rows in the table now, for the context menu and ⌫.
  const listed: SourceRow[] = results ? shown.map((result) => result.source) : (rows ?? []);
  const toTrash = (row: SourceRow) =>
    void onTrash?.({ id: row.id, kind: row.kind, name: format.name(row) });
  const rowKeys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!onTrash) return;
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
    counts.meetings + counts.notes === 0 &&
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
            className="src-find"
            aria-label={t('sources-search')}
            value={query}
            onChange={setQuery}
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
        <motion.section className="empty" variants={rise} aria-label={t('sources-empty-title')}>
          <span className="empty-ic" aria-hidden>
            <StackIcon />
          </span>
          <h2 className="empty-title">{t('sources-empty-title')}</h2>
          <p className="empty-body">{t('sources-empty-body')}</p>
        </motion.section>
      ) : (
        <motion.div className="src" variants={rise}>
          <div className="src-frow">
            <ToggleButtonGroup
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
                revision={revision}
                onNotice={onNotice ?? (() => undefined)}
                onChanged={() => onSourcesChanged?.()}
              />
            </div>
          ) : (
            <div
              className="src-table"
              onContextMenu={(event) => {
                const row = onTrash ? rowOfEvent(event.target, listed) : null;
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
              {results ? (
                <GridList
                  className="src-list"
                  aria-label={t('sources-results-label')}
                  items={shown.map((result) => ({ ...result, id: result.source.id }))}
                  onAction={(key) => {
                    const result = shown.find((candidate) => candidate.source.id === key);
                    if (!result) return;
                    const moment = result.hits.find((hit) => hit.atMs !== null)?.atMs ?? undefined;
                    open(result.source, moment);
                  }}
                  renderEmptyState={() => (
                    <div className="src-empty">
                      <span className="empty-ic" aria-hidden>
                        <MagnifyingGlassIcon />
                      </span>
                      <span className="empty-title">
                        {t('sources-no-results', { query: found?.words ?? words })}
                      </span>
                      <span>{t('sources-no-results-body')}</span>
                      <Button className="btn" onPress={reset}>
                        {t('sources-reset')}
                      </Button>
                    </div>
                  )}
                >
                  {(result) => {
                    const row = result.source;
                    const meeting = row.kind === 'meeting';
                    const Icon = meeting ? WaveformIcon : NoteIcon;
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
              ) : (
                rows !== null && (
                  <GridList
                    className="src-list"
                    aria-label={t('sources-list-label')}
                    items={rows}
                    onAction={(key) => {
                      const row = rows.find((candidate) => candidate.id === key);
                      if (row) open(row);
                    }}
                    renderEmptyState={() => (
                      <div className="src-empty">
                        <span className="empty-title">
                          {without
                            ? t('sources-none-without-project')
                            : projectId !== null
                              ? t('sources-none-in-project')
                              : t('sources-none-of-kind')}
                        </span>
                        {(without || projectId !== null) && (
                          <Button className="btn" onPress={reset}>
                            {t('sources-reset')}
                          </Button>
                        )}
                      </div>
                    )}
                  >
                    {(row) => {
                      const meeting = row.kind === 'meeting';
                      const Icon = meeting ? WaveformIcon : NoteIcon;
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
          {!trash && !searching && next && (
            <div className="src-more">
              <Button className="btn" isDisabled={loadingMore} onPress={loadMore}>
                {t('sources-more')}
              </Button>
            </div>
          )}
        </motion.div>
      )}
      {onTrash && (
        <SourceContextMenu
          at={menu}
          onClose={() => setMenu(null)}
          onOpen={(row) => open(row)}
          onTrash={toTrash}
        />
      )}
    </motion.div>
  );
}
