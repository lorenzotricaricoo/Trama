import { motion, type Variants } from 'motion/react';
import { useRef, useState } from 'react';
import { Button, ListBox, ListBoxItem } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { MeetingTitle, type EditableTitleHandle } from '../meetings/MeetingTitle';
import { errorCode } from '../recording/errors';
import { useSourceFormat } from '../screens/sources';
import type { ShowNotice } from '../shell/Notice';
import {
  ArrowsMergeIcon,
  FileArrowDownIcon,
  PencilSimpleIcon,
  TagIcon,
  UsersIcon,
} from '../ui/icons';
import { useSaveMarkdown } from '../export/useSaveMarkdown';
import { EmptyState } from '../ui/EmptyState';
import { ReadFailed } from '../ui/ReadFailed';
import {
  addPersonAlias,
  getPersonPage,
  listPeople,
  mergePeople,
  renamePerson,
  type Item,
  type PersonRow,
  type Project,
} from './api';
import { ActionList, useActionFolds } from './ActionList';
import { ActionRow, useActionHandlers } from './ActionRow';
import { useItemEdits } from './ItemEdit';
import { AliasDialog } from './AliasDialog';
import { Citations, type OpenCitation } from './Citations';
import { CuratorNotes } from './CuratorNotes';
import { citationPage, initials, personName, quoteText } from './format';
import { HistoryDrawer } from './HistoryDrawer';
import { splitByConfidence } from './LessCertain';
import { MergeDialog } from './MergeDialog';
import { Overview } from './Overview';
import { PageActions } from './PageActions';
import { ProjectIcon, projectColorClass } from './projectIcons';
import { rise, Tile } from './Tile';
import { useCoreQuery, useLastRead } from './useCoreQuery';
import { useItemFocus } from './useItemFocus';
import { useKnowledgePage } from './useKnowledgePage';
import type { KnowledgeKind } from './useKnowledgeRevision';
import './knowledge.css';
import { formatClock, useDay } from '../i18n/dates';

/** The list shows the people: their names, roles and who is "you". */
const PEOPLE: readonly KnowledgeKind[] = ['people'];

interface PeopleScreenProps {
  /** The person picked; the first of the list when undefined. */
  personId: string | undefined;
  onNotice: ShowNotice;
  onOpenPerson: (personId: string, mergedId?: string) => void;
  onOpenProject: (projectId: string) => void;
  onOpenCitation: OpenCitation;
  /** An action to show highlighted, found by the command bar. */
  focusItemId?: string;
}

const list: Variants = { show: { transition: { staggerChildren: 0.05, delayChildren: 0.03 } } };

/**
 * People (flow F7): who shows up in the sources, and for the person picked their projects,
 * their actions and the quotes that mention them, each opening its source at the minute.
 */
