import { isTauri } from '@tauri-apps/api/core';
import { motion, type Variants } from 'motion/react';
import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Button } from 'react-aria-components';
import { useAppearance } from '../appearance';
import { useI18n } from '../i18n/I18nProvider';
import { FailureCode, FailureFixButton } from '../jobs/Failure';
import { describeFailure } from '../jobs/failures';
import { JobAction, useFocusHandoff } from '../jobs/JobAction';
import { canCancel, isActive, type Job } from '../jobs/useJobs';
import type { Citation, Project } from '../knowledge/api';
import {
  ExtractedFailed,
  ExtractedTile,
  LinksTile,
  useSourceKnowledge,
} from '../knowledge/SourceKnowledge';
import { ProjectChip } from '../ui/ProjectChip';
import { READ_ONCE, useCoreQuery, useLastRead } from '../knowledge/useCoreQuery';
import type { KnowledgeKind } from '../knowledge/useKnowledgeRevision';
import { duration, ease } from '../motion';
import { recordingNotes, showRecordingPanel, type RecordingNote } from '../recording/api';
import { minutes } from '../recording/format';
import { api as settingsApi } from '../settings/api';
import type { ShowNotice } from '../shell/Notice';
import { ReadFailed } from '../ui/ReadFailed';
import { AudioPlayer, type PlayerHandle } from './AudioPlayer';
import {
  editSummary,
  getMeeting,
  regenerateSummary,
  retranscribe,
  retryJob,
  setSourceTitle,
  sourceSummary,
  type KeyPoint,
  type Meeting,
  type Summary,
} from './api';
import { isMissingError } from './errors';
import { MeetingTitle } from './MeetingTitle';
import { SummaryTile, Timestamp } from './SummaryTile';
import { SourceMenu } from '../trash/SourceMenu';
import { useSaveMarkdown } from '../export/useSaveMarkdown';
import type { TrashTarget } from '../trash/useTrash';
import { formatClock, useDateFormats } from '../i18n/dates';

interface MeetingScreenProps {
  meetingId: string;
  /** Opens at this moment, in milliseconds from the start: a search hit. */
  startAtMs?: number;
  jobs: readonly Job[];
  onNotice: ShowNotice;
  /** Every project, to link the meeting to one. */
  projects?: readonly Project[];
  onOpenProject?: (projectId: string) => void;
  onOpenPerson?: (personId: string) => void;
  /** Moves the meeting to the trash (the "…" menu). */
  onTrash: (target: TrashTarget) => void;
}

const noop = () => undefined;

/** What the page reads of the meeting. */
interface MeetingRead {
  found: Meeting;
  latest: Summary | null;
  taken: RecordingNote[];
}

/** The meeting, its transcript, summary and notes are sources: the page reads again when they change. */
const MEETING: readonly KnowledgeKind[] = ['sources'];
const NO_NOTES: readonly RecordingNote[] = [];

const list: Variants = { show: { transition: { staggerChildren: 0.045, delayChildren: 0.03 } } };
const rise: Variants = {
  hide: { opacity: 0, y: 10 },
  show: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
};

/** How long a line jumped to stays marked. */
const FLASH_MS = 1600;

/** A line of the transcript: what was said, or a note taken at that moment. */
type Line =
  | { kind: 'segment'; key: string; atMs: number; role: 'me' | 'others'; text: string }
  | { kind: 'note'; key: string; atMs: number; text: string };

function lines(meeting: Meeting, notes: readonly RecordingNote[]): Line[] {
  const said: Line[] = meeting.segments.map((segment) => ({
    kind: 'segment',
    key: `s-${segment.id}`,
    atMs: segment.startMs,
    role: segment.role,
    text: segment.text,
  }));
  const noted: Line[] = notes.map((note) => ({
    kind: 'note',
    key: `n-${note.id}`,
    atMs: note.atMs,
    text: note.text,
  }));
  // A note goes after what was being said when it was taken.
  return [...said, ...noted].sort((a, b) => a.atMs - b.atMs || (a.kind === 'note' ? 1 : -1));
}

