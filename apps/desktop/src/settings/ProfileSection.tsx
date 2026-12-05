import { useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { useCoreQuery } from '../knowledge/useCoreQuery';
import type { KnowledgeKind } from '../knowledge/useKnowledgeRevision';
import { cleanProfile, profileApi, profileOf, sameProfile, type Profile } from '../profile/api';
import { ProfileFields } from '../profile/ProfileFields';
import { CheckIcon, InfoIcon } from '../ui/icons';
import { ReadFailed } from '../ui/ReadFailed';
import { errorCode } from './api';
import { ErrorText } from './ui';
import { Group } from '../ui/Fields';
import './settings.css';
import '../ui/controls.css';

/** The profile is the person with `isMe`. */
const PROFILE: readonly KnowledgeKind[] = ['people'];

/**
 * Profile: who the user is. It is the person with `isMe`, listed on the People page like
 * anyone else; the curator reads the name to know who speaks on the microphone track.
 * Saving is one change in the history, which can be undone.
 */
export function ProfileSection() {
  const { t } = useI18n();
  const [saved, setSaved] = useState<Profile | null>(null);
  const [draft, setDraft] = useState<Profile | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [justSaved, setJustSaved] = useState(false);

  // The user is a person: a rename or a merge on the People page reads the profile again.
  const query = useCoreQuery(() => profileApi.get(), [], { kinds: PROFILE });
  const [read, setRead] = useState<unknown>(undefined);
  if (query.data !== undefined && query.data !== read) {
    setRead(query.data);
    const next = profileOf(query.data);
    // A draft being typed is kept; an unchanged one follows what was read.
    if (draft === null || saved === null || sameProfile(draft, saved)) setDraft(next);
    setSaved(next);
  }

  if (draft === null || saved === null) {
    return query.status === 'failed' ? (
      <ReadFailed variant="line" title={t('settings-profile-failed')} onRetry={query.retry} />
    ) : (
      <p className="set-load" role="status">
        {t('settings-loading')}
      </p>
    );
  }

  const dirty = !sameProfile(draft, saved);

  const save = async () => {
    setSaving(true);
    setError(null);
    try {
      await profileApi.update(draft);
      const clean = cleanProfile(draft);
      setSaved(clean);
      setDraft(clean);
      setJustSaved(true);
    } catch (err) {
      setError(errorCode(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Group title={t('settings-group-profile')} description={t('settings-profile-desc')}>
      {/* A read again that failed: the form and what is typed in it stay. */}
      {query.status === 'failed' && (
        <ReadFailed
          variant="line"
          title={t('settings-profile-reload-failed')}
          onRetry={query.retry}
        />
      )}
      <ProfileFields
        value={draft}
        onChange={(next) => {
          setDraft(next);
          setJustSaved(false);
        }}
      />
      <p className="prof-note">
        <InfoIcon aria-hidden />
        <span>{t('settings-profile-curator')}</span>
      </p>
      <ErrorText code={error} />
      <div className="set-actions prof-actions">
        <Button
          className="set-btn"
          data-variant="primary"
          isDisabled={!dirty}
          isPending={saving}
          onPress={() => void save()}
        >
          {t('settings-profile-save')}
        </Button>
        {dirty && (
          <Button
            className="set-btn"
            data-variant="quiet"
            onPress={() => {
              setDraft(saved);
              setError(null);
            }}
          >
            {t('settings-profile-revert')}
          </Button>
        )}
        <span className="set-status" data-tone="ok" role="status">
          {justSaved && !dirty && (
            <>
              <CheckIcon aria-hidden />
              {t('settings-profile-saved')}
            </>
          )}
        </span>
      </div>
    </Group>
  );
}
