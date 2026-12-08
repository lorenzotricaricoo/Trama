import { useState } from 'react';
import {
  Button,
  Checkbox,
  Form,
  Heading,
  Input,
  Label,
  Text,
  TextField,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { ModalDialog } from '../ui/Dialog';
import { CheckIcon } from '../ui/icons';
import { api, errorCode, fromMicros, toMicros, type Provider, type ProviderModel } from './api';
import { ErrorText, OptionalNumber } from './ui';
import './settings.css';
import '../ui/controls.css';

export function ModelDialog({
  providerId,
  model,
  currency,
  onClose,
  onSaved,
}: {
  providerId: string;
  model: ProviderModel | 'new' | null;
  currency: string;
  onClose: () => void;
  onSaved: (model: ProviderModel) => void;
}) {
  const { t } = useI18n();
  const existing = model !== null && model !== 'new' ? model : null;
  const [modelId, setModelId] = useState(existing?.modelId ?? '');
  const [context, setContext] = useState(existing?.contextTokensOverride ?? null);
  const [output, setOutput] = useState(existing?.maxOutputTokensOverride ?? null);
  const [input, setInput] = useState(fromMicros(existing?.inputPriceMicros ?? null));
  const [reply, setReply] = useState(fromMicros(existing?.outputPriceMicros ?? null));
  // The provider's own word (`low`, `off`): sent as it is, so it is free text.
  const [reasoning, setReasoning] = useState(existing?.reasoningEffort ?? '');
  const [error, setError] = useState<string | null>(null);
  const money = { style: 'currency', currency } as const;
  const tokens = { maximumFractionDigits: 0 } as const;

  const save = async () => {
    setError(null);
    try {
      const saved = await api.setModelSettings({
        providerId,
        modelId: modelId.trim(),
        contextTokens: context,
        maxOutputTokens: output,
        inputPriceMicros: toMicros(input),
        outputPriceMicros: toMicros(reply),
        reasoningEffort: reasoning.trim() || null,
      });
      onSaved(saved);
    } catch (err) {
      setError(errorCode(err));
    }
  };

  return (
    <ModalDialog isOpen={model !== null} onClose={onClose}>
      <Heading slot="title" className="set-dialog-title">
        {existing
          ? t('settings-model-dialog-edit', { model: existing.modelId })
          : t('settings-model-dialog-add')}
      </Heading>
      <Form
        className="set-form"
        onSubmit={(event) => {
          event.preventDefault();
          void save();
        }}
      >
        {!existing && (
          <TextField
            className="set-field"
            value={modelId}
            onChange={setModelId}
            isRequired
            autoFocus
          >
            <Label className="set-field-label">{t('settings-model-id')}</Label>
            <Input className="set-input set-mono" />
          </TextField>
        )}
        <div className="set-form-grid">
          <OptionalNumber
            label={t('settings-model-context')}
            description={
              existing?.catalogContextTokens
                ? t('settings-model-from-catalog', { value: existing.catalogContextTokens })
                : undefined
            }
            value={context}
            onChange={setContext}
            formatOptions={tokens}
            minValue={1}
            autoFocus={Boolean(existing)}
          />
          <OptionalNumber
            label={t('settings-model-output')}
            description={
              existing?.catalogMaxOutputTokens
                ? t('settings-model-from-catalog', { value: existing.catalogMaxOutputTokens })
                : undefined
            }
            value={output}
            onChange={setOutput}
            formatOptions={tokens}
            minValue={1}
          />
          <OptionalNumber
            label={t('settings-model-input-price')}
            value={input}
            onChange={setInput}
            formatOptions={money}
          />
          <OptionalNumber
            label={t('settings-model-output-price')}
            value={reply}
            onChange={setReply}
            formatOptions={money}
          />
        </div>
        <p className="set-field-desc">{t('settings-model-dialog-hint')}</p>
        <TextField className="set-field" value={reasoning} onChange={setReasoning}>
          <Label className="set-field-label">{t('settings-model-reasoning')}</Label>
          <Input
            className="set-input set-mono"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
          />
          <Text slot="description" className="set-field-desc">
            {t('settings-model-reasoning-desc')}
          </Text>
        </TextField>
        <ErrorText code={error} />
        <div className="set-dialog-actions">
          <Button className="set-btn" onPress={onClose}>
            {t('settings-cancel')}
          </Button>
          <Button className="set-btn" data-variant="primary" type="submit">
            {t('settings-save')}
          </Button>
        </div>
      </Form>
    </ModalDialog>
  );
}

export function ProviderDialog({
  provider,
  onClose,
  onSaved,
}: {
  provider: Provider | 'new' | null;
  onClose: () => void;
  onSaved: (provider: Provider) => void;
}) {
  const { t } = useI18n();
  const existing = provider !== null && provider !== 'new' ? provider : null;
  const [name, setName] = useState(existing?.name ?? '');
  const [baseUrl, setBaseUrl] = useState(existing?.baseUrl ?? '');
  const [needsKey, setNeedsKey] = useState(existing?.needsKey ?? true);
  const [apiKey, setApiKey] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const save = async () => {
    setSaving(true);
    setError(null);
    const input = { name, baseUrl, needsKey, apiKey: apiKey.trim() || undefined };
    try {
      const saved = existing
        ? await api.updateProvider(existing.id, input)
        : await api.addProvider(input);
      setApiKey('');
      onSaved(saved);
    } catch (err) {
      setError(errorCode(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <ModalDialog isOpen={provider !== null} onClose={onClose}>
      <Heading slot="title" className="set-dialog-title">
        {existing
          ? t('settings-provider-dialog-edit', { name: existing.name })
          : t('settings-provider-dialog-add')}
      </Heading>
      <Form
        className="set-form"
        onSubmit={(event) => {
          event.preventDefault();
          void save();
        }}
      >
        <TextField className="set-field" value={name} onChange={setName} isRequired autoFocus>
          <Label className="set-field-label">{t('settings-provider-name')}</Label>
          <Input className="set-input" />
        </TextField>
        <TextField
          className="set-field"
          value={baseUrl}
          onChange={setBaseUrl}
          isRequired
          type="url"
        >
          <Label className="set-field-label">{t('settings-provider-url')}</Label>
          <Input className="set-input set-mono" spellCheck={false} />
          <Text slot="description" className="set-field-desc">
            {t('settings-provider-url-desc')}
          </Text>
        </TextField>
        {!existing && (
          <Checkbox className="set-check" isSelected={needsKey} onChange={setNeedsKey}>
            <span className="set-check-box" aria-hidden>
              {needsKey && <CheckIcon weight="bold" />}
            </span>
            {t('settings-provider-needs-key')}
          </Checkbox>
        )}
        {needsKey && (
          <TextField
            className="set-field"
            value={apiKey}
            onChange={setApiKey}
            type="password"
            autoComplete="off"
          >
            <Label className="set-field-label">{t('settings-provider-key')}</Label>
            <Input className="set-input set-mono" spellCheck={false} />
            <Text slot="description" className="set-field-desc">
              {existing?.hasKey
                ? t('settings-provider-key-replace')
                : t('settings-provider-key-desc')}
            </Text>
          </TextField>
        )}
        <ErrorText code={error} />
        <div className="set-dialog-actions">
          <Button className="set-btn" onPress={onClose}>
            {t('settings-cancel')}
          </Button>
          <Button className="set-btn" data-variant="primary" type="submit" isPending={saving}>
            {existing ? t('settings-save') : t('settings-provider-add-confirm')}
          </Button>
        </div>
      </Form>
    </ModalDialog>
  );
}