/** The line being said at `ms`: the last one that started by then. */
function lineAt(transcript: readonly Line[], ms: number, kinds: Line['kind'][]): Line | undefined {
  let found: Line | undefined;
  for (const line of transcript) {
    if (line.atMs > ms) break;
    if (kinds.includes(line.kind)) found = line;
  }
  return found;
}

/** The summary as plain text, for the clipboard. */
function summaryText(title: string, summary: Summary): string {
  const points = summary.keyPoints.map(
    (point) => `- ${point.text}${point.atMs === null ? '' : ` (${formatClock(point.atMs)})`}`,
  );
  return [title, summary.body, points.join('\n')].filter(Boolean).join('\n\n');
}

const TranscriptLine = memo(function TranscriptLine({
  line,
  current,
  flash,
  onSeek,
  meLabel,
  othersLabel,
  noteLabel,
}: {
  line: Line;
  current: boolean;
  flash: boolean;
  /** Present while there is audio to move. */
  onSeek: ((ms: number) => void) | undefined;
  meLabel: string;
  othersLabel: string;
  noteLabel: string;
}) {
  return (
    <li
      className="mt-line"
      data-key={line.key}
      data-note={line.kind === 'note' || undefined}
      data-current={current || undefined}
      data-flash={flash || undefined}
    >
      {onSeek ? (
        <Timestamp ms={line.atMs} onJump={onSeek} />
      ) : (
        <span className="mt-ts">{formatClock(line.atMs)}</span>
      )}
      {line.kind === 'note' ? (
        <span className="mt-notew">{noteLabel}</span>
      ) : (
        <span className={line.role === 'me' ? 'mt-me' : 'mt-oth'}>
          {line.role === 'me' ? meLabel : othersLabel}
        </span>
      )}
      <span className="mt-text">{line.text}</span>
    </li>
  );
});

/**
 * The meeting page (flow F4): the title and summary the user can rewrite, the key points
 * whose timestamps lead to that moment, where the processing stands, the audio while it is
 * kept, and the transcript of the two tracks with the notes taken while recording. Beside
 * them (phase 2): what the curator extracted, each with the minute it was said, and the
 * projects and people the meeting is linked to.
 */
