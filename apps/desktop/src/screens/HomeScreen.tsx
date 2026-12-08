import { isTauri } from '@tauri-apps/api/core';
import { motion, type Variants } from 'motion/react';
import { memo, useCallback, useMemo, useState } from 'react';
import { Button, GridList, GridListItem } from 'react-aria-components';
import { answerDoubt, DOUBT_KINDS, listDoubts, unanswerDoubt, type DoubtCard } from '../doubts/api';
import { choices, question, type Choice } from '../doubts/choices';
import { useI18n } from '../i18n/I18nProvider';
import { ActivityList } from '../jobs/ActivityList';
import type { JobTarget } from '../jobs/api';
import type { Job } from '../jobs/useJobs';
import {
  getHome,
  listActions,
  type HomeChange,
  type HomePerson,
  type HomeProject,
  type ItemPlace,
  type MeetingOutcome,
  type Project,
} from '../knowledge/api';
import type { OpenCitation } from '../knowledge/Citations';
import { citationHint, initials, personName } from '../knowledge/format';
import { historyTag } from '../knowledge/HistoryDrawer';
import { LessCertainRow } from '../knowledge/LessCertain';
import { ProjectIcon, projectColorClass } from '../knowledge/projectIcons';
import { useBusyRows } from '../knowledge/useBusyRows';
import { useUndoRedo } from '../knowledge/useChangeNotice';
import { useCoreQuery, useKeptWhileLoading, useLastRead } from '../knowledge/useCoreQuery';
import type { KnowledgeKind } from '../knowledge/useKnowledgeRevision';
import { ACTION_KINDS } from '../knowledge/useOverdueCount';
import { duration, ease } from '../motion';
import { listSources, type SourceRow } from '../notes/api';
import { SetupTile } from '../onboarding/SetupTile';
import type { Step } from '../onboarding/steps';
import { minutes } from '../recording/format';
import type { ShowNotice } from '../shell/Notice';
import { SHORTCUTS } from '../shell/shortcuts';
import { CheckIcon, HouseIcon, NotePencilIcon, RecordIcon } from '../ui/icons';
import { EmptyState } from '../ui/EmptyState';
import { ProjectChips } from '../ui/ProjectChip';
import { ReadFailed } from '../ui/ReadFailed';
import { NeedsYou } from './NeedsYou';
import { useSourceFormat } from './sources';
import { dateFormats, formatClock, useLocalDay, weekStart } from '../i18n/dates';
import '../knowledge/knowledge.css';

interface HomeScreenProps {
  /** The background jobs: those the user can stop are listed with *Cancel* (#200). */
  jobs?: readonly Job[];
  onOpenNote: (noteId: string) => void;
  onOpenMeeting: (meetingId: string) => void;
  onOpenDocument: (documentId: string) => void;
  onSources: () => void;
  /** Opens Sources on the meetings: the count of this week's meetings (#387). */
  onMeetings?: () => void;
  onNewNote: () => void;
  /** Starts the recording, or stops it when one is running (as the sidebar button). */
  onRecord?: () => void;
  recording?: boolean;
  /** Opens the onboarding at a step it left for later. */
  onSetup?: (step: Step) => void;
  /** The projects, shared with the sidebar: the chips of the meetings. */
  projects?: readonly Project[] | null;
  onNotice?: ShowNotice;
  onOpenProject?: (projectId: string) => void;
  onOpenPerson?: (personId: string) => void;
  onOpenCitation?: OpenCitation;
  onProjects?: () => void;
  onPeople?: () => void;
  onDoubts?: () => void;
  /** Opens the Actions screen on everyone's open actions, those Home counts (#377). */
  onActions?: () => void;
  /** Opens the Actions screen on the user's own: the "Needs you" band's (#387). */
  onMyActions?: () => void;
  /**
   * Opens the page a change of the curator is about (#387): a project's or a person's, at
   * the item when it is about one, highlighted.
   */
  onOpenPage?: (place: ItemPlace, itemId?: string) => void;
}

/**
 * What each read of Home shows, so it reads again when one of them changes: the latest
 * meetings and notes (their titles, states, lengths and projects), the curator's tiles
 * (`get_home`: the week's counts, the changes, the active projects, the people seen), and
 * the doubts waiting.
 */
const TILES: readonly KnowledgeKind[] = ['sources'];
const OVERVIEW: readonly KnowledgeKind[] = ['sources', 'items', 'people', 'projects'];

