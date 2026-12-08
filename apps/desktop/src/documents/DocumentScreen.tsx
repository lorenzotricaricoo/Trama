import { motion, type Variants } from 'motion/react';
import { useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import { Button, ToggleButton } from 'react-aria-components';
import type { Translate } from '../i18n/catalogs';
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
import { READ_ONCE, useCoreQuery } from '../knowledge/useCoreQuery';
import { isMissingError } from '../meetings/errors';
import { setNoteTitle } from '../notes/api';
import { useCuratorColumn } from '../notes/useCuratorColumn';
import { errorCode } from '../recording/errors';
import type { NotePassage } from '../shell/navigation';
import type { ShowNotice } from '../shell/Notice';
import { SourceMenu } from '../trash/SourceMenu';
import type { TrashTarget } from '../trash/useTrash';
import { duration, ease } from '../motion';
import { Hint } from '../ui/Hint';
import { ArrowSquareOutIcon, FileTextIcon, SidebarSimpleIcon } from '../ui/icons';
import { ProjectChip } from '../ui/ProjectChip';
import { ReadFailed } from '../ui/ReadFailed';
import { getDocument, openDocumentOriginal, type Document } from './api';
import './document.css';

interface DocumentScreenProps {
  documentId: string;
  /** A passage to open at, from a citation: it is marked in the text, and in view. */
  passage?: NotePassage;
  /** Shows a short message: the original that can't be opened, a title not saved. */
  onNotice: ShowNotice;
  /** The jobs, to read the curator's work again when one on this document starts or ends. */
  jobs?: readonly Job[];
  /** Every project, to link the document to one. */
  projects?: readonly Project[];
  onOpenProject?: (projectId: string) => void;
  onOpenPerson?: (personId: string) => void;
  /** Moves the document to the trash (the "…" menu). */
  onTrash: (target: TrashTarget) => void;
}

const noop = () => undefined;

/** The curator's column fades in, its tiles one after the other (as a note's). */
const column: Variants = {
  hide: { opacity: 0, x: 8 },
  show: {
    opacity: 1,
    x: 0,
    transition: { duration: duration.d3, ease: ease.out, staggerChildren: 0.045 },
  },
};

/**
 * Where a quoted passage is in the text, in UTF-16 code units: where the quote is found,
 * else the stretch it was quoted from. The core counts Unicode scalars.
 */
export function passageRange(
  text: string,
  passage: NotePassage,
): { from: number; to: number } | undefined {
  const quote = passage.quote.trim();
  const found = quote ? text.indexOf(quote) : -1;
  if (found >= 0) return { from: found, to: found + quote.length };
  const { start, end } = passage;
  if (start !== null && end !== null && start >= 0 && end > start) {
    const scalars = Array.from(text);
    if (end <= scalars.length) {
      const at = (offset: number) => scalars.slice(0, offset).join('').length;
      return { from: at(start), to: at(end) };
    }
  }
  return undefined;
}

/** The size of a file as people read it: kilobytes below a megabyte, else megabytes. */
function fileSize(t: Translate, bytes: number) {
  return bytes < 1024 * 1024
    ? t('document-size-kb', { size: Math.max(1, Math.round(bytes / 1024)) })
    : t('document-size-mb', { size: Math.round((bytes / (1024 * 1024)) * 10) / 10 });
}

/**
 * The page of a document (#433): the text read from a file someone else wrote, which is
 * not edited, the facts of the file and the copy Trama keeps of it, opened with the
 * system's application. Its title is renamed as a note's; the curator's column is a note's.
 */
export default function DocumentScreen({
  documentId,
  passage,
  onNotice,
  jobs = [],
  projects = [],
  onOpenProject = noop,
  onOpenPerson = noop,
  onTrash,
}: DocumentScreenProps) {
  const { t } = useI18n();
  const formats = useDateFormats();
  const read = useCoreQuery(() => getDocument(documentId), [documentId], { kinds: READ_ONCE });
  const loaded = read.data;
  const [shown, setShown] = useState<Document>();
  const [title, setTitle] = useState('');
  const [savedTitle, setSavedTitle] = useState('');
  // The stretch of text marked: the passage a citation opened, or a quote of the column.
  const [marked, setMarked] = useState<{ from: number; to: number }>();
  if (loaded !== undefined && shown !== loaded) {
    setShown(loaded);
    setTitle(loaded.title);
    setSavedTitle(loaded.title);
    setMarked(passage ? passageRange(loaded.body, passage) : undefined);
  }
  const mark = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    mark.current?.scrollIntoView?.({ block: 'center' });
  }, [marked]);

  const jobsKey = jobs
    .filter((job) => job.targetId === documentId)
    .map((job) => `${job.id}:${job.state}`)
    .join(',');
  const knowledge = useSourceKnowledge(documentId, jobsKey);
  const [asideOpen, setAsideOpen] = useCuratorColumn();

  if (read.status === 'failed') {
    return (
      <div className="screen">
        <ReadFailed
          variant="screen"
          heading={1}
          icon={<FileTextIcon />}
          title={t('document-load-failed-title')}
          body={
            isMissingError(read.error)
              ? t('document-load-failed-body')
              : t('document-load-failed-error')
          }
          onRetry={read.retry}
        />
      </div>
    );
  }

  const saveTitle = () => {
    if (title === savedTitle) return;
    const typed = title;
    setNoteTitle(documentId, typed)
      .then((kept) => {
        setSavedTitle(kept);
        // An empty title goes back to the name the core gives it.
        if (!typed.trim()) setTitle(kept);
      })
      .catch((error: unknown) => {
        console.error('Cannot rename the document', error);
        onNotice(t('document-title-failed', { code: errorCode(error) }));
      });
  };
  const onTitleKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key !== 'Enter' || event.nativeEvent.isComposing) return;
    event.preventDefault();
    saveTitle();
  };

  const openOriginal = () => {
    openDocumentOriginal(documentId).catch((error: unknown) => {
      console.error('Cannot open the original of the document', error);
      onNotice(t('document-original-failed'));
    });
  };

  /** Opens a quote of the column: its stretch marked in the text, and in view. */
  const cite = (citation: Citation) => {
    const range =
      loaded &&
      passageRange(loaded.body, {
        quote: citation.quote,
        start: citation.charStart,
        end: citation.charEnd,
      });
    if (!range) {
      onNotice(t('document-passage-gone'));
      return;
    }
    setMarked(range);
  };

  const body = loaded?.body ?? '';
  const showAside = asideOpen && (knowledge.knowledge !== null || knowledge.failed);
  const facts = loaded && [
    t('document-format', { format: loaded.format }),
    loaded.fileName,
    fileSize(t, loaded.fileBytes),
    loaded.pageCount !== null ? t('document-pages', { count: loaded.pageCount }) : null,
  ];

  return (
    <motion.div
      className="screen note-screen doc-screen"
      initial={{ opacity: 0, y: 10 }}
      animate={{ opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } }}
    >
      <header className="note-head">
        <h1 className="visually-hidden">{t('document-title')}</h1>
        <input
          className="note-title"
          value={title}
          placeholder={loaded?.name ?? t('note-title-placeholder')}
          aria-label={t('document-title-label')}
          maxLength={200}
          spellCheck
          disabled={!loaded}
          onChange={(event) => setTitle(event.target.value)}
          onBlur={saveTitle}
          onKeyDown={onTitleKey}
        />
        <SourceMenu
          onTrash={() =>
            onTrash({
              id: documentId,
              kind: 'document',
              name: title.trim() || loaded?.name || loaded?.fileName,
            })
          }
        />
      </header>
      {loaded && (
        <div className="doc-facts">
          <FileTextIcon aria-hidden />
          <span className="doc-facts-list">
            {facts?.filter((fact) => fact !== null).join(' · ')}
          </span>
          {loaded.hasOriginal && (
            <Button className="btn doc-open" onPress={openOriginal}>
              <ArrowSquareOutIcon aria-hidden />
              {t('document-open-original')}
            </Button>
          )}
        </div>
      )}
      {(knowledge.knowledge?.projects.length ?? 0) > 0 && (
        <div className="mt-metas note-metas">
          {knowledge.knowledge?.projects.map((project) => (
            <ProjectChip key={project.id} project={project} onOpen={onOpenProject} />
          ))}
        </div>
      )}

      <div className="note-bar doc-bar">
        <span className="doc-read-only">{t('document-read-only')}</span>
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
      </div>

      <div className="note-work" data-aside={showAside || undefined}>
        <div className="note-panes" data-mode="read">
          <div className="note-pane note-pane-preview">
            <div className="doc-text" aria-label={t('document-text-label')} role="document">
              {marked ? (
                <>
                  {body.slice(0, marked.from)}
                  <mark ref={mark} className="doc-mark">
                    {body.slice(marked.from, marked.to)}
                  </mark>
                  {body.slice(marked.to)}
                </>
              ) : (
                body
              )}
            </div>
          </div>
        </div>
        {showAside && (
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
              <ExtractedTile knowledge={knowledge.knowledge} onCite={cite} onNotice={onNotice} />
            )}
            <LinksTile
              sourceId={documentId}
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
        <span>{loaded ? formats.longDateTime.format(loaded.occurredAt) : ''}</span>
        <span>
          {loaded ? t('document-imported', { date: formats.date.format(loaded.importedAt) }) : ''}
        </span>
      </footer>
    </motion.div>
  );
}
