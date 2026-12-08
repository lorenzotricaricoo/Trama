import { useState, type FormEvent } from 'react';
import { Button, Form, Heading, Label, TextArea, TextField } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { ModalDialog } from '../ui/Dialog';
import type { Item } from './api';
import '../settings/settings.css';
import '../ui/controls.css';

/**
 * Writes a note for the curator about one action, where there is no page to hold the
 * notes' composer (the Actions screen, #377). The dialog stays open, with what was typed,
 * until `onSave` resolves; a failure keeps the text to try again.
 */
export function ItemNoteDialog({
  item,
  onSave,
  onCancel,
}: {
  /** The action the note is about; the dialog is closed without one. */
  item: Item | null;
  onSave: (item: Item, text: string) => Promise<void>;
  onCancel: () => void;
}) {
  const { t } = useI18n();
  const [text, setText] = useState('');
  const [saving, setSaving] = useState(false);
  const clean = text.trim();
  const close = () => {
    setText('');
    onCancel();
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!item || !clean || saving) return;
    setSaving(true);
    onSave(item, clean)
      .then(() => setText(''))
      .catch(() => undefined)
      .finally(() => setSaving(false));
  };
  return (
    <ModalDialog isOpen={item !== null} onClose={close}>
      <Form className="pp-form" onSubmit={submit}>
        <Heading slot="title" className="set-dialog-title">
          {t('actions-note-title')}
        </Heading>
        <div className="set-dialog-body">
          <p>{t('actions-note-body', { text: item?.text ?? '' })}</p>
        </div>
        <TextField className="set-field" value={text} onChange={setText} autoFocus>
          <Label className="set-field-label">{t('note-label')}</Label>
          <TextArea className="set-input" rows={3} placeholder={t('note-placeholder-item')} />
        </TextField>
        <div className="set-dialog-actions">
          <Button className="set-btn" onPress={close}>
            {t('note-cancel')}
          </Button>
          <Button
            className="set-btn"
            data-variant="primary"
            type="submit"
            isDisabled={!clean || saving}
          >
            {t('note-save')}
          </Button>
        </div>
      </Form>
    </ModalDialog>
  );
}
