import { motion, type Variants } from 'motion/react';
import type { ReactNode } from 'react';
import { duration, ease } from '../motion';
import './knowledge.css';

/** How a tile rises in when its page opens. */
export const rise: Variants = {
  hide: { opacity: 0, y: 10 },
  show: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
};

/** A tile of a knowledge page: a title, a count or an action, and its rows. */
export function Tile({
  title,
  count,
  lessCertain,
  action,
  children,
}: {
  title: ReactNode;
  count?: string;
  /** The count of the less certain items, quieter, beside `count`; absent when empty. */
  lessCertain?: string;
  /** A link in the title row, such as *Write* on the notes. */
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <motion.section className="mt-tile" variants={rise}>
      <h2 className="mt-th">
        <span>{title}</span>
        {(count !== undefined || lessCertain || action) && (
          <span className="mt-th-end">
            {count !== undefined && <span className="pj-meta">{count}</span>}
            {lessCertain && <span className="pj-meta pj-meta-less">{lessCertain}</span>}
            {action}
          </span>
        )}
      </h2>
      {children}
    </motion.section>
  );
}
