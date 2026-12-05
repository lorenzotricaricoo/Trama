import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { Person } from './api';
import { initials, personName } from './format';
import './knowledge.css';

/** A person with their role; a link to their page when `onOpen` is given. */
export function PersonLine({
  person,
  onOpen,
}: {
  person: Person;
  onOpen?: (personId: string) => void;
}) {
  const { t } = useI18n();
  const name = personName(t, person);
  const content = (
    <>
      <span className="pj-av" aria-hidden>
        {initials(name)}
      </span>
      <span className="pj-pers-text">
        <span className="pj-pers-name">{name}</span>
        {person.role && <span className="pj-role">{person.role}</span>}
      </span>
    </>
  );
  return onOpen ? (
    <Button className="pj-pers" onPress={() => onOpen(person.id)}>
      {content}
    </Button>
  ) : (
    <span className="pj-pers">{content}</span>
  );
}
