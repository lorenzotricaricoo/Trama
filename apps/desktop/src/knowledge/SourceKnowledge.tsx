import { motion } from 'motion/react';
import { Button, MenuItem } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { Translate } from '../i18n/catalogs';
import { FailureCode, FailureFixButton } from '../jobs/Failure';
import { describeFailure, type FailureFix } from '../jobs/failures';
import { JobAction, useFocusHandoff } from '../jobs/JobAction';
import { useFailedJobCode } from '../jobs/useJobs';
import type { ShowNotice } from '../shell/Notice';
import { Hint } from '../ui/Hint';
import { MenuButton } from '../ui/MenuButton';
import { ProjectChip } from '../ui/ProjectChip';
import { ReadFailed } from '../ui/ReadFailed';
import { PlusIcon, XIcon } from '../ui/icons';
import {
  assignSourceProject,
  getSourceKnowledge,
  unassignSourceProject,
  type Citation,
  type CuratorState,
  type Project,
  type SourceKnowledge,
} from './api';
import { ActionRow, useActionHandlers } from './ActionRow';
import { ItemRow, useItemEdits } from './ItemEdit';
import { citationPage, initials, personName, plainQuote } from './format';
import { ProjectIcon, projectColorClass } from './projectIcons';
import { rise } from './Tile';
import { useChangeNotice } from './useChangeNotice';
import { useCoreQuery, useReadAgainOn } from './useCoreQuery';
import type { KnowledgeKind } from './useKnowledgeRevision';
import { formatClock } from '../i18n/dates';
import './knowledge.css';
import '../ui/controls.css';

/**
 * What a source's curator column shows: it reads again when one of them changes. Not
 * `sources`: each autosave of a note writes a version, and is not read again (FE-19).
 */
const SOURCE_KNOWLEDGE: readonly KnowledgeKind[] = ['items', 'projects', 'people'];

/**
 * What the curator made of a source: read again when the knowledge it shows changes, and
 * when `jobs` changes (a job on the source started or ended: the curator's state is the
 * job's), keeping the column meanwhile. Null while the first read runs, or outside the app.
 */
export function useSourceKnowledge(sourceId: string | undefined, jobs: string) {
  const query = useCoreQuery(
    () => (sourceId !== undefined ? getSourceKnowledge(sourceId) : Promise.resolve(null)),
    [sourceId],
    { kinds: SOURCE_KNOWLEDGE, fallback: null },
  );
  useReadAgainOn(query, jobs);
  return {
    knowledge: query.data ?? null,
    failed: query.status === 'failed',
    /** Reads it again: after a failure, or when an edit makes it belong to an earlier version. */
    retry: query.retry,
  };
}

/**
 * What the curator says about a source when it has nothing to show, or a caveat. A note
 * is read a while after the last edit, so "not read yet" says when.
 */
function curatorNote(
  t: Translate,
  state: CuratorState,
  empty: boolean,
  kind: SourceKind,
  failedCode: string | null,
): string | null {
  switch (state) {
    case 'failed':
      return t(describeFailure('curator', failedCode).message);
    case 'done':
      return empty ? t('source-curator-empty') : null;
    case 'none':
      return kind === 'note' ? t('source-curator-none-note') : t('source-curator-none');
    case 'stale':
      return kind === 'note' ? t('source-curator-stale-note') : t('source-curator-stale');
    case 'waitingModel':
      return t('source-curator-waiting-model');
    default:
      return t(`source-curator-${state}`);
  }
}

/** The kind of source a curator tile is about. */
export type SourceKind = 'meeting' | 'note';

/**
 * The tile of what the curator extracted from a source: decisions, actions, requirements
 * and open questions, each with its quote's minute (a meeting) or passage (a note). When
 * the curator has not read it yet, or waits for a model, the tile says so quietly.
 */
/** The curator's column when what it found could not be read: failed, with *Try again*. */
export function ExtractedFailed({ onRetry }: { onRetry: () => void }) {
  const { t } = useI18n();
  return (
    <motion.section className="mt-tile" variants={rise} aria-labelledby="sk-extracted">
      <h2 className="mt-th" id="sk-extracted">
        <span>{t('source-extracted')}</span>
      </h2>
      <ReadFailed title={t('source-curator-read-failed')} onRetry={onRetry} />
    </motion.section>
  );
}

