<svelte:head><title>Shortwave Guide · Bandscope</title></svelte:head>

<script lang="ts">
	import { onMount } from 'svelte';
	import {
		NOTABLE_CATEGORIES,
		fetchHome,
		loadErrorMessage,
		fetchNotable,
		fetchPropagation,
		fetchReferences,
		fetchShortwaveBands,
		fetchSolar,
		notableCategoryColor,
		notableCategoryLabel,
		type BandRating,
		type ExternalReference,
		type HomeLocation,
		type NotableCategory,
		type NotableFrequency,
		type PropagationReport,
		type ShortwaveBand,
		type SolarState
	} from '../../lib/api';
	import { explorerUrl, tuneUrl } from '../../lib/deeplink';
	import { fmtCoordinate, modeChips, modeUrl, notablePinUrl } from '../../lib/links';

	let bands = $state<ShortwaveBand[]>([]);
	let notable = $state<NotableFrequency[]>([]);
	let propagation = $state<PropagationReport | null>(null);
	let references = $state<ExternalReference[]>([]);
	let home = $state<HomeLocation | null>(null);
	let solar = $state<SolarState | null>(null);
	let solarIsEstimate = $state(false);
	let loadError = $state('');
	let category = $state<NotableCategory | 'all'>('all');
	let bandFilter = $state<'all' | 'now' | 'day' | 'night'>('all');
	let hideRetired = $state(true);

	async function refreshSolar() {
		// Home location if set; otherwise a rough estimate from the
		// browser timezone (longitude from UTC offset, 45°N assumed).
		const lat = home?.latitude ?? 45;
		const lon = home?.longitude ?? -new Date().getTimezoneOffset() / 4;
		solarIsEstimate = !home;
		try {
			solar = await fetchSolar(lat, lon);
		} catch {
			/* keep last solar state */
		}
	}

	onMount(() => {
		(async () => {
			try {
				[bands, notable, home] = await Promise.all([
					fetchShortwaveBands(),
					fetchNotable(),
					fetchHome()
				]);
				await refreshSolar();
			} catch (e) {
				loadError = loadErrorMessage(e);
			}
		})();
		// Space weather + links load independently: slow/offline NOAA
		// must not block the guide itself.
		fetchPropagation()
			.then((r) => (propagation = r))
			.catch(() => {});
		fetchReferences()
			.then((r) => (references = r.filter((x) => x.category === 'propagation')))
			.catch(() => {});
		const timer = setInterval(refreshSolar, 60_000);
		return () => clearInterval(timer);
	});

	const RATING_SCORE: Record<BandRating, number> = { poor: 0, fair: 1, good: 2, excellent: 3 };

	function nowScore(band: ShortwaveBand): number {
		if (!solar) return Math.max(RATING_SCORE[band.day_rating], RATING_SCORE[band.night_rating]);
		if (solar.greyline)
			return Math.max(RATING_SCORE[band.day_rating], RATING_SCORE[band.night_rating]);
		return RATING_SCORE[solar.is_day ? band.day_rating : band.night_rating];
	}

	const visibleBands = $derived(
		bands.filter((b) => {
			if (bandFilter === 'now') return nowScore(b) >= 2;
			if (bandFilter === 'day') return RATING_SCORE[b.day_rating] >= 2;
			if (bandFilter === 'night') return RATING_SCORE[b.night_rating] >= 2;
			return true;
		})
	);

	function fmtTime(unix: number | null): string {
		if (!unix) return '—';
		return new Date(unix * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
	}

	// Sunspot chart geometry: monthly values faint, 13-month smoothed
	// line on top, Cycle 25 (from 2019-12) highlighted.
	const chart = $derived.by(() => {
		const rows = propagation?.sunspots ?? [];
		if (rows.length < 24) return null;
		const W = 960;
		const H = 260;
		const padL = 44;
		const padR = 12;
		const padT = 14;
		const padB = 28;
		const x0 = rows[0].year + (rows[0].month - 1) / 12;
		const x1 = rows[rows.length - 1].year + (rows[rows.length - 1].month - 1) / 12;
		const yMax = 320;
		const X = (r: (typeof rows)[number]) =>
			padL + ((r.year + (r.month - 1) / 12 - x0) / (x1 - x0)) * (W - padL - padR);
		const Y = (v: number) => padT + (1 - Math.min(v, yMax) / yMax) * (H - padT - padB);
		const monthly = rows.map((r) => `${X(r).toFixed(1)},${Y(r.value).toFixed(1)}`).join(' ');
		const smoothed: { x: number; y: number; year: number; month: number; value: number }[] = [];
		for (let i = 6; i < rows.length - 6; i++) {
			// Standard 13-month smoothed sunspot number weights.
			let sum = 0.5 * (rows[i - 6].value + rows[i + 6].value);
			for (let j = i - 5; j <= i + 5; j++) sum += rows[j].value;
			const value = sum / 12;
			smoothed.push({ x: X(rows[i]), y: Y(value), year: rows[i].year, month: rows[i].month, value });
		}
		const line = (pts: typeof smoothed) => pts.map((pt) => `${pt.x.toFixed(1)},${pt.y.toFixed(1)}`).join(' ');
		const cycle25 = smoothed.filter((pt) => pt.year > 2019 || (pt.year === 2019 && pt.month >= 12));
		const latest = rows[rows.length - 1];
		return {
			W,
			H,
			padL,
			padR,
			padB,
			monthly,
			smoothed: line(smoothed),
			cycle25: line(cycle25),
			latest,
			latestSmoothed: smoothed[smoothed.length - 1],
			years: [1750, 1800, 1850, 1900, 1950, 2000, 2025].map((year) => ({
				year,
				x: padL + ((year - x0) / (x1 - x0)) * (W - padL - padR)
			})),
			yTicks: [0, 100, 200, 300].map((v) => ({ v, y: Y(v) }))
		};
	});

	const retiredCount = $derived(notable.filter((n) => n.retired_as_of).length);
	const visible = $derived(
		notable.filter(
			(n) =>
				(category === 'all' || n.category === category) &&
				(!hideRetired || !n.retired_as_of)
		)
	);

	/** Prototype-style frequency: 17.200 kHz, 7.074 MHz, 1575.420 MHz. */
	function fmtNotable(hz: number): string {
		if (hz < 1e6) return `${(hz / 1e3).toFixed(3)} kHz`;
		const mhz = (hz / 1e6).toFixed(4).replace(/0$/, '');
		return `${mhz} MHz`;
	}

	function bandUrl(band: ShortwaveBand): string {
		// VFO at the geometric centre: the middle of the tile on a log scale.
		return explorerUrl({
			freqHz: Math.sqrt(band.freq_low_hz * band.freq_high_hz),
			lowHz: band.freq_low_hz,
			highHz: band.freq_high_hz
		});
	}

	function logUrl(n: NotableFrequency): string {
		return explorerUrl({
			freqHz: n.freq_hz,
			mode: n.mode,
			station: n.name,
			openLog: true
		});
	}
</script>

<h1>Shortwave Guide</h1>
<p class="muted">
	A plain-language starting point for listening with an SDR: what is out there, when to hear it,
	and what actually matters (mostly the antenna).
</p>

{#if loadError}
	<p class="error">{loadError}</p>
{/if}


<section class="panel" id="propagation">
	<h2>Propagation &amp; space weather</h2>
	<p class="muted">
		The ionosphere has weather. Day favours the high bands, night the low ones, dawn/dusk
		(<a href="/glossary#greyline">greyline</a>) is briefly magic, and the
		<a href="/glossary#sunspot-cycle">sunspot cycle</a> sets the long-term budget. Ratings below
		are rules of thumb for a learner, not predictions for a particular path.
	</p>

	<div class="prop-grid">
		<article class="prop-card">
			<h3>Your sky right now</h3>
			{#if solar}
				<p class="prop-big">
					{solar.greyline ? 'Greyline' : solar.is_day ? 'Daytime' : 'Night'}
					<span class="muted">· Sun {solar.elevation_deg.toFixed(1)}° {solar.elevation_deg >= 0 ? 'above' : 'below'} horizon</span>
				</p>
				<p class="muted">
					Sunrise {fmtTime(solar.sunrise_unix)} · Sunset {fmtTime(solar.sunset_unix)} (local)
					{#if solarIsEstimate}
						<br />Estimated from your browser timezone at 45°N — set
						<a href="/home">my home location</a> for real sunrise/sunset.
					{:else if home}
						<br />For {home.source === 'default' ? 'the instance default, ' : ''}{home.label || home.grid}.
						{#if home.source === 'default'}<a href="/home">Set my home location</a> to override it.{/if}
					{/if}
				</p>
				{#if solar.greyline}
					<p class="greyline-callout">Greyline — try the low bands (120m–41m) and 80/40 m amateur.</p>
				{/if}
			{:else}
				<p class="muted">Computing local solar position…</p>
			{/if}
		</article>

		<article class="prop-card">
			<h3>Current conditions {#if propagation?.stale}<span class="stale-badge">stale / offline</span>{/if}</h3>
			{#if propagation?.current}
				{@const c = propagation.current}
				<div class="indices">
					<div><span class="idx-label"><a href="/glossary#solar-flux-index">SFI (F10.7)</a></span><strong>{c.sfi?.toFixed(0) ?? '—'}</strong></div>
					<div><span class="idx-label">Sunspot №{c.sunspot_month ? ` (${c.sunspot_month})` : ''}</span><strong>{c.sunspot_number?.toFixed(0) ?? '—'}</strong></div>
					<div><span class="idx-label"><a href="/glossary#k-index">Kp</a></span><strong>{c.kp?.toFixed(1) ?? '—'}</strong></div>
					<div><span class="idx-label"><a href="/glossary#a-index">A-index (24 h)</a></span><strong>{c.a_index?.toFixed(0) ?? '—'}</strong></div>
				</div>
				<ul class="interpretation">
					{#each c.interpretation as line}<li>{line}</li>{/each}
				</ul>
				<p class="muted small">
					NOAA SWPC{#if propagation.fetched_at_unix}, fetched {new Date(propagation.fetched_at_unix * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}{/if}.
					{#if propagation.error}Last refresh failed: {propagation.error}{/if}
				</p>
			{:else if propagation}
				<p class="muted">
					Current indices unavailable (offline?). The sunspot history below is bundled and
					works without a network.{#if propagation.error}<br />{propagation.error}{/if}
				</p>
			{:else}
				<p class="muted">Fetching NOAA space weather…</p>
			{/if}
		</article>
	</div>

	{#if chart}
		<figure class="sunspot-chart">
			<svg viewBox="0 0 {chart.W} {chart.H}" role="img" aria-label="Monthly sunspot number from 1749 to present, Cycle 25 highlighted">
				{#each chart.yTicks as tick}
					<line x1={chart.padL} x2={chart.W - chart.padR} y1={tick.y} y2={tick.y} class="grid-line" />
					<text x={chart.padL - 6} y={tick.y + 4} text-anchor="end" class="axis-label">{tick.v}</text>
				{/each}
				{#each chart.years as tick}
					<text x={tick.x} y={chart.H - 8} text-anchor="middle" class="axis-label">{tick.year}</text>
				{/each}
				<polyline points={chart.monthly} class="monthly-line" />
				<polyline points={chart.smoothed} class="smoothed-line" />
				<polyline points={chart.cycle25} class="cycle25-line" />
			</svg>
			<figcaption class="muted">
				Monthly mean sunspot number, {chart.latest.year}-{String(chart.latest.month).padStart(2, '0')}
				latest ({chart.latest.value.toFixed(0)}{chart.latest.definitive ? '' : ', provisional'}).
				Faint: monthly values. Bright: 13-month smoothed. Cyan: <strong>Cycle 25</strong> (from
				Dec 2019). Source: {propagation?.sunspot_source}; refresh with
				<code>bandscope fetch sunspots</code>.
			</figcaption>
		</figure>
	{/if}

	{#if references.length}
		<p class="prop-links">
			<strong>Track it like weather:</strong>
			{#each references as r (r.slug)}
				<a href={r.url} target="_blank" rel="noopener noreferrer" title={r.authority}>{r.title}</a>
			{/each}
		</p>
	{/if}
</section>

<section class="panel">
	<h2>Shortwave Broadcast Meter Bands (120m – 11m)</h2>
	<p class="muted">
		Lower meter bands (120m–41m) propagate best at night and twilight; higher bands (31m–11m)
		shine during daylight. Click any band to inspect it on the spectrum.
	</p>
	<div class="filters band-filters" role="group" aria-label="Band time filter">
		<button class:active={bandFilter === 'all'} onclick={() => (bandFilter = 'all')}>All bands</button>
		<button class:active={bandFilter === 'now'} onclick={() => (bandFilter = 'now')}>Good now</button>
		<button class:active={bandFilter === 'day'} onclick={() => (bandFilter = 'day')}>Day bands</button>
		<button class:active={bandFilter === 'night'} onclick={() => (bandFilter = 'night')}>Night bands</button>
		<span class="muted">{visibleBands.length} of {bands.length}</span>
	</div>
	<div class="tiles">
		{#each visibleBands as band (band.id)}
			<a
				class="tile"
				class:good-now={nowScore(band) >= 2}
				class:poor-now={nowScore(band) === 0}
				href={bandUrl(band)}
			>
				<span class="tile-head">
					<strong>{band.name}</strong>
					{#if nowScore(band) >= 2}<span class="good-now-badge">Good now</span>{/if}
					<span class="muted">{band.mode}</span>
				</span>
				<span class="mono tile-range">
					{(band.freq_low_hz / 1e6).toFixed(3)} MHz – {(band.freq_high_hz / 1e6).toFixed(3)} MHz
				</span>
				<span class="ratings">
					<span class="rating rating-{band.day_rating}">☀ Day: {band.day_rating}</span>
					<span class="rating rating-{band.night_rating}">☾ Night: {band.night_rating}</span>
				</span>
				<span class="muted tile-note">{band.propagation_note}</span>
				<span class="muted tile-note">{band.note}</span>
			</a>
		{:else}
			<p class="muted">No bands match this filter right now.</p>
		{/each}
	</div>
</section>

<section class="panel">
	<div class="notable-head">
		<div>
			<h2>Notable SDR &amp; Shortwave Listening Frequencies</h2>
			<p class="muted">
				Reliable worldwide signals, amateur digital calling frequencies, weather satellites, and
				beacons to test your SDR antenna.
			</p>
		</div>
		<div class="filters">
			<button class:active={category === 'all'} onclick={() => (category = 'all')}>
				All Signals
			</button>
			{#each NOTABLE_CATEGORIES as c (c.id)}
				<button class:active={category === c.id} onclick={() => (category = c.id)}>
					{c.label}
				</button>
			{/each}
			<label class="retired-toggle">
				<input type="checkbox" bind:checked={hideRetired} />
				Hide retired ({retiredCount})
			</label>
		</div>
	</div>
	{#each visible as n (n.slug)}
		<article class="notable" class:retired={!!n.retired_as_of}>
			<div class="notable-main">
				<div class="notable-meta mono">
					<span class="notable-freq">{fmtNotable(n.freq_hz)}</span>
					<span class="muted">·
						{#each modeChips(n.mode) as chip}
							{#if chip.slug}<a href={modeUrl(chip.slug)} title="About {chip.label}">{chip.label}</a>{:else}{chip.label}{/if}
						{/each}
						·</span>
					<span style="color:{notableCategoryColor(n.category)}">
						{notableCategoryLabel(n.category)}
					</span>
					<span class="muted">· {n.location}</span>
					{#if n.retired_as_of}<span class="retired-badge">Retired {n.retired_as_of}</span>{/if}
				</div>
				<h3>{n.name}</h3>
				<p class="muted">
					{n.description}
					{#if n.schedule}<span class="schedule">({n.schedule})</span>{/if}
				</p>
			</div>
			<div class="notable-actions">
				{#if n.latitude !== null && n.longitude !== null}
					<a
						class="btn"
						href={notablePinUrl(n.slug)}
						title="Approximate transmitter location: {fmtCoordinate(n.latitude, n.longitude)}"
					>
						⌖ Map pin
					</a>
				{/if}
				<a class="btn" href={tuneUrl(n.freq_hz)}>Tune Scope</a>
				<a class="btn log-btn" href={logUrl(n)}>+ Log Heard</a>
			</div>
		</article>
	{:else}
		<p class="muted">No notable frequencies in this category yet.</p>
	{/each}
</section>

<section class="panel">
	<h2>The one-sentence version</h2>
	<p>
		Shortwave (HF, 3–30 MHz) signals bounce off the ionosphere, so a modest receiver and a length
		of wire can hear stations from the other side of the planet — but which frequencies work
		changes with the time of day, the season, and the Sun. Half the hobby is learning that rhythm;
		the other half is writing down what you heard, which is what the logbook is for.
	</p>
</section>

<section class="panel">
	<h2>Getting started with an SDR</h2>
	<ul>
		<li>
			<strong>Receiver.</strong> An RTL-SDR Blog V4 is the usual first step and covers HF with its
			built-in upconverter. An Airspy HF+ Discovery or SDRplay RSPdx is quieter and better on weak
			HF signals if you get hooked. The spectrum view overlays each receiver's coverage so you can
			see what yours can actually reach.
		</li>
		<li>
			<strong>Software.</strong> SDR# (Windows), SDR++ or GQRX (Linux/macOS) show you a waterfall:
			frequency across, time down, brightness for signal strength. Tune by clicking on signals,
			which is exactly the habit the Spectrum Explorer is built around.
		</li>
		<li>
			<strong>Modes.</strong> Broadcasters use AM. Hams use SSB (USB above 10 MHz, LSB below, by
			convention), CW (Morse), and digital modes like FT8 — which you will find as a dense block
			of tones at places like 7.074 and 14.074 MHz, decodable with WSJT-X.
		</li>
		<li>
			<strong>First targets.</strong> Time stations are the friendliest signals on the dial: WWV/WWVH on 2.5, 5, 10, 15 and 20 MHz. (Canada's CHU left the air in June 2026; it stays in the notable list as history.) If you
			can hear those, your setup works, and which ones are audible tells you what the ionosphere is
			doing right now.
		</li>
	</ul>
</section>

<section class="panel">
	<h2>What to hear where</h2>
	<table>
		<thead>
			<tr><th>Where</th><th>What</th><th>When</th></tr>
		</thead>
		<tbody>
			<tr>
				<td class="mono">530–1700 kHz</td>
				<td>AM broadcast; distant stations roll in after dark</td>
				<td>Night</td>
			</tr>
			<tr>
				<td class="mono">3.5–4.0 MHz</td>
				<td>80 m amateur: regional nets, evening SSB</td>
				<td>Evening / night</td>
			</tr>
			<tr>
				<td class="mono">5.9–6.2 MHz</td>
				<td>49 m shortwave broadcast</td>
				<td>Evening</td>
			</tr>
			<tr>
				<td class="mono">7.0–7.3 MHz</td>
				<td>40 m amateur: CW low, SSB high, FT8 at 7.074</td>
				<td>Most of the day</td>
			</tr>
			<tr>
				<td class="mono">9.4–9.9 MHz</td>
				<td>31 m broadcast, the classic evening band</td>
				<td>Evening</td>
			</tr>
			<tr>
				<td class="mono">11.6–12.1 MHz</td>
				<td>25 m broadcast</td>
				<td>Day / evening</td>
			</tr>
			<tr>
				<td class="mono">14.0–14.35 MHz</td>
				<td>20 m amateur: worldwide DX, FT8 at 14.074</td>
				<td>Day into evening</td>
			</tr>
			<tr>
				<td class="mono">15.1–15.8 MHz</td>
				<td>19 m broadcast</td>
				<td>Day</td>
			</tr>
			<tr>
				<td class="mono">21.0–21.45 MHz</td>
				<td>15 m amateur DX when the Sun cooperates</td>
				<td>Day, solar maximum</td>
			</tr>
			<tr>
				<td class="mono">118–137 MHz</td>
				<td>Airband: pilots and controllers, AM</td>
				<td>Whenever planes fly</td>
			</tr>
			<tr>
				<td class="mono">144.39 MHz</td>
				<td>APRS packet beacons</td>
				<td>Always</td>
			</tr>
			<tr>
				<td class="mono">162.4–162.55 MHz</td>
				<td>Weatheradio Canada / NOAA weather</td>
				<td>Always</td>
			</tr>
			<tr>
				<td class="mono">1090 MHz</td>
				<td>ADS-B aircraft transponders (decode, don't listen)</td>
				<td>Always</td>
			</tr>
		</tbody>
	</table>
</section>

<section class="panel">
	<h2>Propagation basics</h2>
	<ul>
		<li>
			<strong>Day favours high frequencies, night favours low ones.</strong> Sunlight ionizes the
			upper atmosphere and also creates an absorbing lower layer. By day, higher HF (14–28 MHz)
			reflects well and lower HF gets absorbed; after dark the absorption vanishes, 3–7 MHz opens
			up for long distances, and the top of HF closes.
		</li>
		<li>
			<strong>The grey line is magic.</strong> Around sunrise and sunset, paths along the
			day/night terminator often support remarkable DX, especially on the low bands.
		</li>
		<li>
			<strong>Solar cycle.</strong> Sunspot numbers rise and fall over roughly 11 years. Near solar
			maximum, 15/12/10 m open worldwide; near minimum, you live on 40/80 m and broadcast bands.
		</li>
		<li>
			<strong>Sporadic-E.</strong> In late spring and summer, dense patches in the E layer reflect
			50 MHz (6 m) and occasionally FM broadcast and even 2 m over 1,000–2,000 km, appearing and
			vanishing in minutes. The magic band earns its name.
		</li>
		<li>
			<strong>Check before you tune.</strong> WWV audibility, the FT8 watering holes, and the
			broadcast bands are a free propagation report. Log what you hear with the time — patterns
			show up in your own logbook within a few weeks.
		</li>
	</ul>
</section>

<section class="panel">
	<h2>Antenna notes</h2>
	<ul>
		<li>
			<strong>Wire beats receiver.</strong> A 10–20 m length of wire outside, up as high as you can
			get it, will outperform any receiver upgrade on a whip indoors. For receiving, exact length
			and SWR barely matter.
		</li>
		<li>
			<strong>Noise is the enemy, not sensitivity.</strong> Modern houses are full of switching
			power supplies, LED lighting and networking gear that raise the noise floor, especially below
			10 MHz. Getting the antenna away from the house, and feeding it with coax, helps more than
			anything else. A 9:1 unun at the wire and a ground or counterpoise is a good simple start.
		</li>
		<li>
			<strong>Loops for small spaces.</strong> A small tuned or amplified magnetic loop (even
			indoors, rotatable) rejects local electric-field noise and can be rotated to null an
			interferer. Excellent for AM broadcast and NDB hunting.
		</li>
		<li>
			<strong>VHF/UHF is line-of-sight.</strong> Height wins. A simple vertical or discone on the
			roof hears airband, repeaters, weather radio and ADS-B far better than anything at desk
			level.
		</li>
		<li>
			<strong>Safety.</strong> Never put an antenna where it can fall onto power lines, disconnect
			during thunderstorms, and ground outdoor antennas properly. Receiving antennas still collect
			lightning energy.
		</li>
	</ul>
</section>

<section class="panel">
	<h2>Keeping a log worth rereading</h2>
	<p>
		Log the time (UTC makes comparing across days and seasons sane), frequency, mode, station or
		callsign, a signal report, and which receiver and antenna you used. Notes like "grey line to
		Japan, fading fast" are what turn a list into a propagation diary. Export ADIF if you later
		want the entries in ham logbook software; CSV if you want to graph them yourself.
	</p>
</section>

<style>
	section {
		margin-bottom: 1rem;
	}

	li {
		margin-bottom: 0.6rem;
		line-height: 1.55;
	}

	p {
		line-height: 1.55;
	}

	.tiles {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
		gap: 0.7rem;
		margin-top: 0.9rem;
	}

	.tile {
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
		background: var(--panel-2);
		border: 1px solid var(--border);
		border-radius: 8px;
		padding: 0.7rem 0.8rem;
		color: var(--text);
	}

	.tile:hover {
		border-color: #f59e0b;
		text-decoration: none;
	}

	.tile-head {
		display: flex;
		justify-content: space-between;
		align-items: baseline;
	}

	.tile-head strong {
		color: #fbbf24;
		font-size: 1.05rem;
	}

	.tile-range {
		font-size: 0.88rem;
	}

	.tile-note {
		font-size: 0.85rem;
		line-height: 1.4;
	}

	.retired-toggle {
		display: inline-flex;
		gap: 0.4rem;
		align-items: center;
		cursor: pointer;
	}
	.notable.retired {
		opacity: 0.55;
	}
	.retired-badge {
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0.05rem 0.5rem;
		font-size: 0.78em;
	}
	.notable-head {
		display: flex;
		justify-content: space-between;
		gap: 1rem;
		flex-wrap: wrap;
		align-items: start;
	}

	.notable-head h2 {
		margin-top: 0;
	}

	.filters {
		display: flex;
		gap: 0.4rem;
		flex-wrap: wrap;
	}

	.notable {
		display: flex;
		justify-content: space-between;
		gap: 1rem;
		flex-wrap: wrap;
		padding: 0.9rem 0;
		border-bottom: 1px solid #16202f;
	}

	.notable:last-of-type {
		border-bottom: none;
	}

	.notable-main {
		flex: 1 1 28rem;
	}

	.notable-meta {
		font-size: 0.88rem;
	}

	.notable-freq {
		color: var(--accent);
		font-weight: 700;
		font-size: 1rem;
	}

	.notable h3 {
		margin: 0.35rem 0 0.25rem;
		font-size: 1rem;
	}

	.notable p {
		margin: 0;
	}

	.schedule {
		opacity: 0.8;
	}

	.notable-actions {
		display: flex;
		gap: 0.5rem;
		align-items: center;
	}

	.log-btn {
		border-color: var(--accent-dark);
		color: var(--accent);
	}

	.prop-grid {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
		gap: 0.9rem;
		margin: 0.9rem 0;
	}
	.prop-card {
		background: var(--panel-2);
		border: 1px solid var(--border);
		border-radius: 8px;
		padding: 0.8rem 0.9rem;
	}
	.prop-card h3 {
		margin-top: 0;
	}
	.prop-big {
		font-size: 1.25rem;
		font-weight: 700;
		color: #fbbf24;
	}
	.greyline-callout {
		border: 1px solid #f59e0b;
		border-radius: 6px;
		padding: 0.5rem 0.7rem;
		color: #fcd34d;
	}
	.indices {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(110px, 1fr));
		gap: 0.7rem;
	}
	.indices strong {
		display: block;
		font-size: 1.6rem;
		color: var(--accent);
	}
	.idx-label {
		font-size: 0.82rem;
		color: var(--muted, #94a3b8);
	}
	.interpretation {
		margin: 0.7rem 0 0;
		padding-left: 1.1rem;
	}
	.interpretation li {
		margin-bottom: 0.3rem;
	}
	.small {
		font-size: 0.82rem;
	}
	.stale-badge {
		border: 1px solid #f59e0b;
		color: #fcd34d;
		border-radius: 999px;
		padding: 0.05rem 0.5rem;
		font-size: 0.75rem;
		vertical-align: middle;
	}
	.sunspot-chart {
		margin: 0.5rem 0 0;
	}
	.sunspot-chart svg {
		width: 100%;
		height: auto;
		background: #0a0f18;
		border: 1px solid var(--border);
		border-radius: 8px;
	}
	.grid-line {
		stroke: #1e293b;
		stroke-width: 1;
	}
	.axis-label {
		fill: #94a3b8;
		font-size: 12px;
	}
	.monthly-line {
		fill: none;
		stroke: rgba(245, 158, 11, 0.35);
		stroke-width: 1;
	}
	.smoothed-line {
		fill: none;
		stroke: #f59e0b;
		stroke-width: 2;
	}
	.cycle25-line {
		fill: none;
		stroke: #22d3ee;
		stroke-width: 3;
	}
	.prop-links {
		display: flex;
		gap: 0.4rem 1rem;
		flex-wrap: wrap;
		align-items: baseline;
	}
	.band-filters {
		margin: 0.7rem 0 0.2rem;
		align-items: center;
	}
	.tile.good-now {
		border-color: rgba(34, 211, 238, 0.65);
		box-shadow: 0 0 0 1px rgba(34, 211, 238, 0.25);
	}
	.tile.poor-now {
		opacity: 0.5;
	}
	.good-now-badge {
		border: 1px solid var(--accent);
		color: var(--accent);
		border-radius: 999px;
		padding: 0.02rem 0.45rem;
		font-size: 0.72rem;
		font-weight: 700;
	}
	.ratings {
		display: flex;
		gap: 0.35rem;
		flex-wrap: wrap;
		font-size: 0.78rem;
	}
	.rating {
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0.05rem 0.45rem;
		text-transform: capitalize;
	}
	.rating-excellent {
		color: #34d399;
		border-color: rgba(52, 211, 153, 0.6);
	}
	.rating-good {
		color: #22d3ee;
		border-color: rgba(34, 211, 238, 0.5);
	}
	.rating-fair {
		color: #fcd34d;
	}
	.rating-poor {
		color: #94a3b8;
	}
</style>
