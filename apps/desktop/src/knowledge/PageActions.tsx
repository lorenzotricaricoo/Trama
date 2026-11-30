import type { ReactNode } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { ChatTeardropTextIcon, ClockCounterClockwiseIcon } from '../ui/icons';

export function PageActions({
  write,
  history,
  count,
  children,
}: {
  write: () => void;
  history: () => void;
  count: number;
  children: ReactNode;
}) {
  const { t } = useI18n();
  return (
    <div className="pj-acts">
      <Button className="btn" onPress={write}>
        <ChatTeardropTextIcon aria-hidden />
        {t('note-write')}
      </Button>
      <Button className="btn" onPress={history}>
        <ClockCounterClockwiseIcon aria-hidden />
        {t('project-history')}
        <span className="pj-count">{count}</span>
      </Button>
      {children}
    </div>
  );
}
