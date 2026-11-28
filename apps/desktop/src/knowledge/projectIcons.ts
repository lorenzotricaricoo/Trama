import { createElement } from 'react';
import {
  BookOpenIcon,
  ChartLineUpIcon,
  CloudArrowUpIcon,
  CompassIcon,
  CubeIcon,
  FlaskIcon,
  FolderSimpleIcon,
  GlobeHemisphereWestIcon,
  HandshakeIcon,
  LightningIcon,
  PuzzlePieceIcon,
  RocketLaunchIcon,
  ShieldCheckIcon,
  type Icon,
} from '../ui/icons';
import type { ProjectColor } from './api';

/** The icons a project can have, by Phosphor name, with the message id of their name. */
export const PROJECT_ICONS: readonly { name: string; label: string; icon: Icon }[] = [
  { name: 'globe-hemisphere-west', label: 'project-icon-globe', icon: GlobeHemisphereWestIcon },
  { name: 'cloud-arrow-up', label: 'project-icon-cloud', icon: CloudArrowUpIcon },
  { name: 'handshake', label: 'project-icon-handshake', icon: HandshakeIcon },
  { name: 'rocket-launch', label: 'project-icon-rocket', icon: RocketLaunchIcon },
  { name: 'compass', label: 'project-icon-compass', icon: CompassIcon },
  { name: 'cube', label: 'project-icon-cube', icon: CubeIcon },
  { name: 'lightning', label: 'project-icon-lightning', icon: LightningIcon },
  { name: 'flask', label: 'project-icon-flask', icon: FlaskIcon },
  { name: 'shield-check', label: 'project-icon-shield', icon: ShieldCheckIcon },
  { name: 'chart-line-up', label: 'project-icon-chart', icon: ChartLineUpIcon },
  { name: 'book-open', label: 'project-icon-book', icon: BookOpenIcon },
  { name: 'puzzle-piece', label: 'project-icon-puzzle', icon: PuzzlePieceIcon },
];

/** The icon of a project: its own, or a folder when it has none (or one not offered here). */
export function projectIcon(name: string | null): Icon {
  return PROJECT_ICONS.find((entry) => entry.name === name)?.icon ?? FolderSimpleIcon;
}

/** The icon of a project, decorative: the name is always next to it. */
export function ProjectIcon({ name }: { name: string | null }) {
  return createElement(projectIcon(name), { 'aria-hidden': true });
}

/** The class that sets `--pc`; projects without a colour take the first one. */
export function projectColorClass(color: ProjectColor | null): string {
  return `t-${color ?? 'pc1'}`;
}

/** Message ids of the colour names, in the order of the tokens. */
export const COLOR_LABELS: Record<ProjectColor, string> = {
  pc1: 'project-color-coral',
  pc2: 'project-color-azure',
  pc3: 'project-color-violet',
  pc4: 'project-color-green',
  pc5: 'project-color-amber',
  pc6: 'project-color-pink',
};
