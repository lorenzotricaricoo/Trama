import { motion } from 'motion/react';
import type { KeyboardEvent } from 'react';
import { Button, Link } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { Project, ProjectColor } from '../knowledge/api';
import { ProjectStylePicker } from '../knowledge/ProjectStylePicker';
import { ProjectIcon, projectColorClass } from '../knowledge/projectIcons';
import { spring } from '../motion';
import { Hint } from '../ui/Hint';
import { MagnifyingGlassIcon, SidebarSimpleIcon, WarningIcon } from '../ui/icons';
import { NAV_ITEMS, type NavItem } from './navigation';
import { useRecordShortcutLabel } from './recordShortcut';
import { SHORTCUTS } from './shortcuts';

interface SidebarProps {
  active: NavItem['id'];
  /** The project whose page is open: its item in the list is the current one. */
  activeProjectId?: string;
  collapsed: boolean;
  /** A number shown on an item, for example the doubts waiting, the user's overdue actions. */
  counts?: Partial<Record<NavItem['id'], number>>;
  onNavigate: (screen: NavItem['id']) => void;
  /** Confirmed projects that are not archived, listed below the main items. */
  projects?: readonly Project[];
  /** The projects could not be read: a row says so, and reads them again. */
  projectsFailed?: boolean;
  onRetryProjects?: () => void;
  onOpenProject?: (id: string) => void;
  /** A new icon or colour picked for a project. */
  onProjectStyle?: (id: string, changes: { icon?: string; color?: ProjectColor }) => void;
  onToggle: () => void;
  onRecord: () => void;
  /** While recording, the button stops it and shows the time. */
  recording?: { label: string };
  onCommandBar: () => void;
}

/** Moves focus between the sidebar items with the arrow keys, Home and End. */
function onNavKeyDown(event: KeyboardEvent<HTMLElement>) {
  const keys = ['ArrowDown', 'ArrowUp', 'Home', 'End'];
  if (!keys.includes(event.key)) return;
  const items = Array.from(event.currentTarget.querySelectorAll<HTMLElement>('[data-nav-item]'));
  const index = items.findIndex((item) => item === document.activeElement);
  if (index < 0) return;
  event.preventDefault();
  const last = items.length - 1;
  const next = {
    ArrowDown: index === last ? 0 : index + 1,
    ArrowUp: index === 0 ? last : index - 1,
    Home: 0,
    End: last,
  }[event.key];
  items[next ?? index]?.focus();
}