/** Rows in each tile of sources. */
const TILE_ROWS = 6;
/** Answers a doubt offers on Home; the rest are in the queue. */
const HOME_CHOICES = 4;

const list: Variants = { show: { transition: { staggerChildren: 0.05, delayChildren: 0.03 } } };
const rise: Variants = {
  hide: { opacity: 0, y: 10 },
  show: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
};

const noop = () => undefined;
const NO_JOBS: readonly Job[] = [];

/**
 * Home: the counts of the week, each opening what it counts; what needs the user today
 * (#387); the latest meetings with their projects and what came out of them, the first
 * doubt of the curator with its answers, the curator's latest changes with *Undo* (each
 * opening what it is about), the active projects, the recent notes and the people seen
 * most recently (phase 2, #85).
 */
export function HomeScreen({
  jobs = NO_JOBS,
  onOpenNote,
  onOpenMeeting,
  onOpenDocument,
  onSources,
  onNewNote,
  onRecord = noop,
  recording = false,
  onSetup,
  projects = [],
  onNotice = noop,
  onOpenProject = noop,
  onOpenPerson = noop,
  onOpenCitation = noop,
  onProjects = noop,
  onPeople = noop,
  onDoubts = noop,
  onActions = noop,
  onMeetings = onSources,
  onMyActions = onActions,
  onOpenPage = noop,
}: HomeScreenProps) {
  const { t, locale } = useI18n();
  const format = useSourceFormat();
  const today = useLocalDay();
  // Outside the app (a plain browser) there is no core to ask.
  const tiles = useCoreQuery(
    async () => {
      const [latest, recent] = await Promise.all([
        listSources({ kind: 'meeting', limit: TILE_ROWS }),
        listSources({ kind: 'note', limit: TILE_ROWS }),
      ]);
      return { meetings: latest.sources, notes: recent.sources };
    },
    [],
    { kinds: TILES, fallback: () => ({ meetings: [], notes: [] }) },
  );
  // The week of today: on the first day of a new one, its counts start again. Read again
  // only then, not every midnight; the tiles keep the last week's until the new one is in.
  const week = weekStart(locale, new Date(today));
  const home = useCoreQuery(() => getHome(week), [week], {
    kinds: OVERVIEW,
    fallback: null,
  });
  const doubtsQuery = useCoreQuery(() => listDoubts(), [], {
    kinds: DOUBT_KINDS,
    fallback: [],
  });
  // The user's open actions, for the "Needs you" band (#387): the Actions screen's read.
  const mine = useCoreQuery(() => listActions({ kind: 'mine' }, false), [], {
    kinds: ACTION_KINDS,
    fallback: null,
  });
  const myActions = useLastRead(mine, 'mine');
  const meetings = tiles.data?.meetings ?? null;
  const notes = tiles.data?.notes ?? null;
  const overview = useKeptWhileLoading(home) ?? null;
  const doubts = doubtsQuery.data ?? null;
  const [answering, setAnswering] = useState<string | null>(null);
  // Today's date, at the top: a new one at midnight, with the window left open.
  const todayLine = dateFormats(locale).today.format(today);
  const projectMap = useMemo(
    () => new Map((projects ?? []).map((project) => [project.id, project])),
    [projects],
  );
  const outcomes = useMemo(
    () => new Map((overview?.meetings ?? []).map((outcome) => [outcome.sourceId, outcome])),
    [overview],
  );

  // An answer or an undo here changes the knowledge: the reads follow its event.
  const { undo } = useUndoRedo(onNotice);

  // Empty only once everything is read, and found empty: never on a failed read.
  const empty =
    meetings?.length === 0 &&
    notes?.length === 0 &&
    (!isTauri() ||
      (overview !== null &&
        overview.changes.length === 0 &&
        overview.uncertainCount === 0 &&
        overview.projects.length === 0));
  // Nothing could be read: one failure for the whole screen rather than one per tile.
  const nothingRead =
    tiles.status === 'failed' && home.status === 'failed' && doubtsQuery.status === 'failed';
  const retryAll = () => {
    tiles.retry();
    home.retry();
    doubtsQuery.retry();
  };

  const status = useCallback(
    (row: SourceRow) => {
      if (row.status === 'recording')
        return <span className="chip chip-live">{t('source-status-recording')}</span>;
      if (row.status === 'processing')
        return <span className="chip chip-busy">{t('source-status-processing')}</span>;
      if (row.status === 'failed')
        return <span className="chip chip-danger">{t('source-status-failed')}</span>;
      return null;
    },
    [t],
  );

  const answer = useCallback(
    (card: DoubtCard, choice: Choice) => {
      // "Yes, but" asks for another name: the queue has the editor.
      if (choice.edit) {
        onDoubts();
        return;
      }
      setAnswering(card.id);
      answerDoubt(card.id, choice.option)
        .then(() => {
          onNotice(t('home-doubt-answered', { answer: choice.label }), {
            label: t('change-undo'),
            run: () => {
              unanswerDoubt(card.id).catch((error: unknown) => {
                console.error('Cannot undo the answer', error);
                onNotice(t('doubts-failed'));
              });
            },
          });
        })
        .catch((error: unknown) => {
          console.error('Cannot answer the doubt', error);
          onNotice(t('doubts-failed'));
        })
        .finally(() => setAnswering(null));
    },
    [onDoubts, onNotice, t],
  );

  const waiting = useMemo(() => doubts?.filter((card) => card.state === 'open') ?? [], [doubts]);
  const skipped = (doubts?.length ?? 0) - waiting.length;

  const meetingsRow = useCallback(
    (row: SourceRow) => (
      <GridListItem id={row.id} className="home-row home-mrow" textValue={format.name(row)}>
        <time className="home-time" dateTime={new Date(row.occurredAt).toISOString()}>
          {format.when(row.occurredAt)}
        </time>
        <span className="home-mname">
          <span className="home-name">{format.name(row)}</span>
          <Outcome outcome={outcomes.get(row.id)} />
        </span>
        <span className="home-end">
          {status(row) ?? <ProjectChips ids={row.projectIds} projects={projectMap} max={1} />}
        </span>
        <span className="home-len">{format.length(row)}</span>
      </GridListItem>
    ),
    [format, status, projectMap, outcomes],
  );

  const projectsRow = useCallback(
    (project: HomeProject) => (
      <GridListItem id={project.id} className="home-row home-prow" textValue={project.name}>
        <span className={`home-pi ${projectColorClass(project.color)}`} aria-hidden>
          <ProjectIcon name={project.icon} />
        </span>
        <span className="home-name">{project.name}</span>
        {project.news > 0 ? (
          <span className="chip chip-busy">{t('home-project-news', { count: project.news })}</span>
        ) : (
          <span />
        )}
        <span className="home-time">
          {project.lastActivity === null ? '' : format.when(project.lastActivity)}
        </span>
      </GridListItem>
    ),
    [format, t],
  );

  const notesRow = useCallback(
    (row: SourceRow) => (
      <GridListItem id={row.id} className="home-row home-nrow" textValue={format.name(row)}>
        <span className="home-name" data-untitled={!row.title && !row.preview}>
          {format.name(row)}
        </span>
        <time className="home-time" dateTime={new Date(row.updatedAt).toISOString()}>
          {format.when(row.updatedAt)}
        </time>
      </GridListItem>
    ),
    [format],
  );

  const openSource = useCallback(
    (source: SourceRow) =>
      source.kind === 'meeting'
        ? onOpenMeeting(source.id)
        : source.kind === 'document'
          ? onOpenDocument(source.id)
          : onOpenNote(source.id),
    [onOpenMeeting, onOpenNote, onOpenDocument],
  );
  // What a failed job works on: its source, or the page it was writing.
  const openTarget = useCallback(
    (target: JobTarget) => {
      if (target.source) openSource(target.source);
      else if (target.page?.subject === 'project') onOpenProject(target.page.subjectId);
      else if (target.page) onOpenPerson(target.page.subjectId);
    },
    [openSource, onOpenProject, onOpenPerson],
  );

  return (
    <motion.div className="screen home" variants={list} initial="hide" animate="show">
      <motion.header className="screen-top screen-top-row" variants={rise}>
        <div>
          <p className="kicker">{todayLine}</p>
          <h1 className="screen-title">{t('home-title')}</h1>
        </div>
        {overview && (
          <dl className="home-sum">
            <div>
              <dt>
                {/* Every count opens what it counts (#387): here, the meetings. */}
                <Button className="home-sumlink" onPress={onMeetings}>
                  {t('home-sum-meetings', { count: overview.meetingsThisWeek })}
                </Button>
              </dt>
              <dd className="home-sumn">{overview.meetingsThisWeek}</dd>
            </div>
            <div>
              <dt>
                {/* The count opens the actions it counts (#377). */}
                <Button className="home-sumlink" onPress={onActions}>
                  {t('home-sum-actions', { count: overview.openActions })}
                </Button>
                {overview.lessCertainOpenActions > 0 && (
                  <span className="home-sumless">
                    {t('less-certain-count', { count: overview.lessCertainOpenActions })}
                  </span>
                )}
              </dt>
              <dd className="home-sumn">{overview.openActions}</dd>
            </div>
            {doubts !== null && (
              <div>
                <dt>
                  <Button className="home-sumlink" onPress={onDoubts}>
                    {t('home-sum-doubts', { count: doubts.length })}
                  </Button>
                </dt>
                <dd className="home-sumn">{doubts.length}</dd>
              </div>
            )}
          </dl>
        )}
      </motion.header>

      {!nothingRead && (
        <NeedsYou
          actions={myActions}
          today={today}
          week={week}
          waiting={waiting}
          jobs={jobs}
          variants={rise}
          onNotice={onNotice}
          onOpenProject={onOpenProject}
          onOpenCitation={onOpenCitation}
          onMyActions={onMyActions}
          onDoubts={onDoubts}
          onOpenTarget={openTarget}
        />
      )}

      {onSetup && <SetupTile onOpen={onSetup} />}

      <ActivityList jobs={jobs} hideWhenEmpty />

      {nothingRead ? (
        <ReadFailed
          variant="screen"
          icon={<HouseIcon />}
          title={t('home-load-failed')}
          body={t('home-load-failed-body')}
          onRetry={retryAll}
        />
      ) : empty ? (
        <EmptyState
          variants={rise}
          label={t('home-empty-title')}
          icon={<HouseIcon />}
          title={t('home-empty-title')}
          body={t('home-empty-body')}
        >
          <div className="home-empty-acts">
            <Button className="btn" onPress={onRecord}>
              <RecordIcon aria-hidden />
              {recording ? t('record-stop-meeting') : t('record-meeting')}
              <kbd className="kbd" aria-hidden>
                {SHORTCUTS.record.label}
              </kbd>
            </Button>
            <Button className="btn" onPress={onNewNote}>
              <NotePencilIcon aria-hidden />
              {t('note-new')}
              <kbd className="kbd" aria-hidden>
                {SHORTCUTS.newNote.label}
              </kbd>
            </Button>
          </div>
        </EmptyState>
      ) : (
        <div className="home-grid">
          <motion.section
            className="mt-tile home-tile"
            variants={rise}
            aria-labelledby="home-meetings"
          >
            <h2 className="mt-th" id="home-meetings">
              <span>{t('home-latest-meetings')}</span>
              <Button className="home-link" onPress={onSources}>
                {t('home-all-sources')}
              </Button>
            </h2>
            {tiles.status === 'failed' ? (
              <ReadFailed title={t('home-sources-failed')} onRetry={tiles.retry} />
            ) : (
              meetings !== null &&
              (meetings.length === 0 ? (
                <p className="home-none">{t('home-no-meetings')}</p>
              ) : (
                <GridList
                  className="home-list"
                  aria-labelledby="home-meetings"
                  items={meetings}
                  // What came out of a meeting arrives with the curator's tiles.
                  dependencies={[format.when, outcomes]}
                  onAction={(key) => onOpenMeeting(String(key))}
                >
                  {meetingsRow}
                </GridList>
              ))
            )}
          </motion.section>

          <DoubtTile
            failed={doubtsQuery.status === 'failed'}
            onRetry={doubtsQuery.retry}
            doubts={doubts}
            waiting={waiting}
            skipped={skipped}
            answering={answering}
            onAnswer={answer}
            onDoubts={onDoubts}
            onOpenSource={openSource}
          />

          <ChangesTile
            failed={home.status === 'failed'}
            onRetry={home.retry}
            changes={overview?.changes ?? null}
            uncertain={overview?.uncertainChanges ?? []}
            uncertainCount={overview?.uncertainCount ?? 0}
            onUndo={undo}
            onOpenPage={onOpenPage}
            onOpenCitation={onOpenCitation}
            onOpenSource={openSource}
          />

          <div className="home-stack">
            <motion.section
              className="mt-tile home-tile"
              variants={rise}
              aria-labelledby="home-projects"
            >
              <h2 className="mt-th" id="home-projects">
                <span>{t('home-active-projects')}</span>
                <Button className="home-link" onPress={onProjects}>
                  {t('home-all-projects')}
                </Button>
              </h2>
              {home.status === 'failed' ? (
                <ReadFailed title={t('projects-load-failed')} onRetry={home.retry} />
              ) : (
                overview !== null &&
                (overview.projects.length === 0 ? (
                  <p className="home-none">{t('home-no-projects')}</p>
                ) : (
                  <GridList
                    className="home-list"
                    aria-labelledby="home-projects"
                    items={overview.projects}
                    dependencies={[format.when]}
                    onAction={(key) => onOpenProject(String(key))}
                  >
                    {projectsRow}
                  </GridList>
                ))
              )}
            </motion.section>

            <motion.section
              className="mt-tile home-tile"
              variants={rise}
              aria-labelledby="home-notes"
            >
              <h2 className="mt-th" id="home-notes">
                <span>{t('home-recent-notes')}</span>
                <Button className="home-link" onPress={onNewNote}>
                  {t('note-new')}
                </Button>
              </h2>
              {tiles.status === 'failed' ? (
                <ReadFailed title={t('home-sources-failed')} onRetry={tiles.retry} />
              ) : (
                notes !== null &&
                (notes.length === 0 ? (
                  <p className="home-none">{t('home-no-notes')}</p>
                ) : (
                  <GridList
                    className="home-list"
                    aria-labelledby="home-notes"
                    items={notes}
                    dependencies={[format.when]}
                    onAction={(key) => onOpenNote(String(key))}
                  >
                    {notesRow}
                  </GridList>
                ))
              )}
            </motion.section>
          </div>

          <PeopleTile
            failed={home.status === 'failed'}
            onRetry={home.retry}
            people={overview?.people ?? null}
            onPeople={onPeople}
            onOpenPerson={onOpenPerson}
            onOpenCitation={onOpenCitation}
          />
        </div>
      )}
    </motion.div>
  );
}

