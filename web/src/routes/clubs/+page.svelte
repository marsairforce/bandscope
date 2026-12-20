<svelte:head><title>Clubs · Bandscope</title></svelte:head>

<script lang="ts">
	import { onMount } from 'svelte';
	import { auth, canEdit, canUsePersonal, currentUser, ensureAuth, isJanus, isNoAccess } from '../../lib/auth.svelte';
	import NoAccess from '../../lib/NoAccess.svelte';
	import { createClub, fetchClubs, type ClubSummary } from '../../lib/api';

	let clubs = $state<ClubSummary[]>([]);
	let error = $state('');
	let loaded = $state(false);
	let showCreate = $state(false);
	let name = $state('');
	let about = $state('');
	let websiteUrl = $state('');
	let saving = $state(false);

	async function load() {
		try {
			clubs = await fetchClubs();
			error = '';
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
		loaded = true;
	}

	onMount(async () => {
		await ensureAuth();
		if (!isJanus() || !canUsePersonal()) {
			loaded = true;
			return;
		}
		await load();
	});

	async function submitCreate(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		error = '';
		try {
			const club = await createClub({
				name: name.trim(),
				about: about.trim(),
				website_url: websiteUrl.trim()
			});
			location.href = `/clubs/${club.slug}`;
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
			saving = false;
		}
	}

	const mine = $derived(clubs.filter((c) => c.my_role));
	const others = $derived(clubs.filter((c) => !c.my_role));
</script>

{#if auth.loaded && !isJanus()}
	<h1>Clubs</h1>
	<p class="muted">
		Clubs need Janus mode (<span class="mono">AUTH_MODE=janus</span>): they are groups of logged-in
		people with a shared club logbook, and standalone Bandscope is a single local user. Your
		personal logbook works exactly as before.
	</p>
{:else if isNoAccess()}
	<NoAccess feature="clubs and club logbooks" />
{:else if auth.loaded && !currentUser()}
	<h1>Login required</h1>
	<p class="muted">Clubs are for logged-in members — log in with Janus to browse and join.</p>
	<p><a class="btn primary" href="/auth/login">Log in with Janus</a></p>
{:else}
	<h1>Clubs</h1>
	<p class="muted">
		Amateur radio clubs and listening groups, each with its own shared logbook. Ask to join, or
		(if you have edit access) start one. You can belong to several clubs; sharing your personal
		logbook is a separate opt-in per club, off by default.
	</p>

	{#if error}<p class="error">{error}</p>{/if}

	{#if canEdit()}
		<div class="toolbar">
			<button class="primary" onclick={() => (showCreate = !showCreate)}>+ New club</button>
		</div>
		{#if showCreate}
			<section class="panel form-panel">
				<h2>Create a club</h2>
				<p class="muted">You become the owner: you approve join requests and manage members.</p>
				<form onsubmit={submitCreate}>
					<div class="grid">
						<div>
							<label for="club-name">Club name</label>
							<input id="club-name" bind:value={name} required placeholder="Ottawa Amateur Radio Club" />
						</div>
						<div>
							<label for="club-website">Website (optional)</label>
							<input id="club-website" bind:value={websiteUrl} placeholder="https://…" />
						</div>
						<div class="wide">
							<label for="club-about">Hello / about</label>
							<textarea id="club-about" rows="3" bind:value={about} placeholder="Who you are, when you meet, what you listen to…"></textarea>
						</div>
					</div>
					<div class="actions">
						<button type="button" onclick={() => (showCreate = false)}>Cancel</button>
						<button type="submit" class="primary" disabled={saving}>
							{saving ? 'Creating…' : 'Create club'}
						</button>
					</div>
				</form>
			</section>
		{/if}
	{/if}

	{#if loaded && clubs.length === 0}
		<section class="panel">
			<p class="muted">No clubs yet.{canEdit() ? ' Create the first one above.' : ''}</p>
		</section>
	{/if}

	{#if mine.length > 0}
		<h2>My clubs</h2>
		<div class="cards">
			{#each mine as club (club.slug)}
				<a class="card panel" href="/clubs/{club.slug}">
					<strong>{club.name}</strong>
					<span class="chip">{club.my_role}{club.my_status === 'inactive' ? ' · inactive' : ''}</span>
					{#if club.about}<span class="muted">{club.about}</span>{/if}
					<span class="muted small">{club.active_member_count} active member{club.active_member_count === 1 ? '' : 's'}</span>
				</a>
			{/each}
		</div>
	{/if}

	{#if others.length > 0}
		<h2>{mine.length > 0 ? 'Other clubs' : 'All clubs'}</h2>
		<div class="cards">
			{#each others as club (club.slug)}
				<a class="card panel" href="/clubs/{club.slug}">
					<strong>{club.name}</strong>
					{#if club.my_pending_request}<span class="chip">request pending</span>{/if}
					{#if club.about}<span class="muted">{club.about}</span>{/if}
					<span class="muted small">{club.active_member_count} active member{club.active_member_count === 1 ? '' : 's'}</span>
				</a>
			{/each}
		</div>
	{/if}
{/if}

<style>
	.toolbar {
		margin-bottom: 1rem;
	}
	.form-panel {
		margin-bottom: 1rem;
	}
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
		gap: 0.9rem;
	}
	.wide {
		grid-column: 1 / -1;
	}
	input,
	textarea {
		width: 100%;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 0.6rem;
		margin-top: 1rem;
	}
	.cards {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
		gap: 1rem;
		margin-bottom: 1.5rem;
	}
	.card {
		display: flex;
		flex-direction: column;
		gap: 0.45rem;
		color: var(--text);
		align-items: flex-start;
	}
	.card:hover {
		border-color: var(--accent);
		text-decoration: none;
	}
	.small {
		font-size: 0.85rem;
	}
</style>
