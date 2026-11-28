import { isTauri } from '@tauri-apps/api/core';
import { motion, type Variants } from 'motion/react';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Button, Menu, MenuItem, MenuTrigger, Popover } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { MeetingTitle, type EditableTitleHandle } from '../meetings/MeetingTitle';
import { duration, ease } from '../motion';
import type { SourceRow } from '../notes/api';
import { useSourceFormat } from '../screens/sources';
import type { ShowNotice } from '../shell/Notice';
import { Hint } from '../ui/Hint';
import {
  ArrowsMergeIcon,
  ChatTeardropTextIcon,
  CheckIcon,
  ClockCounterClockwiseIcon,
  CopyIcon,
  DotsThreeIcon,
  FoldersIcon,
  PencilSimpleIcon,
  SparkleIcon,
} from '../ui/icons';
import {
  getProjectPage,
  mergeProjects,
  updateProject,
  type Item,
  type Person,
  type Project,
  type ProjectColor,
  type ProjectPage,
} from './api';
import { projectBrief } from './brief';
import { Citations, type OpenCitation } from './Citations';
import { inForce, initials, personName, useDay } from './format';
import { MergeDialog } from './MergeDialog';
import { ProjectStylePicker } from './ProjectStylePicker';
import { ProjectIcon, projectColorClass } from './projectIcons';
import { useChangeNotice } from './useChangeNotice';
import { useItemFocus } from './useItemFocus';
import './knowledge.css';

interface ProjectScreenProps {
  projectId: string;
  /** Changes when the knowledge changes (an edit, an undo): the page reads again. */
  revision: number;
  /** The other projects, to merge into. */
  projects: readonly Project[];
  onNotice: ShowNotice;
  /** Reads the projects again after an edit. */
  onChanged: () => void;
  onOpenCitation: OpenCitation;
  onOpenSource: (source: SourceRow) => void;
  onOpenProject: (id: string) => void;
  /** Opens the history drawer of the page (#84); the button waits for it until then. */
  onOpenHistory?: (projectId: string) => void;
  /** Opens the page of a person, once people have pages. */
  onOpenPerson?: (personId: string) => void;
  /** An item to show highlighted, found by the command bar. */
  focusItemId?: string;
}

type Loaded = { state: 'loading' } | { state: 'ready'; page: ProjectPage } | { state: 'failed' };

const list: Variants = { show: { transition: { staggerChildren: 0.05, delayChildren: 0.03 } } };
const rise: Variants = {
  hide: { opacity: 0, y: 10 },
  show: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
};

/**
 * The page of a project (flow F6): the overview, its decisions, requirements, actions and
 * open questions with their citations, then its people, sources and timeline. A citation
 * opens the meeting at the minute or the note at the passage.
 */