/** The first doubt waiting, with its answers, and the way into the queue. */
const DoubtTile = memo(function DoubtTile({
  failed,
  onRetry,
  doubts,
  waiting,
  skipped,
  answering,
  onAnswer,
  onDoubts,
  onOpenSource,
}: {
  failed: boolean;
  onRetry: () => void;
  doubts: DoubtCard[] | null;
  waiting: readonly DoubtCard[];
  skipped: number;
  answering: string | null;
  onAnswer: (card: DoubtCard, choice: Choice) => void;
  onDoubts: () => void;
  onOpenSource: (source: SourceRow) => void;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const card = waiting[0];
  const meta = card
    ? t('home-doubts-waiting', { count: waiting.length })
    : skipped > 0
      ? t('home-doubts-skipped', { count: skipped })
      : t('home-doubts-none');
  const source = card?.source ?? null;
  const sourceMeta =
    source?.kind === 'meeting' && source.durationMs
      ? t('doubts-source-meeting', {
          when: format.when(source.occurredAt),
          minutes: minutes(source.durationMs),
        })
      : source
        ? t('doubts-source-note', { when: format.when(source.occurredAt) })
        : null;

  return (
    <motion.section className="mt-tile home-tile" variants={rise} aria-labelledby="home-doubts">
      <h2 className="mt-th" id="home-doubts">
        <span>{t('home-doubts')}</span>
        {doubts !== null && <span className="pj-meta">{meta}</span>}
      </h2>
      {failed ? (
        <ReadFailed title={t('doubts-load-failed')} onRetry={onRetry} />
      ) : doubts === null ? null : card ? (
        <div className="home-hd">
          {source && (
            <p className="home-hd-src">
              <Button className="home-hd-srcbtn" onPress={() => onOpenSource(source)}>
                {format.name(source)}
              </Button>
              {sourceMeta && <span> · {sourceMeta}</span>}
            </p>
          )}
          <p className="home-hd-q" id={`home-doubt-${card.id}`}>
            {question(t, card)}
          </p>
          <div className="home-hd-opts" role="group" aria-labelledby={`home-doubt-${card.id}`}>
            {choices(t, card)
              // Another person or project needs the picker: it is in the queue.
              .filter((choice) => !choice.pick)
              .slice(0, HOME_CHOICES)
              .map((choice) => (
                <Button
                  key={`${choice.option}-${String(choice.edit)}`}
                  className="btn home-hd-opt"
                  data-proposal={choice.proposal || undefined}
                  isDisabled={answering === card.id}
                  onPress={() => onAnswer(card, choice)}
                >
                  {choice.label}
                  {choice.proposal && <span className="home-hd-propn">{t('doubts-proposal')}</span>}
                </Button>
              ))}
          </div>
          <div className="home-hd-more">
            <Button className="home-link" onPress={onDoubts}>
              {waiting.length > 1
                ? t('home-doubts-more', { count: waiting.length - 1 })
                : t('home-doubts-evidence')}
            </Button>
          </div>
        </div>
      ) : (
        <div className="home-mini">
          <span className="home-miniok" aria-hidden>
            <CheckIcon />
          </span>
          <div>
            <p className="home-minit">
              {skipped > 0 ? t('home-doubts-done-title') : t('home-doubts-clear-title')}
            </p>
            <p className="home-minid">
              {skipped > 0 ? (
                <Button className="home-link" onPress={onDoubts}>
                  {t('home-doubts-skipped-body', { count: skipped })}
                </Button>
              ) : (
                t('home-doubts-clear-body')
              )}
            </p>
          </div>
        </div>
      )}
    </motion.section>
  );
});

/**
 * The curator's latest changes, each with *Undo* (the history's, #84). Those about less
 * certain items are folded under them (ADR 0010), with *Undo* too. A change opens what it
 * is about on its page, highlighted, or where the curator read it when no page shows it;
 * *Source* beside *Undo* opens that (#387).
 */
const ChangesTile = memo(function ChangesTile({
  failed,
  onRetry,
  changes,
  uncertain,
  uncertainCount,
  onUndo,
  onOpenPage,
  onOpenCitation,
  onOpenSource,
}: {
  failed: boolean;
  onRetry: () => void;
  changes: readonly HomeChange[] | null;
  /** The latest changes about less certain items. */
  uncertain: readonly HomeChange[];
  /** How many there are, those not listed included. */
  uncertainCount: number;
  onUndo: (changeId: string) => Promise<void>;
  onOpenPage: (place: ItemPlace, itemId?: string) => void;
  onOpenCitation: OpenCitation;
  onOpenSource: (source: SourceRow) => void;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const { busy, run } = useBusyRows();
  // Folded under the latest changes; open when there is nothing else to show (#336). That is
  // decided once, when the row first has something: a confident change arriving later does
  // not fold it under the reader. The user can fold it.
  const [chosen, setChosen] = useState<boolean>();
  const [startedAlone, setStartedAlone] = useState<boolean>();
  if (startedAlone === undefined && changes !== null && changes.length + uncertainCount > 0) {
    setStartedAlone(changes.length === 0);
  }
  const open = chosen ?? startedAlone === true;
  const row = (entry: HomeChange, unsure: boolean) => {
    const tag = historyTag(t, entry);
    const what = entry.subject ? `${tag} · ${entry.subject}` : tag;
    const source = entry.source;
    const openSource = source
      ? () => (entry.citation ? onOpenCitation(entry.citation, source) : onOpenSource(source))
      : null;
    const opens = entry.opens;
    // The page that shows it, else where the curator read it, else nothing to open.
    const open = opens
      ? () => onOpenPage(opens, entry.targetKind === 'item' ? entry.targetId : undefined)
      : openSource;
    return (
      <li key={entry.id} className="home-crow" data-unsure={unsure || undefined}>
        <span className="home-tag">{tag}</span>
        {open ? (
          <Button className="home-name home-copen" onPress={open}>
            {entry.subject || tag}
          </Button>
        ) : (
          <span className="home-name">{entry.subject || tag}</span>
        )}
        <span className="home-cend">
          <time className="home-time home-cw" dateTime={new Date(entry.at).toISOString()}>
            {format.when(entry.at)}
          </time>
          <span className="home-cacts">
            {opens && source && openSource && (
              <Button
                className="home-undo"
                aria-label={t('home-change-source-label', { source: format.name(source) })}
                onPress={openSource}
              >
                {t('home-change-source')}
              </Button>
            )}
            <Button
              className="home-undo"
              isDisabled={busy.has(entry.id)}
              aria-label={t('history-undo-label', { what })}
              onPress={() => run(entry.id, () => onUndo(entry.id))}
            >
              {t('history-undo')}
            </Button>
          </span>
        </span>
      </li>
    );
  };
  return (
    <motion.section className="mt-tile home-tile" variants={rise} aria-labelledby="home-changes">
      <h2 className="mt-th" id="home-changes">
        <span>{t('home-changes')}</span>
        <span className="pj-meta">{t('home-changes-meta')}</span>
      </h2>
      {failed && <ReadFailed title={t('home-curator-failed')} onRetry={onRetry} />}
      {!failed &&
        changes !== null &&
        (changes.length === 0 && uncertainCount === 0 ? (
          <EmptyState
            variant="tile"
            prefix="home"
            title={t('home-changes-empty-title')}
            body={t('home-changes-empty-body')}
          />
        ) : (
          <ul className="home-changes">
            {changes.map((entry) => row(entry, false))}
            <LessCertainRow
              count={uncertainCount}
              alone={changes.length === 0}
              open={open}
              onToggle={() => setChosen(!open)}
              of="changes"
            />
            {open && uncertain.map((entry) => row(entry, true))}
            {open && uncertain.length < uncertainCount && (
              <li className="home-crow home-listed">
                {t('home-less-certain-listed', { count: uncertain.length })}
              </li>
            )}
          </ul>
        ))}
    </motion.section>
  );
});

/** The people seen most recently, with where they were last mentioned. */
const PeopleTile = memo(function PeopleTile({
  failed,
  onRetry,
  people,
  onPeople,
  onOpenPerson,
  onOpenCitation,
}: {
  failed: boolean;
  onRetry: () => void;
  people: readonly HomePerson[] | null;
  onPeople: () => void;
  onOpenPerson: (personId: string) => void;
  onOpenCitation: OpenCitation;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  return (
    <motion.section
      className="mt-tile home-tile home-people"
      variants={rise}
      aria-labelledby="home-people"
    >
      <h2 className="mt-th" id="home-people">
        <span>{t('home-recent-people')}</span>
        <Button className="home-link" onPress={onPeople}>
          {t('home-all-people')}
        </Button>
      </h2>
      {failed && <ReadFailed title={t('people-load-failed')} onRetry={onRetry} />}
      {!failed &&
        people !== null &&
        (people.length === 0 ? (
          <p className="home-none">{t('home-no-people')}</p>
        ) : (
          <ul className="home-pplrow">
            {people.map((person) => {
              const name = personName(t, person);
              const sourceName = format.name(person.source);
              const at =
                person.source.kind === 'meeting' && person.mention.atMs !== null
                  ? formatClock(person.mention.atMs)
                  : null;
              return (
                <li key={person.id} className="home-pcard">
                  <Button className="home-pmain" onPress={() => onOpenPerson(person.id)}>
                    <span className="pj-av" aria-hidden>
                      {initials(name)}
                    </span>
                    <span className="home-pcm">
                      <span className="home-pcn">
                        <span className="home-pname">{name}</span>
                        <span className="home-time">{format.when(person.source.occurredAt)}</span>
                      </span>
                      <span className="home-role">{person.role}</span>
                    </span>
                  </Button>
                  <Button
                    className="home-pcl"
                    aria-label={citationHint(t, sourceName, person.source, person.mention)}
                    onPress={() => onOpenCitation(person.mention, person.source)}
                  >
                    {at && <span className="home-pts">{at}</span>}
                    <span className="home-psrc">{sourceName}</span>
                  </Button>
                </li>
              );
            })}
          </ul>
        ))}
    </motion.section>
  );
});

/**
 * What the curator found in a meeting (#387), quietly under its name: "2 decisions · 3
 * actions", the less certain ones beside them as Home counts them (#336). Nothing for a
 * meeting it has not read, or found nothing in.
 */
function Outcome({ outcome }: { outcome: MeetingOutcome | undefined }) {
  const { t } = useI18n();
  if (!outcome) return null;
  const parts = [
    outcome.decisions > 0 ? t('home-meeting-decisions', { count: outcome.decisions }) : null,
    outcome.actions > 0 ? t('home-meeting-actions', { count: outcome.actions }) : null,
  ].filter((part) => part !== null);
  return (
    <span className="home-out">
      {parts.join(' · ')}
      {outcome.lessCertain > 0 && (
        <span className="home-outless">
          {t('less-certain-count', { count: outcome.lessCertain })}
        </span>
      )}
    </span>
  );
}
