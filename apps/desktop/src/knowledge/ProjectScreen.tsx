import { isTauri } from '@tauri-apps/api/core';
import { motion, type Variants } from 'motion/react';
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { Button, Menu, MenuItem, MenuTrigger, Popover } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { MeetingTitle, type EditableTitleHandle } from '../meetings/MeetingTitle';
import type { SourceRow } from '../notes/api';
import { useSourceFormat } from '../screens/sources';
import type { ShowNotice } from '../shell/Notice';
import { Hint } from '../ui/Hint';
import {
  ArrowsMergeIcon,
  ChatTeardropTextIcon,
  ClockCounterClockwiseIcon,
  CopyIcon,
  DotsThreeIcon,
  FoldersIcon,
  PencilSimpleIcon,
} from '../ui/icons';
import {
  getProjectPage,
  mergeProjects,
  updateProject,
  type Item,
  type Project,
  type ProjectColor,
  type ProjectPage,
} from './api';
import { ActionRow, useActionHandlers } from './ActionRow';
import { projectBrief } from './brief';
import { Citations, type OpenCitation } from './Citations';
import { CuratorNotes, type CuratorNotesHandle } from './CuratorNotes';
import { inForce, useDay } from './format';
import { HistoryDrawer } from './HistoryDrawer';
import { LessCertainRow, splitByConfidence, useFolds } from './LessCertain';
import { MergeDialog } from './MergeDialog';
import { Overview } from './Overview';
import { PersonLine } from './PersonLine';
import { ProjectStylePicker } from './ProjectStylePicker';
import { ProjectIcon, projectColorClass } from './projectIcons';
import { rise, Tile } from './Tile';
import { useChangeNotice, useUndoRedo } from './useChangeNotice';
import { useItemFocus } from './useItemFocus';
import './knowledge.css';

interface ProjectScreenProps {
  projectId: string;
  /** Changes when the knowledge changes (an edit, an undo): the page reads again. */
  revision: number;
  /** The other projects, to merge into. */
  projects: readonly Project[];
  onNotice: ShowNotice;
  /** Reads the projects again after an edit. */
  onChanged: () => void;
  onOpenCitation: OpenCitation;
  onOpenSource: (source: SourceRow) => void;
  onOpenProject: (id: string) => void;
  /** Opens the page of a person, once people have pages. */
  onOpenPerson?: (personId: string) => void;
  /** An item to show highlighted, found by the command bar. */
  focusItemId?: string;
}

type Loaded = { state: 'loading' } | { state: 'ready'; page: ProjectPage } | { state: 'failed' };

const list: Variants = { show: { transition: { staggerChildren: 0.05, delayChildren: 0.03 } } };

/**
 * The page of a project (flow F6): the overview, its decisions, requirements, actions and
 * open questions with their citations, then its people, sources and timeline. A citation
 * opens the meeting at the minute or the note at the passage.
 */