export function Sidebar({
  active,
  activeProjectId,
  collapsed,
  counts = {},
  onNavigate,
  projects = [],
  projectsFailed = false,
  onRetryProjects,
  onOpenProject,
  onProjectStyle,
  onToggle,
  onRecord,
  recording,
  onCommandBar,
}: SidebarProps) {
  const { t } = useI18n();
  const recordShortcut = useRecordShortcutLabel();
  const toggleLabel = collapsed ? t('sidebar-expand') : t('sidebar-collapse');

  // On a project listed here, that project is the current item rather than Projects.
  const pinned = projects.some((project) => project.id === activeProjectId);
  const item = (nav: NavItem, shortcut?: string) => {
    const label = t(nav.label);
    const current = nav.id === active && !pinned;
    const Icon = nav.icon;
    const count = counts[nav.id] ?? 0;
    const counted = count > 0 ? t(nav.countLabel ?? 'nav-count', { label, count }) : label;
    return (
      <Hint key={nav.id} label={counted} shortcut={shortcut} isDisabled={!collapsed}>
        <Link
          className="side-item"
          data-nav-item
          aria-current={current ? 'page' : undefined}
          aria-label={count > 0 ? counted : undefined}
          onPress={() => onNavigate(nav.id)}
        >
          {current && (
            // One indicator that slides from item to item.
            <motion.span className="side-ind" layoutId="side-ind" transition={spring.soft} />
          )}
          <Icon className="side-ic" aria-hidden />
          <span className="side-label">{label}</span>
          {count > 0 && (
            // A new count pops once; the key restarts the animation.
            <span key={count} className="side-cnt" data-tone={nav.countTone} aria-hidden>
              {count}
            </span>
          )}
          {shortcut && (
            <kbd className="kbd side-kbd" aria-hidden>
              {shortcut}
            </kbd>
          )}
        </Link>
      </Hint>
    );
  };

  return (
    <aside className="side" data-collapsed={collapsed || undefined} aria-label={t('sidebar-label')}>
      {/* The empty room around the toggle moves the window, like the top bar. */}
      <div className="side-head" data-tauri-drag-region>
        <Hint
          label={toggleLabel}
          shortcut={SHORTCUTS.toggleSidebar.label}
          placement={collapsed ? 'end' : 'bottom'}
        >
          <Button className="side-toggle" aria-label={toggleLabel} onPress={onToggle}>
            <SidebarSimpleIcon aria-hidden />
          </Button>
        </Hint>
      </div>
      <div className="side-body">
        <Hint
          label={t('command-open')}
          shortcut={SHORTCUTS.commandBar.label}
          isDisabled={!collapsed}
        >
          <Button className="side-search" onPress={onCommandBar}>
            <MagnifyingGlassIcon className="side-ic" aria-hidden />
            <span className="side-label">{t('command-open')}</span>
            <kbd className="kbd side-kbd" aria-hidden>
              {SHORTCUTS.commandBar.label}
            </kbd>
          </Button>
        </Hint>
        <Hint
          label={recording ? t('record-stop-meeting') : t('record-meeting')}
          shortcut={recordShortcut ?? undefined}
          isDisabled={!collapsed && !recording}
        >
          <Button
            className="side-rec"
            data-recording={recording ? true : undefined}
            aria-label={recording ? t('record-stop-meeting') : undefined}
            onPress={onRecord}
          >
            <span className="side-recdot" aria-hidden />
            <span className="side-label">{recording ? recording.label : t('record-meeting')}</span>
            {recordShortcut && (
              <kbd className="kbd side-kbd" aria-hidden>
                {recordShortcut}
              </kbd>
            )}
          </Button>
        </Hint>
        <nav className="side-nav" aria-label={t('nav-label')} onKeyDown={onNavKeyDown}>
          {NAV_ITEMS.filter((nav) => nav.place === 'main').map((nav) => item(nav))}
          {(projects.length > 0 || projectsFailed) && (
            <div className="side-slabel" aria-hidden>
              {t('nav-projects')}
            </div>
          )}
          {projects.length > 0 && (
            <>
              {projects.map((project) => {
                const current = project.id === activeProjectId;
                const color = projectColorClass(project.color);
                return (
                  <div key={project.id} className="side-proj">
                    <Hint label={project.name} isDisabled={!collapsed}>
                      <Link
                        className="side-item"
                        data-nav-item
                        aria-current={current ? 'page' : undefined}
                        onPress={() => onOpenProject?.(project.id)}
                      >
                        {current && (
                          <motion.span
                            className="side-ind"
                            layoutId="side-ind"
                            transition={spring.soft}
                          />
                        )}
                        <span className={`side-ic side-pic ${color}`} aria-hidden>
                          <ProjectIcon name={project.icon} />
                        </span>
                        <span className="side-label">{project.name}</span>
                      </Link>
                    </Hint>
                    {!collapsed && onProjectStyle && (
                      <ProjectStylePicker
                        project={project}
                        onChange={(changes) => onProjectStyle(project.id, changes)}
                      >
                        <Button
                          className={`side-pic-btn ${color}`}
                          aria-label={t('project-style-open', { name: project.name })}
                        >
                          <ProjectIcon name={project.icon} />
                        </Button>
                      </ProjectStylePicker>
                    )}
                  </div>
                );
              })}
            </>
          )}
          {projectsFailed && (
            // The projects could not be read: say so rather than list none (FE-08). The
            // ones read before stay above it.
            <Hint label={t('nav-projects-failed')} isDisabled={!collapsed}>
              <Button className="side-item side-failed" onPress={onRetryProjects}>
                <WarningIcon className="side-ic" aria-hidden />
                <span className="side-label">{t('nav-projects-failed')}</span>
              </Button>
            </Hint>
          )}
          <div className="side-grow" />
          {NAV_ITEMS.filter((nav) => nav.place === 'bottom').map((nav) =>
            item(nav, nav.id === 'settings' ? SHORTCUTS.settings.label : undefined),
          )}
        </nav>
      </div>
    </aside>
  );
}
