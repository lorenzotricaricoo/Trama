import { onMac, platform, type Platform } from '../platform';

/** Modifiers of a stored shortcut (`Alt+Super+KeyR`). */
export type Modifier = 'Control' | 'Alt' | 'Shift' | 'Super';

/** The order a label shows the modifiers in. */
export const MODIFIER_ORDER: readonly Modifier[] = ['Control', 'Alt', 'Shift', 'Super'];

/**
 * How each modifier reads: a symbol on macOS, the name of the key elsewhere. These are key
 * names, not sentences: like ⌘ and ⌥ they are the same in every language, so they are not in
 * the catalogs. `Super` is ⌘ on macOS and the Windows key elsewhere.
 */
const LABELS: Record<Modifier, Record<Platform, string>> = {
  Control: { macos: '⌃', windows: 'Ctrl', linux: 'Ctrl' },
  Alt: { macos: '⌥', windows: 'Alt', linux: 'Alt' },
  Shift: { macos: '⇧', windows: 'Shift', linux: 'Shift' },
  Super: { macos: '⌘', windows: 'Win', linux: 'Super' },
};

/** The label of a modifier on this system. */
function modifierLabel(modifier: Modifier): string {
  return LABELS[modifier][platform()];
}

/** A key with its modifiers: `⌥⌘R` on macOS, `Ctrl+Alt+R` elsewhere. */
export function keyCombo(modifiers: readonly Modifier[], key: string): string {
  const names = MODIFIER_ORDER.filter((m) => modifiers.includes(m)).map(modifierLabel);
  return [...names, key].join(onMac() ? '' : '+');
}

/**
 * What every message of the catalogs may read about this system. `$platform` (`macos`,
 * `windows` or `linux`) lets a message say what is right here: `{ $platform -> [windows] … *[other] … }`,
 * where the default branch is the Mac's text. The key names (`{ $keyAlt }`) are for the hints
 * of shortcuts: the modifiers a global shortcut may use, and an example of one.
 */
export function platformKeys(): Record<string, string> {
  return {
    platform: platform(),
    keySuper: modifierLabel('Super'),
    keyAlt: modifierLabel('Alt'),
    keyControl: modifierLabel('Control'),
    // The core's default global shortcut: `Alt+Super+KeyR`, elsewhere `Control+Alt+KeyR`.
    keyExample: keyCombo(onMac() ? ['Alt', 'Super'] : ['Control', 'Alt'], 'R'),
  };
}
