import { motion, type Variants } from 'motion/react';
import { Button } from 'react-aria-components';
import type { DoubtCard } from '../doubts/api';
import { useI18n } from '../i18n/I18nProvider';
import { useJobNames } from '../jobs/ActivityList';
import type { JobTarget } from '../jobs/api';
import { FailureFixButton } from '../jobs/Failure';
import { describeFailure, type FailedWork } from '../jobs/failures';
import { JobAction } from '../jobs/JobAction';
import type { Job, JobKind } from '../jobs/useJobs';
import type { ActionsView } from '../knowledge/api';
import { ActionRow, useActionHandlers } from '../knowledge/ActionRow';
import { groupByDue } from '../knowledge/due';
import { splitByConfidence } from '../knowledge/LessCertain';
import type { OpenCitation } from '../knowledge/Citations';
import type { ShowNotice } from '../shell/Notice';
import { ProjectChip } from '../ui/ProjectChip';
import { SealQuestionIcon, WarningIcon } from '../ui/icons';
import { useSourceFormat } from './sources';

/** Actions the band lists, overdue first; the others are on the Actions screen. */
const NEEDS_ROWS = 5;

/** The work each kind of job does, as a failure names it (`jobs/failures.ts`). */
const FAILED_WORK: Partial<Record<JobKind, FailedWork>> = {
  transcribe: 'transcription',
  summarize: 'summary',
  curate: 'curator',
};

const noop = () => undefined;

/**
 * The user's open actions the band lists: the confident ones past their date, then those
 * due from today to the end of the week, the earliest first; and how many of them there
 * are in all. The less certain ones stay on the Actions screen, as Home counts them.
 */
function dueActions(view: ActionsView | null | undefined, today: number, week: number) {
  if (!view) return { shown: [], total: 0 };
  const groups = groupByDue(splitByConfidence(view.actions).sure, today, week);
  const due = [...groups.overdue, ...groups.week];
  return { shown: due.slice(0, NEEDS_ROWS), total: due.length };
}

/**
 * "Needs you" (#387), at the top of Home: what the user owes that is late or due this week
 * (closed from the row, with *Undo*), the curator's question that waits, and the work that
 * failed in this session with what to do about it. Shown only when it has something: on a
 * day with nothing for the user, Home looks as before.
 */
export function NeedsYou({
  actions,
  today,
  week,
  waiting,
  jobs,
  variants,
  onNotice,
  onOpenProject,
  onOpenCitation,
  onMyActions,
  onDoubts,
  onOpenTarget,
}: {
  /** The user's open actions; null until read, or when the read failed. */
  actions: ActionsView | null | undefined;
  /** The user's day and the start of their week, as Home reads them. */
  today: number;
  week: number;
  /** The curator's doubts that wait for an answer. */
  waiting: readonly DoubtCard[];
  jobs: readonly Job[];
  variants: Variants;
  onNotice: ShowNotice;
  onOpenProject: (projectId: string) => void;
  onOpenCitation: OpenCitation;
  /** Opens the Actions screen on the user's actions. */
  onMyActions: () => void;
  onDoubts: () => void;
  onOpenTarget: (target: JobTarget) => void;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const { shown, total } = dueActions(actions, today, week);
  const failed = jobs.filter((job) => job.state === 'failed');
  const doubt = waiting[0];
  const handlers = useActionHandlers({
    onNotice,
    onNote: noop,
    sources: actions?.sources ?? [],
    onOpenCitation,
  });
  const { labelOf, labelCell } = useJobNames(failed, onOpenTarget);

  if (shown.length === 0 && !doubt && failed.length === 0) return null;
  const projects = new Map((actions?.projects ?? []).map((project) => [project.id, project]));
  const more = total - shown.length;

  return (
    <motion.section className="mt-tile home-needs" variants={variants} aria-labelledby="home-needs">
      <h2 className="mt-th">
        {/* The band is named by its title alone, not by the link beside it. */}
        <span id="home-needs">{t('home-needs')}</span>
        {shown.length > 0 && (
          <Button className="home-link" onPress={onMyActions}>
            {t('home-needs-actions')}
          </Button>
        )}
      </h2>
      {shown.length > 0 && (
        <ul className="pj-rows home-needs-acts">
          {shown.map((item) => {
            const project = item.projectId ? projects.get(item.projectId) : undefined;
            return (
              <ActionRow
                key={item.id}
                item={item}
                cites={null}
                extra={project && <ProjectChip project={project} onOpen={onOpenProject} />}
                handlers={handlers}
                compact
              />
            );
          })}
          {more > 0 && (
            <li className="home-needs-more">
              <Button className="home-link" onPress={onMyActions}>
                {t('home-needs-more', { count: more })}
              </Button>
            </li>
          )}
        </ul>
      )}
      {(doubt || failed.length > 0) && (
        <ul className="home-needs-lines">
          {doubt && (
            <li className="home-need">
              <SealQuestionIcon className="home-need-icon" aria-hidden />
              <Button className="home-need-open" onPress={onDoubts}>
                <span className="home-need-what">
                  {t('home-needs-doubt', { count: waiting.length })}
                </span>
                {/* Where it comes from, not the question: the Doubts tile below asks it. */}
                {doubt.source && (
                  <span className="home-need-detail">
                    {t('home-needs-doubt-source', { source: format.name(doubt.source) })}
                  </span>
                )}
              </Button>
            </li>
          )}
          {failed.map((job) => {
            const work = FAILED_WORK[job.kind];
            const failure = work ? describeFailure(work, job.errorCode) : null;
            return (
              <li key={job.id} className="home-need" data-failed>
                <WarningIcon className="home-need-icon" aria-hidden />
                <span className="home-need-body">
                  {labelCell(job, labelOf(job))}
                  <span className="home-need-detail">
                    {failure ? t(failure.message) : t('activity-failed')}
                  </span>
                </span>
                {failure && failure.fix !== 'retry' ? (
                  <FailureFixButton fix={failure.fix} />
                ) : (
                  <JobAction jobId={job.id} action="retry" description={labelOf(job)} />
                )}
              </li>
            );
          })}
        </ul>
      )}
    </motion.section>
  );
}
