import { motion, type Variants } from 'motion/react';
import { useState } from 'react';
import { Button, ToggleButton, ToggleButtonGroup, type Key } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { useLocalDay, weekStart } from '../i18n/dates';
import type { ShowNotice } from '../shell/Notice';
import { useOpenSettings, type ActionsWhose } from '../shell/navigation';
import { CheckCircleIcon } from '../ui/icons';
import { EmptyState } from '../ui/EmptyState';
import { ProjectChip } from '../ui/ProjectChip';
import { ReadFailed } from '../ui/ReadFailed';
import { addCuratorNote, listActions, type ActionsView, type Item } from './api';
import { ActionRow, useActionHandlers } from './ActionRow';
import { Citations, type OpenCitation } from './Citations';
import { DUE_GROUPS, groupByDue, orderActions } from './due';
import { useItemEdits } from './ItemEdit';
import { ItemNoteDialog } from './ItemNoteDialog';
import { LessCertainRow, splitByConfidence } from './LessCertain';
import { rise, Tile } from './Tile';
import { useChangeNotice } from './useChangeNotice';
import { useCoreQuery, useLastRead } from './useCoreQuery';
import { ACTION_KINDS } from './useOverdueCount';
import { useRemembered } from './useRemembered';
import './knowledge.css';

/** The groups' titles, in the order the screen shows them. */
const GROUP_TITLES = {
  overdue: 'actions-group-overdue',
  week: 'actions-group-week',
  later: 'actions-group-later',
  none: 'actions-group-none',
} as const;

const list: Variants = { show: { transition: { staggerChildren: 0.05, delayChildren: 0.03 } } };

interface ActionsScreenProps {
  /** Whose actions to open on; the last choice (the user's at first) when undefined. */
  whose?: ActionsWhose;
  onNotice: ShowNotice;
  onOpenProject: (projectId: string) => void;
  onOpenPerson: (personId: string) => void;
  onOpenCitation: OpenCitation;
}

/**
 * Actions (#377): what is owed across the projects, the user's or everyone's, grouped by
 * due date (overdue, this week, later, no date) around the user's day and week. Each row is
 * the one of a project page, with its project: closed, opened again or noted from its "…"
 * menu, with *Undo*. The less certain ones fold below, then the closed ones, read when
 * their fold opens. The screen reads again when the actions change (a curation, an edit).
 */
