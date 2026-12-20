<svelte:head><title>Band Reference · Bandscope</title></svelte:head>

<script lang="ts">
	import { onMount } from 'svelte';
	import {
		LANES,
		fetchAllocations,
		fetchReceivers,
		laneColor,
		type Allocation,
		type Receiver
	} from '../../lib/api';
	import { explorerUrl } from '../../lib/deeplink';
	import { fmtFreq, ituDesignation, wavelength } from '../../lib/format';
	import { modeChips, modeUrl, regionBadge, regionUrl } from '../../lib/links';

	let allocations = $state<Allocation[]>([]);
	let receivers = $state<Receiver[]>([]);
	let q = $state('');
	let error = $state('');

	onMount(async () => {
		try {
			[allocations, receivers] = await Promise.all([fetchAllocations(), fetchReceivers()]);
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
	});

	const ITU_TABLE = [
		{ band: 'ELF', n: 1, low: 3, high: 30, guidance: 'Earth-ionosphere cavity waveguide; global penetration including deep seawater.', sdr: 'Specialized soundcard or magnetic loop sensors; below standard SDR frontends.' },
		{ band: 'SLF', n: 2, low: 30, high: 300, guidance: 'Earth-ionosphere waveguide; 50/60 Hz mains harmonics dominate urban reception.', sdr: 'Audio-rate ADC + large induction coil away from AC mains.' },
		{ band: 'ULF', n: 3, low: 300, high: 3000, guidance: 'Through-earth propagation and magnetospheric whistlers.', sdr: 'Audible directly through a PC soundcard on a passive magnetic loop.' },
		{ band: 'VLF', n: 4, low: 3000, high: 30000, guidance: 'Low-attenuation Earth-ionosphere waveguide; thousands of km day and night.', sdr: '192 kHz soundcards or upconverter SDRs receive 16-25 kHz naval FSK and SAQ.' },
		{ band: 'LF', n: 5, low: 30000, high: 300000, guidance: 'Stable groundwave to 1,000+ km; enhanced nighttime ionospheric reflection.', sdr: 'Home to 60 kHz WWVB/MSF, 77.5 kHz DCF77, NDB beacons, 2200 m amateur.' },
		{ band: 'MF', n: 6, low: 300000, high: 3e6, guidance: 'Daytime D-layer absorbs skywave; at dusk long-distance skywave opens rapidly.', sdr: 'AM broadcast, NAVTEX 518 kHz, 630 m and 160 m amateur. Avoid overloading cheap SDRs near AM towers.' },
		{ band: 'HF', n: 7, low: 3e6, high: 30e6, guidance: 'Ionospheric F2/E skywave enables intercontinental DX. Lower bands peak at night; higher bands in daylight.', sdr: 'Primary shortwave and amateur DX playground. Active loop (MLA-30+) or longwire with an HF-capable SDR.' },
		{ band: 'VHF', n: 8, low: 30e6, high: 300e6, guidance: 'Primarily line-of-sight and horizon diffraction, occasional summer sporadic-E and tropospheric ducting.', sdr: 'Sweet spot for RTL-SDR: FM radio, airband AM, NOAA weather satellites, 2 m ham, marine VHF.' },
		{ band: 'UHF', n: 9, low: 300e6, high: 3e9, guidance: 'Strict line-of-sight; compact antennas, directional dishes/Yagis work indoors or on balconies.', sdr: '70 cm ham, FRS/GMRS, 433 MHz ISM sensors, ADS-B 1090 MHz, L-band satellites.' }
	];

	function rangeUrl(low: number, high: number): string {
		return explorerUrl({ freqHz: Math.sqrt(low * high), lowHz: low, highHz: high });
	}

	function meterLabel(a: Allocation): string {
		const match = a.name.match(/^([\d.]+)\s*(m|cm) amateur/);
		return match
			? `${match[1]}${match[2]}`
			: a.name.replace(' amateur band', '').replace(' amateur channels', '');
	}

	const amateur = $derived(allocations.filter((a) => a.lane === 'amateur'));
	const filtered = $derived(
		allocations.filter((a) => {
			const needle = q.trim().toLowerCase();
			if (!needle) return true;
			return [a.name, a.modes, a.description, a.region, fmtFreq(a.freq_low_hz)]
				.join(' ')
				.toLowerCase()
				.includes(needle);
		})
	);
</script>

{#snippet modeChipList(modes: string)}
	<span class="chips">
		{#each modeChips(modes) as chip}
			{#if chip.slug}
				<a class="chip mode-chip" href={modeUrl(chip.slug)} title="About {chip.label}">{chip.label}</a>
			{:else}
				<span class="chip">{chip.label}</span>
			{/if}
		{/each}
	</span>
{/snippet}

<h1>Band Reference</h1>
<p class="muted">
	Every row is a junction: the <strong>range</strong> opens the Spectrum Explorer zoomed there,
	<strong>mode chips</strong> open the Modes page, and the <strong>region badge</strong> opens the
	ITU Regions map highlighted. Canadian / Region 2 edges where they differ; anything approximate
	says so. For which bands are likely open right now — day/night ratings, greyline, sunspots and
	space weather — see <a href="/guide#propagation">Propagation &amp; space weather</a> in the
	Shortwave Guide.
</p>

{#if error}<p class="error">{error}</p>{/if}

<section class="panel">
	<h2>ITU Radio Spectrum Classification (ELF to UHF)</h2>
	<p class="muted">ITU decade bands, 3 Hz to 3 GHz. Click a band to open it in the Spectrum Explorer.</p>
	<div class="table-wrap">
		<table>
			<thead>
				<tr><th>Band</th><th>Frequency span</th><th>Wavelength</th><th>Propagation &amp; SDR guidance</th></tr>
			</thead>
			<tbody>
				{#each ITU_TABLE as row (row.band)}
					<tr>
						<td><a class="band-name" href={rangeUrl(row.low, row.high)}>{row.band}</a> <span class="muted">({row.n})</span></td>
						<td class="mono nowrap"><a href={rangeUrl(row.low, row.high)}>{fmtFreq(row.low)} – {fmtFreq(row.high)}</a></td>
						<td class="mono nowrap muted">{wavelength(row.high)} – {wavelength(row.low)}</td>
						<td>{row.guidance}<br /><span class="muted">{row.sdr}</span></td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
</section>

<section class="panel">
	<h2>Amateur Radio Band Allocations</h2>
	<p class="muted">
		Voice convention: LSB below 10 MHz (except 60 m USB), USB at 10 MHz and above, FT8/WSPR
		always USB — see <a href="/modes#ssb">Modes</a>. Canadian / Region 2 edges.
	</p>
	<div class="table-wrap">
		<table>
			<thead>
				<tr><th>Meter band</th><th>ITU</th><th>Frequency allocation</th><th>Common modes</th><th>Region</th><th>Notes</th></tr>
			</thead>
			<tbody>
				{#each amateur as a (a.id)}
					<tr>
						<td><a class="band-name" href={rangeUrl(a.freq_low_hz, a.freq_high_hz)}>{meterLabel(a)}</a></td>
						<td class="muted nowrap">{ituDesignation(a.freq_low_hz).split(' ')[0]}</td>
						<td class="mono nowrap"><a href={rangeUrl(a.freq_low_hz, a.freq_high_hz)}>{fmtFreq(a.freq_low_hz)} – {fmtFreq(a.freq_high_hz)}</a></td>
						<td>{@render modeChipList(a.modes)}</td>
						<td><a class="chip region-chip" href={regionUrl(a.region)} title={a.region}>{regionBadge(a.region)}</a></td>
						<td>{a.description}</td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
</section>

<h2 class="section-title">All allocations by service lane</h2>
<div class="toolbar">
	<input type="search" placeholder="Search bands, modes, descriptions…" bind:value={q} />
	<span class="muted">{filtered.length} of {allocations.length} allocations</span>
</div>

{#each LANES as lane (lane.id)}
	{@const rows = filtered.filter((a) => a.lane === lane.id)}
	{#if rows.length}
		<section class="panel">
			<h2><span class="dot" style="background:{laneColor(lane.id)}"></span> {lane.label}</h2>
			<div class="table-wrap">
				<table>
					<thead>
						<tr><th>Allocation</th><th>Range</th><th>ITU</th><th>Modes</th><th>What it is</th><th>Region</th></tr>
					</thead>
					<tbody>
						{#each rows as a (a.id)}
							<tr>
								<td><strong>{a.name}</strong></td>
								<td class="mono nowrap"><a href={rangeUrl(a.freq_low_hz, a.freq_high_hz)}>{fmtFreq(a.freq_low_hz)} – {fmtFreq(a.freq_high_hz)}</a></td>
								<td class="nowrap muted">{ituDesignation(a.freq_low_hz)}</td>
								<td>{@render modeChipList(a.modes)}</td>
								<td>{a.description}</td>
								<td>
									<a class="chip region-chip" href={regionUrl(a.region)}>{regionBadge(a.region)}</a>
									<div class="muted region-text">{a.region}</div>
								</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		</section>
	{/if}
{/each}

<section class="panel">
	<h2>Common Beginner &amp; Enthusiast SDR Coverage Ranges</h2>
	<p class="muted">Compare popular SDR tuning limits; select any receiver in the VFO bar to overlay its coverage on the Spectrum Explorer.</p>
	<div class="receiver-grid">
		{#each receivers as r (r.id)}
			<article class="receiver">
				<h3>{r.name} <span class="dot" style="background:var(--success)"></span></h3>
				{#each r.ranges as range}
					<p class="mono range">
						<a href={rangeUrl(Math.max(range.freq_low_hz, 3), Math.min(range.freq_high_hz, 3e9))}>
							{fmtFreq(range.freq_low_hz)} – {fmtFreq(range.freq_high_hz)}
						</a>
						<span class="muted">{range.label}</span>
					</p>
				{/each}
				<p class="muted">{r.notes}</p>
			</article>
		{/each}
	</div>
</section>

<style>
	.toolbar { display: flex; gap: 1rem; align-items: center; margin-bottom: 1rem; flex-wrap: wrap; }
	.toolbar input { min-width: 300px; }
	section { margin-bottom: 1rem; }
	.section-title { margin-top: 1.5rem; }
	.table-wrap { overflow-x: auto; }
	.nowrap { white-space: nowrap; }
	.band-name { font-family: var(--mono); font-weight: 700; }
	.chips { display: inline-flex; gap: 0.3rem; flex-wrap: wrap; }
	.mode-chip { color: var(--accent); }
	.mode-chip:hover, .region-chip:hover { border-color: var(--accent); text-decoration: none; }
	.region-chip { color: var(--accent-soft-text); white-space: nowrap; }
	.region-text { font-size: 0.8rem; margin-top: 0.25rem; }
	.receiver-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(320px, 1fr)); gap: 1rem; }
	.receiver { border: 1px solid var(--border); border-radius: 10px; padding: 0.9rem 1rem; background: var(--panel-2); }
	.receiver h3 { margin: 0 0 0.4rem; display: flex; justify-content: space-between; align-items: center; }
	.range { color: var(--success); margin: 0.2rem 0; }
</style>
