import { Button, Menu, MenuItem, MenuTrigger, Popover, Text } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { TrashBlock } from '../notes/api';
import '../settings/settings.css';
import { Hint } from '../ui/Hint';
import { DotsThreeIcon, TrashIcon } from '../ui/icons';
import './trash.css';

/**
 * The "…" menu of a meeting or a note page: *Move to trash*. `blocked` is why it can't go
 * there now, as the core says it (a meeting that records or is transcribed); the item is
 * then disabled, with the reason under it.
 */
export function SourceMenu({
  onTrash,
  blocked = null,
}: {
  onTrash: () => void;
  blocked?: TrashBlock | null;
}) {
  const { t } = useI18n();
  return (
    <MenuTrigger>
      <Hint label={t('source-menu')} placement="bottom">
        <Button className="icon-btn trash-more" aria-label={t('source-menu')}>
          <DotsThreeIcon aria-hidden />
        </Button>
      </Hint>
      <Popover className="set-popover trash-menu-pop" placement="bottom end">
        <Menu
          className="set-listbox"
          aria-label={t('source-menu')}
          disabledKeys={blocked ? ['trash'] : []}
          onAction={(key) => {
            if (key === 'trash') onTrash();
          }}
        >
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
          </MenuItem>
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}
