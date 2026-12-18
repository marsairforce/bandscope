<script lang="ts">
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { fetchReferences, type ExternalReference } from '../../lib/api';
	import { LAND_PATH } from '../../lib/world';

	// Land outline: bundled Natural Earth 110m (see lib/world.ts).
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

	let selected = $state(2);
	let references = $state<ExternalReference[]>([]);
	let error = $state('');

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
		const url = new URL(window.location.href);
		url.searchParams.set('region', String(n));
		history.replaceState(null, '', url);
	}

	onMount(async () => {
		const param = Number(page.url.searchParams.get('region'));
		if ([1, 2, 3].includes(param)) selected = param;
		try {
			references = await fetchReferences();
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
	});

	const current = $derived(REGIONS.find((r) => r.n === selected) ?? REGIONS[1]);
</script>

<h1>ITU Regions</h1>
<p class="muted">
	The world is divided into three radio regions, and band edges differ between them — which is why
	a European band chart will lie to you in Canada. Click a region on the map (or below) to
	highlight it. Boundaries are schematic; the legal definitions are in ITU Radio Regulations
	Article 5. <strong>Canada is Region 2.</strong>
</p>

<section class="panel map-panel">
	<svg viewBox="0 0 1000 500" role="img" aria-label="World map with ITU regions">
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
		<path d={LAND_PATH} class="coast" />
		<text x={x(15)} y={y(52)} class="map-label">REGION 1</text>
		<text x={x(-100)} y={y(45)} class="map-label">REGION 2</text>
		<text x={x(105)} y={y(35)} class="map-label">REGION 3</text>
		<text x={x(-100)} y={y(58)} class="map-sub">Canada</text>
	</svg>
	<div class="region-buttons">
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
</section>

<section class="panel detail" style="border-color:{current.color}">
	<h2>{current.name}{current.n === 2 ? ' — home' : ''}</h2>
	<p><strong>Includes:</strong> {current.includes}</p>
	<p><strong>Notable allocation differences:</strong> {current.differences}</p>
	<p class="muted">
		Band Reference rows link here with <span class="mono">/regions?region={current.n}</span>;
		allocation ranges link back to the Spectrum Explorer, and mode chips link to the Modes page.
	</p>
</section>

<section class="panel">
	<h2>Canonical references</h2>
	<p class="muted">
		Bandscope is a listening reference, not a regulatory document. These are the published
		sources its data traces to — curated in <span class="mono">data/references.csv</span> under
		the same overlay lifecycle as every other collection.
	</p>
	{#if error}<p class="error">{error}</p>{/if}
	<ul class="refs">
		{#each references as ref (ref.slug)}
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
	.region-buttons {
		display: flex;
		gap: 0.6rem;
		justify-content: center;
		padding: 0.6rem 0 0.2rem;
		flex-wrap: wrap;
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
