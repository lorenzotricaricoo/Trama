import { motion, type Variants } from 'motion/react';
import { useState, type FormEvent, type KeyboardEvent } from 'react';
import {
  Button,
  ListBox,
  ListBoxItem,
  Popover,
  Select,
  SelectValue,
  TextArea,
  TextField,
  type Key,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { formatClock, useDay } from '../i18n/dates';
import { Citations, type OpenCitation } from '../knowledge/Citations';
import type { ProjectRow } from '../knowledge/api';
import { citationPage } from '../knowledge/format';
import { rise } from '../knowledge/Tile';
import { useCoreQuery } from '../knowledge/useCoreQuery';
import { sourceCounts, type SourceRow } from '../notes/api';
import { useSourceFormat } from '../screens/sources';
import { api as settingsApi } from '../settings/api';
import { useErrorText } from '../settings/ui';
import { useOpenSettings } from '../shell/navigation';
import { ConfirmDialog } from '../ui/Dialog';
import { EmptyState } from '../ui/EmptyState';
import { IconButton } from '../ui/IconButton';
import { ReadFailed } from '../ui/ReadFailed';
import {
  ArrowUpIcon,
  CaretDownIcon,
  ChatCircleIcon,
  InfoIcon,
  PlusIcon,
  TrashIcon,
  WarningIcon,
} from '../ui/icons';
import {
  ask,
  cancel,
  getConversation,
  listConversations,
  newQuestion,
  openConversation,
  removeConversation,
  setScope,
  useAsk,
  type ConversationRow,
  type TurnView,
} from './api';
import '../knowledge/knowledge-projects.css';
import './ask.css';

const list: Variants = { hide: {}, show: { transition: { staggerChildren: 0.04 } } };

/** The scope "every source" in the picker, which has no project id. */
const EVERYTHING = 'everything';

/** The name of a source's kind in the sources of an answer. */
const KIND_LABEL = {
  meeting: 'ask-kind-meeting',
  note: 'ask-kind-note',
  document: 'ask-kind-document',
} as const;

/** What stops a question before it is asked: no sources, no provider, no model. */
type Blocker = 'empty' | 'no_provider' | 'no_model' | null;

async function readBlocker(): Promise<Blocker> {
  const [counts, providers, tasks] = await Promise.all([
    sourceCounts(),
    settingsApi.listProviders(),
    settingsApi.taskModels(),
  ]);
  if (counts.meetings + counts.notes + counts.documents === 0) return 'empty';
  if (providers.length === 0) return 'no_provider';
  if (!tasks.some((task) => task.task === 'answers')) return 'no_model';
  return null;
}

/**
 * *Ask* (#432): a question about the user's meetings, notes and documents, answered in short
 * sentences, each followed by the numbered chips of the sources it was said in (as on a
 * project page); the sources under it, with the passage used; a follow-up in the same
 * conversation; the kept conversations on the right.
 */
export default function AskScreen({
  projects,
  onOpenCitation,
}: {
  /** The projects a new conversation can be about. */
  projects: readonly ProjectRow[];
  onOpenCitation: OpenCitation;
}) {
  const { t } = useI18n();
  const state = useAsk();
  const openSettings = useOpenSettings();
  const [deleting, setDeleting] = useState<string | null>(null);
  const [deleteFailed, setDeleteFailed] = useState(false);
  const blocker = useCoreQuery(readBlocker, []);
  const conversations = useCoreQuery(listConversations, [state.revision]);
  const open = state.open;
  const conversation = useCoreQuery(
    () => (open === null ? Promise.resolve(null) : getConversation(open)),
    [open, state.revision],
  );
  const view = open === null ? null : conversation.data;

  const header = (
    <motion.header className="screen-top screen-top-row" variants={rise}>
      <div>
        <h1 className="screen-title">{t('ask-title')}</h1>
        <p className="screen-desc">{t('ask-desc')}</p>
      </div>
      {open !== null && (
        <Button className="btn" onPress={newQuestion}>
          <PlusIcon aria-hidden />
          {t('ask-new')}
        </Button>
      )}
    </motion.header>
  );

  const blocked = blocker.data ?? null;
  if (blocked !== null && open === null && (conversations.data?.length ?? 0) === 0) {
    return (
      <motion.div className="screen" variants={list} initial="hide" animate="show">
        {header}
        <EmptyState
          icon={<ChatCircleIcon />}
          title={t(`ask-blocked-${blocked.replace('_', '-')}-title`)}
          body={t(`ask-blocked-${blocked.replace('_', '-')}-body`)}
          variants={rise}
        >
          {blocked !== 'empty' && openSettings && (
            <Button className="btn" onPress={() => openSettings('providers')}>
              {t('ask-open-settings')}
            </Button>
          )}
        </EmptyState>
      </motion.div>
    );
  }

  const confirmDelete = () => {
    const id = deleting;
    setDeleting(null);
    if (id === null) return;
    removeConversation(id).catch((error: unknown) => {
      console.error('Cannot delete the conversation', error);
      setDeleteFailed(true);
    });
  };

  const pending = state.pending?.conversationId === open ? state.pending : null;
  const failed = state.failed?.conversationId === open ? state.failed : null;

  return (
    <motion.div className="screen" variants={list} initial="hide" animate="show">
      {header}
      <div className="ask">
        <motion.div className="ask-main" variants={rise}>
          <div className="ask-thread" aria-live="polite">
            {open !== null && conversation.status === 'failed' && (
              <ReadFailed
                variant="line"
                title={t('ask-read-failed')}
                onRetry={conversation.retry}
              />
            )}
            {view?.turns.map((turn) => (
              <Turn key={turn.id} turn={turn} onOpenCitation={onOpenCitation} />
            ))}
            {open === null && !pending && !failed && <p className="ask-hint">{t('ask-hint')}</p>}
            {pending && (
              <>
                <div className="ask-q">{pending.question}</div>
                <div className="ask-wait" role="status">
                  <span className="ask-spin" aria-hidden />
                  {t('ask-waiting')}
                  <Button className="btn" onPress={cancel}>
                    {t('ask-cancel')}
                  </Button>
                </div>
              </>
            )}
            {failed && <Failed failed={failed} />}
          </div>
          <Field
            key={open ?? 'new'}
            projects={projects}
            conversationScope={view ? (view.scopeName ?? t('ask-scope-everything')) : null}
            scope={state.scope}
            busy={state.pending !== null}
            followUp={open !== null}
            blocked={blocked}
            initial={failed?.question ?? ''}
          />
        </motion.div>
        <motion.aside className="ask-rail" variants={rise} aria-labelledby="ask-rail-h">
          <h2 className="ask-rail-h" id="ask-rail-h">
            {t('ask-conversations')}
          </h2>
          {conversations.status === 'failed' && (
            <ReadFailed variant="line" title={t('ask-list-failed')} onRetry={conversations.retry} />
          )}
          {conversations.data?.length === 0 && (
            <p className="ask-rail-empty">{t('ask-conversations-none')}</p>
          )}
          {conversations.data?.map((row) => (
            <ConversationLink
              key={row.id}
              row={row}
              current={row.id === open}
              onDelete={() => setDeleting(row.id)}
            />
          ))}
          {deleteFailed && (
            <p className="ask-error" role="alert">
              <WarningIcon aria-hidden />
              {t('ask-delete-failed')}
            </p>
          )}
        </motion.aside>
      </div>
      <ConfirmDialog
        isOpen={deleting !== null}
        title={t('ask-delete-title')}
        body={<p>{t('ask-delete-body')}</p>}
        confirm={t('ask-delete-confirm')}
        destructive
        onConfirm={confirmDelete}
        onCancel={() => setDeleting(null)}
      />
    </motion.div>
  );
}

function ConversationLink({
  row,
  current,
  onDelete,
}: {
  row: ConversationRow;
  current: boolean;
  onDelete: () => void;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const scope = row.scopeName ?? t('ask-scope-everything');
  return (
    <div className="ask-conv" aria-current={current || undefined}>
      <Button className="ask-conv-open" onPress={() => openConversation(row.id)}>
        <span className="ask-conv-t">{row.title}</span>
        <span className="ask-conv-m">
          {t('ask-conversation-meta', {
            date: format.when(row.updatedAt),
            scope,
            count: row.questions,
          })}
        </span>
      </Button>
      <IconButton
        icon={TrashIcon}
        className="ask-conv-del"
        label={t('ask-delete', { title: row.title })}
        onPress={onDelete}
      />
    </div>
  );
}

/** A question and its answer, with what the answer could not say. */
function Turn({ turn, onOpenCitation }: { turn: TurnView; onOpenCitation: OpenCitation }) {
  const { t } = useI18n();
  const note = turnNote(turn);
  return (
    <>
      <div className="ask-q">{turn.question}</div>
      <div className="ask-a">
        {turn.sentences.map((sentence, index) => (
          <p key={index}>
            {sentence.text}
            <Citations
              citations={sentence.citations}
              sources={turn.sources}
              onOpen={onOpenCitation}
            />
          </p>
        ))}
        {note && (
          <div className="ask-left">
            <InfoIcon aria-hidden />
            {t(note, { count: turn.leftOut })}
          </div>
        )}
        {turn.sources.length > 0 && <Sources turn={turn} onOpenCitation={onOpenCitation} />}
      </div>
    </>
  );
}

/** What the line under an answer says, if anything. */
function turnNote(turn: TurnView): string | null {
  // By meaning too, other words would find nothing more: the hint is only for words.
  if (turn.nothingFound) return turn.searchedByMeaning ? 'ask-nothing-close' : 'ask-nothing-found';
  if (!turn.answered) return turn.leftOut > 0 ? 'ask-no-citation' : 'ask-not-said';
  if (turn.sentences.length === 0) return 'ask-answer-gone';
  if (turn.leftOut > 0) return 'ask-left-out';
  return null;
}

/** The sources of an answer: per number, its title, kind, day, minute and what was said. */
function Sources({ turn, onOpenCitation }: { turn: TurnView; onOpenCitation: OpenCitation }) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const day = useDay();
  const citations = turn.sentences.flatMap((sentence) => sentence.citations);
  return (
    <section className="ask-src" aria-label={t('ask-sources')}>
      <div className="ask-src-h">{t('ask-sources')}</div>
      {turn.sources.map((source: SourceRow, index) => {
        const citation = citations.find((c) => c.sourceId === source.id);
        if (!citation) return null;
        const meta = [
          t(KIND_LABEL[source.kind]),
          day(source.occurredAt),
          source.kind === 'meeting' && citation.atMs !== null ? formatClock(citation.atMs) : null,
          source.kind === 'document' ? citationPage(t, citation) : null,
        ]
          .filter(Boolean)
          .join(' · ');
        return (
          <Button
            key={source.id}
            className="ask-src-row"
            onPress={() => onOpenCitation(citation, source)}
          >
            <span className="cite" aria-hidden>
              {index + 1}
            </span>
            <span>
              <span className="ask-src-t">{format.name(source)}</span>
              <span className="ask-src-m">{meta}</span>
              {citation.quote && (
                <span className="ask-src-x">{t('ask-quote', { text: citation.quote })}</span>
              )}
            </span>
          </Button>
        );
      })}
    </section>
  );
}

/** A question that was not answered, with the way to fix it or try again. */
function Failed({ failed }: { failed: { question: string; code: string } }) {
  const { t } = useI18n();
  const errorText = useErrorText();
  const openSettings = useOpenSettings();
  const inSettings = ['no_model_for_task', 'missing_key', 'budget_exceeded', 'limits_unknown'];
  return (
    <>
      <div className="ask-q">{failed.question}</div>
      <div className="ask-error" role="alert">
        <WarningIcon aria-hidden />
        <span>{failed.code === 'ask_running' ? t('ask-running') : errorText(failed.code)}</span>
        <Button className="btn" onPress={() => void ask(failed.question)}>
          {t('ask-retry')}
        </Button>
        {inSettings.includes(failed.code) && openSettings && (
          <Button className="btn" onPress={() => openSettings('providers')}>
            {t('ask-open-settings')}
          </Button>
        )}
      </div>
    </>
  );
}

/** The question field, with the scope of a new conversation and the send button. */
function Field({
  projects,
  conversationScope,
  scope,
  busy,
  followUp,
  blocked,
  initial,
}: {
  projects: readonly ProjectRow[];
  /** The scope of the open conversation, by name: its questions stay in it. */
  conversationScope: string | null;
  scope: string | null;
  busy: boolean;
  followUp: boolean;
  blocked: Blocker;
  initial: string;
}) {
  const { t } = useI18n();
  const [text, setText] = useState(initial);
  const canSend = text.trim() !== '' && !busy && blocked === null;
  const send = (event?: FormEvent) => {
    event?.preventDefault();
    if (!canSend) return;
    const question = text.trim();
    setText('');
    void ask(question);
  };
  const onKeyDown = (event: KeyboardEvent) => {
    // Enter sends; Shift+Enter goes to a new line.
    if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      send();
    }
  };
  const options = [
    { id: EVERYTHING, label: t('ask-scope-everything') },
    ...projects
      .filter((project) => !project.archived)
      .map((project) => ({ id: project.id, label: project.name })),
  ];
  const chosen = scope !== null && projects.some((p) => p.id === scope) ? scope : EVERYTHING;
  return (
    <form className="ask-foot" onSubmit={send}>
      <div className="ask-field">
        {conversationScope !== null ? (
          <span className="btn ask-scope" title={t('ask-scope-locked')}>
            {conversationScope}
          </span>
        ) : (
          <Select
            className="ask-scope-select"
            aria-label={t('ask-scope')}
            selectedKey={chosen}
            onSelectionChange={(key: Key | null) => {
              if (key !== null) setScope(key === EVERYTHING ? null : String(key));
            }}
          >
            <Button className="btn ask-scope">
              <SelectValue />
              <CaretDownIcon aria-hidden />
            </Button>
            <Popover className="set-popover">
              <ListBox className="set-listbox" items={options}>
                {(option) => (
                  <ListBoxItem className="set-option" id={option.id} textValue={option.label}>
                    {option.label}
                  </ListBoxItem>
                )}
              </ListBox>
            </Popover>
          </Select>
        )}
        <TextField
          className="ask-input"
          aria-label={t('ask-question')}
          value={text}
          onChange={setText}
          isDisabled={blocked !== null}
        >
          <TextArea
            rows={1}
            placeholder={t(followUp ? 'ask-placeholder-more' : 'ask-placeholder')}
            onKeyDown={onKeyDown}
          />
        </TextField>
        <Button type="submit" className="ask-send" aria-label={t('ask-send')} isDisabled={!canSend}>
          <ArrowUpIcon aria-hidden weight="bold" />
        </Button>
      </div>
      <p className="ask-note">{t('ask-note')}</p>
    </form>
  );
}
