<script lang="ts">
	import { auth, currentUser, isAdmin, isJanus } from '../../lib/auth.svelte';
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import {
		deleteLog,
		fetchLog,
		fetchReceivers,
		type LogEntry
	} from '../../lib/api';
	import { fmtDateTime, fmtFreq } from '../../lib/format';
	import { fmtCoordinate, logPinUrl } from '../../lib/links';
	import LogForm from '../../lib/LogForm.svelte';

	let entries = $state<LogEntry[]>([]);
	let receiverNames = $state<string[]>([]);
	let q = $state('');
	let mode = $state('');
	let error = $state('');
	let showForm = $state(false);
	let editing = $state<LogEntry | null>(null);

	const modes = $derived([...new Set(entries.map((e) => e.mode).filter(Boolean))].sort());

	async function load() {
		try {
			entries = await fetchLog({ q: q || undefined, mode: mode || undefined });
			error = '';
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
	}

	onMount(async () => {
		if (page.url.searchParams.get('new')) showForm = true;
		await load();
		try {
			receiverNames = (await fetchReceivers()).map((r) => r.name);
		} catch {
			/* suggestions only */
		}
	});

	async function remove(entry: LogEntry) {
		if (!confirm(`Delete the ${fmtFreq(entry.freq_hz)} entry for ${entry.station || '(no station)'}?`)) return;
		try {
			await deleteLog(entry.id);
			entries = entries.filter((e) => e.id !== entry.id);
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
	}

	function onSaved(entry: LogEntry) {
		if (editing) {
			entries = entries.map((e) => (e.id === entry.id ? entry : e));
		} else {
			entries = [entry, ...entries];
		}
		editing = null;
		showForm = false;
	}
</script>

{#if auth.loaded && isJanus() && !currentUser()}
	<h1>Login required</h1>
	<p class="muted">Your station logbook is personal — log in with Janus to see and edit your own log.</p>
	<p><a class="btn primary" href="/auth/login">Log in with Janus</a></p>
{:else}

<h1>Station Logbook</h1>
<p class="muted">
	Every signal you've heard and bothered to write down. Export as CSV for spreadsheets or <a href="/glossary#adif">ADIF</a> for
	ham <a href="/glossary#logbook">logbook</a> software. Coordinates export as a
	<a href="/glossary#maidenhead">Maidenhead gridsquare</a> in ADIF.
</p>

<div class="toolbar">
	<input
		type="search"
		placeholder="Search station, notes, receiver…"
		bind:value={q}
		oninput={load}
	/>
	<select bind:value={mode} onchange={load}>
		<option value="">All modes</option>
		{#each modes as m (m)}<option value={m}>{m}</option>{/each}
	</select>
	<span class="spacer"></span>
	<a class="btn" href="/api/log/export.csv">Export CSV</a>
	<a class="btn" href="/api/log/export.adi">Export ADIF</a>
	<button
		class="primary"
		onclick={() => {
			editing = null;
			showForm = !showForm;
		}}>+ Log Signal</button
	>
</div>

{#if error}<p class="error">{error}</p>{/if}

{#if showForm || editing}
	<section class="panel form-panel">
		<h2>{editing ? 'Edit entry' : 'Log a signal'}</h2>
		<LogForm
			entry={editing}
			receivers={receiverNames}
			onsaved={onSaved}
			oncancel={() => {
				showForm = false;
				editing = null;
			}}
		/>
	</section>
{/if}

<section class="panel">
	{#if entries.length === 0}
		<p class="muted">No entries{q || mode ? ' match that filter' : ' yet'}. Hear something, log it.</p>
	{:else}
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>Heard</th>
						<th>Frequency</th>
						<th>Station</th>
						<th>Mode</th>
						<th>RST</th>
						<th>Receiver / Antenna</th>
						<th>Location</th>
						<th>Notes</th>
						<th></th>
					</tr>
				</thead>
				<tbody>
					{#each entries as e (e.id)}
						<tr>
							<td class="nowrap">{fmtDateTime(e.heard_at)}</td>
							<td class="mono nowrap">{fmtFreq(e.freq_hz)}</td>
							<td><strong>{e.station}</strong></td>
							<td>{e.mode}</td>
							<td class="mono">{e.rst}</td>
							<td class="muted">{[e.receiver, e.antenna].filter(Boolean).join(' · ')}</td>
							<td class="nowrap">
								{#if e.latitude !== null && e.longitude !== null}
									<a href={logPinUrl(e.id)} title="Show this pin on the map">
										⌖ {fmtCoordinate(e.latitude, e.longitude)}
									</a>
								{/if}
							</td>
							<td>{e.notes}</td>
							<td class="nowrap actions">
								<button
									onclick={() => {
										editing = e;
										showForm = false;
									}}>Edit</button
								>
								<button class="danger" onclick={() => remove(e)}>Delete</button>
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</section>

{/if}

<style>
	.toolbar {
		display: flex;
		gap: 0.6rem;
		flex-wrap: wrap;
		margin-bottom: 1rem;
		align-items: center;
	}

	.toolbar input[type='search'] {
		min-width: 260px;
	}

	.spacer {
		flex: 1;
	}

	.form-panel {
		margin-bottom: 1rem;
	}

	.table-wrap {
		overflow-x: auto;
	}

	.nowrap {
		white-space: nowrap;
	}

	.actions button {
		padding: 0.25rem 0.6rem;
		font-size: 0.85rem;
	}
</style>
