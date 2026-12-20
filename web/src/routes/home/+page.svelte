<svelte:head><title>My home location · Bandscope</title></svelte:head>

<script lang="ts">
	// My home location: personal data, editable by any
	// personal-layer user (standalone: the local user). Without a
	// personal home, the instance default (Settings, admin-set)
	// is inherited as the fallback.
	import { auth, canUsePersonal, currentUser, ensureAuth, isJanus, isNoAccess } from '../../lib/auth.svelte';
	import NoAccess from '../../lib/NoAccess.svelte';
	import { onMount } from 'svelte';
	import {
		clearMyHome,
		fetchMyHome,
		setMyHome,
		type HomeInput,
		type MyHomeState
	} from '../../lib/api';
	import HomeLocationForm from '../../lib/HomeLocationForm.svelte';

	let homeState = $state<MyHomeState | null>(null);
	let error = $state('');
	let notice = $state('');

	onMount(async () => {
		await ensureAuth();
		if (!canUsePersonal()) return; // login wall renders instead
		try {
			homeState = await fetchMyHome();
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
	});

	async function save(input: HomeInput) {
		homeState = await setMyHome(input);
		notice = `My home set to ${homeState.personal?.label || homeState.personal?.grid} (${homeState.personal?.grid}). Stored only in this Bandscope database, visible only to you.`;
	}

	async function clear() {
		homeState = await clearMyHome();
		notice = homeState.effective
			? `Personal home cleared — now inheriting the instance default (${homeState.effective.label || homeState.effective.grid}).`
			: 'Personal home cleared. No instance default is set, so distances and solar times have no home to compute from.';
	}
</script>

{#if !auth.loaded}
	<h1>My home location</h1>
	<p class="muted">Loading…</p>
{:else if isNoAccess()}
	<NoAccess feature="your home location" />
{:else if isJanus() && !canUsePersonal()}
	<h1>Login required</h1>
	<p class="muted">
		Your home location is personal — log in with Janus to set where "local" is for you.
	</p>
	{#if !currentUser()}
		<p><a class="btn primary" href="/auth/login">Log in with Janus</a></p>
	{/if}
{:else}
	<h1>My home location</h1>
	<p class="muted">
		Where "local" is <em>for you</em>: repeater distance/bearing and nearest-first sorting, guide
		sunrise/sunset and greyline, and your pin on the regions map compute from here. Give
		latitude/longitude, or a <a href="/glossary#maidenhead">Maidenhead grid</a> (its centre is
		used). Stored only in this Bandscope database and visible only to you — never in seed or
		overlay files, never public.
	</p>

	{#if error}<p class="error">{error}</p>{/if}
	{#if notice}<p class="notice">{notice}</p>{/if}

	<section class="panel">
		{#if homeState}
			{#if homeState.personal}
				<p class="muted small">
					Using your personal home: <strong>{homeState.personal.label || homeState.personal.grid}</strong>
					({homeState.personal.grid}).
					{#if homeState.default}
						Clearing it falls back to the instance default ({homeState.default.label ||
							homeState.default.grid}).
					{/if}
				</p>
			{:else if homeState.default}
				<p class="muted small">
					You have not set a personal home, so you are inheriting the instance default:
					<strong>{homeState.default.label || homeState.default.grid}</strong> ({homeState.default.grid}).
					Set yours below to override it — the default stays untouched for everyone else.
				</p>
			{:else}
				<p class="muted small">
					No personal home and no instance default: repeater distances, solar times and the map
					pin have nothing to compute from until you set one.
				</p>
			{/if}
			{#key homeState.personal ? `${homeState.personal.label}|${homeState.personal.latitude}|${homeState.personal.longitude}` : 'none'}
				<HomeLocationForm
					initial={homeState.personal}
					saveLabel="Save my home"
					clearLabel="Clear my home"
					onSave={save}
					onClear={clear}
				/>
			{/key}
		{:else if !error}
			<p class="muted">Loading…</p>
		{/if}
	</section>
{/if}

<style>
	.small {
		font-size: 0.85rem;
	}
	.error {
		color: var(--danger);
	}
	.notice {
		color: var(--success);
	}
</style>
