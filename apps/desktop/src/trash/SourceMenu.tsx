import type { ReactNode } from 'react';
import { MenuItem, Text } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { TrashBlock } from '../notes/api';
import { FileArrowDownIcon, TrashIcon } from '../ui/icons';
import { MenuButton } from '../ui/MenuButton';
import './trash.css';
import '../ui/controls.css';

/**
 * The "…" menu of a meeting or a note page: *Save as Markdown…* when the page can, and
 * *Move to trash*. `blocked` is why it can't go there now, as the core says it (a meeting
 * that records or is transcribed); the item is then disabled, with the reason under it.
 */
export function SourceMenu({
  onTrash,
  onSaveMarkdown,
  blocked = null,
}: {
  onTrash: () => void;
  /** Saves the page as a Markdown file (#388). */
  onSaveMarkdown?: () => void;
  blocked?: TrashBlock | null;
}) {
  const { t } = useI18n();
  return (
    <MenuButton
      ariaLabel={t('source-menu')}
      hint={t('source-menu')}
      buttonClassName="icon-btn trash-more"
      popoverClassName="trash-menu-pop"
      menuProps={{
        'aria-label': t('source-menu'),
        disabledKeys: blocked ? ['trash'] : [],
        onAction: (key) => {
          if (key === 'trash') onTrash();
          if (key === 'markdown') onSaveMarkdown?.();
        },
      }}
    >
      {onSaveMarkdown && (
        <MenuItem
          id="markdown"
          className="set-option trash-menu-item"
          textValue={t('save-markdown')}
        >
          <FileArrowDownIcon aria-hidden />
          <span className="trash-menu-text">
            <Text slot="label">{t('save-markdown')}</Text>
          </span>
        </MenuItem>
      )}
      <TrashMenuItem blocked={blocked} />
    </MenuButton>
  );
}

/**
 * *Move to trash* in a menu of a source, with id `trash`: disabled by the menu's
 * `disabledKeys` when `blocked`, with the reason under it; `shortcut` shows its key.
 */
export function TrashMenuItem({
  blocked,
  shortcut,
}: {
  blocked: TrashBlock | null;
  shortcut?: ReactNode;
}) {
  const { t } = useI18n();
  return (
    <MenuItem id="trash" className="set-option trash-menu-item" textValue={t('trash-move')}>
      <TrashIcon aria-hidden />
      <span className="trash-menu-text">
        <Text slot="label">{t('trash-move')}</Text>
        {blocked && (
          <Text slot="description" className="trash-menu-why">
            {t(`trash-blocked-${blocked}`)}
          </Text>
        )}
      </span>
      {shortcut}
    </MenuItem>
  );
}
