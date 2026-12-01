import { isTauri } from '@tauri-apps/api/core';
import { motion } from 'motion/react';
import { useCallback, useEffect, useState } from 'react';
import { Button, Menu, MenuItem, MenuTrigger, Popover } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { Translate } from '../i18n/catalogs';
import { formatClock } from '../recording/format';
import type { ShowNotice } from '../shell/Notice';
import { Hint } from '../ui/Hint';
import { PlusIcon, XIcon } from '../ui/icons';
import {
  assignSourceProject,
  getSourceKnowledge,
  unassignSourceProject,
  type Citation,
  type CuratorState,
  type Item,
  type Person,
  type Project,
  type SourceKnowledge,
} from './api';
import { initials, personName, plainQuote } from './format';
import { ProjectIcon, projectColorClass } from './projectIcons';
import { rise } from './Tile';
import { useChangeNotice } from './useChangeNotice';

/**
 * What the curator made of a source, read again when `revision` changes (a job on the
 * source started or ended). Null while the first read runs, or outside the app.
 */
export function useSourceKnowledge(sourceId: string | undefined, revision: string | number) {
  const [knowledge, setKnowledge] = useState<SourceKnowledge | null>(null);
  const [own, setOwn] = useState(0);
  const reload = useCallback(() => setOwn((current) => current + 1), []);

  useEffect(() => {
    if (!isTauri() || sourceId === undefined) return;
    let active = true;
    getSourceKnowledge(sourceId)
      .then((found) => {
        if (active) setKnowledge(found);
      })
      .catch((error: unknown) => {
        console.error('Cannot read what the curator found', error);
      });
    return () => {
      active = false;
    };
  }, [sourceId, revision, own]);

  return { knowledge, reload };
}

/** The label of an item's kind, with the owner of an action: "Action · Giulia R.". */
export function itemLabel(t: Translate, item: Item, people: readonly Person[]): string {
  const kind = t('item-kind', { kind: item.kind });
  const owner = item.ownerId ? people.find((person) => person.id === item.ownerId) : undefined;
  return owner ? `${kind} · ${personName(t, owner)}` : kind;
}

/**
 * What the curator says about a source when it has nothing to show, or a caveat. A note
 * is read a while after the last edit, so "not read yet" says when.
 */
function curatorNote(
  t: Translate,
  state: CuratorState,
  empty: boolean,
  kind: SourceKind,
): string | null {
  switch (state) {
    case 'done':
      return empty ? t('source-curator-empty') : null;
    case 'none':
      return kind === 'note' ? t('source-curator-none-note') : t('source-curator-none');
    case 'stale':
      return kind === 'note' ? t('source-curator-stale-note') : t('source-curator-stale');
    case 'waitingModel':
      return t('source-curator-waiting-model');
    default:
      return t(`source-curator-${state}`);
  }
}

/** The kind of source a curator tile is about. */
export type SourceKind = 'meeting' | 'note';

/**
 * The tile of what the curator extracted from a source: decisions, actions, requirements
 * and open questions, each with its quote's minute (a meeting) or passage (a note). When
 * the curator has not read it yet, or waits for a model, the tile says so quietly.
 */