export default function ProjectScreen({
  projectId,
  revision,
  projects,
  onNotice,
  onChanged,
  onOpenCitation,
  onOpenSource,
  onOpenProject,
  onOpenHistory,
  onOpenPerson,
  focusItemId,
}: ProjectScreenProps) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const day = useDay();
  const [loaded, setLoaded] = useState<Loaded>(() =>
    isTauri() ? { state: 'loading' } : { state: 'failed' },
  );
  const [merging, setMerging] = useState(false);
  const title = useRef<EditableTitleHandle>(null);
  const announce = useChangeNotice(onNotice, onChanged);
  useItemFocus(focusItemId, loaded.state === 'ready');

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    getProjectPage(projectId)
      .then((page) => {
        if (active) setLoaded({ state: 'ready', page });
      })
      .catch((error: unknown) => {
        console.error('Cannot open the project', error);
        if (active) setLoaded({ state: 'failed' });
      });
    return () => {
      active = false;
    };
  }, [projectId, revision]);

  if (loaded.state === 'loading') return <div className="screen" />;
  if (loaded.state === 'failed') {
    return (
      <div className="screen">
        <section className="empty" role="alert">
          <span className="empty-ic" aria-hidden>
            <FoldersIcon />
          </span>
          <h1 className="empty-title">{t('project-load-failed-title')}</h1>
          <p className="empty-body">{t('project-load-failed-body')}</p>
        </section>
      </div>
    );
  }

  const { page } = loaded;
  const { project, sources } = page;
  const color = projectColorClass(project.color);
  const people = new Map(page.people.map((person) => [person.id, person]));
  const others = projects.filter((other) => other.id !== project.id && !other.archived);

  const rename = async (name: string) => {
    if (!name) return;
    try {
      const change = await updateProject(project.id, { name });
      announce(t('project-renamed', { name }), change);
    } catch (error) {
      console.error('Cannot rename the project', error);
      onNotice(t('project-edit-failed'));
    }
  };
  const restyle = (changes: { icon?: string; color?: ProjectColor }) => {
    updateProject(project.id, changes)
      .then(() => onChanged())
      .catch((error: unknown) => {
        console.error('Cannot change the project icon', error);
        onNotice(t('project-edit-failed'));
      });
  };
  const merge = (into: string) => {
    setMerging(false);
    const target = others.find((other) => other.id === into);
    mergeProjects(project.id, into)
      .then((change) => {
        onOpenProject(into);
        announce(t('project-merged', { name: project.name, into: target?.name ?? '' }), change);
      })
      .catch((error: unknown) => {
        console.error('Cannot merge the projects', error);
        onNotice(t('project-edit-failed'));
      });
  };
  const copyBrief = () => {
    const text = projectBrief(page, { t, sourceName: format.name, day });
    navigator.clipboard
      .writeText(text)
      .then(() => onNotice(t('project-brief-copied', { name: project.name })))
      .catch((error: unknown) => {
        console.error('Cannot copy the brief', error);
        onNotice(t('project-brief-failed'));
      });
  };

  const decisions = inForce(page.items, 'decision');
  const requirements = inForce(page.items, 'requirement');
  const actions = inForce(page.items, 'action');
  const questions = inForce(page.items, 'openQuestion');
  const open = actions.filter((action) => action.state === 'open').length;
  const cites = (item: { citations: Item['citations'] }) => (
    <Citations citations={item.citations} sources={sources} onOpen={onOpenCitation} />
  );

  // The timeline: decisions as they were taken, and the project's creation.
  const timeline = [
    ...decisions.map((item) => ({
      id: item.id,
      at: item.decidedOn ?? item.createdAt,
      text: t('project-timeline-decided', { text: item.text }),
    })),
    { id: 'created', at: project.createdAt, text: t('project-timeline-created') },
  ].sort((a, b) => sortKey(b.at) - sortKey(a.at));

  return (
    <motion.div className="screen" variants={list} initial="hide" animate="show">
      <motion.header className="screen-top screen-top-row pj-top" variants={rise}>
        <div className="pj-head">
          <p className="kicker">
            {t('project-kicker', {
              created: day(project.createdAt),
              updated: day(project.updatedAt),
            })}
          </p>
          <div className="pj-title">
            <ProjectStylePicker project={project} onChange={restyle}>
              <Button
                className={`pj-big pj-big-btn ${color}`}
                aria-label={t('project-style-open', { name: project.name })}
              >
                <ProjectIcon name={project.icon} />
              </Button>
            </ProjectStylePicker>
            <MeetingTitle
              ref={title}
              title={project.name}
              placeholder={project.name}
              label={t('project-name-label')}
              onRename={rename}
            />
          </div>
        </div>
        <div className="pj-acts">
          <Button
            className="btn"
            isDisabled={!onOpenHistory}
            onPress={() => onOpenHistory?.(project.id)}
          >
            <ClockCounterClockwiseIcon aria-hidden />
            {t('project-history')}
            <span className="pj-count">{page.history}</span>
          </Button>
          <Button className="btn pj-primary" onPress={copyBrief}>
            <CopyIcon aria-hidden />
            {t('project-copy-brief')}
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
                  if (key === 'merge') setMerging(true);
                }}
                disabledKeys={others.length === 0 ? ['merge'] : []}
              >
                <MenuItem id="rename" className="set-option pj-menu-item">
                  <PencilSimpleIcon aria-hidden />
                  {t('project-rename')}
                </MenuItem>
                <MenuItem id="merge" className="set-option pj-menu-item">
                  <ArrowsMergeIcon aria-hidden />
                  {t('project-merge')}
                </MenuItem>
              </Menu>
            </Popover>
          </MenuTrigger>
        </div>
      </motion.header>

      <div className="pj-body">
        <motion.section className="pj-wiki" variants={rise} aria-label={t('project-overview')}>
          {page.overview && page.overview.sentences.length > 0 ? (
            <>
              <p className="pj-wiki-text">
                {page.overview.sentences.map((sentence, index) => (
                  <span key={index} className="pj-sent">
                    {sentence.text}
                    {cites(sentence)}{' '}
                  </span>
                ))}
              </p>
              <p className="pj-wiki-meta">
                <SparkleIcon aria-hidden />
                <span>
                  {t('project-overview-meta', {
                    sources: sources.length,
                    date: day(page.overview.writtenAt),
                  })}
                </span>
                <span className="pj-dot" aria-hidden>
                  ·
                </span>
                <span>{t('project-overview-hint')}</span>
              </p>
            </>
          ) : (
            project.description && <p className="pj-wiki-text">{project.description}</p>
          )}
        </motion.section>

        <div className="pj-grid">
          <div className="pj-col">
            <Tile title={t('project-decisions')} count={String(decisions.length)}>
              {decisions.length === 0 ? (
                <p className="pj-none">{t('project-no-decisions')}</p>
              ) : (
                <ul className="pj-rows">
                  {decisions.map((item) => (
                    <li key={item.id} className="pj-row pj-dec" data-item={item.id}>
                      <span className="pj-text pj-strong">
                        {item.text}
                        {cites(item)}
                      </span>
                      <span className="pj-meta">{day(item.decidedOn ?? item.createdAt)}</span>
                    </li>
                  ))}
                </ul>
              )}
            </Tile>
            <Tile title={t('project-requirements')} count={String(requirements.length)}>
              {requirements.length === 0 ? (
                <p className="pj-none">{t('project-no-requirements')}</p>
              ) : (
                <ul className="pj-rows">
                  {requirements.map((item) => (
                    <li key={item.id} className="pj-row pj-dec" data-item={item.id}>
                      <span className="pj-text">
                        {item.text}
                        {cites(item)}
                      </span>
                      <span className="pj-meta">{day(item.createdAt)}</span>
                    </li>
                  ))}
                </ul>
              )}
            </Tile>
            <Tile
              title={t('project-actions')}
              count={t('project-actions-count', { open, closed: actions.length - open })}
            >
              {actions.length === 0 ? (
                <p className="pj-none">{t('project-no-actions')}</p>
              ) : (
                <ul className="pj-rows">
                  {actions.map((item) => (
                    <ActionRow
                      key={item.id}
                      item={item}
                      owner={item.ownerId ? people.get(item.ownerId) : undefined}
                      cites={cites(item)}
                      onOpenPerson={onOpenPerson}
                    />
                  ))}
                </ul>
              )}
            </Tile>
            {questions.length > 0 && (
              <Tile title={t('project-questions')} count={String(questions.length)}>
                <ul className="pj-rows">
                  {questions.map((item) => (
                    <li key={item.id} className="pj-row pj-dec" data-item={item.id}>
                      <span className="pj-text">
                        {item.text}
                        {cites(item)}
                      </span>
                      <span className="pj-meta">
                        {t('project-question-since', { date: day(item.createdAt) })}
                      </span>
                    </li>
                  ))}
                </ul>
              </Tile>
            )}
          </div>

          <aside className="pj-col" aria-label={t('project-aside')}>
            {page.notes.length > 0 && (
              <Tile
                title={
                  <span className="pj-notes-h">
                    <ChatTeardropTextIcon aria-hidden />
                    {t('project-notes')}
                  </span>
                }
                count={String(page.notes.length)}
              >
                <ul className="pj-rows">
                  {page.notes.map((note) => (
                    <li key={note.id} className="pj-note">
                      <q className="pj-note-q">{note.text}</q>
                      <span className="pj-note-m">
                        <span className="pj-note-ok">
                          <CheckIcon aria-hidden />
                          {t('project-note-taken')}
                        </span>
                        <span>{t('project-note-by-you', { date: day(note.createdAt) })}</span>
                      </span>
                    </li>
                  ))}
                </ul>
              </Tile>
            )}
            <Tile title={t('project-people')}>
              {page.people.length === 0 ? (
                <p className="pj-none">{t('project-no-people')}</p>
              ) : (
                <ul className="pj-rows pj-plain">
                  {page.people.map((person) => (
                    <li key={person.id}>
                      <PersonLine person={person} onOpen={onOpenPerson} />
                    </li>
                  ))}
                </ul>
              )}
            </Tile>
            <Tile title={t('project-sources')}>
              {sources.length === 0 ? (
                <p className="pj-none">{t('project-no-sources')}</p>
              ) : (
                <ul className="pj-rows">
                  {sources.map((source, index) => (
                    <li key={source.id}>
                      <Button className="pj-src" onPress={() => onOpenSource(source)}>
                        <span className="cite cite-static" aria-hidden>
                          {index + 1}
                        </span>
                        <span className="pj-src-name">{format.name(source)}</span>
                        <span className="pj-meta">{day(source.occurredAt)}</span>
                      </Button>
                    </li>
                  ))}
                </ul>
              )}
            </Tile>
            <Tile title={t('project-timeline')}>
              <ol className="pj-tl">
                {timeline.map((entry, index) => (
                  <li key={entry.id} className="pj-tl-row">
                    <span
                      className="pj-tl-dot"
                      data-latest={index === 0 || undefined}
                      aria-hidden
                    />
                    <span>
                      <span className="pj-meta">{day(entry.at)}</span> · {entry.text}
                    </span>
                  </li>
                ))}
              </ol>
            </Tile>
          </aside>
        </div>
      </div>

      <MergeDialog
        isOpen={merging}
        title={t('project-merge-title', { name: project.name })}
        body={t('project-merge-body', { name: project.name })}
        intoLabel={t('project-merge-into')}
        options={others.map((other) => ({ id: other.id, label: other.name }))}
        onMerge={merge}
        onCancel={() => setMerging(false)}
      />
    </motion.div>
  );
}

