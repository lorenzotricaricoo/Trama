import {
  animate,
  motion,
  useDragControls,
  useMotionValue,
  useTransform,
  type MotionValue,
  type PanInfo,
  type Variants,
} from 'motion/react';
import { useEffect, useRef, type PointerEvent as ReactPointerEvent } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import type { OpenCitation } from '../knowledge/Citations';
import type { SourceRow } from '../notes/api';
import { spring } from '../motion';
import { CheckIcon } from '../ui/icons';
import type { DoubtCard, OtherAnswer, PickRetry, ProjectOverrides } from './api';
import { dragOutcome, pickKind, proposalIndex, type Choice } from './choices';
import { CardBody, ProjectEditor } from './DoubtCard';
import { RecordPicker } from './RecordPicker';

/** What the top card shows instead of its answers. */
export type Mode = 'edit' | 'pick';

/** Cards seen in the stack. */
export const STACK = 3;

export type Direction = 1 | -1;

/** How cards come and go: the direction of the last move, and whether it was an undo. */
export interface Flow {
  direction: Direction;
  undo: boolean;
  reduced: boolean;
}

const pose = (index: number) => ({ y: 14 * index, scale: 1 - 0.045 * index });

const cardVariants = (index: number): Variants => ({
  enter: (flow: Flow) =>
    index === 0 && flow.undo && !flow.reduced
      ? { x: flow.direction * 700, y: -40, rotate: flow.direction * 22, opacity: 0 }
      : { ...pose(STACK), opacity: 0 },
  pose: { x: 0, ...pose(index), rotate: 0, opacity: 1, transition: spring.soft },
  exit: (flow: Flow) =>
    flow.reduced
      ? { opacity: 0, transition: { duration: 0.14 } }
      : {
          x: flow.direction * 900,
          y: -50,
          rotate: flow.direction * 18,
          opacity: 0,
          transition: { duration: 0.42, ease: [0.2, 0.6, 0.4, 1] },
        },
});

interface StackCardProps {
  card: DoubtCard;
  index: number;
  choices: readonly Choice[];
  label: string;
  /** The top card shows the editor of a new project, or the picker of another answer. */
  editing: Mode | null;
  /** For the picker: the choice of an answer that could not be saved. */
  retry: PickRetry | null;
  flow: Flow;
  /** How far the top card is dragged, from 0 to 1: the cards below rise with it. */
  lift: MotionValue<number>;
  reduced: boolean;
  onChoose: (index: number, dragged?: boolean) => void;
  onSkip: (dragged?: boolean) => void;
  onEdit: (on: boolean) => void;
  onConfirmEdit: (overrides: ProjectOverrides) => void;
  onConfirmPick: (answer: OtherAnswer, label: string) => void;
  onOpenSource: (source: SourceRow) => void;
  onOpenCitation: OpenCitation;
}

export function StackCard({
  card,
  index,
  choices,
  label,
  editing,
  retry,
  flow,
  lift,
  reduced,
  onChoose,
  onSkip,
  onEdit,
  onConfirmEdit,
  onConfirmPick,
  onOpenSource,
  onOpenCitation,
}: StackCardProps) {
  const { t } = useI18n();
  const top = index === 0;
  const x = useMotionValue(0);
  const grip = useRef(1);
  const left = useRef(false);
  const controls = useDragControls();
  const rotate = useTransform(x, (value) =>
    reduced ? 0 : Math.max(-16, Math.min(16, (value / 600) * 26)) * grip.current,
  );
  const yes = useTransform(x, [0, 100], [0, 1]);
  const no = useTransform(x, [-100, 0], [1, 0]);
  // The cards below follow the drag of the top one.
  const liftY = useTransform(lift, (p) => (top ? 0 : -14 * p));
  const liftScale = useTransform(lift, (p) => (top ? 1 : 1 + 0.045 * p));
  const proposal = choices[proposalIndex(choices)];
  const pick = pickKind(card);

  useEffect(() => {
    if (!top) return;
    return x.on('change', (value) => {
      if (!left.current) lift.set(Math.min(Math.abs(value) / 150, 1));
    });
  }, [top, x, lift]);

  const startDrag = (event: ReactPointerEvent<HTMLElement>) => {
    if (!top || editing) return;
    if (event.pointerType === 'mouse' && event.button !== 0) return;
    if ((event.target as HTMLElement).closest('button, a, input, [role="link"]')) return;
    const box = event.currentTarget.getBoundingClientRect();
    // Held low, the card turns the other way, as a real card would.
    grip.current = event.clientY - box.top > box.height * 0.6 ? -1 : 1;
    controls.start(event);
  };

  const endDrag = (_: unknown, info: PanInfo) => {
    const outcome = dragOutcome(info.offset.x, info.velocity.x);
    if (outcome === 'accept') {
      left.current = true;
      onChoose(proposalIndex(choices), true);
      return;
    }
    if (outcome === 'skip') {
      left.current = true;
      onSkip(true);
      return;
    }
    if (reduced) {
      x.set(0);
    } else {
      void animate(x, 0, spring.soft);
    }
    void animate(lift, 0, reduced ? { duration: 0 } : spring.soft);
  };

  return (
    <motion.article
      className="ds-card"
      data-top={top || undefined}
      style={{ zIndex: STACK - index }}
      custom={flow}
      variants={cardVariants(index)}
      initial="enter"
      animate="pose"
      exit="exit"
      aria-hidden={top ? undefined : true}
      inert={!top}
      aria-labelledby={top ? `doubt-q-${card.id}` : undefined}
      aria-roledescription={top ? label : undefined}
    >
      <motion.div className="ds-lift" style={{ y: liftY, scale: liftScale }}>
        <motion.section
          className="ds-face"
          style={{ x, rotate }}
          drag={top && !editing ? 'x' : false}
          dragControls={controls}
          dragListener={false}
          dragMomentum={false}
          onPointerDown={startDrag}
          onDragEnd={endDrag}
        >
          {top && (
            <>
              <motion.div className="ds-stamp ds-yes" style={{ opacity: yes }} aria-hidden>
                <CheckIcon />
                <span>{proposal?.label}</span>
              </motion.div>
              <motion.div className="ds-stamp ds-no" style={{ opacity: no }} aria-hidden>
                <span>{t('doubts-stamp-skip')}</span>
              </motion.div>
            </>
          )}
          {top && editing === 'edit' ? (
            <ProjectEditor
              card={card}
              onBack={() => {
                onEdit(false);
              }}
              onConfirm={onConfirmEdit}
            />
          ) : top && editing === 'pick' && pick ? (
            <RecordPicker
              card={card}
              kind={pick}
              initial={retry}
              onBack={() => {
                onEdit(false);
              }}
              onConfirm={onConfirmPick}
            />
          ) : (
            <CardBody
              card={card}
              choices={choices}
              top={top}
              onChoose={(choice) => {
                onChoose(choice);
              }}
              onOpenSource={onOpenSource}
              onOpenCitation={onOpenCitation}
            />
          )}
          <motion.span
            className="ds-dim"
            aria-hidden
            initial={false}
            animate={{ opacity: Math.min(0.85, 0.3 * index) }}
          />
        </motion.section>
      </motion.div>
    </motion.article>
  );
}