export function ExtractedTile({
  knowledge,
  onCite,
  kind = 'meeting',
}: {
  knowledge: SourceKnowledge | null;
  /** Opens a quote: the transcript at its minute, or the note at its passage. */
  onCite: (citation: Citation) => void;
  kind?: SourceKind;
}) {
  const { t } = useI18n();
  if (!knowledge) return null;
  const { items, people, curator } = knowledge;
  const note = curatorNote(t, curator, items.length === 0, kind);
  return (
    <motion.section className="mt-tile" variants={rise} aria-labelledby="sk-extracted">
      <h2 className="mt-th" id="sk-extracted">
        <span>{t('source-extracted')}</span>
      </h2>
      {note && (
        <p className="sk-note" data-state={curator} role="status">
          {(curator === 'running' || curator === 'queued') && (
            <span className="sk-pulse" aria-hidden />
          )}
          {note}
        </p>
      )}
      {items.length > 0 && (
        <ul className="sk-items">
          {items.map((item) => {
            const citation = item.citations[0];
            const label = itemLabel(t, item, people);
            return (
              <li key={item.id} className="sk-item">
                <span className="sk-type">{label}</span>
                <span className="sk-text">
                  {item.text}
                  {citation && (
                    <>
                      {' '}
                      <CitationJump citation={citation} onCite={onCite} />
                    </>
                  )}
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </motion.section>
  );
}

/** The minute of a quote in a meeting, or a link to the passage of a note. */
function CitationJump({
  citation,
  onCite,
}: {
  citation: Citation;
  onCite: (citation: Citation) => void;
}) {
  const { t } = useI18n();
  const atMs = citation.atMs;
  if (atMs !== null) {
    const time = formatClock(atMs);
    return (
      <Button
        className="sk-ts"
        aria-label={t('meeting-jump', { time })}
        onPress={() => onCite(citation)}
      >
        {time}
      </Button>
    );
  }
  return (
    <Button
      className="sk-ts"
      aria-label={t('source-open-passage', { quote: plainQuote(citation.quote) })}
      onPress={() => onCite(citation)}
    >
      {t('history-passage')}
    </Button>
  );
}

/** A project chip that opens the project page. */
export function ProjectChip({
  project,
  onOpen,
}: {
  project: Pick<Project, 'id' | 'name' | 'icon' | 'color'>;
  onOpen: (projectId: string) => void;
}) {
  return (
    <Button className="chip src-pchip sk-chip" onPress={() => onOpen(project.id)}>
      <span className={`src-pic ${projectColorClass(project.color)}`} aria-hidden>
        <ProjectIcon name={project.icon} />
      </span>
      <span className="src-pname">{project.name}</span>
    </Button>
  );
}

/**
 * The tile of what a source is linked to: its projects, which the user can add and remove
 * (each a change with *Undo*), and the people it mentions.
 */
export function LinksTile({
  sourceId,
  knowledge,
  projects,
  onChanged,
  onNotice,
  onOpenProject,
  onOpenPerson,
}: {
  sourceId: string;
  knowledge: SourceKnowledge | null;
  /** Every project, to add one. */
  projects: readonly Project[];
  /** The links changed: read the source's knowledge and the projects again. */
  onChanged: () => void;
  onNotice: ShowNotice;
  onOpenProject: (projectId: string) => void;
  onOpenPerson: (personId: string) => void;
}) {
  const { t } = useI18n();
  const announce = useChangeNotice(onNotice, onChanged);
  if (!knowledge) return null;
  const linked = new Set(knowledge.projects.map((project) => project.id));
  const others = projects.filter((project) => !project.archived && !linked.has(project.id));

  const link = (project: Project) => {
    assignSourceProject(sourceId, project.id)
      .then((change) => announce(t('source-project-linked', { name: project.name }), change))
      .catch((error: unknown) => {
        console.error('Cannot link the project', error);
        onNotice(t('source-project-failed'));
      });
  };
  const unlink = (project: Project) => {
    unassignSourceProject(sourceId, project.id)
      .then((change) => announce(t('source-project-unlinked', { name: project.name }), change))
      .catch((error: unknown) => {
        console.error('Cannot unlink the project', error);
        onNotice(t('source-project-failed'));
      });
  };

  return (
    <motion.section className="mt-tile" variants={rise} aria-labelledby="sk-links">
      <h2 className="mt-th" id="sk-links">
        <span>{t('source-links')}</span>
      </h2>
      <h3 className="sk-label" id="sk-links-projects">
        {t('source-links-projects')}
      </h3>
      <ul className="sk-chips" aria-labelledby="sk-links-projects">
        {knowledge.projects.map((project) => (
          <li key={project.id} className="sk-chipw">
            <ProjectChip project={project} onOpen={onOpenProject} />
            <Hint label={t('source-project-unlink', { name: project.name })} placement="bottom">
              <Button
                className="sk-x"
                aria-label={t('source-project-unlink', { name: project.name })}
                onPress={() => unlink(project)}
              >
                <XIcon aria-hidden />
              </Button>
            </Hint>
          </li>
        ))}
        {others.length > 0 && (
          <li>
            <MenuTrigger>
              <Button className="chip sk-add" aria-label={t('source-project-add')}>
                <PlusIcon aria-hidden />
                {knowledge.projects.length === 0 ? t('source-project-add') : null}
              </Button>
              <Popover className="set-popover sk-pop" placement="bottom start">
                <Menu
                  className="set-listbox"
                  aria-label={t('source-project-add')}
                  items={others}
                  onAction={(key) => {
                    const project = others.find((option) => option.id === key);
                    if (project) link(project);
                  }}
                >
                  {(project) => (
                    <MenuItem
                      id={project.id}
                      className="set-option src-proj-option"
                      textValue={project.name}
                    >
                      <span className={`src-pic ${projectColorClass(project.color)}`} aria-hidden>
                        <ProjectIcon name={project.icon} />
                      </span>
                      <span className="src-pname">{project.name}</span>
                    </MenuItem>
                  )}
                </Menu>
              </Popover>
            </MenuTrigger>
          </li>
        )}
      </ul>
      {knowledge.projects.length === 0 && others.length === 0 && (
        <p className="sk-none">{t('source-links-no-projects')}</p>
      )}
      <h3 className="sk-label" id="sk-links-people">
        {t('source-links-people')}
      </h3>
      {knowledge.people.length === 0 ? (
        <p className="sk-none">{t('source-links-no-people')}</p>
      ) : (
        <ul className="sk-chips" aria-labelledby="sk-links-people">
          {knowledge.people.map((person) => {
            const name = personName(t, person);
            return (
              <li key={person.id}>
                <Button className="chip sk-chip sk-person" onPress={() => onOpenPerson(person.id)}>
                  <span className="pj-av pj-av-sm" aria-hidden>
                    {initials(name)}
                  </span>
                  {name}
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </motion.section>
  );
}
