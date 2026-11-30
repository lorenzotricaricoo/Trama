import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';

export function ReadFailure({ retry, message }: { retry: () => void; message: string }) {
  const { t } = useI18n();
  return (
    <section className="mt-tile" role="alert">
      <p>{message}</p>
      <Button className="btn" onPress={retry}>
        {t('read-retry')}
      </Button>
    </section>
  );
}
