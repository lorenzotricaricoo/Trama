import { memo } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { Project } from '../knowledge/api';
import { ProjectIcon, projectColorClass } from '../knowledge/projectIcons';

/** Project chips shown in a row before "+N". */
const MAX_CHIPS = 2;

/**
 * A project as a chip: its icon in its colour, and its name. With `onOpen` it is a button
 * that opens the project page (`sk-chip`, on the pages of a source); without, a label in a
 * list.
 */
export function ProjectChip({
  project,
  onOpen,
}: {
  project: Pick<Project, 'id' | 'name' | 'icon' | 'color'>;
  onOpen?: (projectId: string) => void;
}) {
  const content = (
    <>
      <span className={`src-pic ${projectColorClass(project.color)}`} aria-hidden>
        <ProjectIcon name={project.icon} />
      </span>
      <span className="src-pname">{project.name}</span>
    </>
  );
  return onOpen ? (
    <Button className="chip src-pchip sk-chip" onPress={() => onOpen(project.id)}>
      {content}
    </Button>
  ) : (
    <span className="chip src-pchip">{content}</span>
  );
}

/** The projects of a source as chips (icon in the project's colour, name), or "no project". */
export const ProjectChips = memo(function ProjectChips({
  ids,
  projects,
  max = MAX_CHIPS,
}: {
  ids: readonly string[] | undefined;
  projects: ReadonlyMap<string, Project>;
  /** Chips shown before "+N". */
  max?: number;
}) {
  const { t } = useI18n();
  // Unknown until the list says; a project not read yet is left out.
  if (ids === undefined) return <span className="src-projects" />;
  const known = ids.flatMap((id) => projects.get(id) ?? []);
  if (known.length === 0) {
    return (
      <span className="src-projects">
        <span className="chip src-pchip src-pchip-none">
          <span className="src-pdot" aria-hidden />
          {t('sources-no-project')}
        </span>
      </span>
    );
  }
  const shown = known.slice(0, max);
  const more = known.length - shown.length;
  return (
    <span className="src-projects">
      {shown.map((project) => (
        <ProjectChip key={project.id} project={project} />
      ))}
      {more > 0 && (
        <span
          className="chip src-pchip src-pmore"
          title={known
            .slice(max)
            .map((project) => project.name)
            .join(', ')}
        >
          {t('sources-projects-more', { count: more })}
        </span>
      )}
    </span>
  );
});
