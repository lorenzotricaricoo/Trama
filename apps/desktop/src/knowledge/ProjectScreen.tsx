import { motion, type Variants } from 'motion/react';
import { useRef, useState, type ReactNode } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { MeetingTitle, type EditableTitleHandle } from '../meetings/MeetingTitle';
import type { SourceRow } from '../notes/api';
import { profileApi } from '../profile/api';
import { errorCode } from '../recording/errors';
import { useSourceFormat } from '../screens/sources';
import type { ShowNotice } from '../shell/Notice';
import {
  ArrowsMergeIcon,
  CopyIcon,
  FileArrowDownIcon,
  FoldersIcon,
  PencilSimpleIcon,
} from '../ui/icons';
import { useSaveMarkdown } from '../export/useSaveMarkdown';
import { ReadFailed } from '../ui/ReadFailed';
import {
  getProjectPage,
  mergeProjects,
  updateProject,
  type Item,
  type Person,
  type Project,
  type ProjectColor,
} from './api';
import { ActionFilters, ALL_ACTIONS, keepActions, type ActionFilter } from './ActionFilters';
import { ActionList, useActionFolds } from './ActionList';
import { ActionRow, useActionHandlers } from './ActionRow';
import { projectBrief } from './brief';
import { Citations, type OpenCitation } from './Citations';
import { CuratorNotes } from './CuratorNotes';
import { HistoryDrawer } from './HistoryDrawer';
import { ItemRow, useItemEdits } from './ItemEdit';
import { LessCertainRow, useFolds } from './LessCertain';
import { MergeDialog } from './MergeDialog';
import { Overview } from './Overview';
import { PageActions } from './PageActions';
import { personName, projectLists } from './format';
import { PersonLine } from './PersonLine';
import { ProjectStylePicker } from './ProjectStylePicker';
import { ProjectIcon, projectColorClass } from './projectIcons';
import { rise, Tile } from './Tile';
import { useCoreQuery } from './useCoreQuery';
import { useItemFocus } from './useItemFocus';
import { useKnowledgePage } from './useKnowledgePage';
import type { KnowledgeKind } from './useKnowledgeRevision';
import { useRemembered } from './useRemembered';
import './knowledge.css';
import { useDay, useLocalDay } from '../i18n/dates';

interface ProjectScreenProps {
  projectId: string;
  /** The other projects, to merge into. */
  projects: readonly Project[];
  onNotice: ShowNotice;
  onOpenCitation: OpenCitation;
  onOpenSource: (source: SourceRow) => void;
  onOpenProject: (id: string, mergedId?: string) => void;
  /** Opens the page of a person, once people have pages. */
  onOpenPerson?: (personId: string) => void;
  /** An item to show highlighted, found by the command bar. */
  focusItemId?: string;
}

const list: Variants = { show: { transition: { staggerChildren: 0.05, delayChildren: 0.03 } } };

/** The lists of a project page. */
type ListKey = 'actions' | 'decisions' | 'requirements' | 'questions';

/**
 * The tiles of the lists, in the order the page shows them (#356): what is open and who
 * owes it first. Changing what the page puts first is changing this list.
 */
const TILE_ORDER: readonly ListKey[] = ['actions', 'decisions', 'requirements', 'questions'];

/** The user is a person: *Mine* follows a rename or a merge on the People page. */
const PROFILE: readonly KnowledgeKind[] = ['people'];

/**
 * The page of a project (flow F6): the overview, its decisions, requirements, actions and
 * open questions with their citations, then its people, sources and timeline. A citation
 * opens the meeting at the minute or the note at the passage.
 */
