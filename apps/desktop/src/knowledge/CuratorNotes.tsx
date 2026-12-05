import { useEffect, useImperativeHandle, useRef, useState, type Ref } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { ShowNotice } from '../shell/Notice';
import { KEY_SYMBOLS, modShortcut, submitPressed } from '../shell/shortcuts';
import { IconButton } from '../ui/IconButton';
import { ChatTeardropTextIcon, CheckIcon, XIcon } from '../ui/icons';
import {
  addCuratorNote,
  editCuratorNote,
  removeCuratorNote,
  type CuratorNote,
  type Item,
} from './api';
import { Tile } from './Tile';
import { useChangeNotice } from './useChangeNotice';
import './history.css';
import { useDay } from '../i18n/dates';
import './knowledge.css';

/** What a note is about: the page, or one of its items. */
export type NoteTargetRef =
  | { kind: 'project' | 'person'; id: string; name: string }
  | { kind: 'item'; id: string; text: string; itemKind: Item['kind'] };

/** Opens the composer from elsewhere on the page (the header button, an item's menu). */
export interface CuratorNotesHandle {
  write: (target?: NoteTargetRef) => void;
}

export interface Composer {
  target: NoteTargetRef;
  /** The note being edited, or null for a new one. */
  editing: string | null;
  text: string;
}

/**
 * The composer's state, kept by the page above the part a failed read replaces: what the
 * user is writing survives a failed read again and is there after *Try again*.
 */
export interface ComposerDraft {
  composer: Composer | null;
  setComposer: (composer: Composer | null) => void;
}

/**
 * The notes for the curator on a project or person page (ADR 0009): the opposite of a
 * doubt, the user tells the curator something. Writing, editing and removing a note are
 * changes, shown in the history and undone like any other.
 */
