import { useRef } from 'react';
import { createPortal } from 'react-dom';
import { Keyboard, Menu, MenuItem, Popover, Text } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { SourceRow } from '../notes/api';
import '../settings/settings.css';
import { KEY_SYMBOLS } from '../shell/shortcuts';
import { ArrowSquareOutIcon, TrashIcon } from '../ui/icons';
import './trash.css';
import '../ui/controls.css';

/** Where the context menu of a row opens, and for which source. */
export interface ContextMenuAt {
  row: SourceRow;
  x: number;
  y: number;
}

/**
 * Finds the source of the row an event happened in (rows carry `data-source-id`), among
 * `rows`.
 */
export function rowOfEvent<T extends { id: string }>(
  target: EventTarget | null,
  rows: readonly T[],
): T | null {
  if (!(target instanceof Element)) return null;
  const id = target.closest('[data-source-id]')?.getAttribute('data-source-id');
  return rows.find((row) => row.id === id) ?? null;
}

/**
 * The context menu of a row in Sources (right click, the context menu key or ⇧F10): open
 * the source, or move it to the trash (also ⌫ on the row). A meeting that records or is
 * transcribed can't go to the trash: the item is disabled, with the reason.
 */
export function SourceContextMenu({
  at,
  onClose,
  onOpen,
  onTrash,
}: {
  at: ContextMenuAt | null;
  onClose: () => void;
  onOpen: (row: SourceRow) => void;
  onTrash: (row: SourceRow) => void;
}) {
  const { t } = useI18n();
  const anchor = useRef<HTMLSpanElement>(null);
  const blocked = at?.row.trashBlocked ?? null;
  return (
    <>
      {/* In the body: a transformed screen would move a fixed element with it. */}
      {createPortal(
        <span
          ref={anchor}
          className="trash-anchor"
          style={{ left: at?.x ?? 0, top: at?.y ?? 0 }}
          aria-hidden
        />,
        document.body,
      )}
      <Popover
        className="set-popover trash-menu-pop"
        triggerRef={anchor}
        isOpen={at !== null}
        onOpenChange={(open) => {
          if (!open) onClose();
        }}
        placement="bottom start"
        offset={2}
      >
        <Menu
          className="set-listbox"
          aria-label={t('source-menu')}
          autoFocus="first"
          disabledKeys={blocked ? ['trash'] : []}
          onAction={(key) => {
            const row = at?.row;
            onClose();
            if (!row) return;
            if (key === 'open') onOpen(row);
            if (key === 'trash') onTrash(row);
          }}
        >
          <MenuItem
            id="open"
            className="set-option trash-menu-item"
            textValue={t('source-menu-open')}
          >
            <ArrowSquareOutIcon aria-hidden />
            <span className="trash-menu-text">
              <Text slot="label">{t('source-menu-open')}</Text>
            </span>
          </MenuItem>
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
            <Keyboard className="kbd trash-menu-kbd">{KEY_SYMBOLS.backspace}</Keyboard>
          </MenuItem>
        </Menu>
      </Popover>
    </>
  );
}
