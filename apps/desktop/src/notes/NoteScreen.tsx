import { motion, type Variants } from 'motion/react';
import { useDeferredValue, useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { ToggleButton, ToggleButtonGroup, Toolbar, type Key } from 'react-aria-components';
import { useDateFormats } from '../i18n/dates';
import { useI18n } from '../i18n/I18nProvider';
import type { Job } from '../jobs/useJobs';
import type { Citation, Project } from '../knowledge/api';
import {
  ExtractedFailed,
  ExtractedTile,
  LinksTile,
  useSourceKnowledge,
} from '../knowledge/SourceKnowledge';
import { ProjectChip } from '../ui/ProjectChip';
import { READ_ONCE, useCoreQuery } from '../knowledge/useCoreQuery';
import { isMissingError } from '../meetings/errors';
import { ReadFailed } from '../ui/ReadFailed';
import { duration, ease } from '../motion';
import type { NotePassage } from '../shell/navigation';
import type { ShowNotice } from '../shell/Notice';
import { modShortcut } from '../shell/shortcuts';
import { Hint } from '../ui/Hint';
import { IconButton } from '../ui/IconButton';
import {
  CheckSquareIcon,
  CodeIcon,
  ColumnsIcon,
  EyeIcon,
  LinkIcon,
  ListBulletsIcon,
  ListNumbersIcon,
  NoteIcon,
  PencilSimpleLineIcon,
  QuotesIcon,
  SidebarSimpleIcon,
  TextBIcon,
  TextHIcon,
  TextItalicIcon,
  type Icon,
} from '../ui/icons';
import { createNote, getNote, saveNote, setNoteTitle } from './api';
import { Autosaver, type SaveStatus } from './autosave';
import { onQuitFlush } from './flush';
import { afterLeftScreens, trackLeftScreen } from './pending';
import { NoteEditor, type FormatAction, type NoteEditorHandle } from './NoteEditor';
import { NotePreview } from './NotePreview';
import { useCuratorColumn } from './useCuratorColumn';
import { SourceMenu } from '../trash/SourceMenu';
import type { TrashTarget } from '../trash/useTrash';
import { useSaveMarkdown } from '../export/useSaveMarkdown';

interface NoteScreenProps {
  /** The note to open; undefined for a new note, created when the first text is saved. */
  noteId: string | undefined;
  /** Navigation entry of this screen, to record the new note's id in it. */
  entry: number;
  onCreated: (entry: number, noteId: string) => void;
  /** Shows a short message: a link that can't be opened, a project linked (with Undo). */
  onNotice: ShowNotice;
  /** A passage to open at, from a citation: it is selected in the text. */
  passage?: NotePassage;
  /** The jobs, to read the curator's work again when one on this note starts or ends. */
  jobs?: readonly Job[];
  /** Every project, to link the note to one. */
  projects?: readonly Project[];
  onOpenProject?: (projectId: string) => void;
  onOpenPerson?: (personId: string) => void;
  /** Moves the note to the trash (the "…" menu), once it exists. */
  onTrash: (target: TrashTarget) => void;
}

const noop = () => undefined;

/** The curator's column fades in, its tiles one after the other. */
const column: Variants = {
  hide: { opacity: 0, x: 8 },
  show: {
    opacity: 1,
    x: 0,
    transition: {
      duration: duration.d3,
      ease: ease.out,
      staggerChildren: 0.045,
      delayChildren: 0.03,
    },
  },
};

/** The note as the screen opened it; `id` is undefined for a new note. */
interface Opened {
  id: string | undefined;
  title: string;
  body: string;
  occurredAt: number;
  /** The name the core gave the note when it was read (null for a new note). */
  name: string | null;
}

/** Write: the text alone; split: text and preview side by side; read: the preview alone. */
export type NoteMode = 'write' | 'split' | 'read';

const MODES: { id: NoteMode; label: string; icon: Icon }[] = [
  { id: 'write', label: 'note-mode-write', icon: PencilSimpleLineIcon },
  { id: 'split', label: 'note-mode-split', icon: ColumnsIcon },
  { id: 'read', label: 'note-mode-read', icon: EyeIcon },
];

const TOOLS: ({ action: FormatAction; label: string; icon: Icon; key?: string } | null)[] = [
  { action: 'heading', label: 'note-format-heading', icon: TextHIcon },
  { action: 'bold', label: 'note-format-bold', icon: TextBIcon, key: 'B' },
  { action: 'italic', label: 'note-format-italic', icon: TextItalicIcon, key: 'I' },
  null,
  { action: 'bullets', label: 'note-format-bullets', icon: ListBulletsIcon },
  { action: 'numbers', label: 'note-format-numbers', icon: ListNumbersIcon },
  { action: 'todo', label: 'note-format-todo', icon: CheckSquareIcon },
  null,
  { action: 'quote', label: 'note-format-quote', icon: QuotesIcon },
  { action: 'code', label: 'note-format-code', icon: CodeIcon },
  { action: 'link', label: 'note-format-link', icon: LinkIcon },
];

/** What the autosaver writes: the title and the text together, so one save creates the note. */
interface Draft {
  title: string;
  body: string;
}

const encode = (draft: Draft) => JSON.stringify([draft.title, draft.body]);
const decode = (text: string): Draft => {
  const [title, body] = JSON.parse(text) as [string, string];
  return { title, body };
};

/** Line ends as the editor has them: CodeMirror turns `\r\n` and a lone `\r` into `\n`. */
const editorLines = (text: string) => text.replace(/\r\n?/g, '\n');

/**
 * Where a quoted passage is in the text, as the editor addresses it: where the quote is
 * found, else the stretch it was quoted from when that is still inside the text.
 */
export function findPassage(
  body: string,
  passage: NotePassage,
): { from: number; to: number } | undefined {
  const quote = editorLines(passage.quote).trim();
  const found = quote ? editorLines(body).indexOf(quote) : -1;
  if (found >= 0) return { from: found, to: found + quote.length };
  const { start, end } = passage;
  if (start !== null && end !== null && start >= 0 && end > start) {
    // The core counts Unicode scalars of the text as stored, `\r` included (an imported
    // note keeps its line ends). CodeMirror addresses UTF-16 code units, with one `\n`
    // for each line end.
    const scalars = Array.from(body);
    if (end <= scalars.length) {
      const at = (offset: number) => editorLines(scalars.slice(0, offset).join('')).length;
      return { from: at(start), to: at(end) };
    }
  }
  return undefined;
}

/** Words of a text, in any script; Markdown marks don't count. */
function countWords(text: string): number {
  return text.match(/[\p{L}\p{N}]+(?:['’][\p{L}\p{N}]+)*/gu)?.length ?? 0;
}

/**
 * The Note screen (flow F3): a title and a Markdown document that save on their own, shown
 * as text, as text beside its preview, or as the preview alone. Edits are written after a
 * short pause in the typing, and at once when the editor loses focus, the window is
 * hidden, the screen is left or the app quits.
 */
export default function NoteScreen({
  noteId,
  entry,
  onCreated,
  onNotice,
  passage,
  jobs = [],
  projects = [],

  onOpenProject = noop,
  onOpenPerson = noop,
  onTrash,
}: NoteScreenProps) {
  const { t } = useI18n();
  const formats = useDateFormats();
  // What this screen opened with; a new note gets its id later without reloading.
  const [opened] = useState({ noteId, entry });
  const [status, setStatus] = useState<SaveStatus>('idle');
  const [savedAt, setSavedAt] = useState<number | null>(null);
  const [title, setTitle] = useState('');
  const [body, setBody] = useState('');
  // A new note opens ready to type; an existing one opens as it reads, or on the text at
  // the passage a citation points to.
  const [mode, setMode] = useState<NoteMode>(
    noteId === undefined || passage !== undefined ? 'write' : 'read',
  );
  const preview = useDeferredValue(body);
  const editor = useRef<NoteEditorHandle>(null);
  const saver = useRef<Autosaver | null>(null);
  const draft = useRef<Draft>({ title: '', body: '' });
  const latest = useRef({ entry, onCreated });
  useEffect(() => {
    latest.current = { entry, onCreated };
  });
  // The note's id once it exists: a new note gets one with its first save.
  const [sourceId, setSourceId] = useState<string | undefined>(noteId);
  // After a save, what to do about the curator's column (see below).
  const afterSave = useRef<() => void>(noop);
  const [asideOpen, setAsideOpen] = useCuratorColumn();

  // Reads the note once the writes of screens left earlier are done: coming Back to a new
  // note whose creation was still running opens that note instead of creating another.
  // Read once: from then on the title field and the editor hold the text, and no change
  // of the knowledge reads it again over what is being typed.
  const read = useCoreQuery(
    () =>
      afterLeftScreens(opened.entry).then(async (createdId): Promise<Opened> => {
        const id = opened.noteId ?? createdId;
        if (id === undefined)
          return { id, title: '', body: '', occurredAt: Date.now(), name: null };
        const note = await getNote(id);
        return {
          id,
          title: note.title,
          body: note.body,
          occurredAt: note.occurredAt,
          name: note.name,
        };
      }),
    [opened],
    { kinds: READ_ONCE },
  );
  const loaded = read.data;
  const [shown, setShown] = useState<Opened>();
  if (loaded !== undefined && shown !== loaded) {
    setShown(loaded);
    setSourceId(loaded.id);
    setTitle(loaded.title);
    setBody(loaded.body);
    // Nothing to read yet: open ready to write.
    if (!loaded.body.trim()) setMode('write');
  }

  // One autosaver for the life of the screen; leaving the screen writes what is pending.
  const ready = loaded !== undefined;
  const readyId = loaded?.id;
  useEffect(() => {
    if (!loaded) return;
    draft.current = { title: loaded.title, body: loaded.body };
    let id = readyId;
    // What the core holds, to write only what changed.
    let stored: Draft = { ...draft.current };
    const autosaver = new Autosaver(
      async (text) => {
        const next = decode(text);
        if (id === undefined) {
          const note = await createNote(next.title, next.body);
          id = note.id;
          stored = next;
          setSourceId(note.id);
          latest.current.onCreated(opened.entry, note.id);
          return;
        }
        if (next.body !== stored.body) {
          await saveNote(id, next.body);
          stored = { ...stored, body: next.body };
        }
        if (next.title !== stored.title) {
          await setNoteTitle(id, next.title);
          stored = { ...stored, title: next.title };
        }
      },
      (next) => {
        setStatus(next);
        if (next === 'saved') {
          setSavedAt(Date.now());
          afterSave.current();
        }
      },
    );
    saver.current = autosaver;
    const flush = () => autosaver.flush();
    const onHidden = () => {
      if (document.visibilityState === 'hidden') void flush();
    };
    const removeQuitFlush = onQuitFlush(flush);
    document.addEventListener('visibilitychange', onHidden);
    window.addEventListener('pagehide', flush);
    return () => {
      document.removeEventListener('visibilitychange', onHidden);
      window.removeEventListener('pagehide', flush);
      saver.current = null;
      const first = flush();
      // A screen opened later from the same entry waits for this attempt (not the retries).
      trackLeftScreen(
        opened.entry,
        first.then(() => id),
      );
      // A failed save stays registered for the quit, and keeps retrying, until it lands.
      void first.then(async (saved) => {
        if (!saved) await autosaver.whenClean();
        removeQuitFlush();
      });
    };
  }, [loaded, readyId, opened]);

  // What the curator made of the note, read again when what it shows changes and when a
  // job on it starts or ends.
  const jobsKey = jobs
    .filter((job) => job.targetId === sourceId)
    .map((job) => `${job.id}:${job.state}`)
    .join(',');
  const knowledge = useSourceKnowledge(sourceId, jobsKey);
  // A save after the curator read the note makes its work belong to an earlier version:
  // the column is read again once, then no more after each autosave (FE-19).
  const readAgain = knowledge.retry;
  const curatorDone = knowledge.knowledge?.curator === 'done';
  useEffect(() => {
    afterSave.current = curatorDone ? readAgain : noop;
  }, [curatorDone, readAgain]);

  /** Opens a quote of this note: its stretch selected in the editor, and in view. */
  const cite = (citation: Citation) => {
    const range = findPassage(draft.current.body, {
      quote: citation.quote,
      start: citation.charStart,
      end: citation.charEnd,
    });
    if (!range) {
      onNotice(t('note-passage-gone'));
      return;
    }
    if (mode === 'read') setMode('write');
    // After the editor pane is shown again.
    requestAnimationFrame(() => editor.current?.select(range));
  };

  const change = (next: Partial<Draft>) => {
    draft.current = { ...draft.current, ...next };
    saver.current?.change(encode(draft.current));
  };

  const created = loaded ? formats.longDateTime.format(loaded.occurredAt) : '';
  const words = useMemo(() => countWords(preview), [preview]);
  const showAside =
    asideOpen && sourceId !== undefined && (knowledge.knowledge !== null || knowledge.failed);
  const statusText =
    status === 'saved' && savedAt !== null
      ? t('note-status-saved-at', {
          time: formats.time.format(savedAt),
        })
      : t(STATUS_MESSAGE[status]);
  // What was typed is saved first, so the file holds it.
  const saveNoteMarkdown = useSaveMarkdown('note', onNotice);
  const saveMarkdown = (id: string) => {
    void (saver.current?.flush() ?? Promise.resolve(true)).finally(() => saveNoteMarkdown(id));
  };

  if (read.status === 'failed') {
    return (
      <div className="screen">
        <ReadFailed
          variant="screen"
          heading={1}
          icon={<NoteIcon />}
          title={t('note-load-failed-title')}
          body={
            isMissingError(read.error) ? t('note-load-failed-body') : t('note-load-failed-error')
          }
          onRetry={read.retry}
        />
      </div>
    );
  }

  const onTitleKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key !== 'Enter' || event.nativeEvent.isComposing) return;
    event.preventDefault();
    if (mode === 'read') setMode('write');
    // After the editor pane is shown again.
    requestAnimationFrame(() => editor.current?.focus());
  };

  return (
    <motion.div
      className="screen note-screen"
      initial={{ opacity: 0, y: 10 }}
      animate={{ opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } }}
    >
      <header className="note-head">
        <h1 className="visually-hidden">{t('note-title')}</h1>
        <input
          className="note-title"
          value={title}
          placeholder={t('note-title-placeholder')}
          aria-label={t('note-title-label')}
          maxLength={200}
          spellCheck
          disabled={!ready}
          onChange={(event) => {
            setTitle(event.target.value);
            change({ title: event.target.value });
          }}
          onBlur={() => void saver.current?.flush()}
          onKeyDown={onTitleKey}
        />
        {/* Visible state only: announcing every save would interrupt VoiceOver while typing.
            A failure is announced, below. */}
        <span className="note-status" data-status={status}>
          {statusText}
        </span>
        {noteId !== undefined && (
          <SourceMenu
            onSaveMarkdown={() => saveMarkdown(noteId)}
            onTrash={() =>
              onTrash({ id: noteId, kind: 'note', shownName: title.trim() || loaded?.name })
            }
          />
        )}
      </header>
      {(knowledge.knowledge?.projects.length ?? 0) > 0 && (
        <div className="mt-metas note-metas">
          {knowledge.knowledge?.projects.map((project) => (
            <ProjectChip key={project.id} project={project} onOpen={onOpenProject} />
          ))}
        </div>
      )}
      <div className="visually-hidden" role="alert">
        {status === 'error' ? t('note-status-error') : ''}
      </div>

      <div className="note-bar">
        <Toolbar
          className="note-tools"
          aria-label={t('note-format-label')}
          data-hidden={mode === 'read' || undefined}
        >
          {TOOLS.map((tool, index) =>
            tool === null ? (
              <span key={`sep-${index}`} className="note-tools-sep" aria-hidden />
            ) : (
              <Hint
                key={tool.action}
                label={t(tool.label)}
                shortcut={tool.key && modShortcut(tool.key)}
                placement="bottom"
              >
                <IconButton
                  icon={tool.icon}
                  label={t(tool.label)}
                  isDisabled={!ready || mode === 'read'}
                  onPress={() => editor.current?.format(tool.action)}
                />
              </Hint>
            ),
          )}
        </Toolbar>
        <ToggleButtonGroup
          className="note-modes"
          aria-label={t('note-mode-label')}
          selectionMode="single"
          disallowEmptySelection
          selectedKeys={[mode]}
          onSelectionChange={(keys: Set<Key>) => {
            const [next] = [...keys];
            if (next !== undefined) setMode(next as NoteMode);
          }}
        >
          {MODES.map((item) => (
            <ToggleButton key={item.id} id={item.id} className="note-mode">
              <item.icon aria-hidden />
              {t(item.label)}
            </ToggleButton>
          ))}
        </ToggleButtonGroup>
        {sourceId !== undefined && (
          <Hint
            label={asideOpen ? t('note-curator-hide') : t('note-curator-show')}
            placement="bottom"
          >
            <ToggleButton
              className="icon-btn note-aside-toggle"
              aria-label={t('source-curator-aside')}
              isSelected={asideOpen}
              onChange={setAsideOpen}
            >
              <SidebarSimpleIcon aria-hidden />
            </ToggleButton>
          </Hint>
        )}
      </div>

      <div className="note-work" data-aside={showAside || undefined}>
        <div className="note-panes" data-mode={mode}>
          {/* The editor stays mounted in every mode, so undo and the caret survive a switch. */}
          <div className="note-pane note-pane-edit" hidden={mode === 'read'}>
            {loaded && (
              <NoteEditor
                ref={editor}
                initialText={loaded.body}
                label={t('note-editor-label')}
                placeholder={t('note-placeholder')}
                autoFocus={opened.noteId === undefined}
                selection={passage ? findPassage(loaded.body, passage) : undefined}
                onChange={(text) => {
                  setBody(text);
                  change({ body: text });
                }}
                onBlur={() => void saver.current?.flush()}
              />
            )}
          </div>
          {mode !== 'write' && (
            <div
              className="note-pane note-pane-preview"
              onDoubleClick={() => {
                if (mode === 'read') setMode('write');
              }}
            >
              <NotePreview
                text={preview}
                empty={t('note-preview-empty')}
                onLinkFailed={() => onNotice(t('note-link-failed'))}
              />
            </div>
          )}
        </div>
        {showAside && sourceId !== undefined && (
          <motion.aside
            className="note-aside"
            aria-label={t('source-curator-aside')}
            variants={column}
            initial="hide"
            animate="show"
          >
            {knowledge.failed ? (
              <ExtractedFailed onRetry={knowledge.retry} />
            ) : (
              <ExtractedTile
                knowledge={knowledge.knowledge}
                onCite={cite}
                onNotice={onNotice}
                kind="note"
              />
            )}
            <LinksTile
              sourceId={sourceId}
              knowledge={knowledge.knowledge}
              projects={projects}
              onNotice={onNotice}
              onOpenProject={onOpenProject}
              onOpenPerson={onOpenPerson}
            />
          </motion.aside>
        )}
      </div>

      <footer className="note-foot">
        <span>{created}</span>
        <span>
          {words > 0
            ? t('note-stats', { count: words, minutes: Math.max(1, Math.round(words / 200)) })
            : t('note-stats-empty')}
        </span>
      </footer>
    </motion.div>
  );
}

const STATUS_MESSAGE: Record<SaveStatus, string> = {
  idle: 'note-status-idle',
  pending: 'note-status-saving',
  saving: 'note-status-saving',
  saved: 'note-status-saved',
  error: 'note-status-error',
};
