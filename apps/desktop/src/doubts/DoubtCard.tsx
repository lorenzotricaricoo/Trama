import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { Button, Input, Link, TextField } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { OpenCitation } from '../knowledge/Citations';
import type { Citation, ProjectColor } from '../knowledge/api';
import { quoteText } from '../knowledge/format';
import { ProjectStyleFields } from '../knowledge/ProjectStylePicker';
import { ProjectIcon, projectColorClass } from '../knowledge/projectIcons';
import type { SourceRow } from '../notes/api';
import { formatClock, minutes } from '../recording/format';
import { useSourceFormat } from '../screens/sources';
import type { DoubtCard, ProjectOverrides, ProjectSide } from './api';
import { question, type Choice } from './choices';

/** Where the source of a card was said: its name, when, and how long for a meeting. */
function SourceLine({
  source,
  onOpen,
  focusable,
}: {
  source: SourceRow | null;
  onOpen: (source: SourceRow) => void;
  focusable: boolean;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  if (!source) return <div className="ds-src">{t('doubts-source-none')}</div>;
  const meta =
    source.kind === 'meeting' && source.durationMs
      ? t('doubts-source-meeting', {
          when: format.when(source.occurredAt),
          minutes: minutes(source.durationMs),
        })
      : t('doubts-source-note', { when: format.when(source.occurredAt) });
  return (
    <div className="ds-src">
      {t('doubts-source')}{' '}
      <Link
        className="ds-srca"
        isDisabled={!focusable}
        onPress={() => {
          onOpen(source);
        }}
      >
        {format.name(source)}
      </Link>{' '}
      · {meta}
    </div>
  );
}

const DAY_MS = 86_400_000;

/** Whole days from a moment to now. */
function daysSince(at: number): number {
  return Math.max(1, Math.floor((Date.now() - at) / DAY_MS));
}

/** The source a quote comes from: one of the card's sources, or the card's own. */
function quoteSource(card: DoubtCard, quote: Citation): SourceRow | null {
  return card.sources.find((source) => source.id === quote.sourceId) ?? card.source;
}

interface QuoteProps {
  quote: Citation;
  card: DoubtCard;
  top: boolean;
  onOpenCitation: OpenCitation;
}

/** A quote, with the moment or passage that opens its source. */
function Quote({ quote, card, top, onOpenCitation }: QuoteProps) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const source = quoteSource(card, quote);
  const at = quote.atMs === null ? null : formatClock(quote.atMs);
  return (
    <div className="ds-quote">
      <q>{quoteText(source, quote.quote)}</q>
      {source && (
        <Button
          className="ds-ts"
          isDisabled={!top}
          aria-label={
            at === null
              ? t('doubts-open-passage', { source: format.name(source) })
              : t('history-open-source-at', { source: format.name(source), at })
          }
          onPress={() => {
            onOpenCitation(quote, source);
          }}
        >
          {at ?? t('history-passage')}
        </Button>
      )}
    </div>
  );
}

interface ProjectPairProps {
  /** The project that would be merged, then the one it would join. */
  sides: readonly ProjectSide[];
  card: DoubtCard;
  top: boolean;
  onOpenCitation: OpenCitation;
}

/** Two projects that may be the same, side by side, each with a quote of its own. */
function ProjectPair({ sides, card, top, onOpenCitation }: ProjectPairProps) {
  const { t } = useI18n();
  return (
    <div className="ds-pair">
      {sides.map((side, index) => (
        <div key={side.id} className="ds-side" data-kept={index === 1 || undefined}>
          <div className="ds-sideh">
            <span className={`pj-big ${projectColorClass(side.color)}`} aria-hidden>
              <ProjectIcon name={side.icon} />
            </span>
            <div className="ds-sidet">
              <div className="ds-npn">{side.name}</div>
              <div className="ds-npd">{side.description || t('doubts-project-no-description')}</div>
            </div>
            {index === 1 && <span className="ds-kept">{t('doubts-project-kept')}</span>}
          </div>
          {side.quotes.slice(0, 1).map((quote, at) => (
            <Quote key={at} quote={quote} card={card} top={top} onOpenCitation={onOpenCitation} />
          ))}
        </div>
      ))}
    </div>
  );
}

interface CardBodyProps {
  card: DoubtCard;
  choices: readonly Choice[];
  /** Only the card on top can be used; the others are seen behind it. */
  top: boolean;
  onChoose: (index: number) => void;
  onOpenSource: (source: SourceRow) => void;
  onOpenCitation: OpenCitation;
}

