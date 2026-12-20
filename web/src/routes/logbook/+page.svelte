<svelte:head><title>Station Logbook · Bandscope</title></svelte:head>

<script lang="ts">
	import { auth, canUsePersonal, currentUser, ensureAuth, isJanus, isNoAccess } from '../../lib/auth.svelte';
	import NoAccess from '../../lib/NoAccess.svelte';
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import {
		createClubLog,
		deleteClubLog,
		deleteLog,
		fetchClub,
		fetchClubLog,
		fetchClubs,
		fetchLog,
		fetchReceivers,
		fetchSharedLog,
		updateClubLog,
		type ClubSummary,
		type LogEntry,
		type LogInput
	} from '../../lib/api';
	import { fmtDateTime, fmtFreq } from '../../lib/format';
	import { fmtCoordinate, logPinUrl } from '../../lib/links';
	import LogForm from '../../lib/LogForm.svelte';

	// Scope: 'personal', 'club:<slug>', or 'shared:<slug>:<sub>'.
	// Deep-linkable via ?scope= (club pages link straight here).
	let scope = $state('personal');
	let myClubs = $state<ClubSummary[]>([]);
	let sharedOptions = $state<{ value: string; label: string }[]>([]);

	let entries = $state<LogEntry[]>([]);
	let receiverNames = $state<string[]>([]);
	let q = $state('');
	let mode = $state('');
	let error = $state('');
	let showForm = $state(false);
	let editing = $state<LogEntry | null>(null);

	const modes = $derived([...new Set(entries.map((e) => e.mode).filter(Boolean))].sort());
	const isPersonal = $derived(scope === 'personal');
	const isClub = $derived(scope.startsWith('club:'));
	const isShared = $derived(scope.startsWith('shared:'));
	const clubSlug = $derived(
		isClub ? scope.slice('club:'.length) : isShared ? scope.split(':')[1] : ''
	);
	const scopeClub = $derived(myClubs.find((c) => c.slug === clubSlug));
	const heading = $derived(
		isPersonal
			? 'Station Logbook'
			: isClub
				? `${scopeClub?.name ?? clubSlug} — club logbook`
				: (sharedOptions.find((o) => o.value === scope)?.label ?? 'Shared logbook')
	);

	function filterEntries(rows: LogEntry[]): LogEntry[] {
		const needle = q.trim().toLowerCase();
		return rows.filter(
			(e) =>
				(!needle ||
					e.station.toLowerCase().includes(needle) ||
					e.notes.toLowerCase().includes(needle) ||
					e.receiver.toLowerCase().includes(needle) ||
					e.antenna.toLowerCase().includes(needle) ||
					e.mode.toLowerCase().includes(needle)) &&
				(!mode || e.mode.toLowerCase() === mode.toLowerCase())
		);
	}

	async function load() {
		try {
			if (isPersonal) {
				entries = await fetchLog({ q: q || undefined, mode: mode || undefined });
			} else if (isClub) {
				entries = filterEntries(await fetchClubLog(clubSlug));
			} else {
				const [, slug, sub] = scope.split(':');
				entries = filterEntries(await fetchSharedLog(slug, sub));
			}
			error = '';
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
	}

	async function loadScopes() {
		if (!isJanus() || !currentUser()) return;
		try {
			const clubs = await fetchClubs();
			myClubs = clubs.filter((c) => c.my_role && c.my_status === 'active');
			const shared: { value: string; label: string }[] = [];
			for (const club of myClubs) {
				const detail = await fetchClub(club.slug).catch(() => null);
				for (const m of detail?.shared_logbooks ?? []) {
					if (m.user_sub === currentUser()?.sub) continue;
					shared.push({
						value: `shared:${club.slug}:${m.user_sub}`,
						label: `Shared: ${m.display_name || m.username} (${club.name})`
					});
				}
			}
			sharedOptions = shared;
		} catch {
			/* scope switcher is additive; personal log still works */
		}
	}

	onMount(async () => {
		await ensureAuth();
		if (!canUsePersonal()) return; // login wall renders instead
		if (page.url.searchParams.get('new')) showForm = true;
		const requested = page.url.searchParams.get('scope');
		if (requested && requested !== 'personal') scope = requested;
		await loadScopes();
		await load();
		try {
			receiverNames = (await fetchReceivers()).map((r) => r.name);
		} catch {
			/* suggestions only */
		}
	});

	async function changeScope(event: Event) {
		scope = (event.currentTarget as HTMLSelectElement).value;
		editing = null;
		showForm = false;
		await load();
	}

	function canModify(entry: LogEntry): boolean {
		if (isPersonal) return true;
		if (!isClub) return false;
		return entry.author_sub === currentUser()?.sub || scopeClub?.my_role === 'owner';
	}

	async function saveEntry(input: LogInput, entry: LogEntry | null): Promise<LogEntry> {
		if (isClub) {
			return entry
				? updateClubLog(clubSlug, entry.id, input)
				: createClubLog(clubSlug, input);
		}
		// Personal path is LogForm's default; this is only wired for clubs.
		throw new Error('not a club scope');
	}

	async function remove(entry: LogEntry) {
		if (!confirm(`Delete the ${fmtFreq(entry.freq_hz)} entry for ${entry.station || '(no station)'}?`)) return;
		try {
			if (isClub) await deleteClubLog(clubSlug, entry.id);
			else await deleteLog(entry.id);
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

{#if isNoAccess()}
	<NoAccess feature="your station logbook (and club or shared logbooks)" />
{:else if auth.loaded && isJanus() && !currentUser()}
	<h1>Login required</h1>
	<p class="muted">Your station logbook is personal — log in with Janus to see and edit your own log.</p>
	<p><a class="btn primary" href="/auth/login">Log in with Janus</a></p>
{:else}

<h1>{heading}</h1>
{#if isPersonal}
	<p class="muted">
		Every signal you've heard and bothered to write down. Export as CSV for spreadsheets or <a href="/glossary#adif">ADIF</a> for
		ham <a href="/glossary#logbook">logbook</a> software. Coordinates export as a
		<a href="/glossary#maidenhead">Maidenhead gridsquare</a> in ADIF.
		{#if isJanus()}Club logbooks and members' shared logs live in the scope switcher below.{/if}
	</p>
{:else if isClub}
	<p class="muted">
		Shared by active members of <a href="/clubs/{clubSlug}">{scopeClub?.name ?? clubSlug}</a>.
		You can edit your own entries; the club owner can edit any.
	</p>
{:else}
	<p class="muted">A club member's personal logbook, shared read-only with the club.</p>
{/if}

<div class="toolbar">
	{#if myClubs.length > 0 || sharedOptions.length > 0}
		<select value={scope} onchange={changeScope} aria-label="Logbook scope">
			<option value="personal">Personal</option>
			{#each myClubs as club (club.slug)}
				<option value="club:{club.slug}">Club: {club.name}</option>
			{/each}
			{#each sharedOptions as option (option.value)}
				<option value={option.value}>{option.label}</option>
			{/each}
		</select>
	{/if}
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
	{#if isPersonal}
		<a class="btn" href="/api/log/export.csv">Export CSV</a>
		<a class="btn" href="/api/log/export.adi">Export ADIF</a>
	{/if}
	{#if !isShared}
		<button
			class="primary"
			onclick={() => {
				editing = null;
				showForm = !showForm;
			}}>+ Log Signal</button
		>
	{/if}
</div>

{#if error}<p class="error">{error}</p>{/if}

{#if showForm || editing}
	<section class="panel form-panel">
		<h2>{editing ? 'Edit entry' : 'Log a signal'}</h2>
		<LogForm
			entry={editing}
			receivers={receiverNames}
			save={isClub ? saveEntry : undefined}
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
						{#if !isPersonal}<th>Logged by</th>{/if}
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
							{#if !isPersonal}
								<td class="muted">{e.author_display_name || e.author_username || ''}</td>
							{/if}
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
								{#if canModify(e)}
									<button
										onclick={() => {
											editing = e;
											showForm = false;
										}}>Edit</button
									>
									<button class="danger" onclick={() => remove(e)}>Delete</button>
								{/if}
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
