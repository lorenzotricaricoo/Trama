import { useImperativeHandle, useState, type KeyboardEvent, type Ref } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { PencilSimpleIcon } from '../ui/icons';

interface MeetingTitleProps {
  /** The stored title; empty until a summary or the user gives one. */
  title: string;
  /** What shows while the title is empty. */
  placeholder: string;
  /** Saves the title; an empty one gives the title back to the summaries. */
  onRename: (title: string) => Promise<void>;
  /** Accessible name of the field; the meeting title's by default. */
  label?: string;
  /** Lets a menu item start the editing. */
  ref?: Ref<EditableTitleHandle>;
  /** A second-level heading, for a record shown below the screen's own title. */
  secondary?: boolean;
}

export interface EditableTitleHandle {
  edit: () => void;
}

const tidy = (text: string) => text.split(/\s+/).filter(Boolean).join(' ');

/** The page title: a heading that turns into a field when pressed. */
export function MeetingTitle({
  title,
  placeholder,
  onRename,
  label,
  ref,
  secondary = false,
}: MeetingTitleProps) {
  const { t } = useI18n();
  const [draft, setDraft] = useState<string | null>(null);
  useImperativeHandle(ref, () => ({ edit: () => setDraft(title) }), [title]);

  const commit = () => {
    if (draft === null) return;
    const next = tidy(draft);
    setDraft(null);
    if (next !== title) void onRename(next);
  };

  const onKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      commit();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      setDraft(null);
    }
  };

  if (draft !== null) {
    return (
      <input
        className={`screen-title mt-title-input${secondary ? ' mt-title-2' : ''}`}
        value={draft}
        placeholder={placeholder}
        aria-label={label ?? t('meeting-title-label')}
        maxLength={200}
        onChange={(event) => setDraft(event.target.value)}
        onKeyDown={onKey}
        onBlur={commit}
        autoFocus
      />
    );
  }

  const Heading = secondary ? 'h2' : 'h1';
  return (
    <Heading
      className={`screen-title mt-title${secondary ? ' mt-title-2' : ''}`}
      data-untitled={!title || undefined}
    >
      <Button className="mt-title-btn" onPress={() => setDraft(title)}>
        {title || placeholder}
        <PencilSimpleIcon className="mt-title-pen" aria-hidden />
      </Button>
    </Heading>
  );
}
