import { useId, useState } from 'react';
import { Button, Input, Label, Tag, TagGroup, TagList, TextField } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { PlusIcon, XIcon } from '../ui/icons';
import type { Profile } from './api';
import './profile.css';
import '../settings/settings.css';
import '../ui/controls.css';

/**
 * The user's name, other names and role, as Settings › Profile, the onboarding and the
 * phase 2 welcome ask them. `onCommit` runs when a field is left or a name is added or
 * removed, for the forms that save as you go.
 */
export function ProfileFields({
  value,
  onChange,
  onCommit,
  showRole = true,
  autoFocus,
}: {
  value: Profile;
  onChange: (profile: Profile) => void;
  onCommit?: (profile: Profile) => void;
  showRole?: boolean;
  autoFocus?: boolean;
}) {
  const { t } = useI18n();
  const [alias, setAlias] = useState('');
  const hintId = useId();

  const addAlias = () => {
    const name = alias.trim();
    if (name === '') return;
    const known = [value.name, ...value.aliases].some(
      (existing) => existing.trim().toLowerCase() === name.toLowerCase(),
    );
    setAlias('');
    if (known) return;
    const next = { ...value, aliases: [...value.aliases, name] };
    onChange(next);
    onCommit?.(next);
  };

  const removeAliases = (keys: Set<string | number>) => {
    const next = { ...value, aliases: value.aliases.filter((name) => !keys.has(name)) };
    onChange(next);
    onCommit?.(next);
  };

  return (
    <div className="prof-fields">
      <div className="prof-grid" data-single={!showRole || undefined}>
        <TextField
          className="set-field"
          value={value.name}
          onChange={(name) => onChange({ ...value, name })}
          onBlur={() => onCommit?.(value)}
          autoComplete="name"
          autoFocus={autoFocus}
        >
          <Label className="set-field-label">{t('profile-name')}</Label>
          <Input className="set-input" placeholder={t('profile-name-placeholder')} />
        </TextField>
        {showRole && (
          <TextField
            className="set-field"
            value={value.role}
            onChange={(role) => onChange({ ...value, role })}
            onBlur={() => onCommit?.(value)}
            autoComplete="organization-title"
          >
            <Label className="set-field-label">{t('profile-role')}</Label>
            <Input className="set-input" placeholder={t('profile-role-placeholder')} />
          </TextField>
        )}
      </div>
      <div className="set-field">
        <TagGroup
          className="prof-aliases"
          onRemove={(keys) => removeAliases(keys as Set<string | number>)}
        >
          <Label className="set-field-label">{t('profile-aliases')}</Label>
          <TagList
            className="prof-tags"
            items={value.aliases.map((name) => ({ id: name }))}
            renderEmptyState={() => (
              <span className="prof-tags-empty">{t('profile-aliases-empty')}</span>
            )}
          >
            {(item) => (
              <Tag className="prof-tag" id={item.id} textValue={item.id}>
                <span>{item.id}</span>
                <Button
                  slot="remove"
                  className="prof-tag-remove"
                  aria-label={t('profile-alias-remove')}
                >
                  <XIcon aria-hidden weight="bold" />
                </Button>
              </Tag>
            )}
          </TagList>
        </TagGroup>
        <div className="prof-add">
          <TextField
            className="prof-add-field"
            value={alias}
            onChange={setAlias}
            onKeyDown={(event) => {
              if (event.key === 'Enter') {
                event.preventDefault();
                addAlias();
              }
            }}
            aria-label={t('profile-alias-new')}
            aria-describedby={hintId}
          >
            <Input className="set-input" placeholder={t('profile-alias-placeholder')} />
          </TextField>
          <Button className="set-btn" onPress={addAlias} isDisabled={alias.trim() === ''}>
            <PlusIcon aria-hidden />
            {t('profile-alias-add')}
          </Button>
        </div>
        <p className="set-field-desc" id={hintId}>
          {t('profile-aliases-desc')}
        </p>
      </div>
    </div>
  );
}
