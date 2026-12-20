<svelte:head><title>Regions · Bandscope</title></svelte:head>

<script lang="ts">
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import {
		fetchCountries,
		fetchHome,
		fetchPersonalLog,
		fetchNotable,
		fetchReferences,
		type Country,
		type ExternalReference,
		type HomeLocation,
		type LogEntry,
		type NotableFrequency
	} from '../../lib/api';
	import { explorerUrl, tuneUrl } from '../../lib/deeplink';
	import { fmtDateTime, fmtFreq } from '../../lib/format';
	import { fmtCoordinate, modeChips, modeUrl } from '../../lib/links';
	import { LAND_PATH } from '../../lib/world';
	import { COUNTRIES, type CountryShape } from '../../lib/countries';

	// Land outline: bundled Natural Earth 110m (see lib/world.ts),
	// equirectangular 1000x500: x = (lon+180)/360*1000,
	// y = (90-lat)/180*500. Pins use the same projection.
	// Approximate ITU region overlays (lon/lat polygons, clipped to land).
	const REGION_SHAPES: Record<number, [number, number][][]> = {
		1: [
			// Europe + Africa + Middle East + northern Asia (west of ~40E in the north, to ~60E south)
			[[-25,72],[45,72],[45,50],[60,42],[63,25],[58,12],[52,-5],[45,-35],[-20,-35],[-25,35]]
		],
		2: [
			// Americas + Greenland
			[[-180,85],[-18,85],[-18,68],[-30,55],[-35,0],[-40,-60],[-90,-60],[-120,-20],[-180,10]]
		],
		3: [
			// Asia-Pacific east of the Region 1 boundary
			[[45,72],[180,72],[180,-60],[95,-60],[90,-20],[52,-5],[58,12],[63,25],[60,42],[45,50]]
		]
	};

	const REGIONS = [
		{
			n: 1,
			name: 'Region 1',
			color: '#f59e0b',
			includes: 'Europe, Africa, the Middle East west of the Persian Gulf, and northern Asia (Russia west of the Urals in allocation terms, extending east across Siberia for some services).',
			differences:
				'40 m amateur is 7.0-7.2 MHz (broadcasters sit above 7.2), 80 m is narrower (3.5-3.8 MHz in most of Europe), longwave broadcast exists (153-279 kHz), 433 MHz is an ISM band, and FM broadcast uses 100 kHz channels with RDS everywhere.'
		},
		{
			n: 2,
			name: 'Region 2',
			color: '#22d3ee',
			includes: 'North and South America and Greenland. Canada is Region 2 — Bandscope uses Canadian / Region 2 band edges wherever they differ.',
			differences:
				'40 m amateur extends to 7.3 MHz, 80 m is the full 3.5-4.0 MHz, 2 m is 144-148 MHz, 70 cm is 430-450 MHz, AM broadcast uses 10 kHz channels, and there is no longwave broadcasting. CHU and WWV are our time stations.'
		},
		{
			n: 3,
			name: 'Region 3',
			color: '#34d399',
			includes: 'Asia east of Iran, most of Oceania and the Pacific: China, Japan, India, Southeast Asia, Australia, New Zealand.',
			differences:
				'40 m amateur is 7.0-7.2 MHz (7.0-7.3 in parts of Oceania), 80 m allocations vary by country, 2 m is typically 144-146 MHz, and broadcast band plans differ from both other regions.'
		}
	];

	interface MapPin {
		key: string;
		kind: 'notable' | 'log' | 'adhoc' | 'home';
		label: string;
		latitude: number;
		longitude: number;
		search: string;
		notable?: NotableFrequency;
		entry?: LogEntry;
		home?: HomeLocation;
	}

	const PIN_COLORS = { notable: '#fbbf24', log: '#f472b6', adhoc: '#e2e8f0', home: '#22d3ee' };

	let selected = $state(2);
	let references = $state<ExternalReference[]>([]);
	let notable = $state<NotableFrequency[]>([]);
	let entries = $state<LogEntry[]>([]);
	let error = $state('');
	let showNotable = $state(true);
	let showLog = $state(true);
	let showHome = $state(true);
	let home = $state<HomeLocation | null>(null);
	let showRetired = $state(false);
	let pinSearch = $state('');
	let selectedPinKey = $state<string | null>(null);
	let adhocPin = $state<MapPin | null>(null);
	let countries = $state<Country[]>([]);
	let selectedCountry = $state<CountryShape | null>(null);
	// Drill-in viewBox: world by default, region extent when drilled.
	const REGION_VIEWS: Record<number, [number, number, number, number]> = {
		1: [395, 35, 310, 330],
		2: [5, 5, 430, 430],
		3: [585, 30, 415, 380]
	};
	const WORLD_VIEW: [number, number, number, number] = [0, 0, 1000, 500];
	let view = $state<[number, number, number, number]>([...WORLD_VIEW]);
	let drilled = $state(false);
	const scale = $derived(view[2] / 1000); // shrink strokes/labels/pins as we zoom
	function zoomTo(target: [number, number, number, number]) {
		const from = [...view] as [number, number, number, number];
		if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
			view = [...target];
			return;
		}
		const start = performance.now();
		const step = (t: number) => {
			const k = Math.min(1, (t - start) / 550);
			const e = 1 - Math.pow(1 - k, 3);
			view = from.map((v, i) => v + (target[i] - v) * e) as [number, number, number, number];
			if (k < 1) requestAnimationFrame(step);
		};
		requestAnimationFrame(step);
	}
	function showWorld() {
		drilled = false;
		selectedCountry = null;
		zoomTo(WORLD_VIEW);
		const url = new URL(window.location.href);
		url.searchParams.delete('region');
		url.searchParams.delete('country');
		history.replaceState(null, '', url);
	}
	function selectCountry(shape: CountryShape) {
		selectedCountry = shape;
		selected = shape.region;
		drilled = true;
		zoomTo(REGION_VIEWS[shape.region]);
		const url = new URL(window.location.href);
		url.searchParams.set('region', String(shape.region));
		if (shape.code) url.searchParams.set('country', shape.code);
		history.replaceState(null, '', url);
	}
	const seededCountry = $derived(
		selectedCountry ? countries.find((c) => c.code === selectedCountry?.code) : undefined
	);

	function x(lon: number): number {
		return ((lon + 180) / 360) * 1000;
	}
	function y(lat: number): number {
		return ((90 - lat) / 180) * 500;
	}
	function path(poly: [number, number][]): string {
		return poly.map(([lon, lat], i) => `${i === 0 ? 'M' : 'L'}${x(lon).toFixed(1)},${y(lat).toFixed(1)}`).join(' ') + ' Z';
	}

	function select(n: number) {
		selected = n;
		drilled = true;
		zoomTo(REGION_VIEWS[n]);
		const url = new URL(window.location.href);
		url.searchParams.set('region', String(n));
		history.replaceState(null, '', url);
	}

	const allPins = $derived<MapPin[]>([
		...(home
			? [
					{
						key: 'home',
						kind: 'home' as const,
						label:
							home.source === 'personal'
								? `My home — ${home.label || home.grid}`
								: `Instance default home — ${home.label || home.grid}`,
						latitude: home.latitude,
						longitude: home.longitude,
						search: `home ${home.label} ${home.grid}`.toLowerCase(),
						home
					}
				]
			: []),
		...notable
			.filter((n) => n.latitude !== null && n.longitude !== null)
			.map((n) => ({
				key: `notable:${n.slug}`,
				kind: 'notable' as const,
				label: n.name,
				latitude: n.latitude as number,
				longitude: n.longitude as number,
				search: `${n.name} ${n.location} ${n.mode} ${fmtFreq(n.freq_hz)} ${n.freq_hz}`.toLowerCase(),
				notable: n
			})),
		...entries
			.filter((e) => e.latitude !== null && e.longitude !== null)
			.map((e) => ({
				key: `log:${e.id}`,
				kind: 'log' as const,
				label: e.station || fmtFreq(e.freq_hz),
				latitude: e.latitude as number,
				longitude: e.longitude as number,
				search: `${e.station} ${e.mode} ${fmtFreq(e.freq_hz)} ${e.freq_hz} ${e.notes}`.toLowerCase(),
				entry: e
			})),
		...(adhocPin ? [adhocPin] : [])
	]);

	const notablePinCount = $derived(allPins.filter((p) => p.kind === 'notable').length);
	const logPinCount = $derived(allPins.filter((p) => p.kind === 'log').length);

	const visiblePins = $derived(
		allPins.filter((p) => {
			if (p.kind === 'notable' && !showNotable) return false;
			if (p.kind === 'notable' && p.notable?.retired_as_of && !showRetired) return false;
			if (p.kind === 'log' && !showLog) return false;
			const q = pinSearch.trim().toLowerCase();
			return q === '' || p.search.includes(q) || p.label.toLowerCase().includes(q);
		})
	);

	const selectedPin = $derived(allPins.find((p) => p.key === selectedPinKey) ?? null);

	function selectPin(pin: MapPin) {
		selectedPinKey = pin.key;
		const url = new URL(window.location.href);
		url.searchParams.delete('notable');
		url.searchParams.delete('log');
		url.searchParams.delete('pin');
		url.searchParams.delete('label');
		url.searchParams.delete('home');
		if (pin.kind === 'notable' && pin.notable) url.searchParams.set('notable', pin.notable.slug);
		if (pin.kind === 'log' && pin.entry) url.searchParams.set('log', String(pin.entry.id));
		if (pin.kind === 'home') url.searchParams.set('home', '1');
		if (pin.kind === 'adhoc') {
			url.searchParams.set('pin', `${pin.latitude},${pin.longitude}`);
			url.searchParams.set('label', pin.label);
		}
		history.replaceState(null, '', url);
	}

	function logHeardUrl(n: NotableFrequency): string {
		return explorerUrl({ freqHz: n.freq_hz, mode: n.mode, station: n.name, openLog: true });
	}

	onMount(async () => {
		const params = page.url.searchParams;
		const region = Number(params.get('region'));
		if ([1, 2, 3].includes(region)) {
			selected = region;
			drilled = true;
			view = [...REGION_VIEWS[region]];
		}
		const countryCode = params.get('country')?.toUpperCase();
		if (countryCode) {
			const shape = COUNTRIES.find((c) => c.code === countryCode);
			if (shape) {
				selectedCountry = shape;
				selected = shape.region;
				drilled = true;
				view = [...REGION_VIEWS[shape.region]];
			}
		}
		try {
			[references, notable, entries, countries, home] = await Promise.all([
				fetchReferences(),
				fetchNotable(),
				fetchPersonalLog(),
				fetchCountries(),
				fetchHome()
			]);
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
			return;
		}
		// Pin deep links: ensure the target layer is visible, then
		// select (highlight + open the card for) that pin.
		if (params.get('home') && home) {
			showHome = true;
			selectedPinKey = 'home';
		}
		const notableSlug = params.get('notable');
		const logId = params.get('log');
		const pinParam = params.get('pin');
		if (selectedPinKey === 'home') {
			// home deep link already selected above
		} else if (notableSlug) {
			showNotable = true;
			showRetired = true; // deep link to a retired pin must reveal it
			if (allPins.some((p) => p.key === `notable:${notableSlug}`)) {
				selectedPinKey = `notable:${notableSlug}`;
			}
		} else if (logId) {
			showLog = true;
			if (allPins.some((p) => p.key === `log:${logId}`)) {
				selectedPinKey = `log:${logId}`;
			}
		} else if (pinParam) {
			const [lat, lon] = pinParam.split(',').map(Number);
			if (
				Number.isFinite(lat) &&
				Number.isFinite(lon) &&
				lat >= -90 &&
				lat <= 90 &&
				lon >= -180 &&
				lon <= 180
			) {
				const label = params.get('label') || fmtCoordinate(lat, lon);
				adhocPin = {
					key: 'adhoc',
					kind: 'adhoc',
					label,
					latitude: lat,
					longitude: lon,
					search: label.toLowerCase()
				};
				selectedPinKey = 'adhoc';
			}
		}
	});

	const current = $derived(REGIONS.find((r) => r.n === selected) ?? REGIONS[1]);
