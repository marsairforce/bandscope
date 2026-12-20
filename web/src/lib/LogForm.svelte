<script lang="ts">
	import { untrack } from 'svelte';
	import { createLog, updateLog, type LogEntry, type LogInput } from './api';
	import { toLocalInput } from './format';

	interface Props {
		/** Existing entry to edit, or null to create. */
		entry?: LogEntry | null;
		/** Prefill for a new entry (from the VFO). */
		prefill?: Partial<LogInput>;
		receivers?: string[];
		/** Override where the entry goes (club logbook); default personal. */
		save?: (input: LogInput, entry: LogEntry | null) => Promise<LogEntry>;
		onsaved: (entry: LogEntry) => void;
		oncancel: () => void;
	}

	let { entry = null, prefill = {}, receivers = [], save, onsaved, oncancel }: Props = $props();

	const MODES = ['SSB', 'USB', 'LSB', 'CW', 'AM', 'FM', 'FT8', 'FT4', 'RTTY', 'PSK31', 'SSTV', 'Packet', 'DMR', 'Other'];

	// Form fields intentionally capture the initial entry/prefill only.
	const initial = untrack(() => ({ entry, prefill }));
	let heardAt = $state(
		toLocalInput(initial.entry?.heard_at ?? initial.prefill.heard_at ?? new Date().toISOString())
	);
	let freqMhz = $state(((initial.entry?.freq_hz ?? initial.prefill.freq_hz ?? 7_074_000) / 1e6).toString());
	let mode = $state(initial.entry?.mode ?? initial.prefill.mode ?? 'SSB');
	let station = $state(initial.entry?.station ?? initial.prefill.station ?? '');
	let rst = $state(initial.entry?.rst ?? initial.prefill.rst ?? '');
	let receiver = $state(initial.entry?.receiver ?? initial.prefill.receiver ?? '');
	let antenna = $state(initial.entry?.antenna ?? initial.prefill.antenna ?? '');
	let notes = $state(initial.entry?.notes ?? initial.prefill.notes ?? '');
	let latitude = $state(
		(initial.entry?.latitude ?? initial.prefill.latitude)?.toString() ?? ''
	);
	let longitude = $state(
		(initial.entry?.longitude ?? initial.prefill.longitude)?.toString() ?? ''
	);
	let error = $state('');
	let saving = $state(false);

	async function submit(event: SubmitEvent) {
		event.preventDefault();
		error = '';
		const mhz = Number.parseFloat(freqMhz);
		if (!Number.isFinite(mhz) || mhz <= 0) {
			error = 'Enter a frequency in MHz, e.g. 7.074';
			return;
		}
		if (!heardAt) {
			error = 'Enter when you heard it.';
			return;
		}
		const latText = latitude.trim();
		const lonText = longitude.trim();
		if ((latText === '') !== (lonText === '')) {
			error = 'Latitude and longitude go together — fill in both or neither.';
			return;
		}
		const lat = latText === '' ? null : Number.parseFloat(latText);
		const lon = lonText === '' ? null : Number.parseFloat(lonText);
		if (
			(lat !== null && (!Number.isFinite(lat) || lat < -90 || lat > 90)) ||
			(lon !== null && (!Number.isFinite(lon) || lon < -180 || lon > 180))
		) {
			error = 'Latitude must be -90..90 and longitude -180..180 (decimal degrees).';
			return;
		}
		const input: LogInput = {
			heard_at: new Date(heardAt).toISOString(),
			freq_hz: Math.round(mhz * 1e6),
			mode: mode.trim(),
			station: station.trim(),
			rst: rst.trim(),
			receiver: receiver.trim(),
			antenna: antenna.trim(),
			notes: notes.trim(),
			latitude: lat,
			longitude: lon
		};
		saving = true;
		try {
			const saved = save
				? await save(input, entry)
				: entry
					? await updateLog(entry.id, input)
					: await createLog(input);
			onsaved(saved);
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		} finally {
			saving = false;
		}
	}
</script>

<form onsubmit={submit}>
	<div class="grid">
		<div>
			<label for="lf-when">Heard at (local time)</label>
			<input id="lf-when" type="datetime-local" bind:value={heardAt} required />
		</div>
		<div>
			<label for="lf-freq">Frequency (MHz)</label>
			<input id="lf-freq" inputmode="decimal" bind:value={freqMhz} required />
		</div>
		<div>
			<label for="lf-mode">Mode</label>
			<input id="lf-mode" list="lf-modes" bind:value={mode} />
			<datalist id="lf-modes">
				{#each MODES as m (m)}<option value={m}></option>{/each}
			</datalist>
		</div>
		<div>
			<label for="lf-station">Callsign / station</label>
			<input id="lf-station" bind:value={station} placeholder="VE3ABC, WWV, CHU…" />
		</div>
		<div>
			<label for="lf-rst">RST / signal report</label>
			<input id="lf-rst" bind:value={rst} placeholder="599, -12, S9…" />
		</div>
		<div>
			<label for="lf-rx">Receiver</label>
			<input id="lf-rx" list="lf-receivers" bind:value={receiver} />
			<datalist id="lf-receivers">
				{#each receivers as r (r)}<option value={r}></option>{/each}
			</datalist>
		</div>
		<div>
			<label for="lf-ant">Antenna</label>
			<input id="lf-ant" bind:value={antenna} placeholder="long wire, dipole, whip…" />
		</div>
		<div>
			<label for="lf-lat">Latitude (optional)</label>
			<input id="lf-lat" inputmode="decimal" bind:value={latitude} placeholder="45.295" />
		</div>
		<div>
			<label for="lf-lon">Longitude (optional)</label>
			<input id="lf-lon" inputmode="decimal" bind:value={longitude} placeholder="-75.758" />
		</div>
		<div class="wide">
			<label for="lf-notes">Notes</label>
			<textarea id="lf-notes" rows="3" bind:value={notes}></textarea>
		</div>
	</div>
	{#if error}<p class="error">{error}</p>{/if}
	<div class="actions">
		<button type="button" onclick={oncancel}>Cancel</button>
		<button type="submit" class="primary" disabled={saving}>
			{saving ? 'Saving…' : entry ? 'Save changes' : 'Log it'}
		</button>
	</div>
</form>

<style>
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
		gap: 0.9rem;
	}

	.wide {
		grid-column: 1 / -1;
	}

	input,
	textarea {
		width: 100%;
	}

	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 0.6rem;
		margin-top: 1rem;
	}
</style>
