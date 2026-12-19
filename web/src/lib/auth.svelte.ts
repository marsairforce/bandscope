// Auth state for AUTH_MODE=standalone|janus. The backend enforces
// everything; this only decides what the UI shows. Identity items
// (profile, API keys, sessions) live in Janus and are deep-linked,
// never duplicated here — fleet pattern, see PATTERNS.md.

export interface Me {
	mode: 'standalone' | 'janus';
	issuer_url: string | null;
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

export async function loadMe(): Promise<void> {
	try {
		const res = await fetch('/api/me');
		auth.me = res.ok ? ((await res.json()) as Me) : null;
	} catch {
		auth.me = null;
	}
	auth.loaded = true;
}

export const isJanus = () => auth.me?.mode === 'janus';
export const currentUser = () => auth.me?.user ?? null;
export const isAdmin = () =>
	auth.me?.mode === 'standalone' || (auth.me?.user?.roles.includes('admin') ?? false);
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