export default function ActionsScreen({
  whose: asked,
  onNotice,
  onOpenProject,
  onOpenPerson,
  onOpenCitation,
}: ActionsScreenProps) {
  const { t, locale } = useI18n();
  const today = useLocalDay();
  const week = weekStart(locale, new Date(today));
  const openSettings = useOpenSettings();
  // Mine or everyone's, kept while the app runs; a way in that says which (Home's count is
  // of everyone's) sets it.
  const [whose, setWhose] = useRemembered<ActionsWhose>('actions:whose', 'mine');
  const [applied, setApplied] = useState<ActionsWhose | undefined>(undefined);
  if (asked !== undefined && asked !== applied) {
    setApplied(asked);
    if (asked !== whose) setWhose(asked);
  }
  const owner = { kind: whose } as const;
  const query = useCoreQuery(() => listActions(owner, false), [whose], {
    kinds: ACTION_KINDS,
    fallback: null,
  });
  // A failed read again keeps the list: the failure shows above it.
  const view = useLastRead(query, whose);
  // The closed ones are read when their fold opens, and again with the open ones.
  const [closedOpen, setClosedOpen] = useState(false);
  const [lessOpen, setLessOpen] = useState<boolean | null>(null);
  const closedQuery = useCoreQuery(
    () => (closedOpen ? listActions(owner, true) : Promise.resolve(null)),
    [whose, closedOpen],
    { kinds: ACTION_KINDS, fallback: null },
  );
  const closed = closedQuery.data ?? null;
  const [noting, setNoting] = useState<Item | null>(null);
  const announce = useChangeNotice(onNotice);
  // Correcting an action by hand (#386): its text in place, the other fields in a dialog.
  const { edits, dialog: editDialog } = useItemEdits(onNotice);

  const handlers = useActionHandlers({
    onNotice,
    onNote: setNoting,
    edits,
    sources: view?.sources ?? [],
    onOpenCitation,
  });
  const closedHandlers = useActionHandlers({
    onNotice,
    onNote: setNoting,
    edits,
    sources: closed?.sources ?? [],
    onOpenCitation,
  });

  const saveNote = (item: Item, text: string) =>
    addCuratorNote('item', item.id, text)
      .then((change) => {
        announce(t('note-saved'), change);
        setNoting(null);
      })
      .catch((error: unknown) => {
        console.error('Cannot save the note', error);
        onNotice(t('note-failed'));
        throw error;
      });

  const choose = (next: ActionsWhose) => {
    if (next === whose) return;
    setWhose(next);
    setClosedOpen(false);
    setLessOpen(null);
  };

  const header = (
    <motion.header className="screen-top screen-top-row" variants={rise}>
      <div>
        <h1 className="screen-title">{t('actions-title')}</h1>
        <p className="screen-desc">{t('actions-desc')}</p>
      </div>
      <ToggleButtonGroup
        className="seg"
        aria-label={t('actions-whose')}
        selectionMode="single"
        disallowEmptySelection
        selectedKeys={[whose]}
        onSelectionChange={(keys) => {
          const [choice] = [...keys] as Key[];
          if (choice === 'mine' || choice === 'everyone') choose(choice);
        }}
      >
        <ToggleButton id="mine" className="seg-item">
          {t('actions-mine')}
        </ToggleButton>
        <ToggleButton id="everyone" className="seg-item">
          {t('actions-everyone')}
        </ToggleButton>
      </ToggleButtonGroup>
    </motion.header>
  );

  const failed = query.status === 'failed';
  if (!view) {
    return (
      <motion.div className="screen" variants={list} initial="hide" animate="show">
        {header}
        {failed && (
          <ReadFailed
            variant="screen"
            icon={<CheckCircleIcon />}
            title={t('actions-load-failed')}
            onRetry={query.retry}
          />
        )}
      </motion.div>
    );
  }

  const row = (from: ActionsView, rowHandlers: typeof handlers) => {
    const projects = new Map(from.projects.map((project) => [project.id, project]));
    const people = new Map(from.people.map((person) => [person.id, person]));
    const noted = new Set(from.noted);
    return (item: Item) => {
      const project = item.projectId ? projects.get(item.projectId) : undefined;
      return (
        <ActionRow
          key={item.id}
          item={item}
          owner={whose === 'everyone' && item.ownerId ? people.get(item.ownerId) : undefined}
          onOpenPerson={onOpenPerson}
          cites={
            <Citations citations={item.citations} sources={from.sources} onOpen={onOpenCitation} />
          }
          extra={project && <ProjectChip project={project} onOpen={onOpenProject} />}
          hasNote={noted.has(item.id)}
          handlers={rowHandlers}
          unsure={!item.confident}
        />
      );
    };
  };
  const openRow = row(view, handlers);
  const { sure, unsure } = splitByConfidence(view.actions);
  const groups = groupByDue(sure, today, week);
  const lessCertain = orderActions(unsure).open;
  // With no confident action, the less certain ones show unfolded, as on a page.
  const showLess = lessOpen ?? sure.length === 0;
  const nothingOpen = view.actions.length === 0;
  const unnamed = view.me.name.trim() === '';

  const empty =
    whose === 'mine' ? (
      <EmptyState
        variants={rise}
        label={t('actions-empty-mine-title')}
        icon={<CheckCircleIcon />}
        title={t('actions-empty-mine-title')}
        body={unnamed ? t('actions-empty-me-body') : t('actions-empty-mine-body')}
      >
        {unnamed && openSettings && (
          <Button className="btn" onPress={() => openSettings('profile')}>
            {t('actions-empty-me-profile')}
          </Button>
        )}
      </EmptyState>
    ) : (
      <EmptyState
        variants={rise}
        label={t('actions-empty-everyone-title')}
        icon={<CheckCircleIcon />}
        title={t('actions-empty-everyone-title')}
        body={t('actions-empty-everyone-body')}
      />
    );

  return (
    <motion.div className="screen" variants={list} initial="hide" animate="show">
      {header}
      {failed && (
        <ReadFailed variant="line" title={t('actions-reload-failed')} onRetry={query.retry} />
      )}
      {nothingOpen && empty}
      {(!nothingOpen || view.closed > 0) && (
        <div className="pj-body">
          {DUE_GROUPS.map((group) =>
            groups[group].length === 0 ? null : (
              <Tile key={group} title={t(GROUP_TITLES[group])} count={String(groups[group].length)}>
                <ul className="pj-rows" data-group={group}>
                  {groups[group].map(openRow)}
                </ul>
              </Tile>
            ),
          )}
          {(lessCertain.length > 0 || view.closed > 0) && (
            <motion.section className="mt-tile" variants={rise}>
              <ul className="pj-rows">
                <LessCertainRow
                  count={lessCertain.length}
                  alone={sure.length === 0}
                  open={showLess}
                  onToggle={() => setLessOpen(!showLess)}
                  check
                />
                {showLess && lessCertain.map(openRow)}
                <LessCertainRow
                  of="closed"
                  count={view.closed}
                  alone={nothingOpen}
                  open={closedOpen}
                  onToggle={() => setClosedOpen(!closedOpen)}
                  check
                />
                {closedOpen && closedQuery.status === 'failed' && (
                  <li className="pj-row">
                    <ReadFailed
                      variant="line"
                      title={t('actions-closed-failed')}
                      onRetry={closedQuery.retry}
                    />
                  </li>
                )}
                {closedOpen && closed && closed.actions.map(row(closed, closedHandlers))}
              </ul>
            </motion.section>
          )}
        </div>
      )}
      <ItemNoteDialog item={noting} onSave={saveNote} onCancel={() => setNoting(null)} />
      {editDialog}
    </motion.div>
  );
}