export function ExtractedTile({
  knowledge,
  onCite,
  onNotice,
  kind = 'meeting',
}: {
  knowledge: SourceKnowledge | null;
  /** Announces a correction, with *Undo*, or its refusal. */
  onNotice: ShowNotice;
  /** Opens a quote: the transcript at its minute, or the note at its passage. */
  onCite: (citation: Citation) => void;
  kind?: SourceKind;
}) {
  const { t } = useI18n();
  // *Cancel* hands the focus to the *Try again* that takes its place (#200).
  const handoff = useFocusHandoff();
  // Why the curator's last reading failed (#353): from the shell's list while it holds the
  // job, else as the read model stored it, after a restart too (#380).
  const failedCode = useFailedJobCode(knowledge?.curatorJobId, knowledge?.curatorErrorCode);
  // The rows are the project page's: closing an action and correcting an item (#386) work
  // the same here. The note composer and "Open source" are left out of the menu: the page
  // is the source, and the row keeps its own jump to the quote.
  const { edits, dialog: editDialog } = useItemEdits(onNotice);
  const handlers = useActionHandlers({ onNotice, edits, sources: [] });
  if (!knowledge) return null;
  const { items, people, curator, curatorJobId } = knowledge;
  const note = curatorNote(t, curator, items.length === 0, kind, failedCode);
  // What fixes a reading that waits or failed, in Settings.
  const fix: FailureFix | null =
    curator === 'waitingModel'
      ? 'providers'
      : curator === 'paused'
        ? 'budget'
        : curator === 'failed'
          ? describeFailure('curator', failedCode).fix
          : null;
  const action =
    curatorJobId === null ? null : curator === 'running' || curator === 'queued' ? (
      <JobAction
        jobId={curatorJobId}
        action="cancel"
        description={note ?? undefined}
        onPress={handoff.arm}
        onFailed={handoff.disarm}
      />
    ) : curator === 'cancelled' || curator === 'failed' ? (
      <JobAction
        jobId={curatorJobId}
        action="retry"
        // A failure's message is long: the task names what is tried again.
        description={curator === 'failed' ? t('activity-task-curate') : (note ?? undefined)}
        autoFocus={handoff.armed}
        onFocused={handoff.disarm}
      />
    ) : null;
  return (
    <motion.section className="mt-tile" variants={rise} aria-labelledby="sk-extracted">
      <h2 className="mt-th" id="sk-extracted">
        <span>{t('source-extracted')}</span>
      </h2>
      {note && (
        <div className="sk-status">
          <p className="sk-note" data-state={curator} role="status">
            {(curator === 'running' || curator === 'queued') && (
              <span className="sk-pulse" aria-hidden />
            )}
            {note}
          </p>
          {fix !== null && <FailureFixButton fix={fix} />}
          {action}
          {curator === 'failed' && <FailureCode code={failedCode} />}
        </div>
      )}
      {items.length > 0 && (
        <ul className="sk-items">
          {items.map((item) => {
            const citation = item.citations[0];
            const label = <span className="sk-type">{t('item-kind', { kind: item.kind })}</span>;
            const cites = citation && <CitationJump citation={citation} onCite={onCite} />;
            if (item.kind === 'action') {
              return (
                <ActionRow
                  key={item.id}
                  item={item}
                  owner={item.ownerId ? people.find((p) => p.id === item.ownerId) : undefined}
                  cites={cites}
                  handlers={handlers}
                  unsure={!item.confident}
                  lead={label}
                />
              );
            }
            return (
              <ItemRow
                key={item.id}
                item={item}
                strong={item.kind === 'decision'}
                cites={cites}
                edits={edits}
                lead={label}
              />
            );
          })}
        </ul>
      )}
      {editDialog}
    </motion.section>
  );
}

/** The minute of a quote in a meeting, or a link to the passage of a note (its page in a PDF). */
function CitationJump({
  citation,
  onCite,
}: {
  citation: Citation;
  onCite: (citation: Citation) => void;
}) {
  const { t } = useI18n();
  const atMs = citation.atMs;
  if (atMs !== null) {
    const time = formatClock(atMs);
    return (
      <Button
        className="sk-ts"
        aria-label={t('meeting-jump', { time })}
        onPress={() => onCite(citation)}
      >
        {time}
      </Button>
    );
  }
  return (
    <Button
      className="sk-ts"
      // A screen reader reads " · " out loud: the blocks are joined by a plain space.
      aria-label={t('source-open-passage', { quote: plainQuote(citation.quote, ' ') })}
      onPress={() => onCite(citation)}
    >
      {citationPage(t, citation) ?? t('history-passage')}
    </Button>
  );
}

