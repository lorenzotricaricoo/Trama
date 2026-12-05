import type { ReactNode } from 'react';
import {
  Button,
  Label,
  ListBox,
  ListBoxItem,
  Popover,
  Select,
  SelectValue,
  Text,
  type Key,
} from 'react-aria-components';
import { CaretDownIcon } from './icons';
import './controls.css';

/** A group of settings: a title, an optional description, then its rows. */
export function Group({
  title,
  description,
  action,
  children,
}: {
  title: string;
  description?: ReactNode;
  /** A control beside the title, such as Refresh. */
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="set-group" aria-label={title}>
      <div className="set-group-head">
        <div className="set-group-text">
          <h2 className="set-group-title">{title}</h2>
          {description && <p className="set-group-desc">{description}</p>}
        </div>
        {action}
      </div>
      <div className="set-group-body">{children}</div>
    </section>
  );
}

/** One row of a group: the label and description on the left, the control on the right. */
export function Row({
  label,
  description,
  children,
  wide,
}: {
  label?: ReactNode;
  description?: ReactNode;
  children: ReactNode;
  /** The control goes under the text, across the whole width. */
  wide?: boolean;
}) {
  return (
    <div className="set-row" data-wide={wide || undefined}>
      {(label || description) && (
        <div className="set-row-text">
          {label && <div className="set-row-label">{label}</div>}
          {description && <div className="set-row-desc">{description}</div>}
        </div>
      )}
      <div className="set-row-control">{children}</div>
    </div>
  );
}

export interface Option {
  id: string;
  label: string;
}

/** A labelled select (React Aria), keyboard and VoiceOver friendly. */
export function SelectField({
  label,
  description,
  options,
  value,
  onChange,
  isDisabled,
  placeholder,
  mono,
  labelHidden,
}: {
  label: string;
  /** The label is shown elsewhere (by the row); it still names the control. */
  labelHidden?: boolean;
  description?: string;
  options: readonly Option[];
  value: string | null;
  onChange: (value: string) => void;
  isDisabled?: boolean;
  placeholder?: string;
  /** Values are identifiers (model names), shown in the monospaced font. */
  mono?: boolean;
}) {
  return (
    <Select
      className="set-select"
      data-mono={mono || undefined}
      selectedKey={value}
      onSelectionChange={(key: Key | null) => {
        if (key !== null) onChange(String(key));
      }}
      isDisabled={isDisabled}
      placeholder={placeholder}
      aria-label={labelHidden ? label : undefined}
    >
      {!labelHidden && <Label className="set-row-label">{label}</Label>}
      {description && (
        <Text slot="description" className="set-row-desc">
          {description}
        </Text>
      )}
      <Button className="set-select-btn">
        <SelectValue className="set-select-value" />
        <CaretDownIcon aria-hidden />
      </Button>
      <Popover className="set-popover">
        <ListBox className="set-listbox" items={options}>
          {(option) => (
            <ListBoxItem className="set-option" id={option.id} textValue={option.label}>
              {option.label}
            </ListBoxItem>
          )}
        </ListBox>
      </Popover>
    </Select>
  );
}