/** Calendar dates and timestamps on one scale, to sort the timeline. */
function sortKey(at: number | string): number {
  return typeof at === 'number' ? at : new Date(`${at}T12:00:00`).getTime();
}

export function Tile({
  title,
  count,
  children,
}: {
  title: ReactNode;
  count?: string;
  children: ReactNode;
}) {
  return (
    <motion.section className="mt-tile" variants={rise}>
      <h2 className="mt-th">
        <span>{title}</span>
        {count !== undefined && <span className="pj-meta">{count}</span>}
      </h2>
      {children}
    </motion.section>
  );
}

/** A person with their role; a link to their page when `onOpen` is given. */
export function PersonLine({
  person,
  onOpen,
}: {
  person: Person;
  onOpen?: (personId: string) => void;
}) {
  const { t } = useI18n();
  const name = personName(t, person);
  const content = (
    <>
      <span className="pj-av" aria-hidden>
        {initials(name)}
      </span>
      <span className="pj-pers-text">
        <span className="pj-pers-name">{name}</span>
        {person.role && <span className="pj-role">{person.role}</span>}
      </span>
    </>
  );
  return onOpen ? (
    <Button className="pj-pers" onPress={() => onOpen(person.id)}>
      {content}
    </Button>
  ) : (
    <span className="pj-pers">{content}</span>
  );
}

