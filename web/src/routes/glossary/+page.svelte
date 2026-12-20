<svelte:head><title>Glossary · Bandscope</title></svelte:head>

<script lang="ts">
	import { onMount, tick } from 'svelte';
	import {
		GLOSSARY_CATEGORIES,
		fetchGlossary,
		glossaryCategoryLabel,
		type GlossaryTerm
	} from '../../lib/api';

	let terms = $state<GlossaryTerm[]>([]);
	let q = $state('');
	let category = $state('all');
	let highlighted = $state('');
	let error = $state('');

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
				terms = await fetchGlossary();
				await highlightFromHash();
			} catch (e) {
				error = e instanceof Error ? e.message : String(e);
			}
		})();
		window.addEventListener('hashchange', highlightFromHash);
		return () => window.removeEventListener('hashchange', highlightFromHash);
	});

	const bySlug = $derived(new Map(terms.map((t) => [t.slug, t])));

	const filtered = $derived(
		terms
			.filter((t) => {
				if (category !== 'all' && t.category !== category) return false;
				const needle = q.trim().toLowerCase();
				if (!needle) return true;
				return [t.term, t.definition, glossaryCategoryLabel(t.category)]
					.join(' ')
					.toLowerCase()
					.includes(needle);
			})
			.sort((a, b) => a.term.localeCompare(b.term))
	);

	function seeAlso(t: GlossaryTerm): GlossaryTerm[] {
		return t.see_also
			.split(';')
			.map((slug) => bySlug.get(slug.trim()))
			.filter((other): other is GlossaryTerm => !!other);
	}
</script>

<h1>Glossary</h1>
<p class="muted">
	Radio runs on jargon, and nobody is born knowing what a
	<a href="/glossary#codeplug">codeplug</a> is. Every term the other pages lean on is defined
	here in plain language, and the pages link back to these entries where the words first appear.
	Curated in <span class="mono">data/glossary.csv</span>; add or edit terms in
	<a href="/settings">Settings</a> — your wording lives in the user layer.
</p>

<div class="toolbar">
	<input type="search" placeholder="Search terms…" bind:value={q} />
	<button class:active={category === 'all'} onclick={() => (category = 'all')}>All terms</button>
	{#each GLOSSARY_CATEGORIES as c (c.id)}
		<button class:active={category === c.id} onclick={() => (category = c.id)}>{c.label}</button>
	{/each}
	<span class="muted">{filtered.length} of {terms.length} terms</span>
</div>

{#if error}<p class="error">{error}</p>{/if}

<div class="grid">
	{#each filtered as t (t.slug)}
		<article class="panel term" id={t.slug} class:highlight={highlighted === t.slug}>
			<header>
				<h2>{t.term}</h2>
				<span class="chip">{glossaryCategoryLabel(t.category)}</span>
			</header>
			<p>{t.definition}</p>
			{#if seeAlso(t).length}
				<p class="see-also">
					See also:
					{#each seeAlso(t) as other (other.slug)}
						<a class="chip" href="/glossary#{other.slug}">{other.term}</a>
					{/each}
				</p>
			{/if}
		</article>
	{/each}
</div>
{#if terms.length && filtered.length === 0}<p class="muted">No terms match that search.</p>{/if}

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
	.term {
		scroll-margin-top: 1rem;
	}
	.term.highlight {
		border-color: var(--accent);
		box-shadow:
			0 0 0 1px var(--accent),
			0 0 24px rgba(34, 211, 238, 0.25);
	}
	.term header {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		flex-wrap: wrap;
	}
	.term h2 {
		margin: 0;
		color: var(--accent);
		font-size: 1.1rem;
	}
	.chip {
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0.08rem 0.5rem;
		font-size: 0.8rem;
		white-space: nowrap;
	}
	.see-also {
		font-size: 0.88rem;
		color: var(--muted);
	}
	.see-also .chip {
		margin-left: 0.3rem;
	}
	.error {
		color: var(--danger);
	}
</style>
