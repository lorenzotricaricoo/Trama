import {
  AnimatePresence,
  animate,
  motion,
  useDragControls,
  useMotionValue,
  useReducedMotionConfig,
  useTransform,
  type MotionValue,
  type PanInfo,
  type Variants,
} from 'motion/react';
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { OpenCitation } from '../knowledge/Citations';
import { useCoreQuery } from '../knowledge/useCoreQuery';
import type { SourceRow } from '../notes/api';
import type { ShowNotice } from '../shell/Notice';
import { modifierHeld } from '../shell/shortcuts';
import { spring } from '../motion';
import { ArrowCounterClockwiseIcon, CheckIcon, SealQuestionIcon } from '../ui/icons';
import { ReadFailed } from '../ui/ReadFailed';
import {
  DOUBT_CHANGED,
  DOUBT_KINDS,
  NAME_TAKEN,
  answerDoubt,
  listDoubts,
  reopenDoubt,
  skipDoubt,
  unanswerDoubt,
  type DoubtCard,
  type OtherAnswer,
  type PickRetry,
  type ProjectOverrides,
} from './api';
import { choices as choicesOf, dragOutcome, pickKind, proposalIndex, type Choice } from './choices';
import { CardBody, ProjectEditor } from './DoubtCard';
import { RecordPicker } from './RecordPicker';
import './doubts.css';
import '../knowledge/knowledge.css';

/** What the top card shows instead of its answers. */
type Mode = 'edit' | 'pick';

/** The card being edited, and how. */
interface Editing {
  id: string;
  mode: Mode;
}

/** The key that takes the last step back, shown on its buttons. */
const UNDO_KEY = 'Z';
/** Cards seen in the stack. */
const STACK = 3;
/** Up to this many doubts the progress has one step each; beyond, one compact bar. */
const STEPS_FIT = 20;

type Direction = 1 | -1;

const bySeq = (a: Step, b: Step) => a.seq - b.seq;

/**
 * `list` with `ids` back where they stood in `before`: each just before the first card
 * that followed it then and is still in the list, or at the end.
 */
function putBack(list: readonly string[], ids: readonly string[], before: readonly string[]) {
  let out = list.filter((id) => !ids.includes(id));
  for (const id of ids) {
    const after = before.slice(before.indexOf(id) + 1);
    const at = out.findIndex((other) => after.includes(other));
    out = at === -1 ? [...out, id] : [...out.slice(0, at), id, ...out.slice(at)];
  }
  return out;
}

/** A map without one key, the same map when it has none. */
function without<V>(map: ReadonlyMap<string, V>, key: string): ReadonlyMap<string, V> {
  if (!map.has(key)) return map;
  const next = new Map(map);
  next.delete(key);
  return next;
}

/** A step of the session that Undo takes back. */
interface Step {
  /** The order of the steps, to put one back where it was when saving it fails. */
  seq: number;
  id: string;
  type: 'answer' | 'skip';
  direction: Direction;
}

