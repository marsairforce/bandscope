<script lang="ts">
	// Dedicated no-access state: signed in through Janus, but no
	// Bandscope role granted yet (backend /api/me has_access=false).
	// This is not a login wall and not an error — the person is
	// authenticated, an administrator simply has not granted them
	// this application in Janus. Public reference pages still work;
	// personal features wait for the grant. Shown instead of empty
	// personal pages or confusing 401/403 banners.
	import { auth, currentUser, logout } from './auth.svelte';

	let { feature = '' }: { feature?: string } = $props();

	const user = $derived(currentUser());
	const appName = $derived(auth.me?.app_name || 'Bandscope');
	const issuer = $derived(auth.me?.issuer_url ?? '');
	const username = $derived(user?.username || user?.display_name || '');
</script>

<section class="panel no-access" role="status">
	<h1>You have not been granted access to this application yet</h1>
	<p>
		You're signed in to Janus as <strong>{username}</strong>{#if user?.display_name && user.display_name !== username}
			({user.display_name}){/if}, but your account has not been granted access to
		<strong>{appName}</strong> yet. An administrator must grant you a {appName} role (for example
		<span class="mono">login</span>) in Janus before the personal features open up — there is
		nothing you need to fix, and signing in again won't change it until the grant is made.
	</p>
	{#if feature}
		<p class="muted">
			That includes {feature}: it stays unavailable until an administrator grants your account
			access to {appName} in Janus.
		</p>
	{/if}
	<p class="muted">
		The public reference still works in the meantime — the
		<a href="/">Spectrum Explorer</a>, <a href="/guide">Shortwave Guide</a>,
		<a href="/bands">Band Reference</a>, <a href="/modes">Modes</a>,
		<a href="/regions">Regions</a>, <a href="/glossary">Glossary</a> and
		<a href="/codes">Codes</a> need no grant. Your station logbook, clubs, repeaters, home
		location and settings are the parts that wait for access.
	</p>
	<div class="actions">
		{#if issuer}
			<a class="btn primary" href={issuer}>Open Janus</a>
		{/if}
		<a class="btn" href="/">Browse the public reference</a>
		<button type="button" onclick={logout}>Log out / switch user</button>
	</div>
	<p class="muted small">
		Wrong account? Log out / switch user ends this Janus session and returns you here, where you
		can sign in as someone else.
	</p>
</section>

<style>
	.no-access {
		max-width: 46rem;
	}
	.actions {
		display: flex;
		gap: 0.6rem;
		flex-wrap: wrap;
		margin: 1rem 0 0.5rem;
	}
	.small {
		font-size: 0.85rem;
	}
</style>
