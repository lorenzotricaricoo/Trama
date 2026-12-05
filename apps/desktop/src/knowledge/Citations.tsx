import { memo } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { SourceRow } from '../notes/api';
import { useSourceFormat } from '../screens/sources';
import { Hint } from '../ui/Hint';
import type { Citation } from './api';
import { citationHint, citationNumber, distinctCitations } from './format';

/** Opens what a citation points to: a meeting at its minute, a note at its passage. */
export type OpenCitation = (citation: Citation, source: SourceRow) => void;

interface CitationsProps {
  citations: readonly Citation[];
  /** The page's sources, oldest first: a chip shows its source's position. */
  sources: readonly SourceRow[];
  onOpen: OpenCitation;
}

/**
 * Numbered chips after a statement, one per source it was said in. A chip names its source
 * and what it opens to screen readers and in its tooltip.
 */
export const Citations = memo(function Citations({ citations, sources, onOpen }: CitationsProps) {
  const { t } = useI18n();
  const format = useSourceFormat();
  return (
    <>
      {distinctCitations(citations).map((citation) => {
        const n = citationNumber(sources, citation);
        const source = sources[n - 1];
        if (!source) return null;
        const hint = citationHint(t, format.name(source), source, citation);
        return (
          <Hint key={`${citation.sourceId}-${citation.atMs}`} label={hint} placement="bottom">
            <Button
              className="cite"
              aria-label={t('cite-label', { n, hint })}
              onPress={() => onOpen(citation, source)}
            >
              {n}
            </Button>
          </Hint>
        );
      })}
    </>
  );
});