export default function ProjectScreen({
  projectId,
  projects,
  onNotice,
  onOpenCitation,
  onOpenSource,
  onOpenProject,
  onOpenPerson,
  focusItemId,
}: ProjectScreenProps) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const day = useDay();
  const {
    query,
    notes: notesRef,
    draft,
    history,
    setHistory,
    announce,
    undo,
    redo,
    noteOn,
  } = useKnowledgePage(getProjectPage, projectId, onNotice);
  const page = query.data;
  const [merging, setMerging] = useState(false);
  const title = useRef<EditableTitleHandle>(null);
  useItemFocus(focusItemId, page !== undefined);
  // Correcting an item by hand (#386): its text in place, the other fields in a dialog.
  const { edits, dialog: editDialog } = useItemEdits(onNotice);
  const handlers = useActionHandlers({
    onNotice,
    onNote: noteOn,
    edits,
    sources: page?.sources ?? [],
    onOpenCitation,
  });
  // Each list: its confident items, and the less certain ones folded under them (ADR 0010).
  const noItems = { sure: [] as Item[], unsure: [] as Item[] };
  const lists = page
    ? projectLists(page)
    : { decisions: noItems, requirements: noItems, actions: noItems, questions: noItems };
  const { actions: actionLists, ...otherLists } = lists;
  const folds = useFolds(focusItemId, otherLists, page?.project.id);
  const actionFolds = useActionFolds(
    focusItemId,
    actionLists.sure,
    actionLists.unsure,
    page?.project.id,
  );
  const today = useLocalDay();
  // Who the user is, for *Mine* and their name on their actions: the project's people
  // leave them out. Unknown outside the app and while it is read.
  const me =
    useCoreQuery<Person | null>(() => profileApi.get(), [], { kinds: PROFILE, fallback: null })
      .data ?? null;
  // Which tiles are folded and which actions show, kept for each project while the app runs.
  const [foldedTiles, setFoldedTiles] = useRemembered<readonly ListKey[]>(
    `project:${projectId}:folded`,
    [],
  );
  const [filter, setFilter] = useRemembered<ActionFilter>(
    `project:${projectId}:actions`,
    ALL_ACTIONS,
  );
  // An item found by the command bar is shown: its tile opens, the filter lets it through.
  const [shownFocus, setShownFocus] = useState<string | undefined>(undefined);
  if (page && focusItemId !== shownFocus) {
    setShownFocus(focusItemId);
    const holds = TILE_ORDER.find((key) =>
      [...lists[key].sure, ...lists[key].unsure].some((item) => item.id === focusItemId),
    );
    if (holds && foldedTiles.includes(holds)) {
      setFoldedTiles(foldedTiles.filter((key) => key !== holds));
    }
    if (holds === 'actions' && filter.kind !== 'all') setFilter(ALL_ACTIONS);
  }

  const saveMarkdown = useSaveMarkdown('project', onNotice);

  if (query.status === 'failed') {
    return (
      <div className="screen">
        <ReadFailed
          variant="screen"
          heading={1}
          icon={<FoldersIcon />}
          title={t('project-load-failed-title')}
          body={
            errorCode(query.error) === 'project_not_found'
              ? t('project-load-failed-body')
              : t('project-load-failed-error')
          }
          onRetry={query.retry}
        />
      </div>
    );
  }

  if (!page) return <div className="screen" />;
  const { project, sources } = page;
  const color = projectColorClass(project.color);
  const people = new Map(page.people.map((person) => [person.id, person]));
  // The user owns actions too, though the project's people leave them out.
  if (me && !people.has(me.id)) people.set(me.id, me);
  const others = projects.filter((other) => other.id !== project.id && !other.archived);

  const rename = async (name: string) => {
    if (!name) return;
    try {
      const change = await updateProject(project.id, { name });
      announce(t('project-renamed', { name }), change);
    } catch (error) {
      console.error('Cannot rename the project', error);
      onNotice(t('project-edit-failed'));
    }
  };
  // A new icon or colour is a change like any other: undone from its notice (FE-11).
  const restyle = (changes: { icon?: string; color?: ProjectColor }) => {
    updateProject(project.id, changes)
      .then((change) => announce(t('project-restyled', { name: project.name }), change))
      .catch((error: unknown) => {
        console.error('Cannot change the project icon', error);
        onNotice(t('project-edit-failed'));
      });
  };
  const merge = (into: string) => {
    setMerging(false);
    const target = others.find((other) => other.id === into);
    mergeProjects(project.id, into)
      .then((change) => {
        onOpenProject(into, project.id);
        announce(t('project-merged', { name: project.name, into: target?.name ?? '' }), change);
      })
      .catch((error: unknown) => {
        console.error('Cannot merge the projects', error);
        onNotice(t('project-edit-failed'));
      });
  };
  const copyBrief = () => {
    const text = projectBrief(page, { t, sourceName: format.name, day });
    navigator.clipboard
      .writeText(text)
      .then(() => onNotice(t('project-brief-copied', { name: project.name })))
      .catch((error: unknown) => {
        console.error('Cannot copy the brief', error);
        onNotice(t('project-brief-failed'));
      });
  };

  const noted = new Set(
    page.notes.filter((note) => note.targetKind === 'item').map((note) => note.targetId),
  );
  const cites = (item: { citations: Item['citations'] }) => (
    <Citations citations={item.citations} sources={sources} onOpen={onOpenCitation} />
  );

  const decisions = lists.decisions.sure;
  const requirements = lists.requirements.sure;
  const questions = lists.questions.sure;
  const { counts } = page;
  /** The quiet count of the less certain items beside a tile's, none when there are none. */
  const lessCertain = (count: number, id = 'less-certain-count') =>
    count > 0 ? t(id, { count }) : undefined;
  type OtherKey = keyof typeof otherLists;
  /** The folded row of a list, and its less certain items once open. */
  const folded = (key: OtherKey, row: (item: Item) => ReactNode) => {
    const { sure, unsure } = lists[key];
    return (
      <>
        <LessCertainRow
          count={unsure.length}
          alone={sure.length === 0}
          open={folds.isOpen(key)}
          onToggle={() => folds.toggle(key)}
        />
        {folds.isOpen(key) && unsure.map(row)}
      </>
    );
  };
  /** Nothing to show, not even folded. */
  const none = (key: ListKey) => lists[key].sure.length === 0 && lists[key].unsure.length === 0;
  const decisionRow = (item: Item) => (
    <ItemRow
      key={item.id}
      item={item}
      strong
      meta={day(item.decidedOn ?? item.createdAt)}
      cites={cites(item)}
      edits={edits}
    />
  );
  const requirementRow = (item: Item) => (
    <ItemRow
      key={item.id}
      item={item}
      meta={day(item.createdAt)}
      cites={cites(item)}
      edits={edits}
    />
  );
  const actionRow = (item: Item) => (
    <ActionRow
      key={item.id}
      item={item}
      owner={item.ownerId ? people.get(item.ownerId) : undefined}
      cites={cites(item)}
      onOpenPerson={onOpenPerson}
      hasNote={noted.has(item.id)}
      handlers={handlers}
      unsure={!item.confident}
    />
  );
  const questionRow = (item: Item) => (
    <ItemRow
      key={item.id}
      item={item}
      meta={t('project-question-since', { date: day(item.createdAt) })}
      cites={cites(item)}
      edits={edits}
    />
  );
  // The actions shown (#356): those the filter keeps, the less certain and closed ones
  // folded. A filter that no longer applies (the owner merged away, the user unknown)
  // shows them all.
  const allActions = [...lists.actions.sure, ...lists.actions.unsure];
  const meId = me?.id ?? null;
  const owning = new Set(allActions.map((item) => item.ownerId));
  const owners = [
    ...(me && owning.has(me.id) ? [me] : []),
    ...page.people.filter((person) => owning.has(person.id) && person.id !== meId),
  ];
  const owner = filter.kind === 'owner' ? owners.find((o) => o.id === filter.ownerId) : undefined;
  const active: ActionFilter =
    (filter.kind === 'mine' && meId === null) || (filter.kind === 'owner' && !owner)
      ? ALL_ACTIONS
      : filter;
  const keep = keepActions(active, meId, today);
  const filteredEmpty = (
    <p className="pj-none">
      {active.kind === 'mine'
        ? t('project-actions-none-mine')
        : active.kind === 'overdue'
          ? t('project-actions-none-overdue')
          : t('project-actions-none-owner', { name: owner ? personName(t, owner) : '' })}
    </p>
  );
  /** A tile folds from its header; which are folded is kept for the project. */
  const foldTile = (key: ListKey) => ({
    folded: foldedTiles.includes(key),
    onToggle: () =>
      setFoldedTiles(
        foldedTiles.includes(key)
          ? foldedTiles.filter((other) => other !== key)
          : [...foldedTiles, key],
      ),
  });
  const tiles: Record<ListKey, ReactNode> = {
    actions: (
      <Tile
        key="actions"
        title={t('project-actions')}
        count={t('project-actions-count', {
          open: counts.openActions,
          closed: counts.closedActions,
        })}
        lessCertain={lessCertain(counts.lessCertainOpenActions + counts.lessCertainClosedActions)}
        {...foldTile('actions')}
      >
        {allActions.length > 0 && (
          <ActionFilters
            filter={active}
            onChange={setFilter}
            owners={owners}
            canMine={meId !== null}
            shown={keep ? allActions.filter(keep).length : allActions.length}
            total={allActions.length}
          />
        )}
        <ActionList
          sure={lists.actions.sure}
          unsure={lists.actions.unsure}
          keep={keep}
          folds={actionFolds}
          row={actionRow}
          empty={<p className="pj-none">{t('project-no-actions')}</p>}
          filtered={filteredEmpty}
        />
      </Tile>
    ),
    decisions: (
      <Tile
        key="decisions"
        title={t('project-decisions')}
        count={String(counts.decisions)}
        lessCertain={lessCertain(counts.lessCertainDecisions)}
        {...foldTile('decisions')}
      >
        {none('decisions') ? (
          <p className="pj-none">{t('project-no-decisions')}</p>
        ) : (
          <ul className="pj-rows">
            {decisions.map(decisionRow)}
            {folded('decisions', decisionRow)}
          </ul>
        )}
      </Tile>
    ),
    requirements: (
      <Tile
        key="requirements"
        title={t('project-requirements')}
        count={String(counts.requirements)}
        lessCertain={lessCertain(counts.lessCertainRequirements, 'less-certain-count-requirements')}
        {...foldTile('requirements')}
      >
        {none('requirements') ? (
          <p className="pj-none">{t('project-no-requirements')}</p>
        ) : (
          <ul className="pj-rows">
            {requirements.map(requirementRow)}
            {folded('requirements', requirementRow)}
          </ul>
        )}
      </Tile>
    ),
    questions: none('questions') ? null : (
      <Tile
        key="questions"
        title={t('project-questions')}
        count={String(counts.questions)}
        lessCertain={lessCertain(counts.lessCertainQuestions)}
        {...foldTile('questions')}
      >
        <ul className="pj-rows">
          {questions.map(questionRow)}
          {folded('questions', questionRow)}
        </ul>
      </Tile>
    ),
  };

  // The timeline: decisions as they were taken, and the project's creation.
  const timeline = [
    ...decisions.map((item) => ({
      id: item.id,
      at: item.decidedOn ?? item.createdAt,
      text: t('project-timeline-decided', { text: item.text }),
    })),
    { id: 'created', at: project.createdAt, text: t('project-timeline-created') },
  ].sort((a, b) => sortKey(b.at) - sortKey(a.at));

  return (
    <motion.div className="screen" variants={list} initial="hide" animate="show">
      <motion.header className="screen-top screen-top-row pj-top" variants={rise}>
        <div className="pj-head">
          <p className="kicker">
            {t('project-kicker', {
              created: day(project.createdAt),
              updated: day(project.updatedAt),
            })}
          </p>
          <div className="pj-title">
            <ProjectStylePicker project={project} onChange={restyle}>
              <Button
                className={`pj-big pj-big-btn ${color}`}
                aria-label={t('project-style-open', { name: project.name })}
              >
                <ProjectIcon name={project.icon} />
              </Button>
            </ProjectStylePicker>
            <MeetingTitle
              ref={title}
              title={project.name}
              placeholder={project.name}
              label={t('project-name-label')}
              onRename={rename}
            />
          </div>
        </div>
        <PageActions
          history={page.history}
          onWrite={() => notesRef.current?.write()}
          onHistory={() => setHistory(true)}
          menu={[
            { id: 'rename', icon: PencilSimpleIcon, label: t('project-rename') },
            { id: 'merge', icon: ArrowsMergeIcon, label: t('project-merge') },
            { id: 'markdown', icon: FileArrowDownIcon, label: t('save-markdown') },
          ]}
          disabled={others.length === 0 ? ['merge'] : []}
          onMenu={(key) => {
            if (key === 'rename') title.current?.edit();
            if (key === 'merge') setMerging(true);
            if (key === 'markdown') saveMarkdown(project.id);
          }}
        >
          <Button className="btn pj-primary" onPress={copyBrief}>
            <CopyIcon aria-hidden />
            {t('project-copy-brief')}
          </Button>
        </PageActions>
      </motion.header>

      <div className="pj-body">
        <Overview
          overview={page.overview}
          status={page.overviewStatus}
          versions={page.overviewVersions}
          subject="project"
          name={project.name}
          sources={sources}
          onOpenCitation={onOpenCitation}
          fallback={project.description || undefined}
        />

        <div className="pj-grid">
          <div className="pj-col">{TILE_ORDER.map((key) => tiles[key])}</div>

          <aside className="pj-col" aria-label={t('project-aside')}>
            <CuratorNotes
              ref={notesRef}
              page={{ kind: 'project', id: project.id, name: project.name }}
              notes={page.notes}
              draft={draft}
              items={page.items}
              onNotice={onNotice}
            />
            <Tile title={t('project-people')}>
              {page.people.length === 0 ? (
                <p className="pj-none">{t('project-no-people')}</p>
              ) : (
                <ul className="pj-rows pj-plain">
                  {page.people.map((person) => (
                    <li key={person.id}>
                      <PersonLine person={person} onOpen={onOpenPerson} />
                    </li>
                  ))}
                </ul>
              )}
            </Tile>
            <Tile title={t('project-sources')}>
              {sources.length === 0 ? (
                <p className="pj-none">{t('project-no-sources')}</p>
              ) : (
                <ul className="pj-rows">
                  {sources.map((source, index) => (
                    <li key={source.id}>
                      <Button className="pj-src" onPress={() => onOpenSource(source)}>
                        <span className="cite cite-static" aria-hidden>
                          {index + 1}
                        </span>
                        <span className="pj-src-name">{format.name(source)}</span>
                        <span className="pj-meta">{day(source.occurredAt)}</span>
                      </Button>
                    </li>
                  ))}
                </ul>
              )}
            </Tile>
            <Tile title={t('project-timeline')}>
              <ol className="pj-tl">
                {timeline.map((entry, index) => (
                  <li key={entry.id} className="pj-tl-row">
                    <span
                      className="pj-tl-dot"
                      data-latest={index === 0 || undefined}
                      aria-hidden
                    />
                    <span>
                      <span className="pj-meta">{day(entry.at)}</span> · {entry.text}
                    </span>
                  </li>
                ))}
              </ol>
            </Tile>
          </aside>
        </div>
      </div>

      {editDialog}
      <MergeDialog
        isOpen={merging}
        title={t('project-merge-title', { name: project.name })}
        body={t('project-merge-body', { name: project.name })}
        intoLabel={t('project-merge-into')}
        options={others.map((other) => ({ id: other.id, label: other.name }))}
        onMerge={merge}
        onCancel={() => setMerging(false)}
      />
      <HistoryDrawer
        isOpen={history}
        onClose={() => setHistory(false)}
        page={{ kind: 'project', id: project.id, name: project.name }}
        icon={
          <span className={`pj-big hd-big ${color}`} aria-hidden>
            <ProjectIcon name={project.icon} />
          </span>
        }
        onUndo={undo}
        onRedo={redo}
        onOpenCitation={(citation, source) => {
          setHistory(false);
          onOpenCitation(citation, source);
        }}
      />
    </motion.div>
  );
}

/** Calendar dates and timestamps on one scale, to sort the timeline. */
function sortKey(at: number | string): number {
  return typeof at === 'number' ? at : new Date(`${at}T12:00:00`).getTime();
}
