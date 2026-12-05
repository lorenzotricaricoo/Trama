import type { ReactNode } from 'react';
import { Button, Dialog, Heading, Modal, ModalOverlay } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import './controls.css';

/**
 * A modal dialog over the window: the overlay, the modal and the dialog of React Aria with
 * the classes of its kind. `set` is the centred dialog of Settings and of the pages' forms
 * (`set-overlay`, `set-modal`, `set-dialog`, in `controls.css`); the others are styled where
 * they are used: `hd`, the drawer of a page's history and versions; `welcome`, the curator's
 * welcome; `cmd`, the command bar.
 */
export function ModalDialog({
  kind = 'set',
  isOpen = true,
  isDismissable = true,
  isExiting,
  onClose,
  backdrop,
  frame = (dialog) => dialog,
  dialogClassName = `${kind}-dialog`,
  role,
  label,
  children,
}: {
  kind?: 'set' | 'hd' | 'welcome' | 'cmd';
  isOpen?: boolean;
  /** Closes on a click outside and on Esc. */
  isDismissable?: boolean;
  /** Keeps it mounted while it animates away. */
  isExiting?: boolean;
  /** Asked to close: Esc, a click outside. */
  onClose: () => void;
  /** Shown under the modal, inside the overlay (the command bar's scrim). */
  backdrop?: ReactNode;
  /** Wraps the dialog inside the modal (the command bar's animation). */
  frame?: (dialog: ReactNode) => ReactNode;
  dialogClassName?: string;
  role?: 'dialog' | 'alertdialog';
  /** The dialog's accessible name, when no heading names it. */
  label?: string;
  children: ReactNode;
}) {
  return (
    <ModalOverlay
      className={`${kind}-overlay`}
      isOpen={isOpen}
      isDismissable={isDismissable}
      isExiting={isExiting}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      {backdrop}
      <Modal className={`${kind}-modal`}>
        {frame(
          <Dialog className={dialogClassName} role={role} aria-label={label}>
            {children}
          </Dialog>,
        )}
      </Modal>
    </ModalOverlay>
  );
}

/** A modal that asks to confirm an action, with the destructive choice styled as such. */
export function ConfirmDialog({
  isOpen,
  title,
  body,
  confirm,
  destructive,
  onConfirm,
  onCancel,
}: {
  isOpen: boolean;
  title: string;
  body: ReactNode;
  confirm: string;
  destructive?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const { t } = useI18n();
  return (
    <ModalDialog isOpen={isOpen} onClose={onCancel} role="alertdialog">
      <Heading slot="title" className="set-dialog-title">
        {title}
      </Heading>
      <div className="set-dialog-body">{body}</div>
      <div className="set-dialog-actions">
        <Button className="set-btn" onPress={onCancel} autoFocus>
          {t('settings-cancel')}
        </Button>
        <Button
          className="set-btn"
          data-variant={destructive ? 'danger' : 'primary'}
          onPress={onConfirm}
        >
          {confirm}
        </Button>
      </div>
    </ModalDialog>
  );
}
