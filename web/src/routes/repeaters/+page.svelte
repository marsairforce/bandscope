<svelte:head><title>Repeaters · Bandscope</title></svelte:head>

<script lang="ts">
	import { auth, canUsePersonal, currentUser, ensureAuth, isAdmin, isJanus, isNoAccess } from '../../lib/auth.svelte';
	import NoAccess from '../../lib/NoAccess.svelte';
	import { onMount } from 'svelte';
	import {
		clearMyHome,
		fetchMyHome,
		fetchRepeaters,
		importRepeaters,
		setMyHome,
		type HomeInput,
		type HomeLocation,
		type MyHomeState,
		type Repeater
	} from '../../lib/api';
	import HomeLocationForm from '../../lib/HomeLocationForm.svelte';
	import { explorerUrl, tuneUrl } from '../../lib/deeplink';
	import { modeChips, modeUrl } from '../../lib/links';

	let repeaters = $state<Repeater[]>([]);
	let home = $state<HomeLocation | null>(null);
	let homeState = $state<MyHomeState | null>(null);
	let showHomeForm = $state(false);
	let loadError = $state('');
	let notice = $state('');
	let busy = $state(false);

	let country = $state('all');
	let province = $state('all');
	let city = $state('all');
	let band = $state('all');
	let mode = $state('all');
	let radiusKm = $state<number | null>(null);
	let hideRetired = $state(true);
	let search = $state('');

	async function refresh() {
		[repeaters, homeState] = await Promise.all([fetchRepeaters(), fetchMyHome()]);
		home = homeState.effective;
	}

	async function saveMyHome(input: HomeInput) {
		homeState = await setMyHome(input);
		home = homeState.effective;
		showHomeForm = false;
		notice = `My home set to ${home?.label || home?.grid} — distances recomputed from there.`;
		repeaters = await fetchRepeaters();
	}

	async function clearMyHomeHere() {
		homeState = await clearMyHome();
		home = homeState.effective;
		showHomeForm = false;
		notice = home
			? `Personal home cleared — distances now use the instance default (${home.label || home.grid}).`
			: 'Personal home cleared; no instance default is set.';
		repeaters = await fetchRepeaters();
	}

	onMount(async () => {
		await ensureAuth();
		if (!canUsePersonal()) return;
		try {
			await refresh();
		} catch (e) {
			loadError = e instanceof Error ? e.message : String(e);
		}
	});

	const BANDS: { id: string; label: string; low: number; high: number }[] = [
		{ id: '6m', label: '6 m', low: 50e6, high: 54e6 },
		{ id: '2m', label: '2 m', low: 144e6, high: 148e6 },
		{ id: '1.25m', label: '1.25 m', low: 222e6, high: 225e6 },
		{ id: '70cm', label: '70 cm', low: 420e6, high: 450e6 },
		{ id: '33cm', label: '33 cm', low: 902e6, high: 928e6 },
		{ id: '23cm', label: '23 cm', low: 1240e6, high: 1300e6 }
	];

	function bandOf(hz: number): string {
		return BANDS.find((b) => hz >= b.low && hz <= b.high)?.label ?? 'other';
	}

	function uniq(values: string[]): string[] {
		return [...new Set(values.filter(Boolean))].sort((a, b) => a.localeCompare(b));
	}

	const countries = $derived(uniq(repeaters.map((r) => r.country)));
	const provinces = $derived(
		uniq(repeaters.filter((r) => country === 'all' || r.country === country).map((r) => r.province_state))
	);
	const cities = $derived(
		uniq(
			repeaters
				.filter(
					(r) =>
						(country === 'all' || r.country === country) &&
						(province === 'all' || r.province_state === province)
				)
				.map((r) => r.city)
		)
	);
	const modes = $derived(uniq(repeaters.flatMap((r) => r.mode.split('/').map((m) => m.trim()))));
	const retiredCount = $derived(repeaters.filter((r) => r.retired_as_of).length);

	const visible = $derived(
		repeaters.filter((r) => {
			const q = search.trim().toLowerCase();
			return (
				(country === 'all' || r.country === country) &&
				(province === 'all' || r.province_state === province) &&
				(city === 'all' || r.city === city) &&
				(band === 'all' || bandOf(r.output_freq_hz) === band) &&
				(mode === 'all' || r.mode.split('/').map((m) => m.trim()).includes(mode)) &&
				(radiusKm === null || (r.distance_km !== null && r.distance_km <= radiusKm)) &&
				(!hideRetired || !r.retired_as_of) &&
				(!q ||
					[r.callsign, r.city, r.province_state, r.country, r.sponsor, r.notes, r.mode]
						.join(' ')
						.toLowerCase()
						.includes(q))
			);
		})
	);

	function fmtMhz(hz: number): string {
		return `${(hz / 1e6).toFixed(4).replace(/0$/, '')} MHz`;
	}

	function fmtOffset(r: Repeater): string {
		if (r.offset_hz === 0) return 'simplex';
		const sign = r.offset_hz > 0 ? '+' : '−';
		return `${sign}${Math.abs(r.offset_hz / 1e6).toFixed(3).replace(/\.?0+$/, '')} MHz`;
	}

	const COMPASS = ['N', 'NNE', 'NE', 'ENE', 'E', 'ESE', 'SE', 'SSE', 'S', 'SSW', 'SW', 'WSW', 'W', 'WNW', 'NW', 'NNW'];
	function fmtDistance(r: Repeater): string {
		if (r.distance_km === null || r.bearing_deg === null) return '—';
		const point = COMPASS[Math.round(r.bearing_deg / 22.5) % 16];
		return `${r.distance_km.toFixed(r.distance_km < 10 ? 1 : 0)} km ${point} (${Math.round(r.bearing_deg)}°)`;
	}

	function logUrl(r: Repeater): string {
		return explorerUrl({
			freqHz: r.output_freq_hz,
			mode: r.mode.split('/')[0],
			station: r.callsign,
			openLog: true
		});
	}

	function exportUrl(format: 'chirp' | 'csv'): string {
		const slugs = visible.map((r) => r.slug).join(',');
		return `/api/repeaters/export.csv?format=${format}&slugs=${encodeURIComponent(slugs)}`;
	}

	async function onImportFile(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		if (!file) return;
		busy = true;
		notice = '';
		loadError = '';
		try {
			const result = await importRepeaters(await file.text());
			notice =
				`Imported ${file.name} (${result.format}): ${result.added} added, ` +
				`${result.updated} updated, ${result.skipped} skipped.` +
				(result.errors.length ? ` ${result.errors.join('; ')}` : '') +
				' Export the overlay in Settings to persist to a file.';
			await refresh();
		} catch (e) {
			loadError = e instanceof Error ? e.message : String(e);
		} finally {
			busy = false;
			input.value = '';
		}
	}
