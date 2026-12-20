<svelte:head><title>Codes · Bandscope</title></svelte:head>

<script lang="ts">
	import { onMount } from 'svelte';
	import {
		REFERENCE_CATEGORIES,
		fetchCodes,
		fetchReferences,
		type CodeEntry,
		type CodeKind,
		type ExternalReference
	} from '../../lib/api';

	type Tab = 'phonetic' | 'morse' | 'qcode' | 'tencode' | 'links';
	const TABS: { id: Tab; label: string }[] = [
		{ id: 'phonetic', label: 'Phonetic Alphabet' },
		{ id: 'morse', label: 'Morse Code' },
		{ id: 'qcode', label: 'Q Codes & 73' },
		{ id: 'tencode', label: '10 Codes' },
		{ id: 'links', label: 'External Links' }
	];

	let entries = $state<CodeEntry[]>([]);
	let references = $state<ExternalReference[]>([]);
	let tab = $state<Tab>('phonetic');
	let q = $state('');
	let error = $state('');
	let spell = $state('');
	let wpm = $state(15);
	let playText = $state('CQ CQ DE VE3XYZ K');
	let playing = $state(false);
	let playIndex = $state(-1);

	function tabFromLocation() {
		const params = new URLSearchParams(window.location.search);
		const wanted = params.get('tab') ?? window.location.hash.replace('#', '');
		if (TABS.some((t) => t.id === wanted)) tab = wanted as Tab;
	}

	function selectTab(next: Tab) {
		tab = next;
		q = '';
		history.replaceState(null, '', `/codes?tab=${next}`);
	}

	onMount(() => {
		tabFromLocation();
		(async () => {
			try {
				[entries, references] = await Promise.all([fetchCodes(), fetchReferences()]);
			} catch (e) {
				error = e instanceof Error ? e.message : String(e);
			}
		})();
		return () => stopPlayback();
	});

	const ofKind = (kind: CodeKind) =>
		entries.filter((e) => e.kind === kind).sort((a, b) => a.sort_order - b.sort_order);

	function matches(e: CodeEntry): boolean {
		const needle = q.trim().toLowerCase();
		if (!needle) return true;
		return [e.code, e.meaning, e.detail].join(' ').toLowerCase().includes(needle);
	}

	const phonetic = $derived(ofKind('phonetic').filter(matches));
	const morse = $derived(ofKind('morse').filter(matches));
	const qcodes = $derived(ofKind('qcode').filter(matches));
	const numeric = $derived(ofKind('numeric').filter(matches));
	const tencodes = $derived(ofKind('tencode').filter(matches));

	const linksByCategory = $derived(
		REFERENCE_CATEGORIES.map((cat) => ({
			...cat,
			links: references
				.filter((r) => r.category === cat.id)
				.filter((r) => {
					const needle = q.trim().toLowerCase();
					if (!needle) return true;
					return [r.title, r.publisher, r.authority].join(' ').toLowerCase().includes(needle);
				})
				// RepeaterBook pinned first in its category: it is the one
				// directory Bandscope actively integrates with.
				.sort((a, b) =>
					a.slug === 'repeaterbook' ? -1 : b.slug === 'repeaterbook' ? 1 : a.title.localeCompare(b.title)
				)
		})).filter((cat) => cat.links.length > 0)
	);

	const phoneticByChar = $derived(
		new Map(ofKind('phonetic').filter((e) => e.code.length === 1).map((e) => [e.code, e.meaning]))
	);
	const spelled = $derived(
		spell
			.toUpperCase()
			.split('')
			.map((ch) => (ch === ' ' ? '·' : (phoneticByChar.get(ch) ?? ch)))
			.join(' ')
	);

	const morseByChar = $derived(
		new Map(
			ofKind('morse')
				.filter((e) => e.code.length === 1)
				.map((e) => [e.code, e.meaning])
		)
	);

	// ---- Morse audio (WebAudio, PARIS timing: unit = 1200 / WPM ms) ----
	let audioCtx: AudioContext | null = null;
	let scheduled: OscillatorNode[] = [];
	let timers: ReturnType<typeof setTimeout>[] = [];

	function stopPlayback() {
		for (const osc of scheduled) {
			try {
				osc.stop();
			} catch {
				/* already stopped */
			}
		}
		scheduled = [];
		for (const t of timers) clearTimeout(t);
		timers = [];
		playing = false;
		playIndex = -1;
	}

	/** Schedule dit/dah elements starting at ctx time `start`; returns end time. */
	function scheduleElements(ctx: AudioContext, elements: string, start: number, unit: number): number {
		let t = start;
		for (const [i, el] of [...elements].entries()) {
			if (i > 0) t += unit;
			const dur = el === '-' ? 3 * unit : unit;
			const osc = ctx.createOscillator();
			const gain = ctx.createGain();
			osc.frequency.value = 600;
			// Short ramps avoid key clicks.
			gain.gain.setValueAtTime(0, t);
			gain.gain.linearRampToValueAtTime(0.25, t + 0.005);
			gain.gain.setValueAtTime(0.25, t + dur - 0.005);
			gain.gain.linearRampToValueAtTime(0, t + dur);
			osc.connect(gain).connect(ctx.destination);
			osc.start(t);
			osc.stop(t + dur + 0.01);
			scheduled.push(osc);
			t += dur;
		}
		return t;
	}

	function ensureCtx(): AudioContext {
		audioCtx ??= new AudioContext();
		void audioCtx.resume();
		return audioCtx;
	}

	function hear(elements: string) {
		stopPlayback();
		const ctx = ensureCtx();
		const unit = 1.2 / wpm;
		scheduleElements(ctx, elements, ctx.currentTime + 0.05, unit);
	}

	function play() {
		stopPlayback();
		const ctx = ensureCtx();
		const unit = 1.2 / wpm;
		const text = playText.toUpperCase();
		let t = ctx.currentTime + 0.05;
		playing = true;
		let prevWasChar = false;
		for (const [i, ch] of [...text].entries()) {
			if (ch === ' ') {
				t += 4 * unit; // letter gap (3) already added below -> word gap 7 total
				prevWasChar = false;
				continue;
			}
			const elements = morseByChar.get(ch);
			if (!elements) continue;
			if (prevWasChar) t += 3 * unit;
			const atMs = (t - ctx.currentTime) * 1000;
			timers.push(setTimeout(() => (playIndex = i), atMs));
			t = scheduleElements(ctx, elements, t, unit);
			prevWasChar = true;
		}
		timers.push(
			setTimeout(
				() => {
					playing = false;
					playIndex = -1;
				},
				(t - ctx.currentTime) * 1000 + 100
			)
		);
	}
