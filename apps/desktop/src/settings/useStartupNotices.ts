import { isTauri } from '@tauri-apps/api/core';
import { useCallback, useEffect, useState } from 'react';
import { api, type StartupNotice } from './api';

/**
 * The problems found at start (a library that couldn't be opened, settings that had to be
 * reset), read once after the window opens. They stay on screen until the user closes
 * them, and Settings keeps showing them: a library that did not open must not go
 * unnoticed, nor which library new meetings go to instead.
 */
export function useStartupNotices() {
  const [notices, setNotices] = useState<readonly StartupNotice[]>([]);
  useEffect(() => {
    if (!isTauri()) return;
    let current = true;
    api
      .startupNotices()
      .then((read) => {
        if (current) setNotices(read);
      })
      .catch(() => {});
    return () => {
      current = false;
    };
  }, []);
  const dismiss = useCallback(() => setNotices([]), []);
  return { notices, dismiss };
}
