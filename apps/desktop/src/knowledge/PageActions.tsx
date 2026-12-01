import type { ReactNode } from 'react';
import { Button, Menu, MenuItem, MenuTrigger, Popover, type Key } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { Hint } from '../ui/Hint';
import {
  ChatTeardropTextIcon,
  ClockCounterClockwiseIcon,
  DotsThreeIcon,
  type Icon,
} from '../ui/icons';

/** An entry of a page's "More" menu. */
export interface PageMenuItem {
  id: string;
  icon: Icon;
  label: string;
}

/**
 * The actions of a project or person page (FE-06): write a note for the curator, the
 * history with its count, what the page adds (`children`), and the "More" menu.
 */
export function PageActions({
  history,
  onWrite,
  onHistory,
  menu,
  disabled = [],
  onMenu,
  children,
}: {
  /** Changes in the page's history. */
  history: number;
  onWrite: () => void;
  onHistory: () => void;
  menu: readonly PageMenuItem[];
  /** Entries of the menu that can't be picked now. */
  disabled?: readonly string[];
  onMenu: (id: Key) => void;
  children?: ReactNode;
}) {
  const { t } = useI18n();
  return (
    <div className="pj-acts">
      <Button className="btn" onPress={onWrite}>
        <ChatTeardropTextIcon aria-hidden />
        {t('note-write')}
      </Button>
      <Button className="btn" onPress={onHistory}>
        <ClockCounterClockwiseIcon aria-hidden />
        {t('project-history')}
        <span className="pj-count">{history}</span>
      </Button>
      {children}
      <MenuTrigger>
        <Hint label={t('project-more')} placement="bottom">
          <Button className="icon-btn pj-more" aria-label={t('project-more')}>
            <DotsThreeIcon aria-hidden />
          </Button>
        </Hint>
        <Popover className="set-popover pj-menu-pop" placement="bottom end">
          <Menu className="set-listbox" onAction={onMenu} disabledKeys={disabled}>
            {menu.map((entry) => (
              <MenuItem key={entry.id} id={entry.id} className="set-option pj-menu-item">
                <entry.icon aria-hidden />
                {entry.label}
              </MenuItem>
            ))}
          </Menu>
        </Popover>
      </MenuTrigger>
    </div>
  );
}