export default function ProjectScreen({
  projectId,
  revision,
  projects,
  onNotice,
  onChanged,
  onOpenCitation,
  onOpenSource,
  onOpenProject,
  onOpenPerson,
  focusItemId,
}: ProjectScreenProps) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const day = useDay();
  const [loaded, setLoaded] = useState<Loaded>(() =>
    isTauri() ? { state: 'loading' } : { state: 'failed' },
  );
  const [merging, setMerging] = useState(false);
  const [history, setHistory] = useState(false);
  const title = useRef<EditableTitleHandle>(null);
  const notesRef = useRef<CuratorNotesHandle>(null);
  const announce = useChangeNotice(onNotice, onChanged);
  useItemFocus(focusItemId, loaded.state === 'ready');
  const { undo, redo } = useUndoRedo(onNotice, onChanged);
  const noteOn = useCallback((item: Item) => {
    notesRef.current?.write({ kind: 'item', id: item.id, text: item.text, itemKind: item.kind });
  }, []);
  const handlers = useActionHandlers({
    onNotice,
    onChanged,
    onNote: noteOn,
    sources: loaded.state === 'ready' ? loaded.page.sources : [],
    onOpenCitation,
  });
  // Each list: its confident items, and the less certain ones folded under them (ADR 0010).
  const items = loaded.state === 'ready' ? loaded.page.items : [];
  const lists = {
    decisions: splitByConfidence(inForce(items, 'decision')),
    requirements: splitByConfidence(inForce(items, 'requirement')),
    actions: splitByConfidence(inForce(items, 'action')),
    questions: splitByConfidence(inForce(items, 'openQuestion')),
  };
  const folds = useFolds(focusItemId, {
    decisions: lists.decisions.unsure,
    requirements: lists.requirements.unsure,
    actions: lists.actions.unsure,
    questions: lists.questions.unsure,
  });

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    getProjectPage(projectId)
      .then((page) => {
        if (active) setLoaded({ state: 'ready', page });
      })
      .catch((error: unknown) => {
        console.error('Cannot open the project', error);
        if (active) setLoaded({ state: 'failed' });
      });
    return () => {
      active = false;
    };
  }, [projectId, revision]);

  if (loaded.state === 'loading') return <div className="screen" />;
  if (loaded.state === 'failed') {
    return (
      <div className="screen">
        <section className="empty" role="alert">
          <span className="empty-ic" aria-hidden>
            <FoldersIcon />
          </span>
          <h1 className="empty-title">{t('project-load-failed-title')}</h1>
          <p className="empty-body">{t('project-load-failed-body')}</p>
        </section>
      </div>
    );
  }

  const { page } = loaded;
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
  const restyle = (changes: { icon?: string; color?: ProjectColor }) => {
    updateProject(project.id, changes)
      .then(() => onChanged())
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
        onOpenProject(into);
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
  const open = actions.filter((action) => action.state === 'open').length;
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
        <div className="pj-acts">
          <Button className="btn" onPress={() => notesRef.current?.write()}>
            <ChatTeardropTextIcon aria-hidden />
            {t('note-write')}
          </Button>
          <Button className="btn" onPress={() => setHistory(true)}>
            <ClockCounterClockwiseIcon aria-hidden />
            {t('project-history')}
            <span className="pj-count">{page.history}</span>
          </Button>
          <Button className="btn pj-primary" onPress={copyBrief}>
            <CopyIcon aria-hidden />
            {t('project-copy-brief')}
          </Button>
          <MenuTrigger>
            <Hint label={t('project-more')} placement="bottom">
              <Button className="icon-btn pj-more" aria-label={t('project-more')}>
                <DotsThreeIcon aria-hidden />
              </Button>
            </Hint>
            <Popover className="set-popover pj-menu-pop" placement="bottom end">
              <Menu
                className="set-listbox"
                onAction={(key) => {
                  if (key === 'rename') title.current?.edit();
                  if (key === 'merge') setMerging(true);
                }}
                disabledKeys={others.length === 0 ? ['merge'] : []}
              >
                <MenuItem id="rename" className="set-option pj-menu-item">
                  <PencilSimpleIcon aria-hidden />
                  {t('project-rename')}
                </MenuItem>
                <MenuItem id="merge" className="set-option pj-menu-item">
                  <ArrowsMergeIcon aria-hidden />
                  {t('project-merge')}
                </MenuItem>
              </Menu>
            </Popover>
          </MenuTrigger>
        </div>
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
            <Tile title={t('project-decisions')} count={String(decisions.length)}>
              {none('decisions') ? (
                <p className="pj-none">{t('project-no-decisions')}</p>
              ) : (
                <ul className="pj-rows">
                  {decisions.map(decisionRow)}
                  {folded('decisions', decisionRow)}
                </ul>
              )}
            </Tile>
            <Tile title={t('project-requirements')} count={String(requirements.length)}>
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
              count={t('project-actions-count', { open, closed: actions.length - open })}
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
              <Tile title={t('project-questions')} count={String(questions.length)}>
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
              items={page.items}
              onNotice={onNotice}
              onChanged={onChanged}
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
        revision={revision}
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