/** What a card says: the source, the question, why the curator has a doubt, the answers. */
export function CardBody({
  card,
  choices,
  top,
  onChoose,
  onOpenSource,
  onOpenCitation,
}: CardBodyProps) {
  const { t } = useI18n();
  const project = card.kind === 'newProject' ? card.subject.project : null;
  const pair =
    card.kind === 'sameProject' && card.subject.projects.length === 2
      ? card.subject.projects
      : null;
  // The quotes go with their project when each side has its own.
  const pairQuotes = pair?.some((side) => side.quotes.length > 0) ?? false;
  const quiet = card.kind === 'closeAction' && card.subject.stale ? card.subject.quietSince : null;
  // Quotes from several sources (a doubt of the maintenance pass): no single source to name.
  const source = card.sources.length > 1 ? null : card.source;
  return (
    <>
      <SourceLine source={source} onOpen={onOpenSource} focusable={top} />
      <h2 className="ds-q" id={`doubt-q-${card.id}`} tabIndex={top ? -1 : undefined}>
        {question(t, card)}
      </h2>
      {project && (
        <div className="ds-np">
          <span className={`pj-big ${projectColorClass(project.color)}`} aria-hidden>
            <ProjectIcon name={project.icon} />
          </span>
          <div>
            <div className="ds-npn">{project.name}</div>
            <div className="ds-npd">{project.description || t('doubts-new-project-kind')}</div>
          </div>
        </div>
      )}
      {pair && <ProjectPair sides={pair} card={card} top={top} onOpenCitation={onOpenCitation} />}
      {quiet !== null && (
        <p className="ds-quiet">{t('doubts-stale-quiet', { days: daysSince(quiet) })}</p>
      )}
      {card.quotes.length > 0 && !pairQuotes && (
        <div className="ds-ev">
          <div className="ds-label">{t('doubts-why')}</div>
          {card.quotes.slice(0, 2).map((quote, index) => (
            <Quote
              key={index}
              quote={quote}
              card={card}
              top={top}
              onOpenCitation={onOpenCitation}
            />
          ))}
        </div>
      )}
      <div className={choices.length > 3 ? 'ds-opts ds-opts2' : 'ds-opts'}>
        {choices.map((choice, index) => (
          <Button
            key={`${choice.option}-${String(choice.edit)}-${String(choice.pick)}`}
            className="ds-opt"
            data-proposal={choice.proposal || undefined}
            data-pick={choice.pick || undefined}
            isDisabled={!top}
            onPress={() => {
              onChoose(index);
            }}
          >
            <kbd className="kbd" aria-hidden>
              {index + 1}
            </kbd>
            <span className="ds-ol">{choice.label}</span>
            {choice.proposal && <span className="ds-pn">{t('doubts-proposal')}</span>}
          </Button>
        ))}
      </div>
    </>
  );
}

interface ProjectEditorProps {
  card: DoubtCard;
  onBack: () => void;
  onConfirm: (overrides: ProjectOverrides) => void;
}

/** "Yes, but": the new project with another name, icon or colour before it is created. */
export function ProjectEditor({ card, onBack, onConfirm }: ProjectEditorProps) {
  const { t } = useI18n();
  const proposed = card.subject.project;
  const [name, setName] = useState(proposed?.name ?? '');
  const [icon, setIcon] = useState<string | null>(proposed?.icon ?? null);
  const [color, setColor] = useState<ProjectColor | null>(proposed?.color ?? 'pc1');
  const input = useRef<HTMLInputElement>(null);
  const clean = name.trim();

  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);

  const confirm = () => {
    if (!clean) return;
    const overrides: ProjectOverrides = {};
    if (clean !== proposed?.name) overrides.name = clean;
    if (icon && icon !== proposed?.icon) overrides.icon = icon;
    if (color && color !== proposed?.color) overrides.color = color;
    onConfirm(overrides);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onBack();
    } else if (event.key === 'Enter' && (event.target as HTMLElement).tagName === 'INPUT') {
      event.preventDefault();
      confirm();
    }
  };

  return (
    <div className="ds-edit" role="group" aria-label={t('doubts-edit-group')} onKeyDown={onKeyDown}>
      <h2 className="ds-q">{t('doubts-edit-title')}</h2>
      <TextField
        className="ds-name"
        aria-label={t('doubts-edit-name')}
        value={name}
        onChange={setName}
      >
        <span className={`pj-big ${projectColorClass(color)}`} aria-hidden>
          <ProjectIcon name={icon} />
        </span>
        <Input ref={input} className="ds-input" />
      </TextField>
      <div>
        <div className="ds-label" aria-hidden>
          {t('project-style-icon')}
        </div>
        <ProjectStyleFields
          icon={icon}
          color={color}
          iconsClassName="ds-icons"
          colorsClassName="ds-cols"
          colorsLabel={
            <div className="ds-label ds-label-col" aria-hidden>
              {t('project-style-color')}
            </div>
          }
          onChange={(changes) => {
            if (changes.icon) setIcon(changes.icon);
            if (changes.color) setColor(changes.color);
          }}
        />
      </div>
      <div className="ds-eacts">
        <Button className="btn" onPress={onBack}>
          <kbd className="kbd" aria-hidden>
            {t('key-escape')}
          </kbd>
          {t('doubts-edit-back')}
        </Button>
        <span className="ds-hint">{t('doubts-edit-hint')}</span>
        <Button className="btn pj-primary" isDisabled={!clean} onPress={confirm}>
          {t('doubts-edit-create', { name: clean || t('doubts-edit-unnamed') })}
          <kbd className="kbd ds-kbd-pri" aria-hidden>
            ↵
          </kbd>
        </Button>
      </div>
    </div>
  );
}
