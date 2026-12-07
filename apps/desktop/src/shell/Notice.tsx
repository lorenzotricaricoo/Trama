import { AnimatePresence, motion } from 'motion/react';
import { useCallback, useEffect, useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { duration, ease, spring } from '../motion';
import { IconButton } from '../ui/IconButton';
import { InfoIcon, WarningIcon, XIcon } from '../ui/icons';

/** A button in a notice, for example *Undo* after a change. */
interface NoticeAction {
  label: string;
  run: () => void;
}

/**
 * `info` goes away by itself. `error` stays until it is dismissed (a failure should not
 * vanish before it is read), is announced at once and may carry the way to fix it.
 */
export type NoticeTone = 'info' | 'error';

interface NoticeValue {
  id: number;
  text: string;
  tone: NoticeTone;
  action?: NoticeAction;
}

const VISIBLE_MS = 4200;
/** A notice with a button stays longer, so there is time to reach it. */
const ACTION_VISIBLE_MS = 7000;
/** Longer messages (an import listing skipped files) stay longer, up to this. */
const MAX_VISIBLE_MS = 12_000;
/** Extra time per character beyond the first 80, about a reading pace. */
const MS_PER_CHAR = 45;

/** How long a message stays on screen. */
function visibleMs(text: string, withAction = false): number {
  const base = withAction ? ACTION_VISIBLE_MS : VISIBLE_MS;
  return Math.min(MAX_VISIBLE_MS, base + Math.max(0, text.length - 80) * MS_PER_CHAR);
}

/** Shows a short message, optionally with a button and as an error. */
export type ShowNotice = (text: string, action?: NoticeAction, tone?: NoticeTone) => void;

/**
 * A short message at the bottom of the sheet. An info message goes away by itself, and
 * waits while it is hovered or has the focus; an error stays until it is dismissed.
 */
export function useNotice() {
  const [notice, setNotice] = useState<NoticeValue | null>(null);
  const [held, hold] = useState(false);
  const show = useCallback<ShowNotice>((text, action, tone = 'info') => {
    setNotice((current) => ({ id: (current?.id ?? 0) + 1, text, tone, action }));
    hold(false);
  }, []);
  const dismiss = useCallback(() => {
    setNotice(null);
    hold(false);
  }, []);

  useEffect(() => {
    if (!notice || notice.tone === 'error' || held) return;
    // Leaving the notice starts the time again, so there is always time to read it.
    const timer = setTimeout(dismiss, visibleMs(notice.text, notice.action !== undefined));
    return () => clearTimeout(timer);
  }, [notice, held, dismiss]);

  return { notice, show, dismiss, hold };
}

export function Notice({
  notice,
  onDismiss,
  onHold,
}: {
  notice: NoticeValue | null;
  onDismiss: () => void;
  /** Called with `true` while the pointer or the focus is on the notice. */
  onHold?: (held: boolean) => void;
}) {
  const { t } = useI18n();
  const error = notice?.tone === 'error';
  // An error is dismissed with Escape wherever the focus is, unless something else (a
  // menu, a dialog) took the key.
  useEffect(() => {
    if (!error) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented) onDismiss();
    };
    document.addEventListener('keydown', onKeyDown);
    return () => document.removeEventListener('keydown', onKeyDown);
  }, [error, onDismiss]);

  const shown = (tone: NoticeTone) => (notice?.tone === tone ? notice : null);
  return (
    // An info message appears in a region that is always in the page, so screen readers
    // announce it when they are free; an error is an alert of its own, announced at once.
    <div className="notices">
      <div role="status">{renderNotice(shown('info'))}</div>
      {renderNotice(shown('error'))}
    </div>
  );

  function renderNotice(value: NoticeValue | null) {
    return (
      <AnimatePresence>
        {value && (
          <motion.div
            key={value.id}
            className="notice"
            data-tone={value.tone}
            role={value.tone === 'error' ? 'alert' : undefined}
            onMouseEnter={() => onHold?.(true)}
            onMouseLeave={() => onHold?.(false)}
            onFocus={() => onHold?.(true)}
            onBlur={() => onHold?.(false)}
            onKeyDown={(event) => {
              if (event.key === 'Escape') onDismiss();
            }}
            initial={{ opacity: 0, y: 18, scale: 0.94 }}
            animate={{ opacity: 1, y: 0, scale: 1, transition: spring.pop }}
            exit={{
              opacity: 0,
              y: 8,
              scale: 0.96,
              transition: { duration: duration.d2, ease: ease.in },
            }}
          >
            {value.tone === 'error' ? (
              <WarningIcon className="notice-ic" aria-hidden />
            ) : (
              <InfoIcon className="notice-ic" aria-hidden />
            )}
            <span className="notice-text">{value.text}</span>
            {value.action && (
              <Button
                className="notice-act"
                onPress={() => {
                  const { run } = value.action ?? {};
                  onDismiss();
                  run?.();
                }}
              >
                {value.action.label}
              </Button>
            )}
            <IconButton icon={XIcon} label={t('notice-close')} onPress={onDismiss} />
          </motion.div>
        )}
      </AnimatePresence>
    );
  }
}