export function CuratorNotes({
  ref,
  page,
  notes,
  items,
  draft,
  onNotice,
}: {
  ref?: Ref<CuratorNotesHandle>;
  page: { kind: 'project' | 'person'; id: string; name: string };
  notes: readonly CuratorNote[];
  /** The page's items, to name the item a note is about. */
  items: readonly Item[];
  draft: ComposerDraft;
  onNotice: ShowNotice;
}) {
  const { t } = useI18n();
  const day = useDay();
  const announce = useChangeNotice(onNotice);
  const { composer, setComposer } = draft;
  const area = useRef<HTMLTextAreaElement>(null);
  const tile = useRef<HTMLDivElement>(null);
  const writeButton = useRef<HTMLButtonElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const pageTarget: NoteTargetRef = { kind: page.kind, id: page.id, name: page.name };

  // Opening the composer remembers what had the focus (the button that opened it; for a
  // menu's item, the menu's button) to give it back on Esc and Cancel. Nothing focused,
  // nothing is remembered: an older opener is forgotten.
  const openComposer = (next: Composer) => {
    const active = document.activeElement;
    opener.current =
      active instanceof HTMLElement && active !== document.body && !active.closest('.nt-comp')
        ? (menuButtonOf(active) ?? active)
        : null;
    setComposer(next);
  };

  useImperativeHandle(ref, () => ({
    write: (target) => openComposer({ target: target ?? pageTarget, editing: null, text: '' }),
  }));

  // The composer takes the focus when it opens, and shows in the page.
  const open = composer !== null;
  const targetKey = composer ? `${composer.target.id}-${composer.editing}` : '';
  useEffect(() => {
    if (!open) return;
    area.current?.focus();
    tile.current?.scrollIntoView?.({ block: 'nearest' });
  }, [open, targetKey]);

  // Esc and Cancel: the focus goes back to the opener or, when it is gone (the write button
  // hides while the composer is open), to the write button that shows again.
  const returning = useRef(false);
  const cancel = () => {
    returning.current = true;
    setComposer(null);
  };
  useEffect(() => {
    if (open || !returning.current) return;
    returning.current = false;
    const back = opener.current?.isConnected ? opener.current : writeButton.current;
    opener.current = null;
    back?.focus();
  }, [open]);

  const itemOf = (note: CuratorNote) =>
    note.targetKind === 'item' ? items.find((item) => item.id === note.targetId) : undefined;
  const targetOf = (note: CuratorNote): NoteTargetRef => {
    const item = itemOf(note);
    return item ? { kind: 'item', id: item.id, text: item.text, itemKind: item.kind } : pageTarget;
  };

  const fail = (error: unknown) => {
    console.error('Cannot save the note', error);
    onNotice(t('note-failed'));
  };
  // The composer stays open, with its text, until the core saved the note: a failure
  // keeps what the user wrote, to try again.
  const [saving, setSaving] = useState(false);
  const save = () => {
    if (!composer || saving) return;
    const text = composer.text.trim();
    if (!text) return;
    const { target, editing } = composer;
    setSaving(true);
    const saved = editing
      ? editCuratorNote(editing, text).then((change) => announce(t('note-edited'), change))
      : addCuratorNote(target.kind, target.id, text).then((change) =>
          announce(t('note-saved'), change),
        );
    saved
      .then(() => {
        opener.current = null;
        setComposer(null);
      })
      .catch(fail)
      .finally(() => setSaving(false));
  };
  const remove = (note: CuratorNote) => {
    removeCuratorNote(note.id)
      .then((change) => announce(t('note-removed'), change))
      .catch(fail);
  };

  const chip = (target: NoteTargetRef) =>
    target.kind === 'item'
      ? t('note-item-chip', { kind: target.itemKind, text: target.text })
      : target.name;
  const placeholder = (target: NoteTargetRef) =>
    target.kind === 'item'
      ? t('note-placeholder-item')
      : t(target.kind === 'project' ? 'note-placeholder-project' : 'note-placeholder-person', {
          name: target.name,
        });
  const shortcut = modShortcut(KEY_SYMBOLS.return);

  return (
    <div ref={tile} className="nt-wrap">
      <Tile
        title={
          <span className="pj-notes-h">
            <ChatTeardropTextIcon aria-hidden />
            {t('project-notes')}
          </span>
        }
        count={notes.length > 0 ? String(notes.length) : undefined}
        action={
          !open && (
            <Button
              ref={writeButton}
              className="nt-write"
              onPress={() => openComposer({ target: pageTarget, editing: null, text: '' })}
            >
              {t('note-write-short')}
            </Button>
          )
        }
      >
        {composer && (
          <div className="nt-comp">
            <div className="nt-ctop">
              <span>{t('note-composer-target')}</span>
              <span className="chip nt-target">{chip(composer.target)}</span>
              {composer.target.kind === 'item' && composer.editing === null && (
                <IconButton
                  icon={XIcon}
                  label={t('note-composer-whole-page')}
                  className="nt-cx"
                  onPress={() => setComposer({ ...composer, target: pageTarget })}
                />
              )}
            </div>
            <textarea
              ref={area}
              className="nt-ta"
              aria-label={t('note-label')}
              placeholder={placeholder(composer.target)}
              value={composer.text}
              rows={3}
              onChange={(event) => setComposer({ ...composer, text: event.target.value })}
              onKeyDown={(event) => {
                if (submitPressed(event)) {
                  event.preventDefault();
                  save();
                } else if (event.key === 'Escape') {
                  event.preventDefault();
                  event.stopPropagation();
                  cancel();
                }
              }}
            />
            <p className="nt-hint">
              {t('note-hint', {
                scope: composer.target.kind === 'item' ? t('note-scope-item') : page.name,
              })}
            </p>
            <div className="nt-acts">
              <Button className="btn" onPress={cancel}>
                {t('note-cancel')}
              </Button>
              <Button
                className="btn pj-primary"
                isDisabled={saving || !composer.text.trim()}
                onPress={save}
              >
                {composer.editing ? t('note-save-edit') : t('note-save')}
                <kbd className="kbd nt-kbd" aria-hidden>
                  {shortcut}
                </kbd>
              </Button>
            </div>
          </div>
        )}
        {notes.length === 0 && !open ? (
          <p className="pj-none nt-empty">{t('note-empty')}</p>
        ) : (
          <ul className="pj-rows">
            {notes.map((note) => {
              const item = itemOf(note);
              return (
                <li
                  key={note.id}
                  className="pj-note"
                  data-editing={composer?.editing === note.id || undefined}
                >
                  <q className="pj-note-q">{note.text}</q>
                  {item && (
                    <span className="chip nt-item">
                      {t('note-item-chip', { kind: item.kind, text: item.text })}
                    </span>
                  )}
                  <span className="pj-note-m">
                    <span className="pj-note-ok">
                      <CheckIcon aria-hidden />
                      {t('project-note-taken')}
                    </span>
                    <span>{t('project-note-by-you', { date: day(note.createdAt) })}</span>
                    <span className="nt-na">
                      <Button
                        className="nt-link"
                        aria-label={t('note-edit-label', { text: note.text })}
                        onPress={() =>
                          openComposer({
                            target: targetOf(note),
                            editing: note.id,
                            text: note.text,
                          })
                        }
                      >
                        {t('note-edit')}
                      </Button>
                      <Button
                        className="nt-link"
                        aria-label={t('note-remove-label', { text: note.text })}
                        onPress={() => remove(note)}
                      >
                        {t('note-remove')}
                      </Button>
                    </span>
                  </span>
                </li>
              );
            })}
          </ul>
        )}
      </Tile>
    </div>
  );
}

/** The button of the menu an item belongs to, for an item of an open menu. */
function menuButtonOf(element: HTMLElement): HTMLElement | null {
  const menu = element.closest('[role="menu"]');
  const id = menu?.getAttribute('aria-labelledby')?.split(' ')[0];
  const button = id ? document.getElementById(id) : null;
  return button instanceof HTMLElement ? button : null;
}
