<svelte:head><title>Spectrum Explorer · Bandscope</title></svelte:head>

<script lang="ts">
	import { onMount } from 'svelte';
	import {
		LANES,
		fetchAllocations,
		fetchPersonalLog,
		fetchReceivers,
		loadErrorMessage,
		laneColor,
		laneLabel,
		type Allocation,
		type LogEntry,
		type Receiver
	} from '../lib/api';
	import { ITU_STRIP, fmtDateTime, fmtFreq, fmtVfo, ituDesignation, wavelength } from '../lib/format';
	import { parseExplorerLink, windowAround } from '../lib/deeplink';
	import LogForm from '../lib/LogForm.svelte';
	import { auth, canUsePersonal, isJanus } from '../lib/auth.svelte';

	const MIN_LOG = Math.log10(3);
	const MAX_LOG = Math.log10(3e9);

	const PRESETS = [
		{ label: 'Full 3 Hz–3 GHz', low: 3, high: 3e9 },
		{ label: 'ELF–LF (3 Hz–300 kHz)', low: 3, high: 300e3 },
		{ label: 'MF / AM (300 kHz–3 MHz)', low: 300e3, high: 3e6 },
		{ label: 'HF Shortwave (3–30 MHz)', low: 3e6, high: 30e6 },
		{ label: 'VHF (30–300 MHz)', low: 30e6, high: 300e6 },
		{ label: 'UHF (300 MHz–3 GHz)', low: 300e6, high: 3e9 }
	];

	const PASSBANDS = [
		{ label: 'CW (500 Hz)', hz: 500, mode: 'CW' },
		{ label: 'SSB (2.4 kHz)', hz: 2400, mode: 'SSB' },
		{ label: 'FT8 (2.5 kHz)', hz: 2500, mode: 'FT8' },
		{ label: 'AM (6 kHz)', hz: 6000, mode: 'AM' },
		{ label: 'FM narrow (12.5 kHz)', hz: 12500, mode: 'FM' },
		{ label: 'FM broadcast (200 kHz)', hz: 200000, mode: 'FM' }
	];

	let allocations = $state<Allocation[]>([]);
	let receivers = $state<Receiver[]>([]);
	let logEntries = $state<LogEntry[]>([]);
	let loadError = $state('');

	let viewLow = $state(MIN_LOG);
	let viewHigh = $state(MAX_LOG);
	let vfoHz = $state(7_074_000);
	let passband = $state(PASSBANDS[2]);
	let receiverName = $state('RTL-SDR Blog V4');
	let showLogForm = $state(false);
	let editingFreq = $state(false);
	let freqInput = $state('');
	// Prefill carried in by a deep link (e.g. Guide "Log Heard").
	let linkStation = $state('');
	let linkMode = $state('');

	/** Apply /?freq=&low=&high=&mode=&station=&log=1 deep-link params. */
	function applyDeepLink() {
		const link = parseExplorerLink(window.location.search);
		const clampHz = (hz: number) => Math.min(Math.max(hz, 3), 3e9);
		if (link.freqHz) vfoHz = Math.round(clampHz(link.freqHz));
		if (link.lowHz && link.highHz && link.highHz > link.lowHz) {
			viewLow = Math.log10(clampHz(link.lowHz));
			viewHigh = Math.log10(clampHz(link.highHz));
			clampView();
		} else if (link.freqHz) {
			const win = windowAround(vfoHz);
			viewLow = Math.log10(clampHz(win.lowHz));
			viewHigh = Math.log10(clampHz(win.highHz));
			clampView();
		}
		if (link.mode) {
			linkMode = link.mode;
			const wanted = ['USB', 'LSB'].includes(link.mode.toUpperCase())
				? 'SSB'
				: link.mode.toUpperCase();
			const match = PASSBANDS.find((p) => p.mode === wanted);
			if (match) passband = match;
		}
		if (link.station) linkStation = link.station;
		if (link.openLog) showLogForm = true;
	}

	onMount(async () => {
		applyDeepLink();
		try {
			[allocations, receivers, logEntries] = await Promise.all([
				fetchAllocations(),
				fetchReceivers(),
				fetchPersonalLog()
			]);
			if (receivers.length && !receivers.some((r) => r.name === receiverName)) {
				receiverName = receivers[0].name;
			}
		} catch (e) {
			loadError = loadErrorMessage(e);
		}
	});

	const receiver = $derived(receivers.find((r) => r.name === receiverName));
	const vfo = $derived(fmtVfo(vfoHz));
	const containing = $derived(
		allocations
			.filter((a) => vfoHz >= a.freq_low_hz && vfoHz <= a.freq_high_hz)
			.sort((a, b) => a.freq_high_hz - a.freq_low_hz - (b.freq_high_hz - b.freq_low_hz))
	);
	const nearby = $derived(
		allocations
			.filter((a) => !containing.includes(a))
			.map((a) => ({
				a,
				d: Math.min(Math.abs(Math.log10(a.freq_low_hz / vfoHz)), Math.abs(Math.log10(a.freq_high_hz / vfoHz)))
			}))
			.sort((x, y) => x.d - y.d)
			.slice(0, 4)
			.map((x) => x.a)
	);
	const inCoverage = $derived(
		receiver?.ranges.some((r) => vfoHz >= r.freq_low_hz && vfoHz <= r.freq_high_hz) ?? false
	);

	/** Position of a frequency across the current view, 0..100 (%). */
	function x(hz: number): number {
		return ((Math.log10(hz) - viewLow) / (viewHigh - viewLow)) * 100;
	}

	function clampView() {
		const span = Math.min(Math.max(viewHigh - viewLow, 0.15), MAX_LOG - MIN_LOG);
		const mid = (viewLow + viewHigh) / 2;
		viewLow = Math.min(Math.max(mid - span / 2, MIN_LOG), MAX_LOG - span);
		viewHigh = viewLow + span;
	}

	function setPreset(low: number, high: number) {
		viewLow = Math.log10(low);
		viewHigh = Math.log10(high);
	}

	function zoom(factor: number, centerLog = (viewLow + viewHigh) / 2) {
		const span = (viewHigh - viewLow) * factor;
		const frac = (centerLog - viewLow) / (viewHigh - viewLow);
		viewLow = centerLog - span * frac;
		viewHigh = viewLow + span;
		clampView();
	}

	// Pan / tune interaction on the spectrum area.
	let drag: { startX: number; startLow: number; startHigh: number; moved: boolean } | null = null;

	function onPointerDown(event: PointerEvent) {
		drag = { startX: event.clientX, startLow: viewLow, startHigh: viewHigh, moved: false };
		(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
	}

	function trackWidth(el: HTMLElement): number {
		const label = el.querySelector('.lane-label');
		return el.getBoundingClientRect().width - (label?.getBoundingClientRect().width ?? 0);
	}

	function onPointerMove(event: PointerEvent) {
		if (!drag) return;
		const dx = event.clientX - drag.startX;
		if (Math.abs(dx) > 4) drag.moved = true;
		if (drag.moved) {
			const shift =
				(-dx / trackWidth(event.currentTarget as HTMLElement)) * (drag.startHigh - drag.startLow);
			viewLow = drag.startLow + shift;
			viewHigh = drag.startHigh + shift;
			clampView();
		}
	}

	function onPointerUp(event: PointerEvent) {
		if (drag && !drag.moved) {
			const el = event.currentTarget as HTMLElement;
			const rect = el.getBoundingClientRect();
			const labelW = el.querySelector('.lane-label')?.getBoundingClientRect().width ?? 0;
			const frac = Math.min(Math.max((event.clientX - rect.left - labelW) / trackWidth(el), 0), 1);
			vfoHz = Math.round(10 ** (viewLow + frac * (viewHigh - viewLow)));
			// Manual tuning: a deep link's station/mode prefill no longer applies.
			linkStation = '';
			linkMode = '';
		}
		drag = null;
	}

	function wheelZoom(node: HTMLElement) {
		const handler = (event: WheelEvent) => {
			event.preventDefault();
			const rect = node.getBoundingClientRect();
			const labelW = node.querySelector('.lane-label')?.getBoundingClientRect().width ?? 0;
			const frac = Math.min(
				Math.max((event.clientX - rect.left - labelW) / trackWidth(node), 0),
				1
			);
			const center = viewLow + frac * (viewHigh - viewLow);
			zoom(event.deltaY > 0 ? 1.25 : 0.8, center);
		};
		node.addEventListener('wheel', handler, { passive: false });
		return { destroy: () => node.removeEventListener('wheel', handler) };
	}

	const ticks = $derived.by(() => {
		const out: { hz: number; label: string; major: boolean }[] = [];
		for (let e = Math.ceil(viewLow); e <= Math.floor(viewHigh); e++) {
			out.push({ hz: 10 ** e, label: fmtFreq(10 ** e), major: true });
			const minor = 3 * 10 ** e;
			if (Math.log10(minor) < viewHigh) out.push({ hz: minor, label: fmtFreq(minor), major: false });
		}
		return out;
	});

	function commitFreq() {
		const mhz = Number.parseFloat(freqInput);
		if (Number.isFinite(mhz) && mhz > 0) vfoHz = Math.round(mhz * 1e6);
		editingFreq = false;
	}

	function onLogSaved(entry: LogEntry) {
		logEntries = [entry, ...logEntries];
		showLogForm = false;
	}
</script>

{#if loadError}
	<p class="error">{loadError}</p>
{/if}

<section class="panel vfo-panel">
	<div class="vfo-main">
		<div class="label">Active VFO Frequency</div>
		<div class="vfo-readout mono">
			{vfo.main} <span class="unit">{vfo.unit}</span>
			{#if editingFreq}
				<input
					class="freq-input mono"
					bind:value={freqInput}
					placeholder="MHz"
					onkeydown={(e) => e.key === 'Enter' && commitFreq()}
					onblur={commitFreq}
				/>
			{:else}
				<button
					class="edit"
					onclick={() => {
						freqInput = (vfoHz / 1e6).toString();
						editingFreq = true;
					}}>Edit</button
				>
			{/if}
		</div>
	</div>
	<div>
		<div class="label">Wavelength</div>
		<div class="vfo-sub mono">{wavelength(vfoHz)}</div>
	</div>
	<div>
		<div class="label">ITU Designation</div>
		<div class="vfo-sub">{ituDesignation(vfoHz)}</div>
	</div>
	<div class="vfo-controls">
		<div>
			<label for="passband">Demodulator Passband</label>
			<select id="passband" bind:value={passband}>
				{#each PASSBANDS as p (p.label)}<option value={p}>{p.label}</option>{/each}
			</select>
		</div>
		<div>
			<label for="receiver">SDR Receiver Coverage</label>
			<select id="receiver" bind:value={receiverName}>
				{#each receivers as r (r.name)}<option value={r.name}>{r.name}</option>{/each}
			</select>
		</div>
		{#if auth.loaded && isJanus() && !canUsePersonal()}
				<a class="btn primary" href="/auth/login">Log in to log signals</a>
			{:else}
				<button class="primary" onclick={() => (showLogForm = !showLogForm)}>+ Log VFO Signal</button>
			{/if}
	</div>
</section>

{#if showLogForm}
	<section class="panel">
		<h2>Log reception at {fmtFreq(vfoHz)}</h2>
		<LogForm
			prefill={{
				freq_hz: vfoHz,
				mode: linkMode || passband.mode,
				station: linkStation,
				receiver: receiverName
			}}
			receivers={receivers.map((r) => r.name)}
			onsaved={onLogSaved}
			oncancel={() => (showLogForm = false)}
		/>
	</section>
{/if}

<section class="panel spectrum-panel">
	<div class="toolbar">
		<div class="presets">
			{#each PRESETS as p (p.label)}
				<button
					class:active={Math.abs(viewLow - Math.log10(p.low)) < 0.01 &&
						Math.abs(viewHigh - Math.log10(p.high)) < 0.01}
					onclick={() => setPreset(p.low, p.high)}>{p.label}</button
				>
			{/each}
		</div>
		<div class="zoom">
			<button onclick={() => zoom(0.6)}>Zoom In</button>
			<button onclick={() => zoom(1.6)}>Zoom Out</button>
			<button onclick={() => setPreset(3, 3e9)}>Reset</button>
		</div>
	</div>

	<div class="itu-strip">
		{#each ITU_STRIP as band (band.name)}
			{@const left = Math.max(x(band.low), 0)}
			{@const width = Math.min(x(band.high), 100) - left}
			{#if width > 0.5}
				<div class="itu-band" style="left:{left}%;width:{width}%">
					<strong>{band.name}</strong>
					<span>{fmtFreq(band.low)}</span>
				</div>
			{/if}
		{/each}
	</div>

	<div
		class="spectrum"
		role="application"
		aria-label="Logarithmic spectrum. Click to tune the VFO, drag to pan, scroll to zoom."
		use:wheelZoom
		onpointerdown={onPointerDown}
		onpointermove={onPointerMove}
		onpointerup={onPointerUp}
	>
		<div class="ticks">
			{#each ticks as t (t.hz)}
				<div class="tick" class:major={t.major} style="left:{x(t.hz)}%">
					<span>{t.label}</span>
				</div>
			{/each}
		</div>

		<div class="lane coverage-lane">
			<div class="lane-label" style="color:#34d399">SDR Coverage</div>
			<div class="lane-track">
				{#if receiver}
					{#each receiver.ranges as r (r.label)}
						{@const left = Math.max(x(r.freq_low_hz), 0)}
						{@const width = Math.min(x(r.freq_high_hz), 100) - left}
						{#if width > 0}
							<div class="coverage" style="left:{left}%;width:{width}%" title={r.label}>
								{#if width > 12}<span>{receiver.name}: {r.label}</span>{/if}
							</div>
						{/if}
					{/each}
				{/if}
			</div>
		</div>

		{#each LANES as lane (lane.id)}
			<div class="lane">
				<div class="lane-label" style="color:{lane.color}">{lane.label.split(' (')[0]}</div>
				<div class="lane-track">
					{#each allocations.filter((a) => a.lane === lane.id) as a (a.id)}
						{@const left = Math.max(x(a.freq_low_hz), 0)}
						{@const width = Math.min(x(a.freq_high_hz), 100) - left}
						{#if width > 0.08}
							<div
								class="block"
								style="left:{left}%;width:{Math.max(width, 0.25)}%;border-color:{lane.color};background:{lane.color}26"
								title="{a.name} — {fmtFreq(a.freq_low_hz)} to {fmtFreq(a.freq_high_hz)}"
							>
								{#if width > 6.5}<span>{a.name}</span>{/if}
							</div>
						{/if}
					{/each}
				</div>
			</div>
		{/each}

		<div class="lane logged-lane">
			<div class="lane-label" style="color:#f59e0b">Logged Signals</div>
			<div class="lane-track">
				{#each logEntries as e (e.id)}
					{#if x(e.freq_hz) >= 0 && x(e.freq_hz) <= 100}
						<div
							class="marker"
							style="left:{x(e.freq_hz)}%"
							title="{e.station || 'Logged'} — {fmtFreq(e.freq_hz)} {e.mode}"
						></div>
					{/if}
				{/each}
			</div>
		</div>

		{#if x(vfoHz) >= 0 && x(vfoHz) <= 100}
			<div
				class="passband"
				style="left:calc(var(--label-w) + (100% - var(--label-w)) * {x(
					Math.max(vfoHz - passband.hz / 2, 1)
				) / 100});width:calc((100% - var(--label-w)) * {Math.max(
					x(vfoHz + passband.hz / 2) - x(Math.max(vfoHz - passband.hz / 2, 1)),
					0.15
				) / 100})"
			></div>
			<div
				class="vfo-line"
				style="left:calc(var(--label-w) + (100% - var(--label-w)) * {x(vfoHz) / 100})"
			></div>
		{/if}
	</div>

	<div class="legend">
		<span class="muted">Service Lanes:</span>
		{#each LANES as lane (lane.id)}
			<span class="chip"><span class="dot" style="background:{lane.color}"></span>{lane.label}</span>
		{/each}
		<span class="muted window mono">
			Window: {fmtFreq(10 ** viewLow)} – {fmtFreq(10 ** viewHigh)} · scroll to zoom, drag to pan,
			click to tune
		</span>
	</div>
</section>

<div class="below">
	<section class="panel detail">
		<h2>{ituDesignation(vfoHz)} — {fmtFreq(vfoHz)}</h2>
		{#if receiver}
			<p class="muted">
				{receiver.name}:
				{#if inCoverage}
					<span class="ok">this frequency is inside its coverage.</span>
				{:else}
					<span class="error">outside its coverage range.</span>
				{/if}
				{receiver.notes}
			</p>
		{/if}
		{#if containing.length}
			{#each containing as a (a.id)}
				<article class="alloc">
					<h3>
						<span class="dot" style="background:{laneColor(a.lane)}"></span>
						{a.name}
						<span class="muted mono">{fmtFreq(a.freq_low_hz)} – {fmtFreq(a.freq_high_hz)}</span>
					</h3>
					<p>{a.description}</p>
					<p class="muted">
						{laneLabel(a.lane)} · Modes: {a.modes} · {a.region}
					</p>
				</article>
			{/each}
		{:else}
			<p>No curated allocation covers this exact frequency. Nearby:</p>
		{/if}
		{#if nearby.length}
			<h3 class="muted">Nearby allocations</h3>
			<ul class="nearby">
				{#each nearby as a (a.id)}
					<li>
						<button
							class="linklike"
							onclick={() => (vfoHz = Math.round(Math.sqrt(a.freq_low_hz * a.freq_high_hz)))}
						>
							<span class="dot" style="background:{laneColor(a.lane)}"></span>
							{a.name}
						</button>
						<span class="muted mono">{fmtFreq(a.freq_low_hz)} – {fmtFreq(a.freq_high_hz)}</span>
					</li>
				{/each}
			</ul>
		{/if}
	</section>

	<section class="panel recent">
		<h2>Recent logbook activity</h2>
		{#if auth.loaded && isJanus() && !canUsePersonal()}
			<p class="muted">
				Your logbook is personal. <a href="/auth/login">Log in with Janus</a> to see your logged
				signals here and on the spectrum.
			</p>
		{:else if logEntries.length === 0}
			<p class="muted">
				Nothing logged yet. Tune to something you can hear and press
				<strong>+ Log VFO Signal</strong>.
			</p>
		{:else}
			<ul>
				{#each logEntries.slice(0, 8) as e (e.id)}
					<li>
						<button class="linklike mono" onclick={() => (vfoHz = e.freq_hz)}>
							{fmtFreq(e.freq_hz)}
						</button>
						<strong>{e.station || '(no station)'}</strong>
						<span class="muted">{e.mode} · {fmtDateTime(e.heard_at)}</span>
					</li>
				{/each}
			</ul>
			<p><a href="/logbook">Open the full logbook →</a></p>
		{/if}
	</section>
</div>

<style>
	section {
		margin-bottom: 1rem;
	}

	.spectrum-panel {
		--label-w: 9.5rem;
	}

	.label {
		font-size: 0.78rem;
		color: var(--muted);
		text-transform: uppercase;
		letter-spacing: 0.05em;
	}

	.vfo-panel {
		display: flex;
		gap: 2.5rem;
		align-items: end;
		flex-wrap: wrap;
	}

	.vfo-readout {
		font-size: 2.2rem;
		font-weight: 700;
		color: var(--accent);
		line-height: 1.1;
	}

	.vfo-readout .unit {
		font-size: 1rem;
		color: var(--muted);
	}

	.vfo-readout .edit {
		font-size: 0.8rem;
		padding: 0.15rem 0.5rem;
		vertical-align: middle;
	}

	.freq-input {
		width: 9rem;
		font-size: 1.1rem;
		vertical-align: middle;
	}

	.vfo-sub {
		font-size: 1.15rem;
		padding-bottom: 0.35rem;
	}

	.vfo-controls {
		display: flex;
		gap: 1rem;
		align-items: end;
		margin-left: auto;
		flex-wrap: wrap;
	}

	.toolbar {
		display: flex;
		justify-content: space-between;
		gap: 1rem;
		flex-wrap: wrap;
		margin-bottom: 0.8rem;
	}

	.presets,
	.zoom {
		display: flex;
		gap: 0.4rem;
		flex-wrap: wrap;
	}

	.itu-strip {
		position: relative;
		height: 2.6rem;
		background: var(--panel-2);
		border: 1px solid var(--border);
		border-bottom: 2px solid var(--accent);
		border-radius: 6px 6px 0 0;
		margin-left: var(--label-w);
		overflow: hidden;
	}

	.itu-band {
		position: absolute;
		top: 0;
		height: 100%;
		text-align: center;
		border-left: 1px solid var(--border);
		padding-top: 0.3rem;
		font-size: 0.85rem;
		overflow: hidden;
		white-space: nowrap;
	}

	.itu-band span {
		display: block;
		color: var(--muted);
		font-size: 0.72rem;
		font-family: var(--mono);
	}

	.spectrum {
		position: relative;
		border: 1px solid var(--border);
		border-top: none;
		background: var(--panel-2);
		cursor: crosshair;
		touch-action: none;
		user-select: none;
		overflow: hidden;
	}

	.ticks {
		position: relative;
		height: 1.4rem;
		margin-left: var(--label-w);
		border-bottom: 1px solid var(--border);
	}

	.tick {
		position: absolute;
		top: 0;
		height: 100%;
		border-left: 1px solid #263449;
	}

	.tick span {
		position: absolute;
		left: 3px;
		top: 2px;
		font-size: 0.7rem;
		color: var(--muted);
		font-family: var(--mono);
		white-space: nowrap;
	}

	.tick:not(.major) span {
		opacity: 0.55;
	}

	.lane {
		display: flex;
		align-items: stretch;
		border-bottom: 1px solid #16202f;
	}

	.lane-label {
		width: var(--label-w);
		flex: none;
		padding: 0.55rem 0.7rem;
		font-size: 0.82rem;
		border-right: 1px solid var(--border);
	}

	.lane-track {
		position: relative;
		flex: 1;
		min-height: 3.1rem;
	}

	.coverage-lane .lane-track {
		min-height: 1.9rem;
	}

	.logged-lane .lane-track {
		min-height: 1.7rem;
	}

	.block {
		position: absolute;
		top: 18%;
		height: 64%;
		border: 1px solid;
		border-radius: 3px;
		overflow: hidden;
	}

	.block span {
		display: block;
		padding: 0.15rem 0.35rem;
		font-size: 0.72rem;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		color: var(--text);
	}

	.coverage {
		position: absolute;
		top: 15%;
		height: 70%;
		background: #064e3b88;
		border: 1px solid #34d399;
		border-radius: 3px;
		overflow: hidden;
	}

	.coverage span {
		display: block;
		padding: 0.1rem 0.4rem;
		font-size: 0.72rem;
		color: #a7f3d0;
		white-space: nowrap;
	}

	.marker {
		position: absolute;
		top: 50%;
		width: 9px;
		height: 9px;
		background: #f59e0b;
		transform: translate(-50%, -50%) rotate(45deg);
	}

	.passband {
		position: absolute;
		top: 0;
		bottom: 0;
		background: #22d3ee22;
		pointer-events: none;
	}

	.vfo-line {
		position: absolute;
		top: 0;
		bottom: 0;
		width: 2px;
		background: var(--accent);
		box-shadow: 0 0 8px #22d3ee88;
		pointer-events: none;
		transform: translateX(-1px);
	}

	.legend {
		display: flex;
		gap: 0.5rem;
		align-items: center;
		flex-wrap: wrap;
		margin-top: 0.8rem;
		font-size: 0.85rem;
	}

	.legend .window {
		margin-left: auto;
		font-size: 0.78rem;
	}

	.below {
		display: grid;
		grid-template-columns: 2fr 1fr;
		gap: 1rem;
		align-items: start;
	}

	@media (max-width: 900px) {
		.below {
			grid-template-columns: 1fr;
		}
		.spectrum-panel {
			--label-w: 6.5rem;
		}
	}

	.alloc h3 {
		margin: 0.8rem 0 0.3rem;
		font-size: 1rem;
	}

	.alloc p {
		margin: 0.25rem 0;
	}

	.ok {
		color: #34d399;
	}

	.linklike {
		background: none;
		border: none;
		padding: 0;
		color: var(--accent);
		cursor: pointer;
		font: inherit;
	}

	.linklike:hover {
		text-decoration: underline;
	}

	.nearby,
	.recent ul {
		list-style: none;
		padding: 0;
		margin: 0.4rem 0;
	}

	.nearby li,
	.recent li {
		padding: 0.3rem 0;
		border-bottom: 1px solid #16202f;
		display: flex;
		gap: 0.7rem;
		flex-wrap: wrap;
	}
</style>
