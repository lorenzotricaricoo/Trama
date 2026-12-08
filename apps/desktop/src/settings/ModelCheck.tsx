import { useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { CheckCircleIcon, WarningIcon, XIcon } from '../ui/icons';
import { api, errorCode, type ModelCheckEstimate, type ModelCheckPayload, type Task } from './api';
import { cancelModelCheck, startModelCheck, useModelCheck } from './modelCheckStore';
import { ErrorText } from './ui';
import './settings-model-check.css';

/**
 * How many invented texts a check of each task reads; answers have no check yet, and
 * embeddings have their own (`EmbeddingsCheck`).
 */
const TEXTS: Record<Task, number> = {
  extraction: 3,
  summary: 1,
  page_writing: 1,
  answers: 0,
  embeddings: 0,
};

interface Props {
  task: Task;
  /** The task's choice, as a key: a result of another model is not shown. */
  modelKey: string;
  modelId: string;
  currency: string;
}

/**
 * "Check this model" beside a task's model (#375): says first what it sends and about
 * what it costs, then the step it is on, then the verdict with its reasons and a compact
 * detail. The last result stays while the app runs ([`useModelCheck`]).
 */
export function ModelCheck({ task, modelKey, modelId, currency }: Props) {
  const { t } = useI18n();
  const check = useModelCheck(task);
  const state = check?.model === modelKey ? check : undefined;
  const [estimate, setEstimate] = useState<ModelCheckEstimate | 'loading' | null>(null);
  const [estimateError, setEstimateError] = useState<string | null>(null);
  const money = useMoney(currency);

  const ask = async () => {
    setEstimateError(null);
    setEstimate('loading');
    try {
      setEstimate(await api.modelCheckEstimate(task));
    } catch (err) {
      setEstimate(null);
      setEstimateError(errorCode(err));
    }
  };

  const start = () => {
    setEstimate(null);
    void startModelCheck(task, modelKey);
  };

  if (state?.status === 'running') {
    const step = state.step;
    return (
      <div className="set-check" aria-label={t('settings-model-check-label', { model: modelId })}>
        <p role="status" className="set-check-line">
          {step === null
            ? t('settings-model-check-starting')
            : t('settings-model-check-running', {
                step: t(`settings-model-check-step-${step.step}`),
                source: step.source,
                sources: step.sources,
              })}
        </p>
        <Button className="set-link" onPress={() => void cancelModelCheck(task)}>
          {t('settings-model-check-cancel')}
        </Button>
      </div>
    );
  }

  return (
    <div className="set-check" aria-label={t('settings-model-check-label', { model: modelId })}>
      {estimate === null && (
        <Button className="set-link" onPress={() => void ask()}>
          {state === undefined ? t('settings-model-check') : t('settings-model-check-again')}
        </Button>
      )}
      {estimate === 'loading' && (
        <p className="set-check-line">{t('settings-model-check-estimating')}</p>
      )}
      {estimate !== null && estimate !== 'loading' && (
        <div className="set-check-confirm">
          <p className="set-check-line">
            {estimate.costMicros === null
              ? t('settings-model-check-confirm-unpriced', {
                  model: modelId,
                  texts: TEXTS[task],
                  requests: estimate.requests,
                  tokens: estimate.inputTokens + estimate.outputTokens,
                })
              : t('settings-model-check-confirm', {
                  model: modelId,
                  texts: TEXTS[task],
                  requests: estimate.requests,
                  tokens: estimate.inputTokens + estimate.outputTokens,
                  cost: money(estimate.costMicros),
                })}
          </p>
          <div className="set-check-buttons">
            <Button className="set-btn" onPress={start}>
              {t('settings-model-check-start')}
            </Button>
            <Button className="set-link" onPress={() => setEstimate(null)}>
              {t('settings-model-check-not-now')}
            </Button>
          </div>
        </div>
      )}
      <ErrorText code={estimateError} />
      {state?.status === 'cancelled' && (
        <p role="status" className="set-check-line">
          {t('settings-model-check-cancelled')}
        </p>
      )}
      {state?.status === 'failed' && <ErrorText code={state.code} />}
      {state?.status === 'done' && <Result result={state.result} money={money} />}
    </div>
  );
}

function useMoney(currency: string) {
  const { locale } = useI18n();
  return (micros: number) =>
    new Intl.NumberFormat(locale, {
      style: 'currency',
      currency,
      // A check costs cents or less: show them.
      maximumSignificantDigits: 2,
    }).format(micros / 1e6);
}

const VERDICT_ICONS = {
  good: CheckCircleIcon,
  warning: WarningIcon,
  not_usable: XIcon,
} as const;

/** The verdict, its reasons in plain words and the detail. */
function Result({
  result,
  money,
}: {
  result: ModelCheckPayload;
  money: (micros: number) => string;
}) {
  const { t } = useI18n();
  const Icon = VERDICT_ICONS[result.verdict];
  const formats = [...new Set(result.steps.flatMap((s) => (s.format === null ? [] : [s.format])))];
  const detail: string[] = [];
  if (formats.length > 0)
    detail.push(t('settings-model-check-format', { format: formats.join(', ') }));
  if (result.quotes) detail.push(t('settings-model-check-quotes', result.quotes));
  if (result.citations) detail.push(t('settings-model-check-citations', result.citations));
  detail.push(t('settings-model-check-facts', result.facts));
  if (result.confidences) {
    const c = result.confidences;
    detail.push(
      t('settings-model-check-confidence', {
        min: c.minPercent,
        median: c.medianPercent,
        max: c.maxPercent,
        confident: c.confident,
        items: c.items,
        threshold: c.thresholdPercent,
      }),
    );
  }
  detail.push(
    t('settings-model-check-usage', {
      seconds: Math.max(1, Math.round(result.elapsedMs / 1000)),
      requests: result.requests,
      tokens: result.inputTokens + result.outputTokens,
    }),
  );
  if (result.costMicros !== null) detail.push(money(result.costMicros));

  return (
    <div className="set-check-result" data-verdict={result.verdict}>
      <p className="set-check-verdict" role="status">
        <Icon aria-hidden />
        {t(`settings-model-check-verdict-${result.verdict}`)}
      </p>
      {result.reasons.length > 0 && (
        <ul className="set-check-reasons">
          {result.reasons.map((reason, at) => (
            <li key={at}>
              {t(`settings-model-check-reason-${reason.code}`, {
                step: reason.step === null ? '' : t(`settings-model-check-step-${reason.step}`),
                format: reason.format ?? '',
                found: reason.count?.found ?? 0,
                of: reason.count?.of ?? 0,
                threshold: reason.thresholdPercent ?? 0,
              })}
            </li>
          ))}
        </ul>
      )}
      <p className="set-check-detail">{detail.join(' · ')}</p>
    </div>
  );
}