</script>

<h1>Codes</h1>
<p class="muted">
	The staple references every radio room has pinned to the wall: the phonetic alphabet, Morse,
	Q codes and the 73 sign-off, and the ten-codes you will hear on a scanner. Curated in
	<span class="mono">data/codes.csv</span>; correct or extend them in
	<a href="/settings">Settings</a> — your wording lives in the user layer.
</p>

<div class="toolbar">
	{#each TABS as t (t.id)}
		<button class:active={tab === t.id} onclick={() => selectTab(t.id)}>{t.label}</button>
	{/each}
	<input type="search" placeholder="Search this tab…" bind:value={q} />
</div>

{#if error}<p class="error">{error}</p>{/if}

{#if tab === 'phonetic'}
	<p class="muted">
		The NATO/ICAO phonetic alphabet: one unmistakable word per letter, so callsigns survive
		static and accents. Spellings <em>Alfa</em> and <em>Juliett</em> are deliberate (they read
		correctly in many languages). Digits get clipped pronunciations — <em>tree</em>,
		<em>fife</em>, <em>niner</em> — so they cannot be confused with each other.
	</p>
	<div class="panel spell">
		<label>
			Spell a callsign
			<input bind:value={spell} placeholder="VE3XYZ" maxlength="24" />
		</label>
		{#if spell.trim()}<p class="spelled">{spelled}</p>{/if}
	</div>
	<div class="grid phonetic-grid">
		{#each phonetic as e (e.slug)}
			<article class="panel code-card">
				<span class="code">{e.code}</span>
				<span class="meaning">{e.meaning}</span>
				<span class="muted detail">{e.detail}</span>
			</article>
		{/each}
	</div>
{:else if tab === 'morse'}
	<p class="muted">
		<a href="/modes#cw">CW</a> — continuous wave, Morse by keying a carrier on and off. Click
		any character to hear it; timing follows the PARIS standard (one unit = 1200 ÷ WPM
		milliseconds; a dah is three units). New terms:
		<a href="/glossary#qrp">QRP</a>, <a href="/codes?tab=qcode">Q codes</a>.
	</p>
	<div class="panel player">
		<label>
			Speed <strong>{wpm} WPM</strong>
			<input type="range" min="5" max="30" step="1" bind:value={wpm} />
		</label>
		<label class="grow">
			Text to send
			<input bind:value={playText} maxlength="120" />
		</label>
		{#if playing}
			<button onclick={stopPlayback}>Stop</button>
		{:else}
			<button class="primary" onclick={play}>▶ Play</button>
		{/if}
		{#if playText}
			<p class="play-line mono">
				{#each [...playText.toUpperCase()] as ch, i (i)}<span class:current={playIndex === i}
						>{ch === ' ' ? ' ' : ch}</span
					>{/each}
			</p>
			<p class="muted mono">
				{[...playText.toUpperCase()]
					.map((ch) => (ch === ' ' ? '/' : (morseByChar.get(ch) ?? '')))
					.filter(Boolean)
					.join(' ')}
			</p>
		{/if}
	</div>
	<div class="grid morse-grid">
		{#each morse as e (e.slug)}
			<button class="panel code-card morse-card" onclick={() => hear(e.meaning)} title="Hear {e.code}">
				<span class="code">{e.code}</span>
				<span class="elements" aria-label={e.meaning}>
					{#each [...e.meaning] as el, i (i)}<span class={el === '-' ? 'dah' : 'dit'}></span>{/each}
				</span>
				<span class="muted detail">{e.detail}</span>
			</button>
		{/each}
	</div>
{:else if tab === 'qcode'}
	<p class="muted">
		Q codes are three-letter abbreviations from the radiotelegraph era, still daily vocabulary on
		<a href="/modes#cw">CW</a> and voice alike. Each works as a question or a statement
		depending on context. And the numeric sign-offs below them — including
		<strong>73</strong>, best regards.
	</p>
	<table>
		<thead><tr><th>Code</th><th>As a statement</th><th>As a question</th></tr></thead>
		<tbody>
			{#each qcodes as e (e.slug)}
				<tr><td class="mono code-cell">{e.code}</td><td>{e.meaning}</td><td class="muted">{e.detail}</td></tr>
			{/each}
		</tbody>
	</table>
	<h2>Numeric codes</h2>
	<div class="grid">
		{#each numeric as e (e.slug)}
			<article class="panel code-card">
				<span class="code">{e.code}</span>
				<span class="meaning">{e.meaning}</span>
				<span class="muted detail">{e.detail}</span>
			</article>
		{/each}
	</div>
{:else if tab === 'links'}
	<p class="muted">
		The outside world, curated: callsign lookups, regulators, propagation tools, receivers you
		can tune from your browser, and the software/directories Bandscope talks to. Links only —
		Bandscope does not scrape these sites; where data flows in (RepeaterBook), it is through
		your own token and their API. Add your own in <a href="/settings">Settings</a>.
	</p>
	{#each linksByCategory as cat (cat.id)}
		<h2>{cat.label}</h2>
		<div class="grid link-grid">
			{#each cat.links as r (r.slug)}
				<article class="panel code-card" class:featured={r.slug === 'repeaterbook'}>
					<a class="meaning" href={r.url} target="_blank" rel="noopener noreferrer">{r.title} ↗</a>
					<span class="muted detail">{r.publisher}</span>
					<span class="detail">{r.authority}</span>
					{#if r.slug === 'repeaterbook'}
						<span class="detail">
							How the token works: <a href="/glossary#repeaterbook">glossary entry</a> ·
							<a href="/repeaters">Repeaters page</a>
						</span>
					{/if}
					<span class="muted detail mono">checked {r.last_checked}</span>
				</article>
			{/each}
		</div>
	{/each}
	{#if references.length && linksByCategory.length === 0}
		<p class="muted">No links match that search.</p>
	{/if}
{:else}
	<p class="muted">
		Ten-codes come from public-safety radio (APCO), where brevity on a shared channel mattered.
		<strong>Meanings vary by agency and region</strong> — the list below is the common North
		American set, not a universal standard. Amateur radio mostly prefers plain language; you
		will hear these on scanners, and the odd one (10-4, 10-20) has escaped into everyday
		speech.
	</p>
	<table>
		<thead><tr><th>Code</th><th>Meaning</th></tr></thead>
		<tbody>
			{#each tencodes as e (e.slug)}
				<tr><td class="mono code-cell">{e.code}</td><td>{e.meaning}</td></tr>
			{/each}
		</tbody>
	</table>
{/if}

<style>
	.toolbar {
		display: flex;
		gap: 0.6rem;
		align-items: center;
		margin-bottom: 1rem;
		flex-wrap: wrap;
	}
	.toolbar button.active {
		border-color: var(--accent);
		color: var(--accent);
	}
	.toolbar input {
		min-width: 220px;
		margin-left: auto;
	}
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
		gap: 0.75rem;
		margin-top: 1rem;
	}
	.phonetic-grid {
		grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
	}
	.morse-grid {
		grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
	}
	.code-card {
		display: flex;
		flex-direction: column;
		gap: 0.2rem;
	}
	.code {
		font-size: 1.4rem;
		font-weight: 700;
		color: var(--accent);
	}
	.meaning {
		font-weight: 600;
	}
	.detail {
		font-size: 0.85rem;
	}
	.spell {
		display: flex;
		gap: 1rem;
		align-items: center;
		flex-wrap: wrap;
	}
	.spelled {
		font-size: 1.15rem;
		font-weight: 600;
		margin: 0;
	}
	.player {
		display: flex;
		gap: 1rem;
		align-items: end;
		flex-wrap: wrap;
	}
	.player .grow {
		flex: 1;
		min-width: 240px;
	}
	.player .grow input {
		width: 100%;
	}
	.play-line {
		flex-basis: 100%;
		font-size: 1.2rem;
		letter-spacing: 0.15em;
		margin: 0;
	}
	.play-line .current {
		color: var(--accent);
		text-decoration: underline;
	}
	.player p.muted {
		flex-basis: 100%;
		margin: 0;
	}
	.morse-card {
		text-align: left;
		cursor: pointer;
		font: inherit;
	}
	.morse-card:hover {
		border-color: var(--accent);
	}
	.elements {
		display: flex;
		gap: 4px;
		align-items: center;
		min-height: 10px;
	}
	.dit,
	.dah {
		display: inline-block;
		height: 8px;
		border-radius: 4px;
		background: var(--accent);
	}
	.dit {
		width: 8px;
	}
	.dah {
		width: 24px;
	}
	table {
		width: 100%;
		border-collapse: collapse;
		margin-top: 1rem;
	}
	th,
	td {
		text-align: left;
		padding: 0.45rem 0.6rem;
		border-bottom: 1px solid var(--border);
		vertical-align: top;
	}
	.code-cell {
		color: var(--accent);
		font-weight: 700;
		white-space: nowrap;
	}
	.link-grid {
		grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
	}
	.featured {
		border-color: var(--accent);
		box-shadow: 0 0 0 1px var(--accent);
	}
	.error {
		color: var(--danger);
	}
</style>
