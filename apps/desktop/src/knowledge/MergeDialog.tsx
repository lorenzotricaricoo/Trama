import { useState } from 'react';
import { Button, Dialog, Heading, Modal, ModalOverlay } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { SelectField, type Option } from '../settings/ui';

interface MergeDialogProps {
  isOpen: boolean;
  /** "Merge “Atlas” into…" */
  title: string;
  /** What merging does, and that it can be undone. */
  body: string;
  /** Label of the list of records to merge into. */
  intoLabel: string;
  /** The records it can be merged into. */
  options: readonly Option[];
  onMerge: (into: string) => void;
  onCancel: () => void;
}

/**
 * Asks which record to merge a project or a person into. Merging is a change the user can
 * undo, so the dialog explains rather than warns.
 */
export function MergeDialog({
  isOpen,
  title,
  body,
  intoLabel,
  options,
  onMerge,
  onCancel,
}: MergeDialogProps) {
  const { t } = useI18n();
  const [into, setInto] = useState<string | null>(null);
  const chosen = options.some((option) => option.id === into) ? into : null;
  return (
    <ModalOverlay
      className="set-overlay"
      isOpen={isOpen}
      isDismissable
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
    >
      <Modal className="set-modal">
        <Dialog className="set-dialog">
          <Heading slot="title" className="set-dialog-title">
            {title}
          </Heading>
          <div className="set-dialog-body">
            <p>{body}</p>
          </div>
          <SelectField
            label={intoLabel}
            options={options}
            value={chosen}
            onChange={setInto}
            placeholder={t('merge-choose')}
          />
          <div className="set-dialog-actions">
            <Button className="set-btn" onPress={onCancel}>
              {t('settings-cancel')}
            </Button>
            <Button
              className="set-btn"
              data-variant="primary"
              isDisabled={chosen === null}
              onPress={() => {
                if (chosen !== null) onMerge(chosen);
              }}
            >
              {t('merge-confirm')}
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
