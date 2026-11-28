import { isTauri } from '@tauri-apps/api/core';
import { useCallback, useEffect, useState } from 'react';
import { listProjects, type ProjectRow } from './api';

/** The projects, shared by the sidebar and the screens; `revision` changes on every reload. */
export interface Projects {
  /** Null while the first read runs. */
  list: ProjectRow[] | null;
  revision: number;
  /** Reads the projects again, after an edit here or a change of the curator. */
  reload: () => void;
}

export function useProjects(): Projects {
  // Outside the app (a plain browser) there is no core to ask.
  const [list, setList] = useState<ProjectRow[] | null>(() => (isTauri() ? null : []));
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    listProjects()
      .then((projects) => {
        if (active) setList(projects);
      })
      .catch((error: unknown) => {
        console.error('Cannot list the projects', error);
        if (active) setList([]);
      });
    return () => {
      active = false;
    };
  }, [revision]);

  const reload = useCallback(() => setRevision((current) => current + 1), []);
  return { list, revision, reload };
}
