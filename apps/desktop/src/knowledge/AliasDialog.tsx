import { useState, type FormEvent } from 'react';
import { Button, Form, Heading, Input, Label, TextField } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { ModalDialog } from '../ui/Dialog';
import '../settings/settings.css';
import '../ui/controls.css';

interface AliasDialogProps {
  isOpen: boolean;
  /** The person's name, as the page shows it. */
  name: string;
  onAdd: (alias: string) => void;
  onCancel: () => void;
}

/** Asks for another name a person goes by: a first name, a nickname, another spelling. */
export function AliasDialog({ isOpen, name, onAdd, onCancel }: AliasDialogProps) {
  const { t } = useI18n();
  const [alias, setAlias] = useState('');
  const clean = alias.trim();
  const close = () => {
    setAlias('');
    onCancel();
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!clean) return;
    setAlias('');
    onAdd(clean);
  };
  return (
    <ModalDialog isOpen={isOpen} onClose={close}>
      <Form className="pp-form" onSubmit={submit}>
        <Heading slot="title" className="set-dialog-title">
          {t('person-alias-title', { name })}
        </Heading>
        <div className="set-dialog-body">
          <p>{t('person-alias-body', { name })}</p>
        </div>
        <TextField className="set-field" value={alias} onChange={setAlias} autoFocus>
          <Label className="set-field-label">{t('person-alias-field')}</Label>
          <Input className="set-input" maxLength={80} />
        </TextField>
        <div className="set-dialog-actions">
          <Button className="set-btn" onPress={close}>
            {t('settings-cancel')}
          </Button>
          <Button className="set-btn" data-variant="primary" type="submit" isDisabled={!clean}>
            {t('person-alias-confirm')}
          </Button>
        </div>
      </Form>
    </ModalDialog>
  );
}