</script>

{#if isNoAccess()}
	<NoAccess feature="the repeaters list and your home location" />
{:else if auth.loaded && isJanus() && !currentUser()}
	<h1>Login required</h1>
	<p class="muted">Repeaters are part of the personal layer — log in with Janus to view them.</p>
	<p><a class="btn primary" href="/auth/login">Log in with Janus</a></p>
{:else}

<h1>Repeaters</h1>
<p class="muted">
	2 m / 70 cm <a href="/glossary#repeater">repeaters</a> are horribly local, so this list is
	<em>yours</em>: imported from a <a href="/glossary#chirp">CHIRP</a>/Bandscope CSV or fetched
	with your own <a href="/glossary#repeaterbook">RepeaterBook</a> token
	(<span class="mono">bandscope fetch repeaters</span>) into the gitignored overlay — directory
	data is never bundled with the app. Coordinates give distance and bearing from home; repeaters
	deliberately have no map pins (VHF scale would just clutter the world map).
</p>
<p class="muted small">
	<strong>New here?</strong>
	<strong>Import</strong> loads a CSV file of repeaters (Bandscope format, or
	<a href="/glossary#chirp">CHIRP</a> format from the radio-programming software).
	<strong>Export</strong> writes the filtered list back out — as a CHIRP
	<a href="/glossary#codeplug">codeplug</a> CSV to program a handheld, or Bandscope CSV to
	share. <strong>Fetch</strong> downloads your area from
	<a href="/glossary#repeaterbook">RepeaterBook</a> using your own free API token (the glossary
	entry walks through getting one). Unfamiliar words elsewhere — <a href="/glossary#ctcss">CTCSS
	tone</a>, <a href="/glossary#offset">offset</a>, <a href="/glossary#maidenhead">gridsquare</a>
	— are all in the <a href="/glossary">Glossary</a>.
</p>

{#if loadError}<p class="error">{loadError}</p>{/if}
{#if notice}<p class="notice">{notice}</p>{/if}

<section class="panel">
	<div class="toolbar">
		<label>
			Country
			<select bind:value={country} onchange={() => { province = 'all'; city = 'all'; }}>
				<option value="all">All countries</option>
				{#each countries as c (c)}<option value={c}>{c}</option>{/each}
			</select>
		</label>
		<label>
			Province / State
			<select bind:value={province} onchange={() => (city = 'all')}>
				<option value="all">All</option>
				{#each provinces as p (p)}<option value={p}>{p}</option>{/each}
			</select>
		</label>
		<label>
			City
			<select bind:value={city}>
				<option value="all">All</option>
				{#each cities as c (c)}<option value={c}>{c}</option>{/each}
			</select>
		</label>
		<label>
			Band
			<select bind:value={band}>
				<option value="all">All bands</option>
				{#each BANDS as b (b.id)}<option value={b.label}>{b.label}</option>{/each}
				<option value="other">other</option>
			</select>
		</label>
		<label>
			Mode
			<select bind:value={mode}>
				<option value="all">All modes</option>
				{#each modes as m (m)}<option value={m}>{m}</option>{/each}
			</select>
		</label>
		<label>
			Within (km)
			<input
				type="number"
				min="1"
				placeholder={home ? 'any' : 'set home first'}
				disabled={!home}
				bind:value={radiusKm}
			/>
		</label>
		<label class="search">
			Search
			<input bind:value={search} placeholder="callsign, city, sponsor…" />
		</label>
		<label class="toggle">
			<input type="checkbox" bind:checked={hideRetired} />
			Hide retired ({retiredCount})
		</label>
	</div>

	<p class="muted small">
		{#if home}
			{home.source === 'personal' ? 'My home' : 'Instance default home'}:
			<strong>{home.label || home.grid}</strong> ({home.grid}) — sorted nearest first.
			{#if home.source === 'default'}Set your own to override it for your distances.{/if}
		{:else}
			No home location set: set yours for distance, bearing, nearest-first sorting and the
			radius filter.
		{/if}
		<button type="button" onclick={() => (showHomeForm = !showHomeForm)}>
			{showHomeForm ? 'Close' : 'Edit my home location'}
		</button>
		Showing {visible.length} of {repeaters.length} repeaters.
	</p>

	{#if showHomeForm && homeState}
		<div class="home-editor">
			<p class="muted small">
				Your personal home, visible only to you. Clearing it falls back to the instance
				default{homeState.default
					? ` (${homeState.default.label || homeState.default.grid})`
					: ' (none set)'}.
				Full page: <a href="/home">My home location</a>.
			</p>
			{#key homeState.personal ? `${homeState.personal.label}|${homeState.personal.latitude}|${homeState.personal.longitude}` : 'none'}
				<HomeLocationForm
					initial={homeState.personal}
					saveLabel="Save my home"
					clearLabel="Clear my home"
					onSave={saveMyHome}
					onClear={clearMyHomeHere}
				/>
			{/key}
		</div>
	{/if}

	<div class="actions">
		<label class="btn">
			Import CSV / CHIRP…
			<input type="file" accept=".csv,text/csv" hidden disabled={busy} onchange={onImportFile} />
		</label>
		<a class="btn" href={exportUrl('chirp')} download>Export filtered as CHIRP CSV</a>
		<a class="btn" href={exportUrl('csv')} download>Export filtered as Bandscope CSV</a>
	</div>

	{#if repeaters.length === 0}
		<p class="muted">
			No repeaters yet. Import a CSV above, add one in
			<a href="/settings">Settings</a>, or fetch your area with your own <a href="/glossary#repeaterbook">RepeaterBook</a> token:
			<span class="mono">REPEATERBOOK_TOKEN=… bandscope fetch repeaters --country=Canada --state=Ontario</span>
		</p>
	{:else}
		<table>
			<thead>
				<tr>
					<th>Callsign</th><th>Output</th><th><a href="/glossary#offset">Offset</a> / Input</th><th><a href="/glossary#ctcss">Tone</a></th><th>Mode</th>
					<th>City</th><th>Band</th><th>Distance from home</th><th></th>
				</tr>
			</thead>
			<tbody>
				{#each visible as r (r.slug)}
					<tr class:retired={!!r.retired_as_of}>
						<td>
							<strong>{r.callsign}</strong>
							{#if r.retired_as_of}<span class="retired-badge">Retired {r.retired_as_of}</span>{/if}
							{#if r.sponsor}<br /><span class="muted small">{r.sponsor}</span>{/if}
						</td>
						<td class="mono">{fmtMhz(r.output_freq_hz)}</td>
						<td class="mono">{fmtOffset(r)}<br /><span class="muted small">{fmtMhz(r.input_freq_hz)}</span></td>
						<td class="mono">{r.tone_hz ? `${r.tone_hz.toFixed(1)} Hz` : '—'}</td>
						<td>
							{#each modeChips(r.mode) as chip}
								{#if chip.slug}<a class="chip" href={modeUrl(chip.slug)}>{chip.label}</a>{:else}<span class="chip">{chip.label}</span>{/if}
							{/each}
						</td>
						<td>{r.city}<br /><span class="muted small">{r.province_state}{r.country ? `, ${r.country}` : ''}</span></td>
						<td>{bandOf(r.output_freq_hz)}</td>
						<td class="mono">{fmtDistance(r)}</td>
						<td class="row-actions">
							<a class="btn" href={tuneUrl(r.output_freq_hz)}>Tune Scope</a>
							<a class="btn" href={logUrl(r)}>+ Log Heard</a>
						</td>
					</tr>
				{/each}
			</tbody>
		</table>
		{#if visible.length === 0}<p class="muted">Nothing matches those filters.</p>{/if}
	{/if}
</section>

{/if}

<style>
	.toolbar {
		display: flex;
		flex-wrap: wrap;
		gap: 0.9rem;
		align-items: end;
		margin-bottom: 0.75rem;
	}
	.toolbar label {
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
		font-size: 0.88rem;
		color: var(--muted);
	}
	.toolbar .search {
		flex: 1;
		min-width: 180px;
	}
	.toolbar .toggle {
		flex-direction: row;
		align-items: center;
		padding-bottom: 0.45rem;
	}
	.home-editor {
		border: 1px solid var(--border);
		border-radius: 0.6rem;
		padding: 0.9rem;
		margin-bottom: 1rem;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		gap: 0.6rem;
		margin-bottom: 1rem;
	}
	.small {
		font-size: 0.85rem;
	}
	.chip {
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0.08rem 0.5rem;
		font-size: 0.8rem;
		margin-right: 0.3rem;
		white-space: nowrap;
	}
	.row-actions {
		white-space: nowrap;
	}
	.row-actions .btn {
		margin-right: 0.35rem;
		margin-bottom: 0.35rem;
	}
	tr.retired {
		opacity: 0.55;
	}
	.retired-badge {
		color: var(--warn);
		border: 1px solid var(--warn);
		border-radius: 999px;
		padding: 0.05rem 0.5rem;
		font-size: 0.75rem;
		margin-left: 0.4rem;
		white-space: nowrap;
	}
	.error {
		color: var(--danger);
	}
	.notice {
		color: var(--success);
	}
</style>