/** How cards come and go: the direction of the last move, and whether it was an undo. */
interface Flow {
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

function StackCard({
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

interface DoubtsScreenProps {
  onNotice: ShowNotice;
  onOpenSource: (source: SourceRow) => void;
  onOpenCitation: OpenCitation;
}

/** Whether a key press belongs to a field, a menu or a dialog rather than to the cards. */
function elsewhere(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName)) {
    return true;
  }
  return target.closest('[role="dialog"], [role="menu"], [role="listbox"]') !== null;
}

/**
 * The review queue (flow F5): one card at a time. Dragging right or → accepts the
 * curator's proposal, left or ← skips for now, 1–5 picks an answer, Z takes the last one
 * back. A new project can be accepted with another name, icon or colour.
 */
export default function DoubtsScreen({
  onNotice,
  onOpenSource,
  onOpenCitation,
}: DoubtsScreenProps) {
  const { t } = useI18n();
  const reduced = useReducedMotionConfig() ?? false;
  const [cards, setCards] = useState<Map<string, DoubtCard> | null>(null);
  const [queue, setQueue] = useState<string[]>([]);
  const [skipped, setSkipped] = useState<string[]>([]);
  const [log, setLog] = useState<Step[]>([]);
  /** The doubts of this visit, in order, for the progress steps. */
  const [session, setSession] = useState<string[]>([]);
  /**
   * The cards an answer on its way may settle too, set aside until the core says, with
   * where they were: still to do or skipped.
   */
  const [aside, setAside] = useState<ReadonlyMap<string, 'todo' | 'skip'>>(new Map());
  const [editing, setEditing] = useState<Editing | null>(null);
  /** The choices of answers naming other records that could not be saved, by doubt. */
  const [retries, setRetries] = useState<ReadonlyMap<string, PickRetry>>(new Map());
  const [flow, setFlow] = useState<Flow>({ direction: 1, undo: false, reduced });
  const [status, setStatus] = useState('');
  const lift = useMotionValue(0);
  const stage = useRef<HTMLDivElement>(null);
  // Answers reach the core in the order they were given.
  const chain = useRef<Promise<unknown>>(Promise.resolve());
  // The doubts with an answer, a skip or an undo on its way to the core, and how many: a
  // re-list shows them as they were before, so it leaves them as the user put them.
  const pending = useRef(new Map<string, number>());
  const seq = useRef(0);
  // What the queue holds now, and the card being edited, for a re-list.
  const latest = useRef({ queue, skipped, editing, aside });
  useEffect(() => {
    latest.current = { queue, skipped, editing, aside };
  });

  const merge = useCallback((list: DoubtCard[], initial: boolean) => {
    if (initial) {
      setCards(new Map(list.map((card) => [card.id, card])));
      setSession(list.map((card) => card.id));
      setQueue(list.filter((card) => card.state === 'open').map((card) => card.id));
      setSkipped(list.filter((card) => card.state === 'skipped').map((card) => card.id));
      return;
    }
    // A re-list (B16): each card shows what the core has now, new open doubts join the end
    // of the queue, the ones the core no longer has (answered elsewhere, withdrawn by the
    // curator) leave it, and a card skipped or opened again elsewhere moves between the
    // queue and the skipped ones. The doubts on their way to the core, and the card whose
    // project is being edited, keep what the user did with them.
    const { queue: queued, skipped: putAside, editing: edited } = latest.current;
    const busy = new Set([...pending.current.keys(), ...(edited === null ? [] : [edited.id])]);
    const fresh = list.filter((card) => !busy.has(card.id));
    const listed = new Set(list.map((card) => card.id));
    const waiting = new Set([...queued, ...putAside]);
    const withdrawn = new Set([...waiting].filter((id) => !busy.has(id) && !listed.has(id)));
    const opened = new Set(
      fresh.filter((card) => card.state === 'open' && !queued.includes(card.id)).map((c) => c.id),
    );
    const put = new Set(
      fresh
        .filter((card) => card.state === 'skipped' && !putAside.includes(card.id))
        .map((c) => c.id),
    );
    setCards((current) => {
      const next = new Map(current ?? []);
      for (const card of fresh) next.set(card.id, card);
      for (const id of withdrawn) next.delete(id);
      return next;
    });
    setSession((current) => {
      const seen = new Set(current);
      return [
        ...current.filter((id) => !withdrawn.has(id)),
        ...fresh.map((card) => card.id).filter((id) => !seen.has(id)),
      ];
    });
    setQueue((current) => [
      ...current.filter((id) => !withdrawn.has(id) && !put.has(id)),
      ...[...opened].filter((id) => !current.includes(id)),
    ]);
    setSkipped((current) => [
      ...current.filter((id) => !withdrawn.has(id) && !opened.has(id)),
      ...[...put].filter((id) => !current.includes(id)),
    ]);
    setLog((current) => current.filter((step) => !withdrawn.has(step.id)));
  }, []);

  // The doubts, read again on each change to what a card shows. The list is read after
  // the answers already given reach the core, so it shows them.
  const query = useCoreQuery(() => chain.current.then(listDoubts), [], { kinds: DOUBT_KINDS });
  const listedNow = query.data;
  const merged = useRef<DoubtCard[] | undefined>(undefined);
  useEffect(() => {
    if (listedNow === undefined || merged.current === listedNow) return;
    const initial = merged.current === undefined;
    merged.current = listedNow;
    merge(listedNow, initial);
  }, [listedNow, merge]);
  // Never read: the screen says so. Read once, then a re-list failed: the cards stay, and
  // a line above them says the list may be out of date.
  const loadFailed = query.status === 'failed' && cards === null;
  const relistFailed = query.status === 'failed' && cards !== null;

  const relist = query.retry;
  /**
   * Sends a step to the core after the others; on failure, `undo` puts it back, told why.
   * A card out of date (the doubt changed meanwhile) is read again rather than tried again;
   * a name someone has is said in the picker, which comes back.
   */
  const run = useCallback(
    (ids: readonly string[], work: () => Promise<unknown>, undo: (code: string | null) => void) => {
      const held = pending.current;
      for (const id of ids) held.set(id, (held.get(id) ?? 0) + 1);
      chain.current = chain.current
        .then(work)
        .catch((error: unknown) => {
          console.error('Cannot save the answer to a doubt', error);
          const code = typeof error === 'string' ? error : null;
          undo(code);
          if (code === DOUBT_CHANGED) {
            onNotice(t('doubts-changed'));
            relist();
          } else if (code !== NAME_TAKEN) {
            onNotice(t('doubts-failed'));
          }
        })
        .finally(() => {
          for (const id of ids) {
            const count = (held.get(id) ?? 1) - 1;
            if (count > 0) held.set(id, count);
            else held.delete(id);
          }
        });
    },
    [onNotice, relist, t],
  );

  const headId = queue[0];
  const head = headId === undefined ? undefined : cards?.get(headId);
  const headChoices = useMemo(() => (head ? choicesOf(t, head) : []), [head, t]);

  // Focus follows the stack: after an answer, the question of the next card; back from
  // the picker, the answer that opened it.
  const refocus = useCallback((target?: string) => {
    requestAnimationFrame(() => {
      const active = document.activeElement;
      if (active && active !== document.body && stage.current?.contains(active) !== true) return;
      const wanted = target ? stage.current?.querySelector<HTMLElement>(target) : null;
      const heading = stage.current?.querySelector<HTMLElement>('[data-top] .ds-q');
      (wanted ?? heading ?? stage.current)?.focus();
    });
  }, []);

  // A card back into an empty queue is focused once it is on the stage: the frame refocus
  // waits for can come before the render that brings the card back, and would find only
  // the stage.
  const focusWhenBack = useRef(false);
  useEffect(() => {
    if (headId === undefined || !focusWhenBack.current) return;
    focusWhenBack.current = false;
    refocus();
  }, [headId, refocus]);

  const leave = (id: string, direction: Direction) => {
    lift.set(0);
    setFlow({ direction, undo: false, reduced });
    setEditing(null);
    setQueue((current) => current.filter((other) => other !== id));
    refocus();
  };

  /**
   * Answers the top card with a choice: "yes, but" with the `overrides` of the new
   * project, another person or project with the records `other` (and their names, said
   * to a screen reader). Without them, those two open their editor or picker instead.
   */
  const choose = (
    index: number,
    overrides?: ProjectOverrides,
    other?: { answer: OtherAnswer; label: string },
  ) => {
    if (!head) return;
    const choice = headChoices[index];
    if (!choice) return;
    if (choice.edit && overrides === undefined) {
      setEditing({ id: head.id, mode: 'edit' });
      return;
    }
    if (choice.pick && other === undefined) {
      setEditing({ id: head.id, mode: 'pick' });
      return;
    }
    const { id } = head;
    const step: Step = { seq: ++seq.current, id, type: 'answer', direction: 1 };
    // The cards the core says this answer settles too (the same new project, proposed for
    // other sources) leave with it, so none of them can be answered while it is on its way.
    const alongQueued = head.together.filter((other) => queue.includes(other));
    const alongSkipped = head.together.filter((other) => skipped.includes(other));
    const along = new Set([...alongQueued, ...alongSkipped]);
    // Where they were, to put back those the core does not answer after all.
    const queueBefore = queue;
    const skippedBefore = skipped;
    leave(id, 1);
    if (along.size > 0) {
      setQueue((current) => current.filter((other) => !along.has(other)));
      setSkipped((current) => current.filter((other) => !along.has(other)));
      setAside((current) => {
        const next = new Map(current);
        for (const other of alongQueued) next.set(other, 'todo');
        for (const other of alongSkipped) next.set(other, 'skip');
        return next;
      });
    }
    const unset = () => {
      if (along.size === 0) return;
      setAside((current) => new Map([...current].filter(([other]) => !along.has(other))));
    };
    setLog((current) => [...current, step]);
    setStatus(
      t('doubts-announce-answered', { answer: other?.label ?? overrides?.name ?? choice.label }),
    );
    setRetries((current) => without(current, id));
    run(
      [id, ...along],
      async () => {
        const answered = await answerDoubt(id, choice.option, overrides, other?.answer);
        const gone = new Set(answered.filter((other) => other !== id));
        // Set aside but not answered after all: they come back.
        const backQueued = alongQueued.filter((other) => !gone.has(other));
        const backSkipped = alongSkipped.filter((other) => !gone.has(other));
        if (backQueued.length > 0 && latest.current.queue.length === 0)
          focusWhenBack.current = true;
        unset();
        setQueue((current) =>
          putBack(
            current.filter((other) => !gone.has(other)),
            backQueued,
            queueBefore,
          ),
        );
        setSkipped((current) =>
          putBack(
            current.filter((other) => !gone.has(other)),
            backSkipped,
            skippedBefore,
          ),
        );
        // The steps taken on them before this answer no longer apply; a step taken since
        // is the user's own, and stays to be undone.
        setLog((current) =>
          current.filter((other) => !(gone.has(other.id) && other.seq < step.seq)),
        );
      },
      (code) => {
        unset();
        setQueue((current) => [
          id,
          ...alongQueued,
          ...current.filter((other) => other !== id && !along.has(other)),
        ]);
        setSkipped((current) => putBack(current, alongSkipped, skippedBefore));
        setLog((current) => current.filter((other) => other.seq !== step.seq));
        // The card comes back with the picker open on the same choice; out of date, it
        // comes back as the core has it now.
        if (other && code !== DOUBT_CHANGED) {
          const reason = code === NAME_TAKEN ? 'nameTaken' : 'failed';
          setRetries((current) => new Map(current).set(id, { answer: other.answer, reason }));
          setEditing((current) => current ?? { id, mode: 'pick' });
        }
      },
    );
  };

  const skip = () => {
    if (!head) return;
    const { id } = head;
    const step: Step = { seq: ++seq.current, id, type: 'skip', direction: -1 };
    leave(id, -1);
    setSkipped((current) => [...current, id]);
    setLog((current) => [...current, step]);
    setStatus(t('doubts-announce-skipped'));
    run(
      [id],
      () => skipDoubt(id),
      () => {
        setLog((current) => current.filter((other) => other.seq !== step.seq));
        // Set aside by an answer on its way: it comes back through that answer.
        if (latest.current.aside.has(id)) return;
        setSkipped((current) => current.filter((other) => other !== id));
        setQueue((current) => [id, ...current.filter((other) => other !== id)]);
      },
    );
  };

  const undo = () => {
    const last = log.at(-1);
    if (!last) return;
    setLog((current) => current.slice(0, -1));
    setFlow({ direction: last.direction, undo: true, reduced });
    setEditing(null);
    setSkipped((current) => current.filter((id) => id !== last.id));
    setQueue((current) => [last.id, ...current.filter((id) => id !== last.id)]);
    setStatus(t('doubts-announce-undone'));
    refocus();
    run(
      [last.id],
      async () => {
        if (last.type === 'skip') return reopenDoubt(last.id);
        // The cards the core answered with it open again too, right after it.
        const opened = await unanswerDoubt(last.id);
        const others = opened.filter((id) => id !== last.id);
        if (others.length === 0) return;
        const back = new Set(others);
        setSkipped((current) => current.filter((id) => !back.has(id)));
        setQueue((current) => {
          const rest = current.filter((id) => !back.has(id));
          const at = rest.indexOf(last.id) + 1;
          return [...rest.slice(0, at), ...others, ...rest.slice(at)];
        });
      },
      () => {
        setLog((current) => [...current, last].sort(bySeq));
        // Set aside by an answer on its way: it comes back through that answer.
        if (latest.current.aside.has(last.id)) return;
        setQueue((current) => current.filter((id) => id !== last.id));
        if (last.type === 'skip') setSkipped((current) => [...current, last.id]);
      },
    );
  };

  const review = () => {
    const ids = skipped;
    if (ids.length === 0) return;
    const dropped = log.filter((step) => step.type === 'skip');
    setFlow({ direction: -1, undo: true, reduced });
    setSkipped([]);
    setQueue((current) => [...ids, ...current]);
    setLog((current) => current.filter((step) => step.type !== 'skip'));
    refocus();
    // The doubts the core could not open again go back among the skipped ones.
    let failed: string[] = [];
    run(
      ids,
      async () => {
        const results = await Promise.allSettled(ids.map((id) => reopenDoubt(id)));
        failed = ids.filter((_, index) => results[index]?.status === 'rejected');
        const rejected = results.find((result) => result.status === 'rejected');
        if (rejected)
          throw new Error('Cannot open the skipped doubts again', { cause: rejected.reason });
      },
      () => {
        const back = new Set(failed);
        setQueue((current) => current.filter((id) => !back.has(id)));
        setSkipped((current) => [...current, ...failed.filter((id) => !current.includes(id))]);
        setLog((current) =>
          [...current, ...dropped.filter((step) => back.has(step.id))].sort(bySeq),
        );
      },
    );
  };

  // Keys: 1–9 answer, → accepts, ← or S skips, Z takes the last step back.
  const keys = useRef<(event: KeyboardEvent) => void>(() => undefined);
  const onKey = (event: KeyboardEvent) => {
    if (event.defaultPrevented || modifierHeld(event)) return;
    if (editing !== null || elsewhere(event.target)) return;
    const key = event.key;
    if (key === 'z' || key === 'Z') {
      if (log.length > 0) {
        event.preventDefault();
        undo();
      }
      return;
    }
    if (!head) return;
    if (/^[1-9]$/.test(key)) {
      const index = Number(key) - 1;
      if (headChoices[index]) {
        event.preventDefault();
        choose(index);
      }
    } else if (key === 'ArrowRight') {
      event.preventDefault();
      choose(proposalIndex(headChoices));
    } else if (key === 'ArrowLeft' || key === 's' || key === 'S') {
      event.preventDefault();
      skip();
    }
  };
  // The latest handler, so the listener is added once.
  useEffect(() => {
    keys.current = onKey;
  });
  useEffect(() => {
    const listener = (event: KeyboardEvent) => {
      keys.current(event);
    };
    window.addEventListener('keydown', listener);
    return () => {
      window.removeEventListener('keydown', listener);
    };
  }, []);

  const steps = session
    .filter((id) => cards?.has(id))
    .map((id) =>
      id === headId
        ? 'cur'
        : queue.includes(id)
          ? 'todo'
          : skipped.includes(id)
            ? 'skip'
            : (aside.get(id) ?? 'done'),
    );
  const total = steps.length;
  const done = steps.filter((step) => step === 'done').length;
  const current = steps.indexOf('cur') + 1;
  const visible = queue
    .slice(0, STACK)
    .map((id) => cards?.get(id))
    .filter((card): card is DoubtCard => card !== undefined);
  const empty = cards !== null && visible.length === 0;

  return (
    <div className="screen ds-screen">
      <header className="screen-top">
        <h1 className="screen-title">{t('doubts-title')}</h1>
        <p className="screen-desc">{t('doubts-desc')}</p>
      </header>
      <div className="ds-wrap">
        {loadFailed && (
          <ReadFailed
            variant="screen"
            heading={2}
            icon={<SealQuestionIcon />}
            title={t('doubts-load-failed')}
            onRetry={query.retry}
          />
        )}
        {cards !== null && (
          <div className="ds-root">
            {relistFailed && (
              <ReadFailed variant="line" title={t('doubts-relist-failed')} onRetry={query.retry} />
            )}
            <div className="ds-prog">
              <span
                className="ds-steps"
                role="progressbar"
                aria-label={t('doubts-progress-label')}
                aria-valuemin={0}
                aria-valuemax={total}
                aria-valuenow={done}
                aria-valuetext={
                  empty
                    ? t('doubts-progress-done', { done, total })
                    : t('doubts-progress', { current, total })
                }
                data-compact={total > STEPS_FIT ? 'true' : undefined}
              >
                {steps.map((step, index) => (
                  <span key={session[index]} className="ds-step" data-step={step} />
                ))}
              </span>
              <span className="ds-progl">
                {empty
                  ? t('doubts-progress-done', { done, total })
                  : t('doubts-progress', { current, total })}
              </span>
            </div>
            <div className="ds-stage" ref={stage} tabIndex={-1}>
              {empty && (
                <div className="ds-empty">
                  <span className="ds-ok" aria-hidden>
                    <span className="ds-ring" />
                    <span className="ds-ring ds-ring2" />
                    <CheckIcon className="ds-chk" />
                  </span>
                  <h2 className="ds-et">
                    {skipped.length > 0 ? t('doubts-paused-title') : t('doubts-empty-title')}
                  </h2>
                  <p className="ds-ed">
                    {skipped.length > 0
                      ? t('doubts-paused-body', { count: skipped.length })
                      : t('doubts-empty-body')}
                  </p>
                  <div className="ds-ea">
                    {skipped.length > 0 && (
                      <Button className="btn pj-primary" onPress={review}>
                        {t('doubts-review', { count: skipped.length })}
                      </Button>
                    )}
                    {log.length > 0 && (
                      <Button className="btn" onPress={undo}>
                        {t('doubts-undo-last')}
                        <kbd className="kbd" aria-hidden>
                          {UNDO_KEY}
                        </kbd>
                      </Button>
                    )}
                  </div>
                </div>
              )}
              <AnimatePresence initial={false} custom={flow}>
                {visible.map((card, index) => (
                  <StackCard
                    key={card.id}
                    card={card}
                    index={index}
                    choices={index === 0 ? headChoices : choicesOf(t, card)}
                    label={t('doubts-card', { current: current + index, total })}
                    editing={editing?.id === card.id ? editing.mode : null}
                    retry={retries.get(card.id) ?? null}
                    flow={flow}
                    lift={lift}
                    reduced={reduced}
                    onChoose={(choice) => {
                      choose(choice);
                    }}
                    onSkip={skip}
                    onEdit={(on) => {
                      const was = editing?.mode;
                      setEditing(on ? { id: card.id, mode: 'edit' } : null);
                      // Back from the picker: the choice that failed is let go.
                      if (!on) setRetries((current) => without(current, card.id));
                      if (!on) refocus(was === 'pick' ? '[data-top] [data-pick]' : undefined);
                    }}
                    onConfirmEdit={(overrides) => {
                      choose(
                        headChoices.findIndex((choice) => choice.edit),
                        overrides,
                      );
                    }}
                    onConfirmPick={(answer, chosen) => {
                      choose(
                        headChoices.findIndex((choice) => choice.pick),
                        undefined,
                        { answer, label: chosen },
                      );
                    }}
                    onOpenSource={onOpenSource}
                    onOpenCitation={onOpenCitation}
                  />
                ))}
              </AnimatePresence>
            </div>
            {!empty && (
              <div className="ds-acts">
                <Button className="btn" onPress={skip}>
                  <kbd className="kbd" aria-hidden>
                    ←
                  </kbd>
                  {t('doubts-skip')}
                </Button>
                <Button className="btn" isDisabled={log.length === 0} onPress={undo}>
                  <ArrowCounterClockwiseIcon aria-hidden />
                  {t('doubts-undo')}
                  <kbd className="kbd" aria-hidden>
                    {UNDO_KEY}
                  </kbd>
                </Button>
                <span className="ds-hint">
                  {t('doubts-hint')} <kbd className="kbd">1</kbd>–
                  <kbd className="kbd">{Math.max(1, Math.min(9, headChoices.length))}</kbd>
                </span>
                <Button
                  className="btn pj-primary"
                  onPress={() => {
                    choose(proposalIndex(headChoices));
                  }}
                >
                  {t('doubts-accept')}
                  <kbd className="kbd ds-kbd-pri" aria-hidden>
                    →
                  </kbd>
                </Button>
              </div>
            )}
          </div>
        )}
      </div>
      <div className="visually-hidden" role="status" aria-live="polite">
        {status}
      </div>
    </div>
  );
}
