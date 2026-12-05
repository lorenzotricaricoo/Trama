import { useState } from 'react';
import { Button } from 'react-aria-components';
import { isSupportedLocale, SUPPORTED_LOCALES } from '../i18n/catalogs';
import { useI18n } from '../i18n/I18nProvider';
import { READ_ONCE, useCoreQuery } from '../knowledge/useCoreQuery';
import { api, errorCode, type AppSettings } from './api';
import { ErrorText, Segmented, ToggleRow } from './ui';
import { Group } from '../ui/Fields';
import './settings.css';

const SYSTEM = 'system';

/** The name of a language written in that language, capitalised as a menu item. */
export function languageName(tag: string, inLocale: string): string {
  const name = new Intl.DisplayNames([inLocale], { type: 'language' }).of(tag) ?? tag;
  return name.charAt(0).toLocaleUpperCase(inLocale) + name.slice(1);
}

interface Props {
  app: AppSettings;
  onApp: (app: AppSettings) => void;
}

/** General: the interface language, opening at login and notifications. */
export function GeneralSection({ app, onApp }: Props) {
  const { t, setLocale } = useI18n();
  const [languageError, setLanguageError] = useState<string | null>(null);
  const [notifyError, setNotifyError] = useState<string | null>(null);

  const changeNotifyDoubts = async (enabled: boolean) => {
    setNotifyError(null);
    try {
      await api.setNotifyDoubts(enabled);
      onApp({ ...app, notifyDoubts: enabled });
    } catch (error) {
      setNotifyError(errorCode(error));
    }
  };

  // Each interface language is written in itself, so it can be found in any language.
  const options = [
    { id: SYSTEM, label: t('settings-language-system') },
    ...SUPPORTED_LOCALES.map((tag) => ({ id: tag, label: languageName(tag, tag) })),
  ];

  const changeLanguage = async (value: string) => {
    const language = value === SYSTEM ? null : value;
    setLanguageError(null);
    try {
      const negotiated = await api.setInterfaceLanguage(language);
      onApp({ ...app, interfaceLanguage: language });
      if (isSupportedLocale(negotiated)) setLocale(negotiated);
    } catch (error) {
      setLanguageError(errorCode(error));
    }
  };

  return (
    <>
      <Group
        title={t('settings-interface-language')}
        description={t('settings-interface-language-desc')}
      >
        <Segmented
          label={t('settings-interface-language')}
          labelHidden
          options={options}
          value={app.interfaceLanguage ?? SYSTEM}
          onChange={(value) => void changeLanguage(value)}
        />
        <ErrorText code={languageError} />
      </Group>
      <Group title={t('settings-group-startup')}>
        <OpenAtLoginToggle />
      </Group>
      <Group title={t('settings-group-notifications')}>
        <ToggleRow
          label={t('settings-notify-doubts')}
          description={t('settings-notify-doubts-desc')}
          isSelected={app.notifyDoubts}
          onChange={(enabled) => void changeNotifyDoubts(enabled)}
        />
        <ErrorText code={notifyError} />
      </Group>
    </>
  );
}

/** Opening at login, straight into the menu bar: the login item as macOS has it now. */
export function OpenAtLoginToggle() {
  const { t } = useI18n();
  // Unknown until the login item has been read; then what the user chose here.
  const query = useCoreQuery(() => api.openAtLogin(), [], { kinds: READ_ONCE });
  const [chosen, setChosen] = useState<boolean | null>(null);
  const openAtLogin = chosen ?? query.data ?? null;
  const [loginError, setLoginError] = useState<string | null>(null);
  const readFailed = openAtLogin === null && query.status === 'failed';

  const changeOpenAtLogin = async (enabled: boolean) => {
    setLoginError(null);
    try {
      await api.setOpenAtLogin(enabled);
      setChosen(enabled);
    } catch (error) {
      setLoginError(errorCode(error));
    }
  };

  return (
    <>
      <ToggleRow
        label={t('settings-open-at-login')}
        description={t('settings-open-at-login-desc')}
        isSelected={openAtLogin ?? false}
        isDisabled={openAtLogin === null}
        onChange={(enabled) => void changeOpenAtLogin(enabled)}
      />
      <ErrorText code={loginError ?? (readFailed ? errorCode(query.error) : null)} />
      {readFailed && (
        <Button className="set-link" onPress={query.retry}>
          {t('read-retry')}
        </Button>
      )}
    </>
  );
}