export default function PeopleScreen({
  personId,
  onNotice,
  onOpenPerson,
  onOpenProject,
  onOpenCitation,
  focusItemId,
}: PeopleScreenProps) {
  const { t } = useI18n();
  // Outside the app (a plain browser) there is no core to ask.
  const query = useCoreQuery(() => listPeople(), [], {
    kinds: PEOPLE,
    fallback: null,
  });
  // A failed read again keeps the list and the person open (with what is being written
  // on their page): the failure shows above them.
  const rows = useLastRead(query, 'people') ?? null;
  const failed = query.status === 'failed';

  const selected = personId ?? rows?.[0]?.id;

  return (
    <motion.div className="screen" variants={list} initial="hide" animate="show">
      <motion.header className="screen-top" variants={rise}>
        <h1 className="screen-title">{t('people-title')}</h1>
        <p className="screen-desc">{t('people-desc')}</p>
      </motion.header>
      {failed && rows === null && (
        <ReadFailed
          variant="screen"
          icon={<UsersIcon />}
          title={t('people-load-failed')}
          onRetry={query.retry}
        />
      )}
      {failed && rows !== null && (
        <ReadFailed variant="line" title={t('people-reload-failed')} onRetry={query.retry} />
      )}
      {rows !== null &&
        (rows.length === 0 ? (
          <EmptyState
            variants={rise}
            label={t('people-empty-title')}
            icon={<UsersIcon />}
            title={t('people-empty-title')}
            body={t('people-empty-body')}
          />
        ) : (
          <motion.div className="pp-layout" variants={rise}>
            <ListBox
              className="pp-list"
              aria-label={t('people-list')}
              items={rows}
              selectionMode="single"
              disallowEmptySelection
              selectedKeys={selected ? [selected] : []}
              onSelectionChange={(keys) => {
                if (keys === 'all') return;
                const [key] = [...keys];
                if (key !== undefined && key !== selected) onOpenPerson(String(key));
              }}
            >
              {(row) => {
                const name = personName(t, row);
                return (
                  <ListBoxItem id={row.id} className="pp-item" textValue={name}>
                    <span className="pj-av" aria-hidden>
                      {initials(name)}
                    </span>
                    <span className="pj-pers-text">
                      <span className="pj-pers-name">
                        {name}
                        {row.isMe && <span className="pp-you">{t('person-you-tag')}</span>}
                      </span>
                      {row.role && <span className="pj-role">{row.role}</span>}
                    </span>
                  </ListBoxItem>
                );
              }}
            </ListBox>
            {selected && (
              <PersonDetail
                key={selected}
                personId={selected}
                people={rows}
                onNotice={onNotice}
                onOpenPerson={onOpenPerson}
                onOpenProject={onOpenProject}
                onOpenCitation={onOpenCitation}
                focusItemId={focusItemId}
              />
            )}
          </motion.div>
        ))}
    </motion.div>
  );
}

/**
 * A person's page: read again when what it shows changes, the curator's work included,
 * so an open page follows a run of the curator. Its "less certain" fold stays open.
 */
