<script lang="ts">
	// Fleet user-chip pull-down: same avatar/name/chevron/keyboard
	// behaviour as Janus. App-local items first (My logbook), then
	// identity items deep-linking to Janus (Profile, API keys,
	// Sessions) — Janus owns identity, Bandscope never duplicates
	// the profile screen. See PATTERNS.md.
	import { page } from '$app/state';
	import { auth, currentUser, isJanus, isNoAccess, logout } from './auth.svelte';
	import NotificationBell from './NotificationBell.svelte';

	let menuOpen = $state(false);
	let menuEl = $state<HTMLElement | null>(null);
	let menuButton = $state<HTMLButtonElement | null>(null);

	const user = $derived(currentUser());
	const issuer = $derived(auth.me?.issuer_url ?? '');
	const initials = $derived(
		(user?.display_name || user?.username || '?')
			.split(/\s+/)
			.map((w) => w[0])
			.slice(0, 2)
			.join('')
			.toUpperCase()
	);

	$effect(() => {
		void page.url.pathname;
		void page.url.hash;
		menuOpen = false;
	});

	function onWindowClick(e: MouseEvent) {
		if (menuOpen && menuEl && !menuEl.contains(e.target as Node)) menuOpen = false;
	}
	function onWindowKeydown(e: KeyboardEvent) {
		if (menuOpen && e.key === 'Escape') {
			menuOpen = false;
			menuButton?.focus();
		}
	}
</script>

<svelte:window onclick={onWindowClick} onkeydown={onWindowKeydown} />

{#if isJanus()}
	{#if user}
		<div class="chip-area">
		<NotificationBell />
		<div class="user-menu" bind:this={menuEl}>
			<button
				class="user-chip"
				bind:this={menuButton}
				aria-haspopup="menu"
				aria-expanded={menuOpen}
				onclick={() => (menuOpen = !menuOpen)}
			>
				{#if user.picture}
					<img class="avatar" src={user.picture} alt="" width="22" height="22" />
				{:else}
					<span class="avatar initials" style="background:{user.colour}">{initials}</span>
				{/if}
				<span class="user-name">{user.display_name || user.username}</span>
				<span class="chevron" class:open={menuOpen} aria-hidden="true">▾</span>
			</button>
			{#if menuOpen}
				<div class="user-dropdown" role="menu">
					{#if isNoAccess()}
						<p class="menu-note">
							Signed in as {user.username} — no Bandscope access granted yet. An administrator
							must grant your account a role in Janus.
						</p>
						<a role="menuitem" href={issuer}>Open Janus</a>
					{:else}
						<a role="menuitem" href="/logbook">My logbook</a>
						<a role="menuitem" href="/home">My home location</a>
						<a role="menuitem" href="/clubs">My clubs</a>
						<a role="menuitem" href="/api-docs">Logbook API</a>
					{/if}
					<a role="menuitem" href="{issuer}/profile">Profile</a>
					<a role="menuitem" href="{issuer}/profile#api-keys">API keys</a>
					<a role="menuitem" href="{issuer}/sessions">Sessions</a>
					<div class="menu-divider" role="separator"></div>
					<button role="menuitem" class="menu-logout" onclick={logout}>
						{isNoAccess() ? 'Log out / switch user' : 'Log out'}
					</button>
				</div>
			{/if}
		</div>
		</div>
	{:else if auth.loaded}
		<a class="btn primary" href="/auth/login">Log in</a>
	{/if}
{/if}

<style>
	.chip-area {
		display: inline-flex;
		align-items: center;
		gap: 0.5rem;
	}
	.user-menu {
		position: relative;
	}
	.user-chip {
		display: inline-flex;
		align-items: center;
		gap: 0.45rem;
		border-radius: 999px;
		padding: 0.25rem 0.8rem 0.25rem 0.35rem;
		max-width: 16rem;
		background: var(--panel);
		border: 1px solid var(--border);
		color: var(--text);
		cursor: pointer;
		font: inherit;
	}
	.user-name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.avatar {
		border-radius: 50%;
		width: 22px;
		height: 22px;
		object-fit: cover;
		flex: none;
	}
	.initials {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		font-size: 0.65rem;
		font-weight: 700;
		color: #0b0f16;
	}
	.chevron {
		transition: transform 0.15s;
		color: var(--muted);
	}
	.chevron.open {
		transform: rotate(180deg);
	}
	.user-dropdown {
		position: absolute;
		right: 0;
		top: calc(100% + 0.4rem);
		min-width: 12rem;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: 0.6rem;
		padding: 0.35rem;
		z-index: 50;
		box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45);
		display: flex;
		flex-direction: column;
	}
	.user-dropdown a,
	.menu-logout {
		padding: 0.45rem 0.7rem;
		border-radius: 0.4rem;
		color: var(--text);
		text-align: left;
		background: none;
		border: none;
		font: inherit;
		cursor: pointer;
	}
	.user-dropdown a:hover,
	.menu-logout:hover,
	.user-dropdown a:focus-visible,
	.menu-logout:focus-visible {
		background: var(--panel-2);
		text-decoration: none;
		outline: none;
	}
	.menu-note {
		margin: 0;
		padding: 0.45rem 0.7rem;
		color: var(--muted);
		font-size: 0.85rem;
		max-width: 16rem;
	}
	.menu-divider {
		border-top: 1px solid var(--border);
		margin: 0.35rem 0.2rem;
	}
	@media (max-width: 560px) {
		.user-chip {
			max-width: 10rem;
		}
	}
</style>