/** An action: whether it is closed and by whom, who owns it, when it is due. */
export function ActionRow({
  item,
  owner,
  cites,
  onOpenPerson,
  extra,
}: {
  item: Item;
  owner?: Person;
  cites: ReactNode;
  onOpenPerson?: (personId: string) => void;
  /** Something more to show, such as the project of the action on a person's page. */
  extra?: ReactNode;
}) {
  const { t } = useI18n();
  const day = useDay();
  const status =
    item.state === 'open'
      ? t('action-open')
      : item.state === 'dropped'
        ? t('action-dropped')
        : item.closedBy === 'user'
          ? t('action-closed-by-you')
          : t('action-closed-by-curator');
  const ownerName = owner ? personName(t, owner) : '';
  return (
    <li
      className="pj-row pj-act"
      data-item={item.id}
      data-closed={item.state !== 'open' || undefined}
    >
      <span className="pj-check" aria-hidden>
        <CheckIcon />
      </span>
      <span className="pj-text">
        <span className="pj-act-text">{item.text}</span>
        {cites}
        {item.dueOn && <span className="pj-due">{t('action-due', { date: day(item.dueOn) })}</span>}
      </span>
      {extra}
      {owner &&
        (onOpenPerson ? (
          <Button className="chip pj-chip-btn" onPress={() => onOpenPerson(owner.id)}>
            <span className="pj-av pj-av-sm" aria-hidden>
              {initials(ownerName)}
            </span>
            {ownerName}
          </Button>
        ) : (
          <span className="chip">
            <span className="pj-av pj-av-sm" aria-hidden>
              {initials(ownerName)}
            </span>
            {ownerName}
          </span>
        ))}
      <span className="chip pj-status" data-open={item.state === 'open' || undefined}>
        {status}
      </span>
    </li>
  );
}