/**
 * The tile of what a source is linked to: its projects, which the user can add and remove
 * (each a change with *Undo*), and the people it mentions.
 */
export function LinksTile({
  sourceId,
  knowledge,
  projects,
  onNotice,
  onOpenProject,
  onOpenPerson,
}: {
  sourceId: string;
  knowledge: SourceKnowledge | null;
  /** Every project, to add one. */
  projects: readonly Project[];
  onNotice: ShowNotice;
  onOpenProject: (projectId: string) => void;
  onOpenPerson: (personId: string) => void;
}) {
  const { t } = useI18n();
  const announce = useChangeNotice(onNotice);
  if (!knowledge) return null;
  const linked = new Set(knowledge.projects.map((project) => project.id));
  const others = projects.filter((project) => !project.archived && !linked.has(project.id));

  const link = (project: Project) => {
    assignSourceProject(sourceId, project.id)
      .then((change) => announce(t('source-project-linked', { name: project.name }), change))
      .catch((error: unknown) => {
        console.error('Cannot link the project', error);
        onNotice(t('source-project-failed'));
      });
  };
  const unlink = (project: Project) => {
    unassignSourceProject(sourceId, project.id)
      .then((change) => announce(t('source-project-unlinked', { name: project.name }), change))
      .catch((error: unknown) => {
        console.error('Cannot unlink the project', error);
        onNotice(t('source-project-failed'));
      });
  };

  return (
    <motion.section className="mt-tile" variants={rise} aria-labelledby="sk-links">
      <h2 className="mt-th" id="sk-links">
        <span>{t('source-links')}</span>
      </h2>
      <h3 className="sk-label" id="sk-links-projects">
        {t('source-links-projects')}
      </h3>
      <ul className="sk-chips" aria-labelledby="sk-links-projects">
        {knowledge.projects.map((project) => (
          <li key={project.id} className="sk-chipw">
            <ProjectChip project={project} onOpen={onOpenProject} />
            <Hint label={t('source-project-unlink', { name: project.name })} placement="bottom">
              <Button
                className="sk-x"
                aria-label={t('source-project-unlink', { name: project.name })}
                onPress={() => unlink(project)}
              >
                <XIcon aria-hidden />
              </Button>
            </Hint>
          </li>
        ))}
        {others.length > 0 && (
          <li>
            <MenuButton
              icon={PlusIcon}
              ariaLabel={t('source-project-add')}
              buttonClassName="chip sk-add"
              buttonLabel={knowledge.projects.length === 0 ? t('source-project-add') : null}
              popoverClassName="sk-pop"
              placement="bottom start"
              menuProps={{
                'aria-label': t('source-project-add'),
                items: others,
                onAction: (key) => {
                  const project = others.find((option) => option.id === key);
                  if (project) link(project);
                },
              }}
            >
              {(project) => (
                <MenuItem
                  id={project.id}
                  className="set-option src-proj-option"
                  textValue={project.name}
                >
                  <span className={`src-pic ${projectColorClass(project.color)}`} aria-hidden>
                    <ProjectIcon name={project.icon} />
                  </span>
                  <span className="src-pname">{project.name}</span>
                </MenuItem>
              )}
            </MenuButton>
          </li>
        )}
      </ul>
      {knowledge.projects.length === 0 && others.length === 0 && (
        <p className="sk-none">{t('source-links-no-projects')}</p>
      )}
      <h3 className="sk-label" id="sk-links-people">
        {t('source-links-people')}
      </h3>
      {knowledge.people.length === 0 ? (
        <p className="sk-none">{t('source-links-no-people')}</p>
      ) : (
        <ul className="sk-chips" aria-labelledby="sk-links-people">
          {knowledge.people.map((person) => {
            const name = personName(t, person);
            return (
              <li key={person.id}>
                <Button className="chip sk-chip sk-person" onPress={() => onOpenPerson(person.id)}>
                  <span className="pj-av pj-av-sm" aria-hidden>
                    {initials(name)}
                  </span>
                  {name}
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </motion.section>
  );
}
