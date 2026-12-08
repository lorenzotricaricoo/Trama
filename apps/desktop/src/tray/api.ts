import { commands, type TrayPanelEntry } from '../bindings';

/**
 * The commands and events of the panel that Trama's icon opens in the notification area of
 * Windows and in the menu bar of macOS (see `src-tauri/src/tray/panel.rs`). The types are
 * generated from Rust (`src/bindings.ts`).
 */

export type { TrayJobState, TrayPanelEntry, TrayPanelState } from '../bindings';

/** Sent to the panel when what it shows changed. */
export const TRAY_PANEL_STATE_EVENT = 'tray-panel-state';
/** Sent to the panel each time it is shown. */
export const TRAY_PANEL_OPENED_EVENT = 'tray-panel-opened';

/** What the panel shows now, for when it loads. */
export const trayPanelState = () => commands.trayPanelState();

/** Says how tall the panel's content is, in CSS pixels: its window takes that height. */
export const fitTrayPanel = (height: number) => commands.fitTrayPanel(height);

/** Closes the panel. */
export const closeTrayPanel = () => commands.closeTrayPanel();

/** Runs an entry of the panel, as its entry of the icon's menu does. */
export const runTrayPanelEntry = (entry: TrayPanelEntry) => commands.runTrayPanelEntry(entry);