export default function MeetingScreen({
  meetingId,
  startAtMs,
  jobs,
  onNotice,
  projects = [],
  onOpenProject = noop,
  onOpenPerson = noop,
  onTrash,
}: MeetingScreenProps) {
  const { t, locale } = useI18n();
  const { reduceMotion } = useAppearance();
  // The meeting, its summary and the notes taken while recording are one read each, and so
  // one query each: a change of the `sources` knowledge (a transcription, a summary, a
  // rename: their jobs write it) re-reads only the query it touched, not all three at once.
  // The sources kind is the only one these reads map to, so the three still share it.
  const meetingQuery = useCoreQuery(
    () => (isTauri() ? getMeeting(meetingId) : Promise.resolve(null)),
    [meetingId],
    { kinds: MEETING },
  );
  const summaryQuery = useCoreQuery(
    () => (isTauri() ? sourceSummary(meetingId) : Promise.resolve(null)),
    [meetingId],
    { kinds: MEETING },
  );
  const notesQuery = useCoreQuery(
    () => (isTauri() ? recordingNotes(meetingId) : Promise.resolve([])),
    [meetingId],
    { kinds: MEETING },
  );
  // Each panel keeps what it last read while its own query reads again, so the three can
  // arrive at different times without the page blanking; the page is a read once all have
  // one for this meeting.
  const found = useLastRead(meetingQuery, meetingId);
  const latest = useLastRead(summaryQuery, meetingId);
  const taken = useLastRead(notesQuery, meetingId);
  const read = useMemo<MeetingRead | undefined>(
    () =>
      found !== undefined && found !== null && latest !== undefined && taken !== undefined
        ? { found, latest, taken }
        : undefined,
    [found, latest, taken],
  );
  const missing = meetingQuery.status === 'failed' && isMissingError(meetingQuery.error);
  // A failed read again keeps the page (the audio may be playing, the summary being
  // written) and says so in a notice, with *Try again*.
  const anyFailed =
    meetingQuery.status === 'failed' ||
    summaryQuery.status === 'failed' ||
    notesQuery.status === 'failed';
  // What the user just changed, shown until the read that follows it is in.
  const [edited, setEdited] = useState<{ of: MeetingRead; title?: string; summary?: Summary }>();
  const own = edited && read && edited.of === read ? edited : undefined;
  const ownTitle = own?.title;
  const meeting = useMemo(
    () =>
      read ? (ownTitle === undefined ? read.found : { ...read.found, title: ownTitle }) : null,
    [read, ownTitle],
  );
  const summary = own?.summary ?? read?.latest ?? null;
  const notes = read?.taken ?? NO_NOTES;
  const rereadFailed = read !== undefined && !missing && anyFailed;
  const notice = useRef({ onNotice, t });
  useEffect(() => {
    notice.current = { onNotice, t };
  });
  // Each query's `retry` (a stable dispatch) is what re-reads that one; *Try again* tries
  // them all. The query objects themselves are recreated every render, so not in the deps.
  /* eslint-disable react-hooks/exhaustive-deps */
  const retryLoad = useCallback(() => {
    meetingQuery.retry();
    summaryQuery.retry();
    notesQuery.retry();
  }, [meetingQuery.retry, summaryQuery.retry, notesQuery.retry]);
  /* eslint-enable react-hooks/exhaustive-deps */
  useEffect(() => {
    if (!rereadFailed) return;
    const { onNotice: show, t: translate } = notice.current;
    show(translate('meeting-reload-failed'), { label: translate('meeting-retry'), run: retryLoad });
  }, [rereadFailed, retryLoad]);
  const [playingMs, setPlayingMs] = useState<number | null>(null);
  const [flashKey, setFlashKey] = useState<string | null>(null);
  const player = useRef<PlayerHandle>(null);
  const transcriptList = useRef<HTMLOListElement>(null);
  const flashTimer = useRef<number | undefined>(undefined);

  const mine = jobs.filter((job) => job.targetId === meetingId);
  // *Cancel* hands the focus to the *Try again* that takes its place (#200).
  const handoff = useFocusHandoff();
  // The curator's state is its job's: its column reads again when one starts or ends.
  const jobsKey = mine.map((job) => `${job.id}:${job.state}`).join(',');
  const knowledge = useSourceKnowledge(meetingId, jobsKey);

  // Why the audio is gone: the retention setting, named in the transcript header. A
  // setting, not knowledge: read once; without it the header says only that it is gone.
  const audioDeleted = meeting?.audioDeleted ?? false;
  const retention = useCoreQuery(
    () =>
      audioDeleted
        ? settingsApi.librarySettings().then((settings) => settings.audioRetention)
        : Promise.resolve(null),
    [audioDeleted],
    { kinds: READ_ONCE },
  ).data;

  useEffect(() => () => window.clearTimeout(flashTimer.current), []);

  const when = useDateFormats().dayMonthTime;

  const transcript = useMemo(() => (meeting ? lines(meeting, notes) : []), [meeting, notes]);
  const hasAudio = (meeting?.audio.length ?? 0) > 0;

  /** Moves the player and the transcript to a moment. */
  const jump = useCallback(
    (ms: number) => {
      player.current?.seek(ms);
      const line = lineAt(transcript, ms, ['segment', 'note']);
      if (!line) return;
      const element = transcriptList.current?.querySelector(`[data-key="${line.key}"]`);
      element?.scrollIntoView?.({ block: 'center', behavior: reduceMotion ? 'auto' : 'smooth' });
      setFlashKey(line.key);
      window.clearTimeout(flashTimer.current);
      flashTimer.current = window.setTimeout(() => setFlashKey(null), FLASH_MS);
    },
    [transcript, reduceMotion],
  );

  const seekOnly = useCallback((ms: number) => player.current?.seek(ms), []);
  const cite = useCallback(
    (citation: Citation) => {
      if (citation.atMs !== null) jump(citation.atMs);
    },
    [jump],
  );

  // A search hit opens the meeting at its moment, once the transcript is there.
  const started = useRef(false);
  useEffect(() => {
    if (started.current || startAtMs === undefined || transcript.length === 0) return;
    started.current = true;
    jump(startAtMs);
  }, [startAtMs, transcript, jump]);

  const saveMarkdown = useSaveMarkdown('meeting', onNotice);

  if (missing) {
    return (
      <div className="screen">
        <header className="screen-top">
          <h1 className="screen-title">{t('meeting-missing')}</h1>
        </header>
      </div>
    );
  }
  if (!meeting && anyFailed) {
    return (
      <div className="screen">
        <ReadFailed
          variant="screen"
          heading={1}
          title={t('meeting-load-failed-title')}
          body={t('meeting-load-failed-body')}
          onRetry={retryLoad}
        />
      </div>
    );
  }
  if (!meeting || !read) return <div className="screen" aria-busy />;

  // The work the status tile follows: the transcription, or a summary it waits for.
  const processing = mine.filter((job) => job.kind === 'transcribe' || job.kind === 'summarize');
  const running = processing.find((job) => job.state === 'running');
  const queued = processing.find((job) => job.state === 'queued');
  const activeTranscription = mine.find((job) => job.kind === 'transcribe' && isActive(job));
  const cancelledTranscription = mine.find(
    (job) => job.kind === 'transcribe' && job.state === 'cancelled',
  );
  const activeSummary = mine.find((job) => job.kind === 'summarize' && isActive(job));
  const cancelledSummary = mine.find(
    (job) => job.kind === 'summarize' && job.state === 'cancelled',
  );
  const failedTranscription = mine.find(
    (job) => job.kind === 'transcribe' && job.state === 'failed',
  );
  const failedSummary = mine.find((job) => job.kind === 'summarize' && job.state === 'failed');
  const summarizing = mine.some(
    (job) => job.kind === 'summarize' && (job.state === 'running' || job.state === 'queued'),
  );
  const current = running ?? queued;
  const date = when.format(meeting.occurredAt);
  const placeholder = t('meeting-untitled', { date });
  const shownTitle = meeting.title || placeholder;

  const failedAction = (error: unknown, what: string, message: string) => {
    console.error(what, error);
    onNotice(t(message));
  };

  const retry = (job: Job) => {
    retryJob(job.id).catch((error: unknown) =>
      failedAction(error, 'Cannot retry the job', 'meeting-retry-failed'),
    );
  };

  const transcribeAgain = () => {
    retranscribe(meetingId).catch((error: unknown) =>
      failedAction(error, 'Cannot transcribe again', 'meeting-retry-failed'),
    );
  };

  const regenerate = () => {
    regenerateSummary(meetingId).catch((error: unknown) =>
      failedAction(error, 'Cannot generate the summary', 'meeting-retry-failed'),
    );
  };

  const rename = async (title: string) => {
    try {
      const renamed = await setSourceTitle(meetingId, title);
      setEdited((current) => ({
        ...(current?.of === read ? current : {}),
        of: read,
        title: renamed.title,
      }));
    } catch (error) {
      failedAction(error, 'Cannot rename the meeting', 'meeting-rename-failed');
    }
  };

  const saveSummary = async (body: string, keyPoints: KeyPoint[]) => {
    try {
      const saved = await editSummary(meetingId, body, keyPoints);
      setEdited((current) => ({
        ...(current?.of === read ? current : {}),
        of: read,
        summary: saved,
      }));
    } catch (error) {
      failedAction(error, 'Cannot save the summary', 'meeting-summary-save-failed');
      throw error;
    }
  };

  const copySummary = (from: Summary) => {
    navigator.clipboard
      .writeText(summaryText(shownTitle, from))
      .then(() => onNotice(t('meeting-summary-copied')))
      .catch((error: unknown) =>
        failedAction(error, 'Cannot copy the summary', 'meeting-copy-failed'),
      );
  };

  // A failure the job can retry, or one the audio still on disk can recover from (the
  // core says which).
  const canTranscribeAgain = !failedTranscription && meeting.canRetranscribe;

  // A failed meeting tried again shows its transcription waiting or running at once,
  // before the job itself marks it `processing`.
  const shownStatus =
    meeting.status === 'failed' && activeTranscription ? 'processing' : meeting.status;

  // Why the transcription failed, and what fixes it: the model to download, or *Try
  // again* (#353).
  const failure = describeFailure(
    'transcription',
    meeting.errorCode,
    failedTranscription !== undefined || canTranscribeAgain,
  );

  const status = (() => {
    switch (shownStatus) {
      case 'recording':
        return (
          <div className="mt-status">
            <span className="mt-live" aria-hidden />
            <span className="mt-status-text">{t('meeting-recording')}</span>
            <Button
              className="btn"
              onPress={() => {
                showRecordingPanel().catch((error: unknown) => {
                  console.error('Cannot show the recording panel', error);
                });
              }}
            >
              {t('meeting-show-panel')}
            </Button>
          </div>
        );
      case 'processing': {
        const phase =
          current?.kind === 'summarize'
            ? t('meeting-summarizing')
            : current?.state === 'running'
              ? t('meeting-transcribing')
              : t('meeting-queued');
        const progress = current?.state === 'running' ? current.progress : null;
        return (
          <div className="mt-status">
            <span className="mt-status-text">{phase}</span>
            <span
              className="mt-bar"
              role="progressbar"
              aria-label={phase}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={progress === null ? undefined : Math.round(progress * 100)}
              data-indeterminate={progress === null || undefined}
            >
              <span
                className="mt-fill"
                style={{ width: `${Math.round((progress ?? 0.3) * 100)}%` }}
              />
            </span>
            {progress !== null && <span className="mt-pct">{Math.round(progress * 100)}%</span>}
            {current && canCancel(current) && (
              <JobAction
                jobId={current.id}
                action="cancel"
                description={phase}
                onPress={handoff.arm}
                onFailed={handoff.disarm}
              />
            )}
          </div>
        );
      }
      case 'failed':
        if (meeting.errorCode === 'transcription_cancelled') {
          // What was cancelled, that the audio is kept, and *Try again* where *Cancel* was.
          const again = cancelledTranscription ?? (canTranscribeAgain ? meeting : undefined);
          return (
            <div className="mt-status job-stopped" data-cancelled>
              <span className="job-stopped-text" role="status">
                <span className="job-stopped-title">{t('job-cancelled-transcribe')}</span>
                {hasAudio && !meeting.audioDeleted && (
                  <span className="job-stopped-note">{t('meeting-cancelled-audio-kept')}</span>
                )}
              </span>
              {again && (
                <JobAction
                  jobId={again.id}
                  action="retry"
                  run={cancelledTranscription ? undefined : () => retranscribe(meetingId)}
                  description={t('job-cancelled-transcribe')}
                  autoFocus={handoff.armed}
                  onFocused={handoff.disarm}
                />
              )}
            </div>
          );
        }
        return (
          <div className="mt-status" data-failed>
            <span className="mt-status-text fail-text">
              <span role="alert">{t(failure.message)}</span>
              <FailureCode code={meeting.errorCode} />
            </span>
            <FailureFixButton fix={failure.fix} />
            {failedTranscription && (
              <Button className="btn" onPress={() => retry(failedTranscription)}>
                {t('meeting-retry')}
              </Button>
            )}
            {canTranscribeAgain && (
              <Button className="btn" onPress={transcribeAgain}>
                {t('meeting-retry')}
              </Button>
            )}
          </div>
        );
      case 'ready':
        // A recording cut short by a crash, transcribed as far as it went (#380).
        return meeting.errorCode === 'recording_interrupted' ? (
          <div className="mt-status" data-cut-short>
            <span className="mt-status-text">{t('meeting-recording-cut-short')}</span>
          </div>
        ) : null;
    }
  })();

  const language = (() => {
    if (!meeting.language) return null;
    try {
      return new Intl.DisplayNames([locale], { type: 'language' }).of(meeting.language) ?? null;
    } catch {
      return null;
    }
  })();
  const metas = [
    date,
    meeting.durationMs === null
      ? null
      : t('meeting-minutes', { count: minutes(meeting.durationMs) }),
    language,
  ].filter(Boolean);

  const audioNote =
    meeting.audioDeleted && meeting.status !== 'recording'
      ? retention
        ? t('meeting-audio-deleted', { setting: t(`settings-retention-${retention}`) })
        : t('meeting-audio-deleted-plain')
      : null;

  const currentKey =
    hasAudio && playingMs !== null && playingMs > 0
      ? lineAt(transcript, playingMs, ['segment'])?.key
      : undefined;

  return (
    <motion.div className="screen mt" variants={list} initial="hide" animate="show">
      <motion.header className="screen-top screen-top-row" variants={rise}>
        <div className="mt-head">
          <MeetingTitle title={meeting.title} placeholder={placeholder} onRename={rename} />
          <div className="mt-metas">
            <span className="mt-chip">{t('source-kind-meeting')}</span>
            <span className="mt-meta">{metas.join(' · ')}</span>
            {knowledge.knowledge?.projects.map((project) => (
              <ProjectChip key={project.id} project={project} onOpen={onOpenProject} />
            ))}
          </div>
        </div>
        <div className="mt-acts">
          {summary && (
            <Button className="btn" onPress={() => copySummary(summary)}>
              {t('meeting-copy-summary')}
            </Button>
          )}
          <SourceMenu
            onSaveMarkdown={() => saveMarkdown(meeting.id)}
            blocked={meeting.trashBlocked}
            onTrash={() => onTrash({ id: meeting.id, kind: 'meeting', name: shownTitle })}
          />
        </div>
      </motion.header>
      <div className="mt-body mt-grid">
        <div className="mt-col">
          {status && (
            <motion.section className="mt-tile" variants={rise}>
              {status}
            </motion.section>
          )}
          {hasAudio && (
            <motion.section className="mt-tile" variants={rise}>
              <AudioPlayer
                ref={player}
                tracks={meeting.audio}
                durationMs={meeting.durationMs}
                onTime={setPlayingMs}
              />
            </motion.section>
          )}
          {(summary || meeting.status === 'ready' || cancelledSummary) && (
            <motion.section className="mt-tile" variants={rise} aria-labelledby="mt-summary">
              <SummaryTile
                summary={summary}
                failed={!!failedSummary}
                failedCode={failedSummary?.errorCode ?? null}
                waitingCode={activeSummary?.state === 'queued' ? activeSummary.errorCode : null}
                busy={summarizing}
                activeJobId={
                  activeSummary && canCancel(activeSummary) ? activeSummary.id : undefined
                }
                cancelledJobId={cancelledSummary?.id}
                handoff={handoff}
                onGenerate={() => (failedSummary ? retry(failedSummary) : regenerate())}
                onSave={saveSummary}
                onJump={jump}
              />
            </motion.section>
          )}
          <motion.section className="mt-tile" variants={rise} aria-labelledby="mt-transcript">
            <h2 className="mt-th" id="mt-transcript">
              <span>{t('meeting-transcript')}</span>
              {audioNote && <span className="mt-meta">{audioNote}</span>}
            </h2>
            {transcript.length === 0 ? (
              <p className="mt-none">{t('meeting-transcript-pending')}</p>
            ) : (
              <ol className="mt-lines" ref={transcriptList}>
                {transcript.map((line) => (
                  <TranscriptLine
                    key={line.key}
                    line={line}
                    current={line.key === currentKey}
                    flash={line.key === flashKey}
                    onSeek={hasAudio ? seekOnly : undefined}
                    meLabel={t('record-track-me')}
                    othersLabel={t('record-track-others')}
                    noteLabel={t('meeting-note')}
                  />
                ))}
              </ol>
            )}
          </motion.section>
        </div>
        <aside className="mt-col mt-aside" aria-label={t('source-curator-aside')}>
          {knowledge.failed ? (
            <ExtractedFailed onRetry={knowledge.retry} />
          ) : (
            <ExtractedTile knowledge={knowledge.knowledge} onCite={cite} onNotice={onNotice} />
          )}
          <LinksTile
            sourceId={meetingId}
            knowledge={knowledge.knowledge}
            projects={projects}
            onNotice={onNotice}
            onOpenProject={onOpenProject}
            onOpenPerson={onOpenPerson}
          />
        </aside>
      </div>
    </motion.div>
  );
}
