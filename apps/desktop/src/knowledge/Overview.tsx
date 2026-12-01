import { motion } from 'motion/react';
import { useMemo, useState } from 'react';
import {
  Button,
  Dialog,
  Heading,
  ListBox,
  ListBoxItem,
  Modal,
  ModalOverlay,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { SourceRow } from '../notes/api';
import { Hint } from '../ui/Hint';
import { SparkleIcon, XIcon } from '../ui/icons';
import {
  getPageVersion,
  listPageVersions,
  type OVERVIEW_SUBJECTS,
  type Overview as OverviewData,
  type OverviewSection,
  type OverviewStatus,
  type OverviewVersions,
  type PageVersion,
  type PageVersionRow,
} from './api';
import { Citations, type OpenCitation } from './Citations';
import { useDay } from './format';
import './history.css';
import { rise } from './Tile';
import { READ_ONCE, useCoreQuery } from './useCoreQuery';
import type { KnowledgeKind } from './useKnowledgeRevision';

interface OverviewProps {
  overview: OverviewData | null;
  status: OverviewStatus;
  /** The versions of a page with nothing left to say, so the earlier ones can be opened. */
  versions?: OverviewVersions | null;
  /** What the page is about: the empty state says what the overview will be written from. */
  subject: (typeof OVERVIEW_SUBJECTS)[number];
  /** The name of the project or person, for the version history. */
  name: string;
  /** The page's sources, oldest first: a citation shows its source's position. */
  sources: readonly SourceRow[];
  onOpenCitation: OpenCitation;
  /** Shown while there is no overview, such as the project's description. */
  fallback?: string;
}

/**
 * The overview the curator writes for a project or a person (#86): statements, each followed
 * by numbered citations that open the source at the minute or the passage. Below it, how it
 * was written and its versions; without one, why there is none yet.
 */
export function Overview({
  overview,
  status,
  versions,
  subject,
  name,
  sources,
  onOpenCitation,
  fallback,
}: OverviewProps) {
  const { t } = useI18n();
  const day = useDay();
  const [history, setHistory] = useState(false);

  if (!overview || overview.sentences.length === 0) {
    const earlier = status === 'empty' && versions ? versions : null;
    const reason =
      status === 'no_model'
        ? t('overview-no-model')
        : status === 'writing'
          ? t('overview-writing')
          : earlier
            ? t('overview-nothing-left')
            : t(`overview-empty-${subject}`);
    return (
      <motion.section className="pj-wiki" variants={rise} aria-label={t('project-overview')}>
        {fallback && <p className="pj-wiki-text">{fallback}</p>}
        <p className="pj-wiki-meta ov-why" data-status={status}>
          <SparkleIcon aria-hidden />
          <span>{reason}</span>
        </p>
        {earlier && (
          <p className="pj-wiki-meta ov-why-versions">
            <Button className="ov-link" onPress={() => setHistory(true)}>
              {t('overview-versions', { count: earlier.versions })}
            </Button>
          </p>
        )}
        {history && earlier && (
          <PageVersionsDialog
            pageId={earlier.pageId}
            currentId={earlier.versionId}
            name={name}
            onClose={() => setHistory(false)}
            onOpenCitation={(citation, source) => {
              setHistory(false);
              onOpenCitation(citation, source);
            }}
          />
        )}
      </motion.section>
    );
  }

  const cited = new Set(
    overview.sentences.flatMap((sentence) => sentence.citations.map((c) => c.sourceId)),
  ).size;
  return (
    <motion.section className="pj-wiki" variants={rise} aria-label={t('project-overview')}>
      <Statements sections={overview.sections} sources={sources} onOpen={onOpenCitation} />
      <p className="pj-wiki-meta">
        <SparkleIcon aria-hidden />
        <span>{t('project-overview-meta', { sources: cited, date: day(overview.writtenAt) })}</span>
        {overview.stale && (
          <>
            <Dot />
            <span>{t('overview-updating')}</span>
          </>
        )}
        <Dot />
        <Button className="ov-link" onPress={() => setHistory(true)}>
          {t('overview-versions', { count: overview.versions })}
        </Button>
        <Dot />
        <span>{t('project-overview-hint')}</span>
      </p>
      {history && (
        <PageVersionsDialog
          pageId={overview.pageId}
          currentId={overview.versionId}
          name={name}
          onClose={() => setHistory(false)}
          onOpenCitation={(citation, source) => {
            setHistory(false);
            onOpenCitation(citation, source);
          }}
        />
      )}
    </motion.section>
  );
}

function Dot() {
  return (
    <span className="pj-dot" aria-hidden>
      ·
    </span>
  );
}

/** A paragraph per section, each statement followed by its citations. */
function Statements({
  sections,
  sources,
  onOpen,
}: {
  sections: readonly OverviewSection[];
  sources: readonly SourceRow[];
  onOpen: OpenCitation;
}) {
  return (
    <>
      {sections.map((section) => (
        <p key={section.key} className="pj-wiki-text" data-section={section.key}>
          {section.sentences.map((sentence, index) => (
            <span key={index} className="pj-sent">
              {sentence.text}
              <Citations citations={sentence.citations} sources={sources} onOpen={onOpen} />{' '}
            </span>
          ))}
        </p>
      ))}
    </>
  );
}

type Rows = { state: 'loading' } | { state: 'ready'; rows: PageVersionRow[] } | { state: 'failed' };

/** The versions of a page are its own. */
const VERSIONS: readonly KnowledgeKind[] = ['pages'];

/** Date and time of a version: two can be written on the same day. */
function useMoment() {
  const { locale } = useI18n();
  return useMemo(
    () =>
      new Intl.DateTimeFormat(locale, {
        day: 'numeric',
        month: 'short',
        year: 'numeric',
        hour: '2-digit',
        minute: '2-digit',
      }),
    [locale],
  );
}

/**
 * The versions of an overview, in a drawer like the page's history: the newest first, and
 * the one picked as it was written, its statements with their citations numbered over the
 * sources that version cites.
 */
export function PageVersionsDialog({
  pageId,
  currentId,
  name,
  onClose,
  onOpenCitation,
}: {
  pageId: string;
  currentId: string;
  name: string;
  onClose: () => void;
  onOpenCitation: OpenCitation;
}) {
  const { t } = useI18n();
  const moment = useMoment();
  // The versions, read again when the curator writes a new one.
  const list = useCoreQuery(() => listPageVersions(pageId), [pageId], { kinds: VERSIONS });
  const rows: Rows =
    list.status === 'failed'
      ? { state: 'failed' }
      : list.data === undefined
        ? { state: 'loading' }
        : { state: 'ready', rows: list.data };
  // The version picked; else the current one, or the latest when the current isn't listed.
  const [picked, setSelected] = useState<string | null>(null);
  const fallback =
    list.data && !list.data.some((row) => row.id === currentId) ? list.data[0]?.id : undefined;
  const selected = picked ?? fallback ?? currentId;
  // A version, once written, does not change: it is read once.
  const read = useCoreQuery(() => getPageVersion(selected), [selected], { kinds: READ_ONCE });
  const version: PageVersion | null | 'failed' =
    read.status === 'failed' ? 'failed' : (read.data ?? null);

  const selectedRow = rows.state === 'ready' ? rows.rows.find((row) => row.id === selected) : null;
  const shown = version && version !== 'failed' && version.overview.versionId === selected;
  return (
    <ModalOverlay
      className="hd-overlay"
      isOpen
      isDismissable
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <Modal className="hd-modal">
        <Dialog className="hd-drawer" aria-label={t('overview-versions-title', { name })}>
          <header className="hd-head">
            <div className="hd-ht">
              <Heading slot="title" className="hd-title">
                {t('overview-versions-heading')}
              </Heading>
              <p className="hd-sub">{name}</p>
            </div>
            <Hint label={t('overview-versions-close')} placement="bottom">
              <Button
                className="icon-btn"
                aria-label={t('overview-versions-close')}
                onPress={onClose}
              >
                <XIcon aria-hidden />
              </Button>
            </Hint>
          </header>
          {rows.state === 'failed' ? (
            <p className="hd-empty" role="alert">
              {t('overview-versions-failed')}
            </p>
          ) : (
            <>
              <ListBox
                // Mounted again once the versions are read, so the keyboard lands on the current one.
                key={rows.state}
                autoFocus={rows.state === 'ready'}
                aria-label={t('overview-versions-list')}
                className="ov-list"
                selectionMode="single"
                selectionBehavior="replace"
                disallowEmptySelection
                selectedKeys={[selected]}
                onSelectionChange={(keys) => {
                  if (keys === 'all') return;
                  const [key] = [...keys];
                  if (typeof key === 'string') setSelected(key);
                }}
                items={rows.state === 'ready' ? rows.rows : []}
              >
                {(row) => (
                  <ListBoxItem
                    id={row.id}
                    className="ov-row"
                    textValue={t('overview-version', { number: row.number })}
                  >
                    <span className="ov-row-n">
                      {t('overview-version', { number: row.number })}
                      {row.id === currentId && (
                        <span className="ov-current">{t('overview-version-current')}</span>
                      )}
                    </span>
                    <span className="pj-meta">
                      {moment.format(row.writtenAt)} ·{' '}
                      {t('overview-version-statements', { count: row.sentences })}
                    </span>
                  </ListBoxItem>
                )}
              </ListBox>
              <div className="ov-read" aria-live="polite">
                {version === 'failed' ? (
                  <p className="hd-empty" role="alert">
                    {t('overview-versions-failed')}
                  </p>
                ) : shown ? (
                  <>
                    <p className="pj-wiki-meta">
                      <SparkleIcon aria-hidden />
                      <span>
                        {t('overview-version-written', {
                          model: version.overview.model,
                          date: moment.format(version.overview.writtenAt),
                        })}
                      </span>
                    </p>
                    {version.overview.sentences.length === 0 ? (
                      <p className="pj-none">
                        {selectedRow?.sentences === 0
                          ? t('overview-version-empty')
                          : t('overview-version-gone')}
                      </p>
                    ) : (
                      <Statements
                        sections={version.overview.sections}
                        sources={version.sources}
                        onOpen={onOpenCitation}
                      />
                    )}
                  </>
                ) : null}
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
