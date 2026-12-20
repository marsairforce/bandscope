<svelte:head><title>Modes · Bandscope</title></svelte:head>

<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { fetchModes, type Mode } from '../../lib/api';

	let modes = $state<Mode[]>([]);
	let q = $state('');
	let category = $state('all');
	let highlighted = $state('');
	let error = $state('');

	const CATEGORIES = [
		{ id: 'all', label: 'All modes' },
		{ id: 'voice', label: 'Voice' },
		{ id: 'cw', label: 'CW' },
		{ id: 'digital', label: 'Digital' },
		{ id: 'data', label: 'Data' }
	];

	async function highlightFromHash() {
		const slug = window.location.hash.replace('#', '');
		if (!slug) return;
		highlighted = slug;
		category = 'all';
		q = '';
		await tick();
		document.getElementById(slug)?.scrollIntoView({ behavior: 'smooth', block: 'start' });
	}

	onMount(() => {
		(async () => {
			try {
				modes = await fetchModes();
				await highlightFromHash();
			} catch (e) {
				error = e instanceof Error ? e.message : String(e);
			}
		})();
		window.addEventListener('hashchange', highlightFromHash);
		return () => window.removeEventListener('hashchange', highlightFromHash);
	});

	const filtered = $derived(
		modes.filter((m) => {
			if (category !== 'all' && m.category !== category) return false;
			const needle = q.trim().toLowerCase();
			if (!needle) return true;
			return [m.name, m.abbreviation, m.where_used, m.description]
				.join(' ')
				.toLowerCase()
				.includes(needle);
		})
	);
</script>

<h1>Modes</h1>
<p class="muted">
	What the abbreviations in the band tables actually mean: how each mode works, what it sounds
	like, how wide it is, and what to set your SDR demodulator to. The one convention to memorize:
	<strong>LSB below 10 MHz, USB at 10 MHz and above</strong> (60 m amateur is USB, and FT8/WSPR
	are always USB). Curated in <span class="mono">data/modes.csv</span>; edit via the overlay
	lifecycle in Settings.
</p>

<div class="toolbar">
	<input type="search" placeholder="Search modes…" bind:value={q} />
	{#each CATEGORIES as c (c.id)}
		<button class:active={category === c.id} onclick={() => (category = c.id)}>{c.label}</button>
	{/each}
	<span class="muted">{filtered.length} of {modes.length} modes</span>
</div>

{#if error}<p class="error">{error}</p>{/if}

<div class="grid">
	{#each filtered as m (m.slug)}
		<article class="panel mode" id={m.slug} class:highlight={highlighted === m.slug}>
			<header>
				<h2>{m.abbreviation}</h2>
				<span class="chip">{m.category}</span>
				<span class="chip mono">{m.bandwidth}</span>
			</header>
			<p class="name">{m.name}</p>
			<p>{m.description}</p>
			<dl>
				<dt>Where used</dt>
				<dd>{m.where_used}</dd>
				<dt>SDR setting</dt>
				<dd>{m.demodulator}</dd>
				{#if m.notes}
					<dt>Notes</dt>
					<dd>{m.notes}</dd>
				{/if}
			</dl>
		</article>
	{/each}
</div>

<style>
	.toolbar {
		display: flex;
		gap: 0.6rem;
		align-items: center;
		margin-bottom: 1rem;
		flex-wrap: wrap;
	}
	.toolbar input {
		min-width: 240px;
	}
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(360px, 1fr));
		gap: 1rem;
	}
	.mode {
		scroll-margin-top: 1rem;
	}
	.mode.highlight {
		border-color: var(--accent);
		box-shadow: 0 0 0 1px var(--accent), 0 0 24px rgba(34, 211, 238, 0.25);
	}
	.mode header {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		flex-wrap: wrap;
	}
	.mode h2 {
		margin: 0;
		color: var(--accent);
		font-family: var(--mono);
	}
	.name {
		font-weight: 600;
		margin: 0.4rem 0;
	}
	dl {
		margin: 0.6rem 0 0;
		font-size: 0.9rem;
	}
	dt {
		color: var(--muted);
		font-size: 0.78rem;
		text-transform: uppercase;
		letter-spacing: 0.04em;
		margin-top: 0.5rem;
	}
	dd {
		margin: 0.15rem 0 0;
	}
</style>
