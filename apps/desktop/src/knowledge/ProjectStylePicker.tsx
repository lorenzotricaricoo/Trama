import type { ReactElement } from 'react';
import {
  Dialog,
  DialogTrigger,
  Popover,
  ToggleButton,
  ToggleButtonGroup,
  type Key,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { PROJECT_COLORS, type Project, type ProjectColor } from './api';
import { COLOR_LABELS, PROJECT_ICONS, projectColorClass } from './projectIcons';
import './knowledge.css';

interface ProjectStylePickerProps {
  project: Pick<Project, 'name' | 'icon' | 'color'>;
  /** The button that opens the picker (a React Aria Button). */
  children: ReactElement;
  onChange: (changes: { icon?: string; color?: ProjectColor }) => void;
}

const first = (keys: Set<Key>) => {
  const [key] = [...keys];
  return key === undefined ? undefined : String(key);
};

/**
 * The icon and colour of a project, chosen in a popover: twelve icons and the six project
 * colours. Each choice applies at once, as a change the user can undo from the history.
 */
export function ProjectStylePicker({ project, children, onChange }: ProjectStylePickerProps) {
  const { t } = useI18n();
  const title = t('project-style-title', { name: project.name });
  return (
    <DialogTrigger>
      {children}
      <Popover className="pj-pop" placement="bottom start" offset={6}>
        <Dialog className="pj-pop-dialog" aria-label={title}>
          <div className="pj-pop-title" aria-hidden>
            {title}
          </div>
          <ToggleButtonGroup
            className={`pj-pop-icons ${projectColorClass(project.color)}`}
            aria-label={t('project-style-icon')}
            selectionMode="single"
            disallowEmptySelection
            selectedKeys={project.icon ? [project.icon] : []}
            onSelectionChange={(keys) => {
              const icon = first(keys);
              if (icon && icon !== project.icon) onChange({ icon });
            }}
          >
            {PROJECT_ICONS.map((entry) => (
              <ToggleButton
                key={entry.name}
                id={entry.name}
                className="pj-pop-icon"
                aria-label={t(entry.label)}
              >
                <entry.icon aria-hidden />
              </ToggleButton>
            ))}
          </ToggleButtonGroup>
          <ToggleButtonGroup
            className="pj-pop-colors"
            aria-label={t('project-style-color')}
            selectionMode="single"
            disallowEmptySelection
            selectedKeys={project.color ? [project.color] : []}
            onSelectionChange={(keys) => {
              const color = first(keys) as ProjectColor | undefined;
              if (color && color !== project.color) onChange({ color });
            }}
          >
            {PROJECT_COLORS.map((color) => (
              <ToggleButton
                key={color}
                id={color}
                className={`pj-pop-color t-${color}`}
                aria-label={t(COLOR_LABELS[color])}
              />
            ))}
          </ToggleButtonGroup>
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}
