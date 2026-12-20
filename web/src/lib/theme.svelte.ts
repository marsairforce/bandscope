// Light/dark theme, fleet-harmonized (2026-12-20). Same shape as
// Periodic Lab's theme.svelte.ts — a reactive value, `data-theme`
// on <html>, localStorage key 'theme' — plus the per-user server
// preference for Janus mode:
//
//   * First paint: the inline script in app.html reads
//     localStorage before CSS applies, so no dark flash.
//   * Standalone / anonymous / no-access: localStorage only.
//     Standalone never calls PUT /api/me/theme and never applies a
//     stored 'local' row over localStorage — the browser is the
//     one user there is, so the browser remembers.
//   * Janus + granted user: /api/me's `theme` (when set) overrides
//     localStorage on load, so the choice follows the user across
//     browsers; toggling persists via PUT /api/me/theme (and still
//     writes localStorage, as the pre-login cache for next time).
//     Unset on the server (null) keeps the local choice until the
//     user toggles, which is what first writes it server-side.
//
// The layout orchestrates the server half (it owns auth state);
// this module only knows about the DOM + localStorage, so there is
// no import cycle with auth.svelte.ts. "Theme", not "tokens" —
// a token is an API key (Travis).

export type Theme = 'dark' | 'light';

/** Shared reactive theme so canvas/SVG renderers can redraw when
 * the user toggles it (Periodic Lab pattern). */
export const theme = $state<{ value: Theme }>({ value: 'dark' });

const STORAGE_KEY = 'theme';

function isTheme(v: unknown): v is Theme {
	return v === 'dark' || v === 'light';
}

/** Adopt whatever app.html's pre-paint script already applied
 * (localStorage, default dark) into reactive state. */
export function initTheme(): void {
	const applied = document.documentElement.dataset.theme;
	theme.value = isTheme(applied) ? applied : 'dark';
}

/** Apply a theme now and cache it in localStorage. Used for the
 * toggle and for the server preference overriding on login. */
export function applyTheme(value: Theme): void {
	theme.value = value;
	document.documentElement.dataset.theme = value;
	try {
		localStorage.setItem(STORAGE_KEY, value);
	} catch {
		// Private-mode storage denial must not break toggling;
		// the theme still applies for this page view.
	}
}

/** Flip dark<->light, apply + cache locally, return the new value
 * so the caller can persist it server-side when appropriate. */
export function toggleTheme(): Theme {
	const next: Theme = theme.value === 'dark' ? 'light' : 'dark';
	applyTheme(next);
	return next;
}

/** Validate a theme string from /api/me before applying it. */
export function asTheme(v: unknown): Theme | null {
	return isTheme(v) ? v : null;
}
