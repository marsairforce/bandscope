// Auth state for AUTH_MODE=standalone|janus. The backend enforces
// everything; this only decides what the UI shows. Identity items
// (profile, API keys, sessions) live in Janus and are deep-linked,
// never duplicated here — fleet pattern, see PATTERNS.md.

export interface Me {
	app_name?: string;
	mode: 'standalone' | 'janus';
	issuer_url: string | null;
	/** Backend verdict: may this viewer use the personal layer?
	 * False for anonymous Janus visitors AND for signed-in users
	 * not granted a Bandscope role yet (the no-access state). */
	has_access?: boolean;
	roles?: string[];
	/** Per-user theme preference ('dark' | 'light'), null when
	 * never set server-side. Only applied in Janus mode for a
	 * granted user — standalone/anonymous theme is localStorage
	 * (lib/theme.svelte.ts, layout orchestration). */
	theme?: 'dark' | 'light' | null;
	user: {
		sub: string;
		username: string;
		display_name: string;
		picture: string | null;
		colour: string;
		roles: string[];
	} | null;
}

export const auth = $state<{ me: Me | null; loaded: boolean }>({ me: null, loaded: false });

let loadPromise: Promise<void> | null = null;
let lastFetchAt = 0;
let refreshPromise: Promise<void> | null = null;
let recheckTimer: ReturnType<typeof setTimeout> | null = null;

/** Minimum gap between focus/visibility re-checks. Focus and
 * visibilitychange fire together when a tab returns, and alt-tab
 * flapping must not turn into a /api/me hammer; the in-flight
 * promise below coalesces the simultaneous pair, this throttles
 * the rapid-fire case. Short enough that returning from logging
 * out in Janus still drops this tab to logged-out promptly. */
const RECHECK_THROTTLE_MS = 2000;

async function fetchMe(): Promise<void> {
	lastFetchAt = Date.now();
	try {
		const res = await fetch('/api/me');
		// Only a successful answer replaces state: a transient
		// network failure must not flash the UI to logged-out.
		// (The initial load starts from null anyway.)
		if (res.ok) auth.me = (await res.json()) as Me;
	} catch {
		// Keep whatever we had; see above.
	}
	auth.loaded = true;
}

export function loadMe(): Promise<void> {
	// Cached: layout and pages may both await auth state; one
	// /api/me request serves everyone, and pages can wait for it
	// before deciding whether personal-layer fetches are allowed.
	loadPromise ??= fetchMe();
	return loadPromise;
}

/** Wait until auth state is known (mode + user, if any). */
export const ensureAuth = loadMe;

/** Re-check /api/me, bypassing the loadMe cache. This is how an
 * open tab learns its local session is gone — e.g. Travis logs
 * out of Janus, Janus back-channel-logs-out Bandscope (deleting
 * the session server-side), and this tab must drop the user chip
 * and gated UI instead of looking logged in until a reload.
 * Replacing `auth.me` wholesale is what updates the chip/nav:
 * they all derive from it reactively. No-ops unless Janus mode
 * with a signed-in user (standalone/anonymous have nothing to
 * lose), throttled, and never concurrent with itself. */
export function refreshMe(): Promise<void> {
	if (!auth.loaded || auth.me?.mode !== 'janus' || !auth.me.user) {
		return Promise.resolve();
	}
	if (refreshPromise) return refreshPromise;
	const sinceLast = Date.now() - lastFetchAt;
	if (sinceLast < RECHECK_THROTTLE_MS) {
		// Trailing edge: a focus inside the throttle window (load
		// tab, immediately log out of Janus, come straight back)
		// must not be dropped entirely — re-check once the window
		// opens, if the tab is still here and still signed in.
		recheckTimer ??= setTimeout(() => {
			recheckTimer = null;
			if (document.visibilityState === 'visible') void refreshMe();
		}, RECHECK_THROTTLE_MS - sinceLast + 50);
		return Promise.resolve();
	}
	refreshPromise = fetchMe().finally(() => {
		refreshPromise = null;
	});
	return refreshPromise;
}

/** Wire refreshMe to the tab becoming visible/focused again.
 * Returns a cleanup function (layout onMount). */
export function installAuthRecheck(): () => void {
	const onFocus = () => void refreshMe();
	const onVisibility = () => {
		if (document.visibilityState === 'visible') void refreshMe();
	};
	window.addEventListener('focus', onFocus);
	document.addEventListener('visibilitychange', onVisibility);
	return () => {
		window.removeEventListener('focus', onFocus);
		document.removeEventListener('visibilitychange', onVisibility);
	};
}

export const isJanus = () => auth.me?.mode === 'janus';
export const currentUser = () => auth.me?.user ?? null;
export const isAdmin = () =>
	auth.me?.mode === 'standalone' || (auth.me?.user?.roles.includes('admin') ?? false);
/** Personal layer (own logbook, repeaters, home read, clubs):
 * standalone always; Janus mode needs a logged-in user holding a
 * personal role — mirrors CurrentUser::can_use_personal in
 * src/auth.rs. Anonymous public pages must check this before
 * fetching personal data, or the 401 becomes a scary banner. */
export const canUsePersonal = () => {
	if (auth.me?.mode === 'standalone') return true;
	// Prefer the backend's has_access verdict; the role list is
	// only a fallback for an older backend without the field.
	if (typeof auth.me?.has_access === 'boolean') return auth.me.has_access;
	return (
		auth.me?.user?.roles.some((r) =>
			['login', 'read', 'viewer', 'edit', 'editor', 'admin'].includes(r)
		) ?? false
	);
};
/** Signed in through Janus but not granted Bandscope yet: show
 * the dedicated no-access state (lib/NoAccess.svelte), keep the
 * public reference working, and never fire personal fetches that
 * would 403. Distinct from anonymous (login wall) and from a
 * granted user missing a higher role (e.g. non-admin Settings). */
export const isNoAccess = () =>
	auth.loaded && isJanus() && !!currentUser() && !canUsePersonal();
export const canEdit = () =>
	auth.me?.mode === 'standalone' ||
	(auth.me?.user?.roles.some((r) => ['edit', 'editor', 'admin'].includes(r)) ?? false);

export function csrfToken(): string {
	const match = document.cookie.match(/(?:^|;\s*)bandscope_csrf=([^;]*)/);
	return match ? decodeURIComponent(match[1]) : '';
}

export async function logout(): Promise<void> {
	try {
		const res = await fetch('/auth/logout', {
			method: 'POST',
			headers: { 'x-csrf-token': csrfToken() }
		});
		const data = (await res.json().catch(() => ({}))) as { redirect?: string };
		location.href = data.redirect || '/';
	} catch {
		location.href = '/';
	}
}
