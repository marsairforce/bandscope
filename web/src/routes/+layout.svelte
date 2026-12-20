<script lang="ts">
	import '../app.css';
	import { page } from '$app/state';
	import { onMount } from 'svelte';
	import type { Snippet } from 'svelte';
	import {
		auth,
		currentUser,
		installAuthRecheck,
		isAdmin,
		isJanus,
		isNoAccess,
		loadMe
	} from '../lib/auth.svelte';
	import UserChip from '../lib/UserChip.svelte';

	onMount(() => {
		void loadMe();
		// Back-channel logout deletes the local session while this
		// tab sits open; re-checking /api/me on focus/visibility
		// is what drops the chip + gated nav to logged-out when
		// the user comes back to the tab.
		return installAuthRecheck();
	});

	let { children }: { children: Snippet } = $props();

	const allNav = [
		{ href: '/', label: 'Spectrum Explorer' },
		{ href: '/guide', label: 'Shortwave Guide' },
		{ href: '/bands', label: 'Band Reference' },
		{ href: '/modes', label: 'Modes' },
		{ href: '/regions', label: 'Regions' },
		{ href: '/repeaters', label: 'Repeaters' },
		{ href: '/glossary', label: 'Glossary' },
		{ href: '/codes', label: 'Codes' },
		{ href: '/logbook', label: 'Station Logbook' },
		{ href: '/clubs', label: 'Clubs' },
		{ href: '/settings', label: 'Settings' }
	];

	// Settings is admin-only in Janus mode; Clubs exist only in
	// Janus mode with a login (standalone is single-user). The auth
	// state is reactive, so the nav settles once /api/me loads.
	const nav = $derived(
		allNav.filter((item) => {
			if (item.href === '/settings') return !isJanus() || isAdmin();
			if (item.href === '/clubs') return isJanus() && !!currentUser();
			return true;
		})
	);

	function isActive(href: string): boolean {
		return href === '/' ? page.url.pathname === '/' : page.url.pathname.startsWith(href);
	}
</script>

<header>
	<a class="brand" href="/">Bandscope</a>
	<nav>
		{#each nav as item (item.href)}
			<a href={item.href} class:active={isActive(item.href)}>{item.label}</a>
		{/each}
	</nav>
	{#if !isJanus() || (currentUser() && !isNoAccess())}
		<a class="btn primary" href="/logbook?new=1">Log Signal</a>
	{/if}
	<UserChip />
</header>

<main>
	{#if isNoAccess()}
		<p class="no-access-banner" role="status">
			Signed in as <strong>{currentUser()?.username}</strong> — you have not been granted access
			to Bandscope yet. The public reference pages work; your logbook, clubs, repeaters, home
			location and settings open once an administrator grants your account a Bandscope role in
			{#if auth.me?.issuer_url}<a href={auth.me.issuer_url}>Janus</a>{:else}Janus{/if}.
		</p>
	{/if}
	{@render children()}
</main>

<footer>
	<p class="muted">
		Bandscope — a living, interactive reference for the radio spectrum, ELF to UHF. Allocation
		edges are curated in <span class="mono">data/allocations.csv</span>; Canadian / ITU Region 2
		edges where they differ. <a href="/api-docs">Logbook API</a> for station software.
	</p>
</footer>

<style>
	header {
		display: flex;
		align-items: center;
		gap: 2rem;
		padding: 0.8rem 1.5rem;
		border-bottom: 1px solid var(--border);
		background: var(--panel-2);
		flex-wrap: wrap;
	}

	.brand {
		font-size: 1.25rem;
		font-weight: 700;
		color: var(--text);
	}

	.brand:hover {
		text-decoration: none;
		color: var(--accent);
	}

	nav {
		display: flex;
		gap: 1.4rem;
		flex: 1;
		flex-wrap: wrap;
	}

	nav a {
		color: var(--muted);
		padding-bottom: 0.25rem;
		border-bottom: 2px solid transparent;
	}

	nav a:hover {
		color: var(--text);
		text-decoration: none;
	}

	nav a.active {
		color: var(--text);
		border-bottom-color: var(--accent);
	}

	.no-access-banner {
		border: 1px solid var(--accent-dark);
		background: var(--panel);
		border-radius: 10px;
		padding: 0.7rem 1rem;
		margin: 0 0 1.25rem;
	}

	main {
		max-width: 1400px;
		margin: 0 auto;
		padding: 1.25rem 1.5rem 2rem;
	}

	footer {
		max-width: 1400px;
		margin: 0 auto;
		padding: 0 1.5rem 2rem;
		font-size: 0.85rem;
	}
</style>
