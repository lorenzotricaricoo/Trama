import { isTauri } from '@tauri-apps/api/core';
import { motion, type Variants } from 'motion/react';
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Button,
  ListBox,
  ListBoxItem,
  Menu,
  MenuItem,
  MenuTrigger,
  Popover,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { MeetingTitle, type EditableTitleHandle } from '../meetings/MeetingTitle';
import { formatClock } from '../recording/format';
import { useSourceFormat } from '../screens/sources';
import type { ShowNotice } from '../shell/Notice';
import { Hint } from '../ui/Hint';
import {
  ArrowsMergeIcon,
  ChatTeardropTextIcon,
  ClockCounterClockwiseIcon,
  DotsThreeIcon,
  PencilSimpleIcon,
  TagIcon,
  UsersIcon,
} from '../ui/icons';
import {
  addPersonAlias,
  getPersonPage,
  listPeople,
  mergePeople,
  renamePerson,
  type Item,
  type PersonPage,
  type PersonRow,
  type Project,
} from './api';
import { ActionRow, useActionHandlers } from './ActionRow';
import { AliasDialog } from './AliasDialog';
import { Citations, type OpenCitation } from './Citations';
import { CuratorNotes, type CuratorNotesHandle } from './CuratorNotes';
import { initials, personName, quoteText, useDay } from './format';
import { HistoryDrawer } from './HistoryDrawer';
import { LessCertainRow, splitByConfidence, useFolds } from './LessCertain';
import { MergeDialog } from './MergeDialog';
import { Overview } from './Overview';
import { ProjectIcon, projectColorClass } from './projectIcons';
import { rise, Tile } from './Tile';
import { useChangeNotice, useUndoRedo } from './useChangeNotice';
import { useItemFocus } from './useItemFocus';
import './knowledge.css';

