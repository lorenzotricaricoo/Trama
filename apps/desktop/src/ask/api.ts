import { useSyncExternalStore } from 'react';
import { commands, type ConversationRow, type TurnView } from '../bindings';
import { errorCode } from '../lib/error';

/**
 * *Ask* (#432): the commands of `src-tauri/src/ask.rs`, and the question being answered,
 * kept here while the app runs, outside the screen, so opening a source from an answer
 * and coming Back finds the conversation as it was, and a question still being answered.
 */

export type { ConversationRow, TurnView };

export const listConversations = () => commands.listConversations();
export const getConversation = (id: string) => commands.getConversation(id);

/** A question sent and not answered yet. */
interface Pending {
  /** The conversation it follows; null for a new one. */
  conversationId: string | null;
  question: string;
}

/** A question that was not answered: the provider failed, or there is no model. */
interface Failed {
  conversationId: string | null;
  question: string;
  code: string;
}

export interface AskState {
  /** The conversation on screen; null for a new question. */
  open: string | null;
  /** The scope of a new conversation: a project's id, or null for everything. */
  scope: string | null;
  pending: Pending | null;
  failed: Failed | null;
  /** Bumped when a conversation is kept or deleted: the screen reads it again. */
  revision: number;
}

const INITIAL: AskState = { open: null, scope: null, pending: null, failed: null, revision: 0 };
let state: AskState = INITIAL;
/** The question sent last: an answer to an older one, cancelled since, is not shown. */
let sent = 0;
const listeners = new Set<() => void>();

function set(next: Partial<AskState>) {
  state = { ...state, ...next };
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The question being answered and the conversation on screen. */
export function useAsk(): AskState {
  return useSyncExternalStore(subscribe, () => state);
}

/** Opens a kept conversation. */
export function openConversation(id: string) {
  set({ open: id, failed: null });
}

/** Leaves the conversation for a new question, in the same scope. */
export function newQuestion() {
  set({ open: null, failed: null });
}

/** The scope of the next new conversation. */
export function setScope(scope: string | null) {
  set({ scope });
}

/** Asks `question` in the open conversation, or in a new one in the chosen scope. */
export async function ask(question: string): Promise<void> {
  if (state.pending !== null) return;
  const asked = ++sent;
  const conversationId = state.open;
  set({ pending: { conversationId, question }, failed: null });
  try {
    const view = await commands.askQuestion(conversationId, state.scope, question);
    if (asked !== sent) {
      set({ revision: state.revision + 1 });
      return;
    }
    set({ open: view.id, pending: null, revision: state.revision + 1 });
  } catch (error) {
    if (asked !== sent) return;
    const code = errorCode(error);
    set({
      pending: null,
      failed: code === 'cancelled' ? null : { conversationId, question, code },
    });
  }
}

/**
 * Stops the question being answered: the screen lets it go at once, and its answer, if
 * the model still sends one, is dropped.
 */
export function cancel() {
  if (state.pending === null) return;
  sent++;
  set({ pending: null });
  commands.cancelQuestion().catch((error: unknown) => {
    console.error('Cannot cancel the question', error);
  });
}

/** Deletes a conversation for good; the screen leaves it if it was open. */
export async function removeConversation(id: string): Promise<void> {
  await commands.deleteConversation(id);
  set({ open: state.open === id ? null : state.open, revision: state.revision + 1 });
}

/** Forgets the question and the conversation: for the tests. */
export function resetAsk() {
  state = INITIAL;
  sent = 0;
  for (const listener of listeners) listener();
}
