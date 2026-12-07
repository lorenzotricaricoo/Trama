import { isTauri } from '@tauri-apps/api/core';
import { motion } from 'motion/react';
import { useCallback, useEffect, useState } from 'react';
import {
  Autocomplete,
  Header,
  Input,
  Keyboard,
  Menu,
  MenuItem,
  MenuSection,
  TextField,
  useFilter,
  type Key,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { ItemKind } from '../knowledge/api';
import { personName } from '../knowledge/format';
import { ProjectIcon, projectColorClass } from '../knowledge/projectIcons';
import { useCoreQuery, useKeptWhileLoading } from '../knowledge/useCoreQuery';
import type { KnowledgeKind } from '../knowledge/useKnowledgeRevision';
import { duration, ease, spring } from '../motion';
import { searchSources, type SearchResult, type SourceRow } from '../notes/api';
import { Highlighted, plainExcerpt, useSourceFormat } from '../screens/sources';
import {
  searchKnowledge,
  type ItemHit,
  type KnowledgeResults,
  type PersonHit,
  type ProjectHit,
} from '../search/api';
import {
  CheckCircleIcon,
  GavelIcon,
  ListChecksIcon,
  MagnifyingGlassIcon,
  NoteIcon,
  QuestionIcon,
  UserIcon,
  WaveformIcon,
  type Icon,
} from '../ui/icons';
import { EmptyState } from '../ui/EmptyState';
import { ReadFailed } from '../ui/ReadFailed';
import { formatClock } from '../i18n/dates';
import { ModalDialog } from '../ui/Dialog';

export interface Command {
  id: string;
  group: 'navigate' | 'actions';
  /** Translated label, also used to filter. */
  label: string;
  icon: Icon;
  shortcut?: string;
  run: () => void;
}

/** Open state of the command bar, kept open while its exit animation runs. */
type BarState = 'closed' | 'open' | 'closing';

export interface CommandBarState {
  state: BarState;
  isOpen: boolean;
  open: () => void;
  close: () => void;
  toggle: () => void;
  /** Called when the exit animation ends. */
  closed: () => void;
}

export function useCommandBar(): CommandBarState {
  const [state, setState] = useState<BarState>('closed');
  const open = useCallback(() => setState('open'), []);
  const close = useCallback(() => setState((s) => (s === 'open' ? 'closing' : s)), []);
  const toggle = useCallback(() => setState((s) => (s === 'open' ? 'closing' : 'open')), []);
  const closed = useCallback(() => setState((s) => (s === 'closing' ? 'closed' : s)), []);
  return { state, isOpen: state === 'open', open, close, toggle, closed };
}

const GROUPS = [
  { id: 'navigate', label: 'command-group-navigate' },
  { id: 'actions', label: 'command-group-actions' },
] as const;

/** Key prefixes of the search results in the list, by kind. */
const KEY = {
  project: 'project:',
  person: 'person:',
  item: 'item:',
  source: 'hit:',
} as const;
/** Sources shown in the bar. */
const MAX_HITS = 6;
/** Projects, people and items shown in the bar, of each kind. */
const MAX_KNOWLEDGE_HITS = 5;
/** Fewer characters than this search nothing: a single letter matches too much. */
const MIN_QUERY = 2;
/** Pause after typing before searching. */
const SEARCH_DELAY_MS = 150;

/** Icon and message id of each kind of item. */
const ITEM_KINDS: Record<ItemKind, { icon: Icon; label: string }> = {
  decision: { icon: GavelIcon, label: 'command-item-decision' },
  action: { icon: CheckCircleIcon, label: 'command-item-action' },
  requirement: { icon: ListChecksIcon, label: 'command-item-requirement' },
  openQuestion: { icon: QuestionIcon, label: 'command-item-question' },
};

interface Found {
  sources: SearchResult[];
  knowledge: KnowledgeResults;
  /**
   * What of the search failed: `some` (what it shows may not be all there is), `all`
   * (it found nothing because it could not search), or nothing.
   */
  failed: 'some' | 'all' | null;
  /**
   * No result had every word typed, so the core searched again with any of them (#369):
   * what is shown has only some of the words, and the bar says so.
   */
  someWords: boolean;
}

const NOTHING: Found = {
  sources: [],
  knowledge: { projects: [], people: [], items: [], matched: 'all' },
  failed: null,
  someWords: false,
};

/** Whether the knowledge search found anything. */
const hasKnowledge = (knowledge: KnowledgeResults) =>
  knowledge.projects.length + knowledge.people.length + knowledge.items.length > 0;

/** What the search finds: sources, projects, people (by any of their names) and items. */
const SEARCHED: readonly KnowledgeKind[] = ['sources', 'projects', 'people', 'items'];

/**
 * Sources, projects, people and items that contain what is typed, read after a short
 * pause. A search that fails leaves the other's results.
 */
function useSearch(input: string): { found: Found; retry: () => void } {
  const words = input.trim();
  const searchable = words.length >= MIN_QUERY && isTauri();
  // What is searched for, a short pause after typing.
  const [typed, setTyped] = useState('');
  if (!searchable && typed) setTyped('');
  useEffect(() => {
    if (!searchable) return;
    const timer = window.setTimeout(() => setTyped(words), SEARCH_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [words, searchable]);
  const term = searchable ? typed : '';
  const query = useCoreQuery(
    async (): Promise<Found> => {
      if (!term) return NOTHING;
      const [sources, knowledge] = await Promise.allSettled([
        searchSources(term, { limit: MAX_HITS }),
        searchKnowledge(term, { limit: MAX_KNOWLEDGE_HITS }),
      ]);
      if (sources.status === 'rejected') {
        console.error('Cannot search the sources', sources.reason);
      }
      if (knowledge.status === 'rejected') {
        console.error('Cannot search the projects and people', knowledge.reason);
      }
      return {
        sources: sources.status === 'fulfilled' ? sources.value.results : [],
        knowledge: knowledge.status === 'fulfilled' ? knowledge.value : NOTHING.knowledge,
        someWords:
          (sources.status === 'fulfilled' &&
            sources.value.matched === 'some' &&
            sources.value.results.length > 0) ||
          (knowledge.status === 'fulfilled' &&
            knowledge.value.matched === 'some' &&
            hasKnowledge(knowledge.value)),
        failed:
          sources.status === 'rejected' && knowledge.status === 'rejected'
            ? 'all'
            : sources.status === 'rejected' || knowledge.status === 'rejected'
              ? 'some'
              : null,
      };
    },
    [term],
    { kinds: SEARCHED },
  );
  // The results of the last search done; kept while the next one runs.
  const found = useKeptWhileLoading(query);
  if (!searchable) return { found: NOTHING, retry: query.retry };
  // A search that failed says so, never "no results" (FE-08); only for the words typed
  // now, not for the last ones while the new ones are searched.
  const current = term === words;
  const failed = !current ? null : query.status === 'failed' ? 'all' : (query.data?.failed ?? null);
  return { found: { ...(found ?? NOTHING), failed }, retry: query.retry };
}

interface CommandBarProps {
  bar: CommandBarState;
  commands: Command[];
  /** Opens a source found by the search, a meeting at the moment of its first hit. */
  onOpenSource: (source: SourceRow, atMs?: number) => void;
  /** Opens the page of a project found by the search. */
  onOpenProject?: (projectId: string) => void;
  /** Opens the page of a person found by the search. */
  onOpenPerson?: (personId: string) => void;
  /** Shows an item found by the search where it lives (see `ItemHit.opens`). */
  onOpenItem?: (hit: ItemHit) => void;
}

/**
 * Raycast-like bar (⌘K) to move around the app and run commands; what is typed also
 * finds projects, people (by any of their names), items and sources, grouped by kind.
 */
export function CommandBar({
  bar,
  commands,
  onOpenSource,
  onOpenProject,
  onOpenPerson,
  onOpenItem,
}: CommandBarProps) {
  const { t } = useI18n();
  const { contains } = useFilter({ sensitivity: 'base' });
  const format = useSourceFormat();
  const [input, setInput] = useState('');
  const {
    found: { sources: results, knowledge, failed: searchFailed, someWords },
    retry: retrySearch,
  } = useSearch(input);

  const run = (key: Key) => {
    bar.close();
    const id = String(key);
    const after = (prefix: string) => (id.startsWith(prefix) ? id.slice(prefix.length) : null);
    const project = after(KEY.project);
    if (project !== null) return onOpenProject?.(project);
    const person = after(KEY.person);
    if (person !== null) return onOpenPerson?.(person);
    const item = after(KEY.item);
    if (item !== null) {
      const hit = knowledge.items.find((candidate) => candidate.item.id === item);
      if (hit) onOpenItem?.(hit);
      return;
    }
    const source = after(KEY.source);
    if (source !== null) {
      const result = results.find((r) => r.source.id === source);
      if (!result) return;
      const moment = result.hits.find((hit) => hit.atMs !== null)?.atMs ?? undefined;
      onOpenSource(result.source, moment);
      return;
    }
    commands.find((c) => c.id === key)?.run();
  };

  const isSearchKey = (key: Key) =>
    Object.values(KEY).some((prefix) => String(key).startsWith(prefix));

  return (
    <ModalDialog
      kind="cmd"
      isOpen={bar.state === 'open'}
      // Keeps the bar mounted until its exit animation ends.
      isExiting={bar.state === 'closing'}
      onClose={bar.close}
      label={t('command-bar-label')}
      backdrop={
        <motion.div
          className="cmd-scrim"
          aria-hidden
          initial={{ opacity: 0 }}
          animate={
            bar.state === 'closing'
              ? { opacity: 0, transition: { duration: duration.d1 } }
              : { opacity: 1, transition: { duration: duration.d2 } }
          }
        />
      }
      frame={(dialog) => (
        <motion.div
          className="cmd"
          initial="hidden"
          animate={bar.state === 'closing' ? 'exit' : 'visible'}
          variants={{
            hidden: { opacity: 0, y: -10, scale: 0.96 },
            visible: { opacity: 1, y: 0, scale: 1, transition: spring.pop },
            exit: {
              opacity: 0,
              y: -6,
              scale: 0.98,
              transition: { duration: duration.d1, ease: ease.in },
            },
          }}
          onAnimationComplete={(definition) => {
            if (definition === 'exit') {
              bar.closed();
              // The next opening starts empty.
              setInput('');
            }
          }}
        >
          {dialog}
        </motion.div>
      )}
    >
      <Autocomplete
        inputValue={input}
        onInputChange={setInput}
        // Search results are already about what is typed; commands are filtered by name.
        filter={(text, typed, node) => isSearchKey(node.key) || contains(text, typed)}
      >
        <TextField className="cmd-field" aria-label={t('command-input')} autoFocus>
          <MagnifyingGlassIcon className="cmd-field-ic" aria-hidden />
          <Input className="cmd-input" placeholder={t('command-input')} />
          <kbd className="kbd">{t('key-escape')}</kbd>
        </TextField>
        {searchFailed && (
          <ReadFailed
            variant="line"
            className="cmd-failed"
            title={t(
              searchFailed === 'all' ? 'command-search-failed-all' : 'command-search-failed',
            )}
            onRetry={retrySearch}
          />
        )}
        {someWords && !searchFailed && (
          <p className="cmd-some" role="status">
            {t('command-some-words')}
          </p>
        )}
        <Menu
          className="cmd-list"
          aria-label={t('command-bar-label')}
          onAction={run}
          renderEmptyState={() =>
            // A failed search is said above: not "no results" too.
            searchFailed ? null : (
              <EmptyState
                variant="tile"
                prefix="cmd"
                title={t('command-empty-title')}
                body={t('command-empty-body')}
              />
            )
          }
        >
          {GROUPS.map((group) => (
            <MenuSection key={group.id} id={group.id} className="cmd-group">
              <Header className="cmd-group-title">{t(group.label)}</Header>
              {commands
                .filter((command) => command.group === group.id)
                .map(({ id, label, icon: CommandIcon, shortcut }) => (
                  <MenuItem key={id} id={id} className="cmd-item" textValue={label}>
                    <CommandIcon className="cmd-item-ic" aria-hidden />
                    <span className="cmd-item-label">{label}</span>
                    {shortcut && <Keyboard className="kbd">{shortcut}</Keyboard>}
                  </MenuItem>
                ))}
            </MenuSection>
          ))}
          {knowledge.projects.length > 0 && (
            <MenuSection id="projects" className="cmd-group">
              <Header className="cmd-group-title">{t('command-group-projects')}</Header>
              {knowledge.projects.map((hit) => (
                <ProjectResult key={hit.project.id} hit={hit} />
              ))}
            </MenuSection>
          )}
          {knowledge.people.length > 0 && (
            <MenuSection id="people" className="cmd-group">
              <Header className="cmd-group-title">{t('command-group-people')}</Header>
              {knowledge.people.map((hit) => (
                <PersonResult key={hit.person.id} hit={hit} />
              ))}
            </MenuSection>
          )}
          {knowledge.items.length > 0 && (
            <MenuSection id="items" className="cmd-group">
              <Header className="cmd-group-title">{t('command-group-items')}</Header>
              {knowledge.items.map((hit) => (
                <ItemResult key={hit.item.id} hit={hit} />
              ))}
            </MenuSection>
          )}
          {results.length > 0 && (
            <MenuSection id="sources" className="cmd-group">
              <Header className="cmd-group-title">{t('command-group-sources')}</Header>
              {results.map((result) => {
                const row = result.source;
                const SourceIcon = row.kind === 'meeting' ? WaveformIcon : NoteIcon;
                const title = result.hits.find((hit) => hit.kind === 'title');
                const passage = result.hits.find((hit) => hit.kind !== 'title');
                const name = format.name(row);
                return (
                  <MenuItem
                    key={row.id}
                    id={`${KEY.source}${row.id}`}
                    className="cmd-item cmd-hit"
                    textValue={name}
                  >
                    <SourceIcon className="cmd-item-ic" aria-hidden />
                    <span className="cmd-hit-text">
                      <span className="cmd-item-label">
                        {title ? <Highlighted text={title.excerpt} /> : name}
                      </span>
                      {passage && (
                        <span className="cmd-hit-excerpt">
                          {passage.kind === 'summary' && (
                            <span className="hit-in">{t('sources-hit-summary')}</span>
                          )}
                          <Highlighted text={passage.excerpt} />
                        </span>
                      )}
                    </span>
                    {passage?.atMs != null && row.kind === 'meeting' && (
                      <span className="cmd-hit-at">{formatClock(passage.atMs)}</span>
                    )}
                  </MenuItem>
                );
              })}
            </MenuSection>
          )}
        </Menu>
      </Autocomplete>
      <footer className="cmd-foot" aria-hidden>
        <span>
          <kbd className="kbd">↑</kbd>
          <kbd className="kbd">↓</kbd>
          {t('command-hint-move')}
        </span>
        <span>
          <kbd className="kbd">↵</kbd>
          {t('command-hint-run')}
        </span>
        <span>
          <kbd className="kbd">{t('key-escape')}</kbd>
          {t('command-hint-close')}
        </span>
      </footer>
    </ModalDialog>
  );
}

/** A project: its icon in its colour, its name, and the other name that matched. */
function ProjectResult({ hit }: { hit: ProjectHit }) {
  const { t } = useI18n();
  const { project } = hit;
  const alias = hit.field === 'alias';
  const textValue = alias
    ? `${project.name}, ${t('command-also-called', { name: plainExcerpt(hit.excerpt) })}`
    : project.name;
  return (
    <MenuItem
      id={`${KEY.project}${project.id}`}
      className="cmd-item cmd-hit"
      textValue={textValue}
      aria-label={`${textValue}, ${project.archived ? t('project-archived') : t('command-hint-project')}`}
    >
      <span className={`cmd-item-ic cmd-pic ${projectColorClass(project.color)}`} aria-hidden>
        <ProjectIcon name={project.icon} />
      </span>
      <span className="cmd-hit-text">
        <span className="cmd-item-label">
          {alias ? project.name : <Highlighted text={hit.excerpt} />}
        </span>
        {alias && <AlsoCalled excerpt={hit.excerpt} />}
      </span>
      <span className="cmd-hit-meta">
        {project.archived ? t('project-archived') : t('command-hint-project')}
      </span>
    </MenuItem>
  );
}

/** A person: their name, the other name that matched, and their role. */
function PersonResult({ hit }: { hit: PersonHit }) {
  const { t } = useI18n();
  const { person } = hit;
  const name = personName(t, person);
  const alias = hit.field === 'alias';
  const textValue = [
    name,
    alias ? t('command-also-called', { name: plainExcerpt(hit.excerpt) }) : '',
    person.role,
  ]
    .filter(Boolean)
    .join(', ');
  return (
    <MenuItem
      id={`${KEY.person}${person.id}`}
      className="cmd-item cmd-hit"
      textValue={textValue}
      aria-label={textValue}
    >
      <UserIcon className="cmd-item-ic" aria-hidden />
      <span className="cmd-hit-text">
        <span className="cmd-item-label">{alias ? name : <Highlighted text={hit.excerpt} />}</span>
        {alias && <AlsoCalled excerpt={hit.excerpt} />}
      </span>
      {(person.role || person.isMe) && (
        <span className="cmd-hit-meta">{person.isMe ? t('person-me') : person.role}</span>
      )}
    </MenuItem>
  );
}

/** "also called Gigi", with the match marked. */
function AlsoCalled({ excerpt }: { excerpt: string }) {
  const { t } = useI18n();
  // The name is set apart from the sentence so that its match can be marked.
  const [before, after = ''] = t('command-also-called', { name: '\u0000' }).split('\u0000');
  return (
    <span className="cmd-hit-excerpt">
      {before}
      <Highlighted text={excerpt} />
      {after}
    </span>
  );
}

/** An item: its kind, its text with the match marked, and its project. */
function ItemResult({ hit }: { hit: ItemHit }) {
  const { t } = useI18n();
  const kind = ITEM_KINDS[hit.item.kind];
  const KindIcon = kind.icon;
  // A less certain item says so, quietly, as its row does in the lists (ADR 0010).
  const unsure = hit.item.confident ? null : t('less-certain-hint');
  const meta = [t(kind.label), hit.project?.name, unsure].filter(Boolean).join(' · ');
  return (
    <MenuItem
      id={`${KEY.item}${hit.item.id}`}
      className="cmd-item cmd-hit"
      data-unsure={unsure !== null || undefined}
      textValue={`${t(kind.label)}: ${hit.item.text}`}
      aria-label={[`${t(kind.label)}: ${hit.item.text}`, hit.project?.name, unsure]
        .filter(Boolean)
        .join(', ')}
    >
      <KindIcon className="cmd-item-ic" aria-hidden />
      <span className="cmd-hit-text">
        <span className="cmd-item-label cmd-item-text">
          <Highlighted text={hit.excerpt} />
        </span>
      </span>
      <span className="cmd-hit-meta">{meta}</span>
    </MenuItem>
  );
}