interface PeopleScreenProps {
  /** The person picked; the first of the list when undefined. */
  personId: string | undefined;
  onNotice: ShowNotice;
  onOpenPerson: (personId: string) => void;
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
  const [rows, setRows] = useState<PersonRow[] | null>(null);
  const [revision, setRevision] = useState(0);
  const reload = useCallback(() => setRevision((n) => n + 1), []);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    listPeople()
      .then((people) => {
        if (active) setRows(people);
      })
      .catch((error: unknown) => {
        console.error('Cannot read the people', error);
        if (active) setRows([]);
      });
    return () => {
      active = false;
    };
  }, [revision]);

  const selected = personId ?? rows?.[0]?.id;

  return (
    <motion.div className="screen" variants={list} initial="hide" animate="show">
      <motion.header className="screen-top" variants={rise}>
        <h1 className="screen-title">{t('people-title')}</h1>
        <p className="screen-desc">{t('people-desc')}</p>
      </motion.header>
      {rows !== null &&
        (rows.length === 0 ? (
          <motion.section className="empty" variants={rise} aria-label={t('people-empty-title')}>
            <span className="empty-ic" aria-hidden>
              <UsersIcon />
            </span>
            <h2 className="empty-title">{t('people-empty-title')}</h2>
            <p className="empty-body">{t('people-empty-body')}</p>
          </motion.section>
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
                revision={revision}
                people={rows}
                onChanged={reload}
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

type Loaded = { state: 'loading' } | { state: 'ready'; page: PersonPage } | { state: 'failed' };

function PersonDetail({
  personId,
  revision,
  people,
  onChanged,
  onNotice,
  onOpenPerson,
  onOpenProject,
  onOpenCitation,
  focusItemId,
}: {
  personId: string;
  revision: number;
  people: readonly PersonRow[];
  onChanged: () => void;
  onNotice: ShowNotice;
  onOpenPerson: (personId: string) => void;
  onOpenProject: (projectId: string) => void;
  onOpenCitation: OpenCitation;
  focusItemId?: string;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const day = useDay();
  const [loaded, setLoaded] = useState<Loaded>({ state: 'loading' });
  const [dialog, setDialog] = useState<'alias' | 'merge' | null>(null);
  const [history, setHistory] = useState(false);
  const title = useRef<EditableTitleHandle>(null);
  const notesRef = useRef<CuratorNotesHandle>(null);
  const announce = useChangeNotice(onNotice, onChanged);
  useItemFocus(focusItemId, loaded.state === 'ready');
  const { undo, redo } = useUndoRedo(onNotice, onChanged);
  const noteOn = useCallback((item: Item) => {
    notesRef.current?.write({ kind: 'item', id: item.id, text: item.text, itemKind: item.kind });
  }, []);
  const handlers = useActionHandlers({
    onNotice,
    onChanged,
    onNote: noteOn,
    sources: loaded.state === 'ready' ? loaded.page.sources : [],
    onOpenCitation,
  });
  // Their confident actions, and the less certain ones folded under them (ADR 0010).
  const actions = splitByConfidence(loaded.state === 'ready' ? loaded.page.actions : []);
  const folds = useFolds(focusItemId, { actions: actions.unsure });

  useEffect(() => {
    let active = true;
    getPersonPage(personId)
      .then((page) => {
        if (active) setLoaded({ state: 'ready', page });
      })
      .catch((error: unknown) => {
        console.error('Cannot open the person', error);
        if (active) setLoaded({ state: 'failed' });
      });
    return () => {
      active = false;
    };
  }, [personId, revision]);

  if (loaded.state === 'loading') return <div className="pp-detail" />;
  if (loaded.state === 'failed') {
    return (
      <section className="pp-detail empty" role="alert">
        <span className="empty-ic" aria-hidden>
          <UsersIcon />
        </span>
        <h2 className="empty-title">{t('person-load-failed-title')}</h2>
        <p className="empty-body">{t('person-load-failed-body')}</p>
      </section>
    );
  }

  const { page } = loaded;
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
        onOpenPerson(into);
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
        <div className="pj-acts">
          <Button className="btn" onPress={() => notesRef.current?.write()}>
            <ChatTeardropTextIcon aria-hidden />
            {t('note-write')}
          </Button>
          <Button className="btn" onPress={() => setHistory(true)}>
            <ClockCounterClockwiseIcon aria-hidden />
            {t('project-history')}
            <span className="pj-count">{page.history}</span>
          </Button>
          <MenuTrigger>
            <Hint label={t('project-more')} placement="bottom">
              <Button className="icon-btn pj-more" aria-label={t('project-more')}>
                <DotsThreeIcon aria-hidden />
              </Button>
            </Hint>
            <Popover className="set-popover pj-menu-pop" placement="bottom end">
              <Menu
                className="set-listbox"
                onAction={(key) => {
                  if (key === 'rename') title.current?.edit();
                  if (key === 'alias') setDialog('alias');
                  if (key === 'merge') setDialog('merge');
                }}
                disabledKeys={[
                  ...(person.isMe ? ['merge'] : []),
                  ...(others.length === 0 ? ['merge'] : []),
                ]}
              >
                <MenuItem id="rename" className="set-option pj-menu-item">
                  <PencilSimpleIcon aria-hidden />
                  {t('person-rename')}
                </MenuItem>
                <MenuItem id="alias" className="set-option pj-menu-item">
                  <TagIcon aria-hidden />
                  {t('person-add-alias')}
                </MenuItem>
                <MenuItem id="merge" className="set-option pj-menu-item">
                  <ArrowsMergeIcon aria-hidden />
                  {t('person-merge')}
                </MenuItem>
              </Menu>
            </Popover>
          </MenuTrigger>
        </div>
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
      >
        {page.actions.length === 0 ? (
          <p className="pj-none">{t('person-no-actions')}</p>
        ) : (
          <ul className="pj-rows">
            {actions.sure.map(actionRow)}
            <LessCertainRow
              count={actions.unsure.length}
              alone={actions.sure.length === 0}
              open={folds.isOpen('actions')}
              onToggle={() => folds.toggle('actions')}
              check
            />
            {folds.isOpen('actions') && actions.unsure.map(actionRow)}
          </ul>
        )}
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
                    {atMeeting ? formatClock(mention.atMs ?? 0) : t('person-mention-passage')}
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
        items={page.actions}
        onNotice={onNotice}
        onChanged={onChanged}
      />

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
        revision={revision}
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