function PersonDetail({
  personId,
  people,
  onNotice,
  onOpenPerson,
  onOpenProject,
  onOpenCitation,
  focusItemId,
}: {
  personId: string;
  people: readonly PersonRow[];
  onNotice: ShowNotice;
  onOpenPerson: (personId: string, mergedId?: string) => void;
  onOpenProject: (projectId: string) => void;
  onOpenCitation: OpenCitation;
  focusItemId?: string;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const day = useDay();
  const {
    query,
    notes: notesRef,
    draft,
    history,
    setHistory,
    announce,
    undo,
    redo,
    noteOn,
  } = useKnowledgePage(getPersonPage, personId, onNotice);
  const page = query.data;
  const [dialog, setDialog] = useState<'alias' | 'merge' | null>(null);
  const title = useRef<EditableTitleHandle>(null);
  useItemFocus(focusItemId, page !== undefined);
  // Correcting an action by hand (#386): its text in place, the other fields in a dialog.
  const { edits, dialog: editDialog } = useItemEdits(onNotice);
  const handlers = useActionHandlers({
    onNotice,
    onNote: noteOn,
    edits,
    sources: page?.sources ?? [],
    onOpenCitation,
  });
  // Their confident actions, open by due date, the less certain (ADR 0010) and the closed
  // ones (#356) folded under them.
  const actions = splitByConfidence(page?.actions ?? []);
  const folds = useActionFolds(focusItemId, actions.sure, actions.unsure, page?.person.id);
  const saveMarkdown = useSaveMarkdown('person', onNotice);

  if (query.status === 'failed') {
    return (
      <ReadFailed
        variant="screen"
        className="pp-detail"
        icon={<UsersIcon />}
        title={t('person-load-failed-title')}
        body={
          errorCode(query.error) === 'person_not_found'
            ? t('person-load-failed-body')
            : t('person-load-failed-error')
        }
        onRetry={query.retry}
      />
    );
  }
  if (!page) return <div className="pp-detail" />;

  const { person, sources } = page;
  const name = personName(t, person);
  const others = people.filter((other) => other.id !== person.id);
  const open = actions.sure.filter((action) => action.state === 'open').length;
  const sourceOf = new Map(sources.map((source) => [source.id, source]));
  const noted = new Set(
    page.notes.filter((note) => note.targetKind === 'item').map((note) => note.targetId),
  );

  const actionRow = (item: Item) => {
    const project = page.projects.find((p) => p.id === item.projectId);
    return (
      <ActionRow
        key={item.id}
        item={item}
        cites={<Citations citations={item.citations} sources={sources} onOpen={onOpenCitation} />}
        extra={project && <ProjectChip project={project} onOpen={onOpenProject} />}
        hasNote={noted.has(item.id)}
        handlers={handlers}
        unsure={!item.confident}
      />
    );
  };

  const fail = (what: string) => (error: unknown) => {
    console.error(what, error);
    onNotice(t('person-edit-failed'));
  };
  const rename = async (next: string) => {
    if (!next) return;
    try {
      const change = await renamePerson(person.id, next);
      announce(t('person-renamed', { name: next }), change);
    } catch (error) {
      fail('Cannot rename the person')(error);
    }
  };
  const addAlias = (alias: string) => {
    setDialog(null);
    addPersonAlias(person.id, alias)
      .then((change) => announce(t('person-alias-added', { alias, name }), change))
      .catch(fail('Cannot add the name'));
  };
  const merge = (into: string) => {
    setDialog(null);
    const target = others.find((other) => other.id === into);
    mergePeople(person.id, into)
      .then((change) => {
        onOpenPerson(into, person.id);
        announce(t('person-merged', { name, into: target ? personName(t, target) : '' }), change);
      })
      .catch(fail('Cannot merge the people'));
  };

  return (
    <motion.article
      className="pp-detail"
      aria-label={name}
      variants={list}
      initial="hide"
      animate="show"
    >
      <motion.header className="pp-head" variants={rise}>
        <span className="pj-av pp-av-big" aria-hidden>
          {initials(name)}
        </span>
        <div className="pp-who">
          <MeetingTitle
            ref={title}
            title={person.name}
            placeholder={name}
            label={t('person-name-label')}
            onRename={rename}
            secondary
          />
          {person.role && <span className="pj-role">{person.role}</span>}
          {person.aliases.length > 0 && (
            <span className="pp-aliases">
              {t('person-aliases', { aliases: person.aliases.join(', ') })}
            </span>
          )}
        </div>
        <div className="pj-stats pp-stats">
          <span>
            <b className="pj-stat-n">{page.meetings}</b>
            {t('person-stat-meetings', { count: page.meetings })}
          </span>
          <span>
            <b className="pj-stat-n">{open}</b>
            {t('person-stat-open-actions', { count: open })}
            {page.lessCertainOpenActions > 0 && (
              <span className="pj-stat-less">
                {t('less-certain-count', { count: page.lessCertainOpenActions })}
              </span>
            )}
          </span>
        </div>
      </motion.header>

      <motion.div className="pp-row" variants={rise}>
        <div className="pp-chips" role="group" aria-label={t('person-projects')}>
          {page.projects.length === 0 ? (
            <span className="pj-none">{t('person-no-projects')}</span>
          ) : (
            page.projects.map((project) => (
              <ProjectChip key={project.id} project={project} onOpen={onOpenProject} />
            ))
          )}
        </div>
        <PageActions
          history={page.history}
          onWrite={() => notesRef.current?.write()}
          onHistory={() => setHistory(true)}
          menu={[
            { id: 'rename', icon: PencilSimpleIcon, label: t('person-rename') },
            { id: 'alias', icon: TagIcon, label: t('person-add-alias') },
            { id: 'merge', icon: ArrowsMergeIcon, label: t('person-merge') },
            { id: 'markdown', icon: FileArrowDownIcon, label: t('save-markdown') },
          ]}
          disabled={person.isMe || others.length === 0 ? ['merge'] : []}
          onMenu={(key) => {
            if (key === 'rename') title.current?.edit();
            if (key === 'alias') setDialog('alias');
            if (key === 'merge') setDialog('merge');
            if (key === 'markdown') saveMarkdown(person.id);
          }}
        />
      </motion.div>

      {!person.isMe && (
        <Overview
          overview={page.overview}
          status={page.overviewStatus}
          versions={page.overviewVersions}
          subject="person"
          name={name}
          sources={sources}
          onOpenCitation={onOpenCitation}
        />
      )}

      <Tile
        title={t('person-actions')}
        count={page.actions.length > 0 ? t('person-actions-count', { open }) : undefined}
        lessCertain={
          page.lessCertainOpenActions + page.lessCertainClosedActions > 0
            ? t('less-certain-count', {
                count: page.lessCertainOpenActions + page.lessCertainClosedActions,
              })
            : undefined
        }
      >
        <ActionList
          sure={actions.sure}
          unsure={actions.unsure}
          folds={folds}
          row={actionRow}
          empty={<p className="pj-none">{t('person-no-actions')}</p>}
        />
      </Tile>

      <Tile title={t('person-mentions')}>
        {page.mentions.length === 0 ? (
          <p className="pj-none">{t('person-no-mentions')}</p>
        ) : (
          <ul className="pj-rows">
            {page.mentions.map((mention, index) => {
              const source = sourceOf.get(mention.sourceId);
              if (!source) return null;
              const sourceName = format.name(source);
              const atMeeting = source.kind === 'meeting' && mention.atMs !== null;
              return (
                <li key={`${mention.sourceId}-${index}`} className="pp-mention">
                  <q className="pp-quote">{quoteText(source, mention.quote)}</q>
                  <Button
                    className="pp-ts"
                    aria-label={
                      atMeeting
                        ? t('person-mention-open-at', {
                            source: sourceName,
                            at: formatClock(mention.atMs ?? 0),
                          })
                        : t('person-mention-open-passage', { source: sourceName })
                    }
                    onPress={() => onOpenCitation(mention, source)}
                  >
                    {atMeeting
                      ? formatClock(mention.atMs ?? 0)
                      : (citationPage(t, mention) ?? t('person-mention-passage'))}
                  </Button>
                  <span className="pj-role pp-src">
                    {sourceName} · {day(source.occurredAt)}
                  </span>
                </li>
              );
            })}
          </ul>
        )}
      </Tile>

      <CuratorNotes
        ref={notesRef}
        page={{ kind: 'person', id: person.id, name }}
        notes={page.notes}
        draft={draft}
        items={page.actions}
        onNotice={onNotice}
      />

      {editDialog}
      <AliasDialog
        isOpen={dialog === 'alias'}
        name={name}
        onAdd={addAlias}
        onCancel={() => setDialog(null)}
      />
      <MergeDialog
        isOpen={dialog === 'merge'}
        title={t('person-merge-title', { name })}
        body={t('person-merge-body', { name })}
        intoLabel={t('person-merge-into')}
        options={others.map((other) => ({ id: other.id, label: personName(t, other) }))}
        onMerge={merge}
        onCancel={() => setDialog(null)}
      />
      <HistoryDrawer
        isOpen={history}
        onClose={() => setHistory(false)}
        page={{ kind: 'person', id: person.id, name }}
        icon={
          <span className="pj-av hd-av" aria-hidden>
            {initials(name)}
          </span>
        }
        onUndo={undo}
        onRedo={redo}
        onOpenCitation={(citation, source) => {
          setHistory(false);
          onOpenCitation(citation, source);
        }}
      />
    </motion.article>
  );
}

/** A project as a chip that opens its page. */
function ProjectChip({ project, onOpen }: { project: Project; onOpen: (id: string) => void }) {
  return (
    <Button className="chip pj-chip-btn pp-proj" onPress={() => onOpen(project.id)}>
      <span className={`pp-proj-ic ${projectColorClass(project.color)}`} aria-hidden>
        <ProjectIcon name={project.icon} />
      </span>
      {project.name}
    </Button>
  );
}
