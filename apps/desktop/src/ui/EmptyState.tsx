import { motion, type Variants } from 'motion/react';
import type { AriaRole, ReactNode } from 'react';

/**
 * What a screen, a list or a tile shows when it has nothing to show (or could not read it,
 * as `ReadFailed` uses it): an icon, a title, a line under it and the actions that help.
 *
 * - `screen`: in place of a whole screen (`empty`), as Sources shows an empty library.
 * - `block`: in place of a list (`src-empty`), as the trash shows an empty trash.
 * - `tile`: a quieter title and line inside a tile, a drawer or the command bar, with the
 *   classes of that place (`<prefix>-empty`, `<prefix>-empty-title`).
 */
export function EmptyState({
  variant = 'screen',
  icon,
  title,
  body,
  heading = 2,
  prefix,
  className = '',
  label,
  role,
  variants,
  children,
}: {
  variant?: 'screen' | 'block' | 'tile';
  icon?: ReactNode;
  title: ReactNode;
  body?: ReactNode;
  /** The heading level of a `screen`. */
  heading?: 1 | 2;
  /** The classes of a `tile`: `hd`, `home`, `cmd`. */
  prefix?: string;
  /** More classes, for where it stands. */
  className?: string;
  /** The accessible name of a `screen`. */
  label?: string;
  role?: AriaRole;
  /** How a `screen` enters with the rest of its screen. */
  variants?: Variants;
  /** The actions under the text. */
  children?: ReactNode;
}) {
  const iconSpan = icon && (
    <span className="empty-ic" aria-hidden>
      {icon}
    </span>
  );
  if (variant === 'tile') {
    return (
      <div className={`${prefix}-empty ${className}`.trim()} role={role}>
        <p className={`${prefix}-empty-title`}>{title}</p>
        {body && <p>{body}</p>}
        {children}
      </div>
    );
  }
  if (variant === 'block') {
    return (
      <div className={`src-empty ${className}`.trim()} role={role}>
        {iconSpan}
        <span className="empty-title">{title}</span>
        {body && <span>{body}</span>}
        {children}
      </div>
    );
  }
  const Heading = heading === 1 ? 'h1' : 'h2';
  return (
    <motion.section
      className={`empty ${className}`.trim()}
      variants={variants}
      role={role}
      aria-label={label}
    >
      {iconSpan}
      <Heading className="empty-title">{title}</Heading>
      {body && <p className="empty-body">{body}</p>}
      {children}
    </motion.section>
  );
}
