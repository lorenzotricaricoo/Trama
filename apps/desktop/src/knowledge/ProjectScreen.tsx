import { motion, type Variants } from 'motion/react';
import { useRef, useState, type ReactNode } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { MeetingTitle, type EditableTitleHandle } from '../meetings/MeetingTitle';
import type { SourceRow } from '../notes/api';
import { errorCode } from '../recording/errors';
import { useSourceFormat } from '../screens/sources';
import type { ShowNotice } from '../shell/Notice';
import { ArrowsMergeIcon, CopyIcon, FoldersIcon, PencilSimpleIcon } from '../ui/icons';
import { ReadFailed } from '../ui/ReadFailed';
import {
  getProjectPage,
  mergeProjects,
  updateProject,
  type Item,
  type Project,
  type ProjectColor,
} from './api';
import { ActionRow, useActionHandlers } from './ActionRow';
import { projectBrief } from './brief';
import { Citations, type OpenCitation } from './Citations';
import { CuratorNotes } from './CuratorNotes';
import { projectLists } from './format';
import { HistoryDrawer } from './HistoryDrawer';
import { LessCertainRow, useFolds } from './LessCertain';
import { MergeDialog } from './MergeDialog';
import { Overview } from './Overview';
import { PageActions } from './PageActions';
import { PersonLine } from './PersonLine';
import { ProjectStylePicker } from './ProjectStylePicker';
import { ProjectIcon, projectColorClass } from './projectIcons';
import { rise, Tile } from './Tile';
import { useItemFocus } from './useItemFocus';
import { useKnowledgePage } from './useKnowledgePage';
import './knowledge.css';
import { useDay } from '../i18n/dates';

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
  const handlers = useActionHandlers({
    onNotice,
    onNote: noteOn,
    sources: page?.sources ?? [],
    onOpenCitation,
  });
  // Each list: its confident items, and the less certain ones folded under them (ADR 0010).
  const noItems = { sure: [] as Item[], unsure: [] as Item[] };
  const lists = page
    ? projectLists(page)
    : { decisions: noItems, requirements: noItems, actions: noItems, questions: noItems };
  const folds = useFolds(focusItemId, lists, page?.project.id);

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
  const actions = lists.actions.sure;
  const questions = lists.questions.sure;
  const { counts } = page;
  /** The quiet count of the less certain items beside a tile's, none when there are none. */
  const lessCertain = (count: number, id = 'less-certain-count') =>
    count > 0 ? t(id, { count }) : undefined;
  type ListKey = keyof typeof lists;
  /** The folded row of a list, and its less certain items once open. */
  const folded = (key: ListKey, row: (item: Item) => ReactNode, check = false) => {
    const { sure, unsure } = lists[key];
    return (
      <>
        <LessCertainRow
          count={unsure.length}
          alone={sure.length === 0}
          open={folds.isOpen(key)}
          onToggle={() => folds.toggle(key)}
          check={check}
        />
        {folds.isOpen(key) && unsure.map(row)}
      </>
    );
  };
  /** Nothing to show, not even folded. */
  const none = (key: ListKey) => lists[key].sure.length === 0 && lists[key].unsure.length === 0;
  const decisionRow = (item: Item) => (
    <li
      key={item.id}
      className="pj-row pj-dec"
      data-item={item.id}
      data-unsure={!item.confident || undefined}
    >
      <span className="pj-text pj-strong">
        {item.text}
        {cites(item)}
      </span>
      <span className="pj-meta">{day(item.decidedOn ?? item.createdAt)}</span>
    </li>
  );
  const requirementRow = (item: Item) => (
    <li
      key={item.id}
      className="pj-row pj-dec"
      data-item={item.id}
      data-unsure={!item.confident || undefined}
    >
      <span className="pj-text">
        {item.text}
        {cites(item)}
      </span>
      <span className="pj-meta">{day(item.createdAt)}</span>
    </li>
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
    <li
      key={item.id}
      className="pj-row pj-dec"
      data-item={item.id}
      data-unsure={!item.confident || undefined}
    >
      <span className="pj-text">
        {item.text}
        {cites(item)}
      </span>
      <span className="pj-meta">{t('project-question-since', { date: day(item.createdAt) })}</span>
    </li>
  );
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
          ]}
          disabled={others.length === 0 ? ['merge'] : []}
          onMenu={(key) => {
            if (key === 'rename') title.current?.edit();
            if (key === 'merge') setMerging(true);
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
          <div className="pj-col">
            <Tile
              title={t('project-decisions')}
              count={String(counts.decisions)}
              lessCertain={lessCertain(counts.lessCertainDecisions)}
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
            <Tile
              title={t('project-requirements')}
              count={String(counts.requirements)}
              lessCertain={lessCertain(
                counts.lessCertainRequirements,
                'less-certain-count-requirements',
              )}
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
            <Tile
              title={t('project-actions')}
              count={t('project-actions-count', {
                open: counts.openActions,
                closed: counts.closedActions,
              })}
              lessCertain={lessCertain(
                counts.lessCertainOpenActions + counts.lessCertainClosedActions,
              )}
            >
              {none('actions') ? (
                <p className="pj-none">{t('project-no-actions')}</p>
              ) : (
                <ul className="pj-rows">
                  {actions.map(actionRow)}
                  {folded('actions', actionRow, true)}
                </ul>
              )}
            </Tile>
            {!none('questions') && (
              <Tile
                title={t('project-questions')}
                count={String(counts.questions)}
                lessCertain={lessCertain(counts.lessCertainQuestions)}
              >
                <ul className="pj-rows">
                  {questions.map(questionRow)}
                  {folded('questions', questionRow)}
                </ul>
              </Tile>
            )}
          </div>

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
