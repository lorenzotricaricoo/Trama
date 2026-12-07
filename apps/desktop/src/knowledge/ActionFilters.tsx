import {
  Button,
  type Key,
  ListBox,
  ListBoxItem,
  Popover,
  Select,
  SelectValue,
  ToggleButton,
  ToggleButtonGroup,
} from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { CaretDownIcon } from '../ui/icons';
import type { Item, Person } from './api';
import { isOverdue } from './due';
import { personName } from './format';
import '../ui/controls.css';

/** Which actions of a project are shown (#356): all, the user's, the overdue, one person's. */
export type ActionFilter =
  { kind: 'all' } | { kind: 'mine' } | { kind: 'overdue' } | { kind: 'owner'; ownerId: string };

export const ALL_ACTIONS: ActionFilter = { kind: 'all' };

/** The option of the owner picker that picks no one. */
const ANY_OWNER = 'any';

/**
 * Which actions a filter keeps, `undefined` for all. `meId` is the user's person, unknown
 * while it is read; `now` the user's day.
 */
export function keepActions(
  filter: ActionFilter,
  meId: string | null,
  now: number,
): ((item: Item) => boolean) | undefined {
  switch (filter.kind) {
    case 'all':
      return undefined;
    case 'mine':
      return (item) => item.ownerId !== null && item.ownerId === meId;
    case 'overdue':
      return (item) => isOverdue(item, now);
    case 'owner':
      return (item) => item.ownerId === filter.ownerId;
  }
}

/**
 * The filters of a project's actions: *All · Mine · Overdue* side by side, a picker of the
 * owners beside them, and how many actions show when a filter narrows the list. *Mine* is
 * off while the user's person is unknown. Picking an owner clears the three, and the other
 * way round.
 */
export function ActionFilters({
  filter,
  onChange,
  owners,
  canMine,
  shown,
  total,
}: {
  filter: ActionFilter;
  onChange: (filter: ActionFilter) => void;
  /** The people who own actions of the project, the user first. */
  owners: readonly Person[];
  canMine: boolean;
  /** How many actions the filter keeps, of how many the list holds. */
  shown: number;
  total: number;
}) {
  const { t } = useI18n();
  const options = [
    { id: ANY_OWNER, name: t('project-actions-owner-any') },
    ...owners.map((owner) => ({ id: owner.id, name: personName(t, owner) })),
  ];
  return (
    <div className="pj-filters">
      <ToggleButtonGroup
        className="seg"
        aria-label={t('project-actions-filter')}
        selectionMode="single"
        disallowEmptySelection
        selectedKeys={filter.kind === 'owner' ? [] : [filter.kind]}
        onSelectionChange={(keys) => {
          const [choice] = [...keys] as Key[];
          if (choice === 'all' || choice === 'mine' || choice === 'overdue') {
            onChange({ kind: choice });
          }
        }}
      >
        <ToggleButton id="all" className="seg-item">
          {t('project-actions-filter-all')}
        </ToggleButton>
        <ToggleButton id="mine" className="seg-item" isDisabled={!canMine}>
          {t('project-actions-filter-mine')}
        </ToggleButton>
        <ToggleButton id="overdue" className="seg-item">
          {t('project-actions-filter-overdue')}
        </ToggleButton>
      </ToggleButtonGroup>
      {owners.length > 0 && (
        <Select
          className="src-proj"
          aria-label={t('project-actions-owner')}
          selectedKey={filter.kind === 'owner' ? filter.ownerId : ANY_OWNER}
          onSelectionChange={(key) => {
            if (key === null) return;
            onChange(key === ANY_OWNER ? { kind: 'all' } : { kind: 'owner', ownerId: String(key) });
          }}
        >
          <Button className="src-proj-btn" data-active={filter.kind === 'owner' || undefined}>
            <SelectValue className="src-proj-value" />
            <CaretDownIcon className="src-proj-caret" aria-hidden />
          </Button>
          <Popover className="set-popover src-proj-pop" placement="bottom start">
            <ListBox className="set-listbox" items={options}>
              {(option) => (
                <ListBoxItem id={option.id} className="set-option" textValue={option.name}>
                  {option.name}
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
        </Select>
      )}
      <span className="pj-meta pj-filters-meta" aria-live="polite">
        {filter.kind !== 'all' && t('project-actions-shown', { shown, total })}
      </span>
    </div>
  );
}
