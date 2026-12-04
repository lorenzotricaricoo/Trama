import { useCallback } from 'react';
import { usePersistedValue } from '../ui/usePersistedValue';

const KEY = 'trama.sidebar.collapsed';

/** Whether the sidebar is collapsed to the icon rail; remembered across launches. */
export function useSidebarCollapsed(): [boolean, () => void] {
  const [collapsed, setCollapsed] = usePersistedValue<boolean>(
    KEY,
    (raw) => raw === 'true',
    (collapsed) => String(collapsed),
    false,
  );
  const toggle = useCallback(() => {
    setCollapsed(!collapsed);
  }, [collapsed, setCollapsed]);
  return [collapsed, toggle];
}
