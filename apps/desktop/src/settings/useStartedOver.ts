import { createContext, useContext } from 'react';
import type { StartedOver } from './api';

/**
 * Called once the library started over (#153): the window builds the shell again, so
 * every screen reads the library afresh, and says what happened. Outside the app (a
 * test of Settings alone) it does nothing.
 */
export const StartedOverContext = createContext<(done: StartedOver) => void>(() => {});

export function useStartedOver() {
  return useContext(StartedOverContext);
}
