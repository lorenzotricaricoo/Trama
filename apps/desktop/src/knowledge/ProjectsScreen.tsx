import { motion, type Variants } from 'motion/react';
import { GridList, GridListItem } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { duration, ease } from '../motion';
import { FoldersIcon } from '../ui/icons';
import { EmptyState } from '../ui/EmptyState';
import { ReadFailed } from '../ui/ReadFailed';
import type { ProjectRow } from './api';
import { ProjectIcon, projectColorClass } from './projectIcons';
import './knowledge.css';

interface ProjectsScreenProps {
  /** Null while the first read runs, and when it failed. */
  projects: readonly ProjectRow[] | null;
  /**
   * The list could not be read: it shows as failed, never as empty (FE-08); a read again
   * that failed shows a line above the list read before.
   */
  failed?: boolean;
  onRetry?: () => void;
  onOpenProject: (id: string) => void;
}

const list: Variants = { show: { transition: { staggerChildren: 0.05, delayChildren: 0.03 } } };
const rise: Variants = {
  hide: { opacity: 0, y: 10 },
  show: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
};

/**
 * The less certain items of a count, as a quiet "+41" right after the number (#336); the
 * full words are its name and its tooltip. Nothing for zero.
 */
function LessCertainBeside({ count }: { count: number }) {
  const { t } = useI18n();
  if (count === 0) return null;
  const words = t('less-certain-count', { count });
  return (
    <span className="pj-stat-plus" role="img" aria-label={words} title={words}>
      +{count}
    </span>
  );
}

/** Projects (flow F6): a card for each confirmed project, with its counts. */
export function ProjectsScreen({
  projects,
  failed = false,
  onRetry = () => undefined,
  onOpenProject,
}: ProjectsScreenProps) {
  const { t } = useI18n();
  return (
    <motion.div className="screen" variants={list} initial="hide" animate="show">
      <motion.header className="screen-top" variants={rise}>
        <h1 className="screen-title">{t('projects-title')}</h1>
        <p className="screen-desc">{t('projects-desc')}</p>
      </motion.header>
      {failed && projects === null && (
        <ReadFailed
          variant="screen"
          icon={<FoldersIcon />}
          title={t('projects-load-failed')}
          onRetry={onRetry}
        />
      )}
      {failed && projects !== null && (
        <ReadFailed variant="line" title={t('projects-reload-failed')} onRetry={onRetry} />
      )}
      {projects !== null &&
        (projects.length === 0 ? (
          <EmptyState
            variants={rise}
            label={t('projects-empty-title')}
            icon={<FoldersIcon />}
            title={t('projects-empty-title')}
            body={t('projects-empty-body')}
          />
        ) : (
          <motion.div className="pj-list-wrap" variants={rise}>
            <GridList
              className="pj-list"
              aria-label={t('projects-title')}
              layout="grid"
              items={projects}
              onAction={(key) => onOpenProject(String(key))}
            >
              {(project) => {
                return (
                  <GridListItem id={project.id} className="pj-card" textValue={project.name}>
                    <span className="pj-card-head">
                      <span className={`pj-big ${projectColorClass(project.color)}`} aria-hidden>
                        <ProjectIcon name={project.icon} />
                      </span>
                      {project.archived && <span className="chip">{t('project-archived')}</span>}
                    </span>
                    <span className="pj-card-name">{project.name}</span>
                    <span className="pj-card-goal">{project.description}</span>
                    <span className="pj-stats">
                      <span>
                        <b className="pj-stat-n">
                          {project.decisions}
                          <LessCertainBeside count={project.lessCertainDecisions} />
                        </b>
                        {t('projects-stat-decisions', { count: project.decisions })}
                      </span>
                      <span>
                        <b className="pj-stat-n">
                          {project.openActions}
                          <LessCertainBeside count={project.lessCertainOpenActions} />
                        </b>
                        {t('projects-stat-open-actions', { count: project.openActions })}
                      </span>
                      <span>
                        <b className="pj-stat-n">{project.sources}</b>
                        {t('projects-stat-sources', { count: project.sources })}
                      </span>
                    </span>
                  </GridListItem>
                );
              }}
            </GridList>
          </motion.div>
        ))}
    </motion.div>
  );
}
