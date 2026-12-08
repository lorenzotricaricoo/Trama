/** The systems the app runs on; the styles know it as `data-platform` on <html>. */
export type Platform = 'macos' | 'windows' | 'linux';

/** The system the window runs on. The one place that tells, so the keys and the styles agree. */
export function platform(): Platform {
  if (/Mac/.test(navigator.platform) || /Mac OS X/.test(navigator.userAgent)) return 'macos';
  if (/Win/.test(navigator.platform) || /Windows/.test(navigator.userAgent)) return 'windows';
  return 'linux';
}

/** Whether the app runs on macOS: ⌘ shortcuts, traffic lights, vibrancy. */
export function onMac(): boolean {
  return platform() === 'macos';
}

/**
 * Whether the page draws the top of the window: under the transparent title bar of macOS, and
 * on Windows, where the window has no title bar of the system (#409). Elsewhere the system
 * draws one above the page.
 */
export function drawsWindowTop(): boolean {
  return platform() !== 'linux';
}

/** Puts the platform on <html> once at start, for `styles/platform.css`. */
export function applyPlatform() {
  document.documentElement.dataset.platform = platform();
}
