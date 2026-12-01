import type { ReactNode } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { WarningIcon } from './icons';

/**
 * A read from the core that failed, with *Try again*: never an empty list (FE-08).
 *
 * - `screen`: in place of a whole screen, as the project page shows it.
 * - `block`: in place of a list or a tile, as the trash list shows it.
 * - `line`: one line above what is still shown (a read again that failed).
 */
export function ReadFailed({
  title,
  body,
  icon = <WarningIcon />,
  onRetry,
  variant = 'block',
  heading = 2,
  className = '',
}: {
  title: string;
  body?: string;
  icon?: ReactNode;
  onRetry: () => void;
  variant?: 'screen' | 'block' | 'line';
  /** The heading level of a `screen`. */
  heading?: 1 | 2;
  /** More classes, for where it stands (the person page's column). */
  className?: string;
}) {
  const { t } = useI18n();
  const retry = (
    <Button className="btn" onPress={onRetry}>
      {t('read-retry')}
    </Button>
  );
  if (variant === 'line') {
    return (
      <p className={`read-failed-line ${className}`.trim()} role="alert">
        <WarningIcon aria-hidden />
        <span>{title}</span>
        <Button className="home-link" onPress={onRetry}>
          {t('read-retry')}
        </Button>
      </p>
    );
  }
  if (variant === 'screen') {
    const Heading = heading === 1 ? 'h1' : 'h2';
    return (
      <section className={`empty ${className}`.trim()} role="alert">
        <span className="empty-ic" aria-hidden>
          {icon}
        </span>
        <Heading className="empty-title">{title}</Heading>
        {body && <p className="empty-body">{body}</p>}
        {retry}
      </section>
    );
  }
  return (
    <div className={`src-empty read-failed ${className}`.trim()} role="alert">
      <span className="empty-ic" aria-hidden>
        {icon}
      </span>
      <span className="empty-title">{title}</span>
      {body && <span>{body}</span>}
      {retry}
    </div>
  );
}
