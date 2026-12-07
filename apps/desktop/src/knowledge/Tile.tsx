import { motion, type Variants } from 'motion/react';
import { useId, type ReactNode } from 'react';
import { Button } from 'react-aria-components';
import { CaretRightIcon } from '../ui/icons';
import { duration, ease } from '../motion';
import './knowledge.css';

/** How a tile rises in when its page opens. */
export const rise: Variants = {
  hide: { opacity: 0, y: 10 },
  show: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
};

/**
 * A tile of a knowledge page: a title, a count or an action, and its rows. With `onToggle`,
 * the title is a button that folds the tile to its header and opens it again (#356).
 */
export function Tile({
  title,
  count,
  lessCertain,
  action,
  folded = false,
  onToggle,
  children,
}: {
  title: ReactNode;
  count?: string;
  /** The count of the less certain items, quieter, beside `count`; absent when empty. */
  lessCertain?: string;
  /** A link in the title row, such as *Write* on the notes. */
  action?: ReactNode;
  /** The tile shows only its header. */
  folded?: boolean;
  /** Folds or opens the tile: without it, the tile cannot be folded. */
  onToggle?: () => void;
  children: ReactNode;
}) {
  const body = useId();
  return (
    <motion.section className="mt-tile" variants={rise} data-folded={folded || undefined}>
      <h2 className="mt-th">
        {onToggle ? (
          <Button
            className="pj-tile-toggle"
            aria-expanded={!folded}
            aria-controls={body}
            onPress={onToggle}
          >
            <CaretRightIcon className="pj-fold-ic" data-open={!folded || undefined} aria-hidden />
            <span>{title}</span>
          </Button>
        ) : (
          <span>{title}</span>
        )}
        {(count !== undefined || lessCertain || action) && (
          <span className="mt-th-end">
            {count !== undefined && <span className="pj-meta">{count}</span>}
            {lessCertain && <span className="pj-meta pj-meta-less">{lessCertain}</span>}
            {action}
          </span>
        )}
      </h2>
      {onToggle ? (
        <div id={body} className="pj-tile-body" hidden={folded}>
          {!folded && children}
        </div>
      ) : (
        children
      )}
    </motion.section>
  );
}