</script>

<h1>ITU Regions</h1>
<p class="muted">
	The world is divided into three radio regions, and band edges differ between them — which is why
	a European band chart will lie to you in Canada. Click a region on the map (or below) to
	highlight it and drill in to country borders; click a country for its regulator and allocation notes. Boundaries are schematic; the legal definitions are in ITU Radio Regulations
	Article 5. <strong>Canada is Region 2.</strong> Pins mark approximate transmitter locations for
	notable stations, coordinates from your own logbook, and your effective home location (personal,
	or the instance default you inherit) — click one for details.
</p>

<section class="panel map-panel">
	<div class="pin-filters">
		<label>
			<input type="checkbox" bind:checked={showNotable} />
			<span class="dot" style="background:{PIN_COLORS.notable}"></span>
			Notable stations ({notablePinCount})
		</label>
		<label>
			<input type="checkbox" bind:checked={showRetired} />
			Show retired
		</label>
		{#if home}
			<label>
				<input type="checkbox" bind:checked={showHome} />
				<span class="dot" style="background:{PIN_COLORS.home}"></span>
				{home.source === 'personal' ? 'My home' : 'Default home'} ({home.grid})
			</label>
		{/if}
		<label>
			<input type="checkbox" bind:checked={showLog} />
			<span class="dot" style="background:{PIN_COLORS.log}"></span>
			My logbook ({logPinCount})
		</label>
		<input
			type="search"
			placeholder="Filter pins by station, mode, frequency…"
			bind:value={pinSearch}
			aria-label="Filter pins"
		/>
		<span class="muted">{visiblePins.length} pin{visiblePins.length === 1 ? '' : 's'} shown</span>
	</div>
	<svg viewBox="{view.join(' ')}" role="img" aria-label="World map with ITU regions and station pins">
		<defs>
			<clipPath id="land-clip">
				<path d={LAND_PATH} />
			</clipPath>
		</defs>
		<!-- graticule -->
		{#each [-150, -120, -90, -60, -30, 0, 30, 60, 90, 120, 150] as lon}
			<line x1={x(lon)} y1="0" x2={x(lon)} y2="500" class="grat" />
		{/each}
		{#each [-60, -30, 0, 30, 60] as lat}
			<line x1="0" y1={y(lat)} x2="1000" y2={y(lat)} class="grat" />
		{/each}
		<!-- land base -->
		<path d={LAND_PATH} class="land" />
		<!-- region overlays clipped to land -->
		<g clip-path="url(#land-clip)">
			{#each REGIONS as region (region.n)}
				{#each REGION_SHAPES[region.n] as poly}
					<path
						d={path(poly)}
						class="region-shape"
						class:selected={selected === region.n}
						style="fill:{region.color};stroke:{region.color}"
						onclick={() => select(region.n)}
						role="button"
						tabindex="0"
						aria-label="Select {region.name}"
						onkeydown={(e) => e.key === 'Enter' && select(region.n)}
					/>
				{/each}
			{/each}
		</g>
		<!-- glowing coastlines on top -->
		<path d={LAND_PATH} class="coast" style="stroke-width:{Math.max(0.35, scale)}" />
		{#if drilled}
			{#each COUNTRIES as shape (shape.name)}
				<path
					d={shape.path}
					class="country"
					class:selected={selectedCountry?.name === shape.name}
					class:in-region={shape.region === selected}
					style="stroke-width:{Math.max(0.3, 0.8 * scale)}"
					onclick={() => selectCountry(shape)}
					role="button"
					tabindex="-1"
					aria-label="Select {shape.name}"
					onkeydown={(e) => e.key === 'Enter' && selectCountry(shape)}
				>
					<title>{shape.name} — ITU Region {shape.region}</title>
				</path>
			{/each}
			{#each COUNTRIES.filter((c) => c.region === selected && c.area > 260) as shape (shape.name)}
				<text
					x={shape.label[0]}
					y={shape.label[1]}
					class="country-label"
					style="font-size:{Math.max(7, 13 * scale)}px"
				>
					{shape.name}
				</text>
			{/each}
		{/if}
		{#if !drilled}
			<text x={x(15)} y={y(52)} class="map-label">REGION 1</text>
			<text x={x(-100)} y={y(45)} class="map-label">REGION 2</text>
			<text x={x(105)} y={y(35)} class="map-label">REGION 3</text>
			<text x={x(-100)} y={y(58)} class="map-sub">Canada</text>
		{/if}
		<!-- station pins -->
		{#each visiblePins as pin (pin.key)}
			{#if selectedPinKey === pin.key}
				<circle cx={x(pin.longitude)} cy={y(pin.latitude)} r={9 * scale} class="pin-pulse" />
				<circle cx={x(pin.longitude)} cy={y(pin.latitude)} r={9 * scale} class="pin-ring" />
			{/if}
			<circle
				cx={x(pin.longitude)}
				cy={y(pin.latitude)}
				r={Math.max(2.2, 5 * scale)}
				class="pin"
				class:selected={selectedPinKey === pin.key}
				style="fill:{PIN_COLORS[pin.kind]}"
				onclick={() => selectPin(pin)}
				role="button"
				tabindex="0"
				aria-label="Pin: {pin.label}"
				onkeydown={(e) => e.key === 'Enter' && selectPin(pin)}
			>
				<title>{pin.label} — {fmtCoordinate(pin.latitude, pin.longitude)}</title>
			</circle>
		{/each}
	</svg>
	<div class="region-buttons">
		<button class:active={!drilled} onclick={showWorld}>World</button>
		{#each REGIONS as region (region.n)}
			<button
				class:active={selected === region.n}
				style="border-color:{region.color}"
				onclick={() => select(region.n)}
			>
				{region.name}{region.n === 2 ? ' (Canada)' : ''}
			</button>
		{/each}
	</div>
	{#if selectedPin}
		<div class="pin-card">
			<button class="pin-close" onclick={() => (selectedPinKey = null)} aria-label="Close pin details">
				×
			</button>
			{#if selectedPin.notable}
				{@const n = selectedPin.notable}
				<h3>
					<span class="dot" style="background:{PIN_COLORS.notable}"></span>
					{n.name}
				</h3>
				<p class="mono">
					{fmtFreq(n.freq_hz)} ·
					{#each modeChips(n.mode) as chip}
						{#if chip.slug}<a href={modeUrl(chip.slug)}>{chip.label}</a>{:else}{chip.label}{/if}
					{/each}
					· {n.location}
				</p>
				{#if n.retired_as_of}<p><span class="retired-badge">Retired {n.retired_as_of}</span></p>{/if}
				<p class="muted">
					Approximate transmitter location: {fmtCoordinate(selectedPin.latitude, selectedPin.longitude)}
				</p>
				<p>{n.description}</p>
				<p class="pin-actions">
					<a class="btn" href={tuneUrl(n.freq_hz)}>Tune Scope</a>
					<a class="btn" href={logHeardUrl(n)}>+ Log Heard</a>
					<a class="btn" href="/guide">Shortwave Guide</a>
				</p>
			{:else if selectedPin.entry}
				{@const e = selectedPin.entry}
				<h3>
					<span class="dot" style="background:{PIN_COLORS.log}"></span>
					{e.station || 'Logbook entry'}
				</h3>
				<p class="mono">
					{fmtFreq(e.freq_hz)}{e.mode ? ` · ${e.mode}` : ''} · {fmtDateTime(e.heard_at)}
				</p>
				<p class="muted">{fmtCoordinate(selectedPin.latitude, selectedPin.longitude)}</p>
				{#if e.notes}<p>{e.notes}</p>{/if}
				<p class="pin-actions">
					<a class="btn" href={tuneUrl(e.freq_hz)}>Tune Scope</a>
					<a class="btn" href="/logbook">Station Logbook</a>
				</p>
			{:else if selectedPin.home}
				{@const h = selectedPin.home}
				<h3>
					<span class="dot" style="background:{PIN_COLORS.home}"></span>
					{h.source === 'personal' ? 'My home' : 'Instance default home'} — {h.label || h.grid}
				</h3>
				<p class="muted">
					{fmtCoordinate(selectedPin.latitude, selectedPin.longitude)} · grid {h.grid}
					{#if h.source === 'default'}
						<br />You inherit this default because you have not set a personal home.
					{/if}
				</p>
				<p class="pin-actions">
					<a class="btn" href="/home">Edit my home location</a>
					<a class="btn" href="/repeaters">Repeaters from here</a>
				</p>
			{:else}
				<h3>{selectedPin.label}</h3>
				<p class="muted">{fmtCoordinate(selectedPin.latitude, selectedPin.longitude)}</p>
			{/if}
		</div>
	{/if}
</section>

{#if selectedCountry}
	<section class="panel country-panel">
		<button class="pin-close" onclick={() => (selectedCountry = null)} aria-label="Close country details">×</button>
		<h2>{selectedCountry.name}{selectedCountry.code ? ` (${selectedCountry.code})` : ''}</h2>
		<p><strong>ITU Region {selectedCountry.region}</strong>{selectedCountry.code === 'CA' ? ' — home' : ''}</p>
		{#if seededCountry}
			<p><strong>Regulator:</strong> {seededCountry.regulator}</p>
			<p>{seededCountry.notes}</p>
			{#if seededCountry.reference_url}
				<p><a href={seededCountry.reference_url} target="_blank" rel="noreferrer">Allocation / regulator reference ↗</a></p>
			{/if}
		{:else}
			<p class="muted">
				No seeded country notes yet — borders and region only. Add a row to
				<span class="mono">data/countries.csv</span> (or the user overlay) with regulator,
				reference link and allocation differences, then reload from Settings.
			</p>
		{/if}
	</section>
{/if}

<section class="panel detail" style="border-color:{current.color}">
	<h2>{current.name}{current.n === 2 ? ' — home' : ''}</h2>
	<p><strong>Includes:</strong> {current.includes}</p>
	<p><strong>Notable allocation differences:</strong> {current.differences}</p>
	<p class="muted">
		Band Reference rows link here with <span class="mono">/regions?region={current.n}</span>;
		allocation ranges link back to the Spectrum Explorer, and mode chips link to the Modes page.
		Station pins deep-link as <span class="mono">/regions?notable=&lt;slug&gt;</span> or
		<span class="mono">/regions?log=&lt;id&gt;</span>.
	</p>
</section>

<section class="panel">
	<h2>Canonical references</h2>
	<p class="muted">
		Bandscope is a listening reference, not a regulatory document. These are the published
		sources its data traces to — curated in <span class="mono">data/references.csv</span> under
		the same overlay lifecycle as every other collection. The full link list lives under Codes → External Links.
	</p>
	{#if error}<p class="error">{error}</p>{/if}
	<ul class="refs">
		{#each references.filter((r) => r.category === 'regulators') as ref (ref.slug)}
			<li>
				<a href={ref.url} target="_blank" rel="noreferrer">{ref.title}</a>
				<span class="muted"> — {ref.publisher}. {ref.authority}</span>
				<span class="muted mono"> (checked {ref.last_checked})</span>
			</li>
		{/each}
	</ul>
</section>

<style>
	.map-panel {
		padding: 0.75rem;
		background: #070b12;
	}
	.pin-filters {
		display: flex;
		gap: 1rem;
		align-items: center;
		flex-wrap: wrap;
		padding: 0.25rem 0.25rem 0.75rem;
	}
	.pin-filters label {
		display: inline-flex;
		gap: 0.4rem;
		align-items: center;
		cursor: pointer;
	}
	.pin-filters input[type='search'] {
		min-width: 260px;
		flex: 1;
		max-width: 420px;
	}
	.dot {
		display: inline-block;
		width: 0.65rem;
		height: 0.65rem;
		border-radius: 50%;
		vertical-align: baseline;
	}
	svg {
		width: 100%;
		height: auto;
		display: block;
	}
	.grat {
		stroke: #16233a;
		stroke-width: 0.7;
	}
	.land {
		fill: #101a2a;
		stroke: none;
	}
	.region-shape {
		fill-opacity: 0.13;
		stroke-opacity: 0.35;
		stroke-width: 1.2;
		cursor: pointer;
		transition: fill-opacity 0.2s;
	}
	.region-shape:hover {
		fill-opacity: 0.28;
	}
	.region-shape.selected {
		fill-opacity: 0.42;
		stroke-opacity: 0.9;
		stroke-width: 2;
	}
	.coast {
		fill: none;
		stroke: #3d5a80;
		stroke-width: 1;
		pointer-events: none;
	}
	.map-label {
		fill: #e2e8f0;
		font-family: var(--mono);
		font-size: 17px;
		letter-spacing: 0.18em;
		text-anchor: middle;
		pointer-events: none;
		text-shadow: 0 0 8px rgba(34, 211, 238, 0.8);
	}
	.map-sub {
		fill: #a5f3fc;
		font-size: 13px;
		text-anchor: middle;
		pointer-events: none;
	}
	.pin {
		stroke: #070b12;
		stroke-width: 1.4;
		cursor: pointer;
	}
	.pin:hover,
	.pin.selected {
		stroke: #f8fafc;
		stroke-width: 2;
	}
	.pin-ring {
		fill: none;
		stroke: #f8fafc;
		stroke-width: 1.6;
		pointer-events: none;
	}
	.pin-pulse {
		fill: none;
		stroke: #f8fafc;
		stroke-width: 1.2;
		pointer-events: none;
		transform-origin: center;
		transform-box: fill-box;
		animation: pin-pulse 1.6s ease-out infinite;
	}
	@keyframes pin-pulse {
		from {
			transform: scale(0.6);
			opacity: 0.9;
		}
		to {
			transform: scale(2.4);
			opacity: 0;
		}
	}
	.country {
		fill: transparent;
		stroke: #54749e;
		stroke-opacity: 0.55;
		cursor: pointer;
	}
	.country:hover {
		fill: rgba(148, 197, 255, 0.18);
	}
	.country.in-region {
		stroke-opacity: 0.9;
	}
	.country.selected {
		fill: rgba(34, 211, 238, 0.35);
		stroke: #a5f3fc;
		stroke-opacity: 1;
	}
	.country-label {
		fill: #cbd5e1;
		text-anchor: middle;
		pointer-events: none;
		font-family: var(--mono);
		letter-spacing: 0.04em;
	}
	.country-panel {
		position: relative;
		margin-top: 1rem;
	}
	.region-buttons {
		display: flex;
		gap: 0.6rem;
		justify-content: center;
		padding: 0.6rem 0 0.2rem;
		flex-wrap: wrap;
	}
	.pin-card {
		position: relative;
		margin-top: 0.75rem;
		border: 1px solid var(--border);
		border-radius: 8px;
		padding: 0.9rem 1rem;
		background: var(--panel, #0b1220);
	}
	.retired-badge {
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0.05rem 0.5rem;
		font-size: 0.85em;
	}
	.pin-card h3 {
		margin: 0 2rem 0.4rem 0;
	}
	.pin-close {
		position: absolute;
		top: 0.5rem;
		right: 0.5rem;
		padding: 0.1rem 0.55rem;
	}
	.pin-actions {
		display: flex;
		gap: 0.6rem;
		flex-wrap: wrap;
		margin-bottom: 0;
	}
	.detail,
	section.panel {
		margin-top: 1rem;
	}
	.refs {
		line-height: 1.7;
		padding-left: 1.2rem;
	}
</style>
