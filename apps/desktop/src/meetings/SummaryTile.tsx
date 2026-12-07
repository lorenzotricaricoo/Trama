import { useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { FailureCode, FailureFixButton } from '../jobs/Failure';
import { describeFailure } from '../jobs/failures';
import { JobAction } from '../jobs/JobAction';
import { IconButton } from '../ui/IconButton';
import { PlusIcon, XIcon } from '../ui/icons';
import { USER_SUMMARY_MODEL, type KeyPoint, type Summary } from './api';
import { formatClock } from '../i18n/dates';

interface SummaryTileProps {
  summary: Summary | null;
  /** The summary job failed: retry it instead of generating one. */
  failed: boolean;
  /** The code the summary job failed with, which says why and what fixes it (#353). */
  failedCode?: string | null;
  /**
   * The code of the summary job waiting in the queue for something the user does: a model
   * to be chosen, the budget raised (#353).
   */
  waitingCode?: string | null;
  /** A summary job is queued or running. */
  busy: boolean;
  /** The summary job queued or running, which *Cancel* stops (#200). */
  activeJobId?: string;
  /** The summary job the user cancelled, which *Try again* queues again. */
  cancelledJobId?: string;
  /** *Try again* takes the focus when it replaces *Cancel* (`useFocusHandoff`). */
  handoff?: { armed: boolean; arm: () => void; disarm: () => void };
  onGenerate: () => void;
  /** Stores the edit; rejects when it could not. */
  onSave: (body: string, keyPoints: KeyPoint[]) => Promise<void>;
  /** A timestamp was pressed. */
  onJump: (ms: number) => void;
}

interface Draft {
  body: string;
  /** Each point keeps the moment it was pinned to. */
  points: (KeyPoint & { key: number })[];
}

/** A pressable timestamp: it moves the player and the transcript to that moment. */
export function Timestamp({ ms, onJump }: { ms: number; onJump: (ms: number) => void }) {
  const { t } = useI18n();
  const time = formatClock(ms);
  return (
    <Button
      className="mt-ts mt-jump"
      aria-label={t('meeting-jump', { time })}
      onPress={() => onJump(ms)}
    >
      {time}
    </Button>
  );
}

/** The summary with its key points; the user can rewrite both. */
export function SummaryTile({
  summary,
  failed,
  failedCode = null,
  waitingCode = null,
  busy,
  activeJobId,
  cancelledJobId,
  handoff,
  onGenerate,
  onSave,
  onJump,
}: SummaryTileProps) {
  const { t } = useI18n();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [saving, setSaving] = useState(false);

  const edit = (from: Summary) => {
    setDraft({
      body: from.body,
      points: from.keyPoints.map((point, index) => ({ ...point, key: index })),
    });
  };

  const save = () => {
    if (!draft || saving) return;
    setSaving(true);
    onSave(
      draft.body,
      draft.points.map(({ text, atMs }) => ({ text, atMs })),
    )
      .then(() => setDraft(null))
      .catch(() => undefined)
      .finally(() => setSaving(false));
  };

  const setPoint = (key: number, text: string) =>
    setDraft(
      (current) =>
        current && {
          ...current,
          points: current.points.map((point) => (point.key === key ? { ...point, text } : point)),
        },
    );

  const removePoint = (key: number) =>
    setDraft(
      (current) => current && { ...current, points: current.points.filter((p) => p.key !== key) },
    );

  const addPoint = () =>
    setDraft(
      (current) =>
        current && {
          ...current,
          points: [
            ...current.points,
            { text: '', atMs: null, key: Math.max(-1, ...current.points.map((p) => p.key)) + 1 },
          ],
        },
    );

  const header = (
    <h2 className="mt-th" id="mt-summary">
      <span>{t('meeting-summary')}</span>
      {summary && !draft && (
        <span className="mt-th-end">
          <span className="mt-meta">
            {summary.model === USER_SUMMARY_MODEL
              ? t('meeting-summary-edited')
              : t('meeting-summary-generated')}
          </span>
          <Button className="btn mt-btn-sm" onPress={() => edit(summary)}>
            {t('meeting-edit')}
          </Button>
        </span>
      )}
    </h2>
  );

  // Why the summary failed, or waits, and the button that fixes it (#353).
  const failure = failed ? describeFailure('summary', failedCode) : null;
  const waiting = waitingCode === null ? null : describeFailure('summary', waitingCode);
  const waitingFix = waiting !== null && waiting.fix !== 'retry' ? waiting : null;
  const failureRow = failure && (
    <div className="mt-empty-row">
      <span className="fail-text">
        <span>{t(failure.message)}</span>
        <FailureCode code={failedCode} />
      </span>
      <span className="fail-acts">
        <FailureFixButton fix={failure.fix} />
        <Button className="btn" isDisabled={busy} onPress={onGenerate}>
          {t('meeting-retry')}
        </Button>
      </span>
    </div>
  );

  // A summary being written, or written again over the one shown (#200).
  const writing = waitingFix ? t(waitingFix.message) : t('meeting-summarizing');
  const jobRow =
    activeJobId !== undefined ? (
      <div className="mt-empty-row">
        <span>{writing}</span>
        <span className="fail-acts">
          {waitingFix && <FailureFixButton fix={waitingFix.fix} />}
          <JobAction
            jobId={activeJobId}
            action="cancel"
            description={t('meeting-summarizing')}
            onPress={handoff?.arm}
            onFailed={handoff?.disarm}
          />
        </span>
      </div>
    ) : cancelledJobId !== undefined && !failed ? (
      <div className="mt-empty-row">
        <span className="job-stopped-title">{t('job-cancelled-summarize')}</span>
        <JobAction
          jobId={cancelledJobId}
          action="retry"
          description={t('job-cancelled-summarize')}
          autoFocus={handoff?.armed}
          onFocused={handoff?.disarm}
        />
      </div>
    ) : (
      failureRow
    );

  if (!summary && jobRow) {
    return (
      <>
        {header}
        {jobRow}
      </>
    );
  }

  if (!summary) {
    return (
      <>
        {header}
        <div className="mt-empty-row">
          <span>{t('meeting-summary-none')}</span>
          <Button className="btn" isDisabled={busy} onPress={onGenerate}>
            {t('meeting-summary-generate')}
          </Button>
        </div>
      </>
    );
  }

  if (draft) {
    return (
      <>
        {header}
        <textarea
          className="mt-field mt-body-field"
          value={draft.body}
          aria-label={t('meeting-summary-body-label')}
          rows={5}
          onChange={(event) => setDraft({ ...draft, body: event.target.value })}
          autoFocus
        />
        <ul className="mt-kp-edit" aria-label={t('meeting-key-points')}>
          {draft.points.map((point, index) => (
            <li className="mt-kp" key={point.key}>
              <input
                className="mt-field"
                value={point.text}
                aria-label={t('meeting-key-point-label', { n: index + 1 })}
                onChange={(event) => setPoint(point.key, event.target.value)}
              />
              <span className="mt-kp-end">
                {point.atMs !== null && <span className="mt-ts">{formatClock(point.atMs)}</span>}
                <IconButton
                  icon={XIcon}
                  label={t('meeting-key-point-remove')}
                  onPress={() => removePoint(point.key)}
                />
              </span>
            </li>
          ))}
        </ul>
        <div className="mt-edit-acts">
          <Button className="btn mt-btn-sm mt-add" onPress={addPoint}>
            <PlusIcon aria-hidden />
            {t('meeting-key-point-add')}
          </Button>
          <span className="mt-grow" />
          <Button className="btn mt-btn-sm" isDisabled={saving} onPress={() => setDraft(null)}>
            {t('meeting-cancel')}
          </Button>
          <Button className="btn mt-btn-sm mt-btn-primary" isDisabled={saving} onPress={save}>
            {t('meeting-save')}
          </Button>
        </div>
      </>
    );
  }

  return (
    <>
      {header}
      {jobRow}
      {summary.body && <p className="mt-sum">{summary.body}</p>}
      {summary.keyPoints.length > 0 && (
        <ul className="mt-kps" aria-label={t('meeting-key-points')}>
          {summary.keyPoints.map((point, index) => (
            <li className="mt-kp" key={index}>
              <span>{point.text}</span>
              {point.atMs !== null && <Timestamp ms={point.atMs} onJump={onJump} />}
            </li>
          ))}
        </ul>
      )}
    </>
  );
}
