import type { ReactElement, ReactNode } from 'react';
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

interface ProjectStyleFieldsProps {
  icon: string | null;
  color: ProjectColor | null;
  onChange: (changes: { icon?: string; color?: ProjectColor }) => void;
  /** Extra classes for the two groups, to lay them out elsewhere. */
  iconsClassName?: string;
  colorsClassName?: string;
  /** Shown between the two groups, e.g. a visible "Colour" label. */
  colorsLabel?: ReactNode;
}

/** The twelve icons and the six project colours, as two groups of toggle buttons. */
export function ProjectStyleFields({
  icon,
  color,
  onChange,
  iconsClassName = '',
  colorsClassName = '',
  colorsLabel,
}: ProjectStyleFieldsProps) {
  const { t } = useI18n();
  return (
    <>
      <ToggleButtonGroup
        className={`pj-pop-icons ${projectColorClass(color)} ${iconsClassName}`}
        aria-label={t('project-style-icon')}
        selectionMode="single"
        disallowEmptySelection
        selectedKeys={icon ? [icon] : []}
        onSelectionChange={(keys) => {
          const picked = first(keys);
          if (picked && picked !== icon) onChange({ icon: picked });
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
      {colorsLabel}
      <ToggleButtonGroup
        className={`pj-pop-colors ${colorsClassName}`}
        aria-label={t('project-style-color')}
        selectionMode="single"
        disallowEmptySelection
        selectedKeys={color ? [color] : []}
        onSelectionChange={(keys) => {
          const picked = first(keys) as ProjectColor | undefined;
          if (picked && picked !== color) onChange({ color: picked });
        }}
      >
        {PROJECT_COLORS.map((entry) => (
          <ToggleButton
            key={entry}
            id={entry}
            className={`pj-pop-color t-${entry}`}
            aria-label={t(COLOR_LABELS[entry])}
          />
        ))}
      </ToggleButtonGroup>
    </>
  );
}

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
          <ProjectStyleFields icon={project.icon} color={project.color} onChange={onChange} />
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}
