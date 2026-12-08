import { useCallback, type ReactNode } from 'react';
import { Input, Label, NumberField, Radio, RadioGroup, Switch, Text } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { WarningIcon } from '../ui/icons';
import { errorCode, type StartupNotice } from './api';
import './settings.css';
import '../ui/controls.css';

/**
 * Shows `next` at once (optimistic), saves with `save`, and restores the previous value via
 * `rollback` if saving fails. `onError` surfaces the failure next to the control and is
 * cleared when a new change is applied. The value updates immediately instead of waiting for
 * the save to finish, which keeps the UI responsive.
 */
export async function saveOrRollback<T>({
  next,
  apply,
  rollback,
  save,
  onError,
}: {
  next: T;
  /** Show the new value at once. */
  apply: (next: T) => void;
  /** Put back the previous value when saving fails. */
  rollback: () => void;
  save: () => Promise<unknown>;
  onError: (code: string | null) => void;
}): Promise<void> {
  onError(null);
  apply(next);
  try {
    await save();
  } catch (error) {
    rollback();
    onError(errorCode(error));
  }
}

/** Translates an error code: a settings message, a provider message, or a generic one. */
export function useErrorText() {
  const { t, has } = useI18n();
  return useCallback(
    (code: string) => {
      const id = code.replace(/_/g, '-');
      for (const candidate of [`settings-error-${id}`, `provider-error-${id}`]) {
        if (has(candidate)) return t(candidate);
      }
      return t('settings-error-internal');
    },
    [t, has],
  );
}

/** A problem found at start, as a sentence (`settings-notice-<code>`). */
export function useNoticeText() {
  const { t } = useI18n();
  return useCallback(
    (notice: StartupNotice) =>
      t(`settings-notice-${notice.code.replace(/_/g, '-')}`, {
        path: notice.path ?? '',
        openLibrary: notice.openLibrary ?? '',
        found: notice.found ?? 0,
        supported: notice.supported ?? 0,
        // A backup's name never is `none`: the message selects on it.
        backup: notice.backup ?? 'none',
        backupsDir: notice.backupsDir ?? '',
      }),
    [t],
  );
}

/** An error shown next to what failed, announced by screen readers. */
export function ErrorText({ code }: { code: string | null }) {
  const errorText = useErrorText();
  if (code === null) return null;
  return (
    <p className="set-error" role="alert">
      <WarningIcon aria-hidden />
      <span>{errorText(code)}</span>
    </p>
  );
}

/** A row whose control is a switch on the right, as in the macOS settings. */
export function ToggleRow({
  label,
  description,
  isSelected,
  isDisabled,
  onChange,
}: {
  label: string;
  description?: ReactNode;
  isSelected: boolean;
  isDisabled?: boolean;
  onChange: (selected: boolean) => void;
}) {
  return (
    <Switch
      className="set-row set-toggle"
      isSelected={isSelected}
      isDisabled={isDisabled}
      onChange={onChange}
    >
      <span className="set-row-text">
        <span className="set-row-label">{label}</span>
        {description && <span className="set-row-desc">{description}</span>}
      </span>
      <span className="set-switch-track" aria-hidden>
        <span className="set-switch-thumb" />
      </span>
    </Switch>
  );
}

/** A choice among a few options, shown as segments (the macOS segmented control). */
export function Segmented<T extends string>({
  label,
  options,
  value,
  onChange,
  labelHidden,
}: {
  label: string;
  options: readonly { id: T; label: ReactNode }[];
  value: T;
  onChange: (value: T) => void;
  labelHidden?: boolean;
}) {
  return (
    <RadioGroup
      className="set-radios"
      orientation="horizontal"
      value={value}
      onChange={(next) => onChange(next as T)}
      aria-label={labelHidden ? label : undefined}
    >
      {!labelHidden && <Label className="set-row-label">{label}</Label>}
      <div className="set-segments">
        {options.map((option) => (
          <Radio key={option.id} value={option.id} className="set-segment">
            {option.label}
          </Radio>
        ))}
      </div>
    </RadioGroup>
  );
}

/** A number field whose empty value means "not set". */
export function OptionalNumber({
  label,
  labelHidden,
  description,
  value,
  onChange,
  formatOptions,
  minValue = 0,
  autoFocus,
}: {
  label: string;
  labelHidden?: boolean;
  description?: string;
  value: number | null;
  onChange: (value: number | null) => void;
  formatOptions?: Intl.NumberFormatOptions;
  minValue?: number;
  autoFocus?: boolean;
}) {
  return (
    <NumberField
      className="set-field"
      value={value ?? NaN}
      onChange={(next) => onChange(Number.isNaN(next) ? null : next)}
      minValue={minValue}
      formatOptions={formatOptions}
      autoFocus={autoFocus}
      aria-label={labelHidden ? label : undefined}
    >
      {!labelHidden && <Label className="set-field-label">{label}</Label>}
      <Input className="set-input" />
      {description && (
        <Text slot="description" className="set-field-desc">
          {description}
        </Text>
      )}
    </NumberField>
  );
}
