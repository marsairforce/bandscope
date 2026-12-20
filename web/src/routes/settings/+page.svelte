<script lang="ts">
	import { auth, currentUser, ensureAuth, isAdmin, isJanus } from '../../lib/auth.svelte';
	import { onMount } from 'svelte';
	import {
		GLOSSARY_CATEGORIES,
		NOTABLE_CATEGORIES,
		REFERENCE_CATEGORIES,
		clearHome,
		createCode,
		createGlossary,
		createReference,
		createNotable,
		createRepeater,
		deleteCode,
		deleteGlossary,
		deleteReference,
		deleteNotable,
		deleteRepeater,
		fetchCodes,
		fetchCollections,
		fetchGlossary,
		fetchHome,
		fetchNotable,
		fetchReferences,
		fetchRepeaters,
		glossaryCategoryLabel,
		notableCategoryLabel,
		restoreCode,
		restoreGlossary,
		restoreReference,
		restoreNotable,
		restoreRepeater,
		setHome,
		backendMigrate,
		backendTest,
		fetchBackendStatus,
		settingsExport,
		settingsReload,
		settingsReset,
		updateCode,
		updateGlossary,
		updateReference,
		updateNotable,
		updateRepeater,
		type CodeEntry,
		type CodeInput,
		type CodeKind,
		type CollectionDiff,
		type BackendMigrationResult,
		type BackendStatus,
		type CollectionStatus,
		type GlossaryCategory,
		type GlossaryInput,
		type ExternalReference,
		type GlossaryTerm,
		type HomeLocation,
		type NotableCategory,
		type NotableFrequency,
		type NotableInput,
		type Repeater,
		type ReferenceCategory,
		type ReferenceInput,
		type RepeaterInput
	} from '../../lib/api';

	let collections = $state<CollectionStatus[]>([]);
	let notable = $state<NotableFrequency[]>([]);
	let repeaters = $state<Repeater[]>([]);
	let glossary = $state<GlossaryTerm[]>([]);
	let codes = $state<CodeEntry[]>([]);
	let codeKindFilter = $state('all');
	let codeSearch = $state('');
	let editingCode = $state<string | null>(null);
	let codeForm = $state<CodeInput>(blankCodeForm());
	let references = $state<ExternalReference[]>([]);
	let editingReference = $state<string | null>(null);
	let referenceForm = $state<ReferenceInput>(blankReferenceForm());
	let editingTerm = $state<string | null>(null);
	let termForm = $state<GlossaryInput>(blankTermForm());
	let home = $state<HomeLocation | null>(null);
	let homeForm = $state({ label: '', latitude: null as number | null, longitude: null as number | null, grid: '' });
	let editingRepeater = $state<string | null>(null);
	let repeaterForm = $state<RepeaterInput>(blankRepeaterForm());
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	let editing = $state<string | null>(null); // slug, or 'new'
	let form = $state<NotableInput>(blankForm());

	let preview = $state<{ collection: string; diff: CollectionDiff } | null>(null);

	function blankForm(): NotableInput {
		return {
			slug: '',
			name: '',
			freq_hz: 0,
			mode: '',
			category: 'utility' as NotableCategory,
			location: '',
			description: '',
			schedule: '',
			latitude: null,
			longitude: null,
			retired_as_of: null
		};
	}

	function blankRepeaterForm(): RepeaterInput {
		return {
			slug: '',
			callsign: '',
			output_freq_hz: 0,
			offset_hz: 0,
			tone_hz: null,
			mode: 'FM',
			city: '',
			province_state: '',
			country: '',
			latitude: null,
			longitude: null,
			sponsor: '',
			notes: '',
			retired_as_of: null
		};
	}

	function blankCodeForm(): CodeInput {
		return { slug: '', kind: 'qcode' as CodeKind, code: '', meaning: '', detail: '', sort_order: 900 };
	}

	function blankReferenceForm(): ReferenceInput {
		return {
			slug: '',
			title: '',
			publisher: '',
			url: '',
			authority: '',
			last_checked: new Date().toISOString().slice(0, 10),
			category: 'software' as ReferenceCategory
		};
	}

	function blankTermForm(): GlossaryInput {
		return { slug: '', term: '', category: 'radio-basics' as GlossaryCategory, definition: '', see_also: '' };
	}

	async function refresh() {
		[collections, notable, repeaters, glossary, codes, references, home] = await Promise.all([
			fetchCollections(),
			fetchNotable(true),
			fetchRepeaters(true),
			fetchGlossary(true),
			fetchCodes(true),
			fetchReferences(true),
			fetchHome()
		]);
		if (home) {
			homeForm = { label: home.label, latitude: home.latitude, longitude: home.longitude, grid: home.grid };
		}
	}

	async function saveHome() {
		await run(async () => {
			const saved = await setHome({
				label: homeForm.label,
				latitude: homeForm.latitude,
				longitude: homeForm.longitude,
				grid: homeForm.grid.trim() ? homeForm.grid.trim() : null
			});
			return `Home set to ${saved.label || saved.grid} (${saved.latitude.toFixed(4)}, ${saved.longitude.toFixed(4)}, grid ${saved.grid}). Stored only in the local database.`;
		});
	}

	function startEditRepeater(r: Repeater) {
		editingRepeater = r.slug;
		repeaterForm = {
			slug: r.slug,
			callsign: r.callsign,
			output_freq_hz: r.output_freq_hz,
			offset_hz: r.offset_hz,
			tone_hz: r.tone_hz,
			mode: r.mode,
			city: r.city,
			province_state: r.province_state,
			country: r.country,
			latitude: r.latitude,
			longitude: r.longitude,
			sponsor: r.sponsor,
			notes: r.notes,
			retired_as_of: r.retired_as_of
		};
	}

	async function saveRepeater() {
		if (!repeaterForm.retired_as_of) repeaterForm.retired_as_of = null;
		await run(async () => {
			if (editingRepeater === 'new') {
				const created = await createRepeater(repeaterForm);
				editingRepeater = null;
				return `Added repeater ${created.callsign}. Export the overlay to persist it to a file.`;
			}
			const updated = await updateRepeater(editingRepeater!, repeaterForm);
			editingRepeater = null;
			return `Saved repeater ${updated.callsign}.`;
		});
	}

	function startEditTerm(t: GlossaryTerm) {
		editingTerm = t.slug;
		termForm = {
			slug: t.slug,
			term: t.term,
			category: t.category,
			definition: t.definition,
			see_also: t.see_also
		};
	}

	async function saveTerm() {
		await run(async () => {
			if (editingTerm === 'new') {
				const created = await createGlossary(termForm);
				editingTerm = null;
				return `Added glossary term "${created.term}" to the user layer. Export the overlay to persist it to a file.`;
			}
			const updated = await updateGlossary(editingTerm!, termForm);
			editingTerm = null;
			return `Saved "${updated.term}" (copy-on-write: seed row untouched, your wording is in the user layer).`;
		});
	}

	async function removeTerm(t: GlossaryTerm) {
		const msg =
			t.source === 'seed'
				? `Delete "${t.term}"? It will be tombstoned in the user layer; the seed row stays in the seed file and can be restored.`
				: `Delete "${t.term}"?`;
		if (!confirm(msg)) return;
		await run(async () => {
			await deleteGlossary(t.slug);
			return `Deleted ${t.term}.`;
		});
	}

	function startEditCode(c: CodeEntry) {
		editingCode = c.slug;
		codeForm = { slug: c.slug, kind: c.kind, code: c.code, meaning: c.meaning, detail: c.detail, sort_order: c.sort_order };
	}

	async function saveCode() {
		await run(async () => {
			if (editingCode === 'new') {
				const created = await createCode(codeForm);
				editingCode = null;
				return `Added code ${created.code} to the user layer. Export the overlay to persist it to a file.`;
			}
			const updated = await updateCode(editingCode!, codeForm);
			editingCode = null;
			return `Saved ${updated.code} (copy-on-write: seed row untouched).`;
		});
	}

	async function removeCode(c: CodeEntry) {
		if (!confirm(`Delete code ${c.code} (${c.kind})? Seed rows are tombstoned and can be restored.`)) return;
		await run(async () => {
			await deleteCode(c.slug);
			return `Deleted ${c.code}.`;
		});
	}

	const visibleCodes = $derived(
		codes.filter((c) => {
			if (codeKindFilter !== 'all' && c.kind !== codeKindFilter) return false;
			const needle = codeSearch.trim().toLowerCase();
			if (!needle) return true;
			return [c.code, c.meaning, c.detail].join(' ').toLowerCase().includes(needle);
		})
	);

	function startEditReference(r: ExternalReference) {
		editingReference = r.slug;
		referenceForm = {
			slug: r.slug,
			title: r.title,
			publisher: r.publisher,
			url: r.url,
			authority: r.authority,
			last_checked: r.last_checked,
			category: r.category
		};
	}

	async function saveReference() {
		await run(async () => {
			if (editingReference === 'new') {
				const created = await createReference(referenceForm);
				editingReference = null;
				return `Added link "${created.title}" to the user layer. Export the overlay to persist it to a file.`;
			}
			const updated = await updateReference(editingReference!, referenceForm);
			editingReference = null;
			return `Saved "${updated.title}" (copy-on-write: seed row untouched).`;
		});
	}

	async function removeReference(r: ExternalReference) {
		if (!confirm(`Delete link "${r.title}"? Seed rows are tombstoned and can be restored.`)) return;
		await run(async () => {
			await deleteReference(r.slug);
			return `Deleted ${r.title}.`;
		});
	}

	// Side-panel sections, Janus profile style: hash deep-links,
	// roving-tabindex keyboard nav, one panel visible at a time.
	const sections = [
		{ id: 'home', label: 'Home location' },
		{ id: 'collections', label: 'Collections' },
		{ id: 'notable', label: 'Notable frequencies' },
		{ id: 'glossary', label: 'Glossary' },
		{ id: 'repeaters', label: 'Repeaters' },
		{ id: 'codes', label: 'Codes' },
		{ id: 'links', label: 'External links' },
		{ id: 'database', label: 'Database backend' }
	] as const;
	type SectionId = (typeof sections)[number]['id'];
	let activeSection = $state<SectionId>('collections');

	function sectionFromHash(): SectionId {
		const h = location.hash.replace('#', '');
		return sections.some((x) => x.id === h) ? (h as SectionId) : 'collections';
	}
	function selectSection(id: SectionId, focus = false) {
		activeSection = id;
		history.replaceState(null, '', `#${id}`);
		if (focus) document.getElementById(`settings-tab-${id}`)?.focus();
	}
	function onSectionKeydown(e: KeyboardEvent, index: number) {
		let next: number | null = null;
		if (e.key === 'ArrowDown' || e.key === 'ArrowRight') next = (index + 1) % sections.length;
		else if (e.key === 'ArrowUp' || e.key === 'ArrowLeft')
			next = (index - 1 + sections.length) % sections.length;
		else if (e.key === 'Home') next = 0;
		else if (e.key === 'End') next = sections.length - 1;
		if (next !== null) {
			e.preventDefault();
			selectSection(sections[next].id, true);
		}
	}

	onMount(async () => {
		activeSection = sectionFromHash();
		addEventListener('hashchange', () => (activeSection = sectionFromHash()));
		// Settings data is admin-only: anonymous and non-admin
		// visitors get the login wall, not a pile of 401s.
		await ensureAuth();
		if (!isAdmin()) return;
		try {
			await refresh();
			await refreshBackendStatus();
		} catch (e) {
			error = String(e);
		}
	});

	async function run(action: () => Promise<string>) {
		busy = true;
		error = '';
		notice = '';
		try {
			notice = await action();
			await refresh();
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		} finally {
			busy = false;
		}
	}

	function fmtWhen(unix: number | null): string {
		return unix ? new Date(unix * 1000).toLocaleString() : 'never';
	}

	function startEdit(n: NotableFrequency) {
		editing = n.slug;
		form = {
			slug: n.slug,
			name: n.name,
			freq_hz: n.freq_hz,
			mode: n.mode,
			category: n.category,
			location: n.location,
			description: n.description,
			schedule: n.schedule,
			latitude: n.latitude,
			longitude: n.longitude,
			retired_as_of: n.retired_as_of
		};
	}

	async function save() {
		if (!form.retired_as_of) form.retired_as_of = null;
		await run(async () => {
			if (editing === 'new') {
				const created = await createNotable(form);
				editing = null;
				return `Added ${created.name} to the user layer. Export the overlay to persist it to a file.`;
			}
			const updated = await updateNotable(editing!, form);
			editing = null;
			return `Saved ${updated.name} (copy-on-write: seed row untouched, your version is in the user layer).`;
		});
	}

	async function remove(n: NotableFrequency) {
		const msg =
			n.source === 'seed'
				? `Delete "${n.name}"? It will be tombstoned in the user layer; the seed row stays in the seed file and can be restored.`
				: `Delete "${n.name}"?`;
		if (!confirm(msg)) return;
		await run(async () => {
			await deleteNotable(n.slug);
			return `Deleted ${n.name}.`;
		});
	}

	async function reloadPreview(collection: string) {
		await run(async () => {
			const r = await settingsReload(collection, true);
			preview = { collection, diff: r.results[0].diff };
			return '';
		});
	}

	async function reloadApply(collection: string) {
		await run(async () => {
			const r = await settingsReload(collection, false);
			const d = r.results[0].diff;
			preview = null;
			return `Reloaded ${collection}: ${d.added.length} added, ${d.updated.length} updated, ${d.removed.length} removed.`;
		});
	}

	async function reset(collection: string) {
		if (
			!confirm(
				`Reset ${collection} to the seed file? This discards user-layer edits in the database (overlay file is ignored, not deleted).`
			)
		)
			return;
		await run(async () => {
			const r = await settingsReset(collection);
			return `Reset ${collection} to seed (${r.results[0].rows} rows).`;
		});
	}

	// ---- backend migration wizard ----
	// Move Bandscope's data to a different database (typically
	// SQLite -> your own PostgreSQL). The wizard tests and
	// migrates, then shows the DATABASE_URL to put in the
	// environment; Bandscope never writes .env itself (in
	// Kubernetes that value is a Helm secret). Sessions do not
	// migrate: everyone logs in again on the new backend.
	let backendStatus = $state<BackendStatus | null>(null);
	let backendBusy = $state('');
	let backendError = $state('');
	let backendTestResult = $state('');
	let backendResult = $state<BackendMigrationResult | null>(null);
	let backendReveal = $state(false);
	let backendCopied = $state(false);
	let backendForm = $state({
		kind: 'postgres' as 'postgres' | 'sqlite',
		host: 'host.docker.internal',
		port: 5432,
		database: 'app_dev',
		// Dedicated schema inside the database, for shared-database
		// deployments (e.g. database app_dev, schema bandscope).
		// Bandscope only ever inspects/wipes inside this schema.
		// Blank = public.
		schema: 'bandscope',
		username: 'bandscope',
		password: '',
		sqlite_path: '/app/db/bandscope.db'
	});
	let backendWipe = $state(false);
	let backendConfirm = $state('');

	async function refreshBackendStatus() {
		try {
			backendStatus = await fetchBackendStatus();
		} catch {
			backendStatus = null;
		}
	}

	async function backendTestConnect() {
		backendError = '';
		backendTestResult = '';
		backendResult = null;
		backendBusy = 'test';
		try {
			const r = await backendTest({ ...backendForm, port: Number(backendForm.port) });
			backendTestResult = `Connection OK: ${r.target}`;
		} catch (e) {
			backendError = e instanceof Error ? e.message : String(e);
		} finally {
			backendBusy = '';
		}
	}

	async function backendRunMigrate() {
		backendError = '';
		backendTestResult = '';
		backendResult = null;
		backendReveal = false;
		backendCopied = false;
		backendBusy = 'migrate';
		try {
			backendResult = await backendMigrate(
				{ ...backendForm, port: Number(backendForm.port) },
				backendWipe,
				backendConfirm
			);
			// Target credentials have done their job; don't keep
			// them sitting in the form.
			backendForm.password = '';
			backendConfirm = '';
			await refreshBackendStatus();
		} catch (e) {
			backendError = e instanceof Error ? e.message : String(e);
		} finally {
			backendBusy = '';
		}
	}

	async function backendCopyEnv() {
		if (!backendResult) return;
		await navigator.clipboard.writeText(backendResult.env_assignment);
		backendCopied = true;
	}

	async function exportMode(collection: string, mode: 'overlay' | 'seed') {
		await run(async () => {
			const r = await settingsExport(collection, mode);
			const res = r.results[0];
			return res.skipped
				? `${collection} is user-layer only and is never written to the seed file; export the overlay instead.`
				: `Wrote ${res.rows_written} rows to ${res.path}.`;
		});
	}
</script>

{#if !auth.loaded}
	<h1>Settings</h1>
	<p class="muted">Loading…</p>
{:else if isJanus() && !isAdmin()}
	<h1>{currentUser() ? 'Admin role required' : 'Login required'}</h1>
	<p class="muted">
		Settings are admin-only.
		{currentUser()
			? 'Your account does not hold the Bandscope admin role.'
			: 'Log in with an account holding the Bandscope admin role.'}
	</p>
	{#if !currentUser()}
		<p><a class="btn primary" href="/auth/login">Log in with Janus</a></p>
	{/if}
{:else}

<h1>Settings — data collections</h1>
<p class="muted">
	The database is the working store. Seed CSVs live in git; your edits live in the user layer and
	are written to gitignored <span class="mono">*-user.csv</span> overlay files only when you export.
	Nothing reloads on startup after the first run — reload and export are deliberate actions here.
</p>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="notice">{notice}</p>{/if}

<div class="settings-layout">
	<div class="settings-nav" role="tablist" aria-label="Settings sections" aria-orientation="vertical">
		{#each sections as sec, i (sec.id)}
			<button
				id="settings-tab-{sec.id}"
				role="tab"
				aria-selected={activeSection === sec.id}
				aria-controls="settings-panel-{sec.id}"
				tabindex={activeSection === sec.id ? 0 : -1}
				class:active={activeSection === sec.id}
				onclick={() => selectSection(sec.id)}
				onkeydown={(e) => onSectionKeydown(e, i)}
			>
				{sec.label}
			</button>
		{/each}
	</div>
	<div class="settings-content">

<div class="panel" id="settings-panel-home" role="tabpanel" aria-labelledby="settings-tab-home" hidden={activeSection !== 'home'}>
	<h2>Home location</h2>
	<p class="muted small">
		Where "local" is: distance, bearing, nearest-first sorting and the radius filter on the
		Repeaters page compute from here. Stored only in the local database — never in seed or
		overlay files. Give latitude/longitude, or a <a href="/glossary#maidenhead">Maidenhead grid</a> (its centre is used).
	</p>
	<form
		class="edit-form"
		onsubmit={(e) => {
			e.preventDefault();
			saveHome();
		}}
	>
		<label>Label <input bind:value={homeForm.label} placeholder="Home" /></label>
		<label>
			Latitude
			<input type="number" step="any" min="-90" max="90" bind:value={homeForm.latitude} placeholder="45.4215" />
		</label>
		<label>
			Longitude
			<input type="number" step="any" min="-180" max="180" bind:value={homeForm.longitude} placeholder="-75.6972" />
		</label>
		<label><a href="/glossary#maidenhead">Maidenhead grid</a> <input bind:value={homeForm.grid} placeholder="FN25ch" /></label>
		<div class="wide">
			<button class="primary" disabled={busy} type="submit">Save home</button>
			{#if home}
				<button
					disabled={busy}
					type="button"
					onclick={() =>
						run(async () => {
							await clearHome();
							homeForm = { label: '', latitude: null, longitude: null, grid: '' };
							return 'Home location cleared.';
						})}>Clear</button
				>
				<span class="muted small">Current: {home.label || home.grid} — {home.latitude.toFixed(4)}, {home.longitude.toFixed(4)} ({home.grid})</span>
			{/if}
		</div>
	</form>
</div>

<div class="panel" id="settings-panel-collections" role="tabpanel" aria-labelledby="settings-tab-collections" hidden={activeSection !== 'collections'}>
	<h2>Collections</h2>
	<table>
		<thead>
			<tr>
				<th>Collection</th><th>Rows</th><th>User</th><th>Tombstoned</th><th>State</th>
				<th>Last export</th><th>Last reload</th><th>Actions</th>
			</tr>
		</thead>
		<tbody>
			{#each collections as c (c.name)}
				<tr>
					<td>
						<strong>{c.name}</strong><br />
						<span class="muted mono small">{c.file} + {c.overlay_file}</span>
					</td>
					<td>{c.rows}</td>
					<td>{c.user_rows}</td>
					<td>{c.tombstoned}</td>
					<td>
						{#if c.dirty}
							<span class="badge dirty">{c.differing_rows} row(s) differ from files</span>
						{:else}
							<span class="badge clean">in sync</span>
						{/if}
					</td>
					<td class="small">{fmtWhen(c.last_export_unix)}</td>
					<td class="small">{fmtWhen(c.last_reload_unix)}</td>
					<td class="actions">
						<button disabled={busy} onclick={() => reloadPreview(c.name)}>Reload…</button>
						<button disabled={busy} onclick={() => exportMode(c.name, 'overlay')}>
							Export overlay
						</button>
						<button disabled={busy} onclick={() => exportMode(c.name, 'seed')}>
							Export to seed
						</button>
						<button class="danger" disabled={busy} onclick={() => reset(c.name)}>Reset</button>
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
	<p class="muted small">
		<strong>Reload</strong> merges seed + overlay files into the database (preview first).
		<strong>Export overlay</strong> writes your layer to the gitignored user file.
		<strong>Export to seed</strong> writes the current visible rows into the seed file itself — for
		preparing a contribution. <strong>Reset</strong> is destructive: seed file only, overlay ignored.
		To flatten an overlay into the seed file from the CLI: <span class="mono">bandscope apply-overlay</span>.
	</p>
</div>

{#if preview}
	<section class="panel preview" hidden={activeSection !== 'collections'}>
		<h2>Reload preview — {preview.collection}</h2>
		<p>
			{preview.diff.added.length} added, {preview.diff.updated.length} updated,
			{preview.diff.removed.length} removed, {preview.diff.unchanged} unchanged.
		</p>
		{#if preview.diff.added.length}<p class="mono small">+ {preview.diff.added.join(', ')}</p>{/if}
		{#if preview.diff.updated.length}<p class="mono small">~ {preview.diff.updated.join(', ')}</p>{/if}
		{#if preview.diff.removed.length}<p class="mono small">− {preview.diff.removed.join(', ')}</p>{/if}
		<button class="primary" disabled={busy} onclick={() => reloadApply(preview!.collection)}>
			Apply reload
		</button>
		<button disabled={busy} onclick={() => (preview = null)}>Cancel</button>
	</section>
{/if}

<div class="panel" id="settings-panel-notable" role="tabpanel" aria-labelledby="settings-tab-notable" hidden={activeSection !== 'notable'}>
	<div class="head">
		<h2>Notable frequencies</h2>
		<button
			class="primary"
			disabled={busy}
			onclick={() => {
				editing = 'new';
				form = blankForm();
			}}>Add station</button
		>
	</div>

	{#if editing}
		<form
			class="edit-form"
			onsubmit={(e) => {
				e.preventDefault();
				save();
			}}
		>
			<label>Name <input bind:value={form.name} required /></label>
			<label>
				Slug
				<input bind:value={form.slug} disabled={editing !== 'new'} placeholder="auto from name" />
			</label>
			<label>Frequency (Hz) <input type="number" step="any" bind:value={form.freq_hz} required /></label>
			<label>Mode <input bind:value={form.mode} placeholder="CW, USB, FT8…" /></label>
			<label>
				Category
				<select bind:value={form.category}>
					{#each NOTABLE_CATEGORIES as c (c.id)}<option value={c.id}>{c.label}</option>{/each}
				</select>
			</label>
			<label>Location <input bind:value={form.location} /></label>
			<label class="wide">Description <textarea bind:value={form.description} rows="2"></textarea></label>
			<label class="wide">Schedule <input bind:value={form.schedule} /></label>
			<label>
				Latitude (optional)
				<input type="number" step="any" min="-90" max="90" bind:value={form.latitude} placeholder="45.295" />
			</label>
			<label>
				Longitude (optional)
				<input type="number" step="any" min="-180" max="180" bind:value={form.longitude} placeholder="-75.758" />
			</label>
			<label>
				Retired as of (optional)
				<input type="date" bind:value={form.retired_as_of} />
			</label>
			<div class="wide">
				<button class="primary" disabled={busy} type="submit">Save</button>
				<button disabled={busy} type="button" onclick={() => (editing = null)}>Cancel</button>
			</div>
		</form>
	{/if}

	<table>
		<thead>
			<tr><th>Frequency</th><th>Name</th><th>Mode</th><th>Category</th><th>Origin</th><th></th></tr>
		</thead>
		<tbody>
			{#each notable as n (n.slug)}
				<tr class:tombstoned={n.deleted !== 0}>
					<td class="mono">{n.freq_hz.toLocaleString()} Hz</td>
					<td>{n.name}<br /><span class="muted small">{n.location}</span></td>
					<td>{n.mode}</td>
					<td>{notableCategoryLabel(n.category)}</td>
					<td>
						{#if n.deleted !== 0}
							<span class="badge tomb">tombstoned</span>
						{:else}
							<span class="badge {n.source}">{n.source}</span>
						{/if}
					</td>
					<td class="actions">
						{#if n.deleted !== 0}
							<button
								disabled={busy}
								onclick={() =>
									run(async () => {
										await restoreNotable(n.slug);
										return `Restored ${n.name}.`;
									})}>Restore</button
							>
						{:else}
							<button disabled={busy} onclick={() => startEdit(n)}>Edit</button>
							<button class="danger" disabled={busy} onclick={() => remove(n)}>Delete</button>
						{/if}
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
</div>

<div class="panel" id="settings-panel-glossary" role="tabpanel" aria-labelledby="settings-tab-glossary" hidden={activeSection !== 'glossary'}>
	<div class="head">
		<h2>Glossary</h2>
		<button
			class="primary"
			disabled={busy}
			onclick={() => {
				editingTerm = 'new';
				termForm = blankTermForm();
			}}>Add term</button
		>
	</div>
	<p class="muted small">
		Plain-language definitions for the jargon the other pages use, shown on the
		<a href="/glossary">Glossary page</a> and linked from where the words first appear.
		Editing a seed term is copy-on-write into the user layer.
	</p>

	{#if editingTerm}
		<form
			class="edit-form"
			onsubmit={(e) => {
				e.preventDefault();
				saveTerm();
			}}
		>
			<label>Term <input bind:value={termForm.term} required placeholder="CHIRP" /></label>
			<label>
				Slug
				<input bind:value={termForm.slug} disabled={editingTerm !== 'new'} placeholder="auto from term" />
			</label>
			<label>
				Category
				<select bind:value={termForm.category}>
					{#each GLOSSARY_CATEGORIES as c (c.id)}<option value={c.id}>{c.label}</option>{/each}
				</select>
			</label>
			<label class="wide">
				Definition
				<textarea bind:value={termForm.definition} rows="5" required placeholder="Plain language, 2–4 sentences: what it is, why it matters, what to do about it."></textarea>
			</label>
			<label class="wide">
				See also (slugs, semicolon-separated)
				<input bind:value={termForm.see_also} placeholder="codeplug;repeater" />
			</label>
			<div class="wide">
				<button class="primary" disabled={busy} type="submit">Save</button>
				<button disabled={busy} type="button" onclick={() => (editingTerm = null)}>Cancel</button>
			</div>
		</form>
	{/if}

	<table>
		<thead>
			<tr><th>Term</th><th>Category</th><th>Origin</th><th></th></tr>
		</thead>
		<tbody>
			{#each glossary as t (t.slug)}
				<tr class:tombstoned={t.deleted !== 0}>
					<td>
						<a href="/glossary#{t.slug}">{t.term}</a>
						<br /><span class="muted small">{t.definition.slice(0, 90)}…</span>
					</td>
					<td>{glossaryCategoryLabel(t.category)}</td>
					<td>
						{#if t.deleted !== 0}
							<span class="badge tomb">tombstoned</span>
						{:else}
							<span class="badge {t.source}">{t.source}</span>
						{/if}
					</td>
					<td class="actions">
						{#if t.deleted !== 0}
							<button
								disabled={busy}
								onclick={() =>
									run(async () => {
										await restoreGlossary(t.slug);
										return `Restored ${t.term}.`;
									})}>Restore</button
							>
						{:else}
							<button disabled={busy} onclick={() => startEditTerm(t)}>Edit</button>
							<button class="danger" disabled={busy} onclick={() => removeTerm(t)}>Delete</button>
						{/if}
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
</div>

<div class="panel" id="settings-panel-repeaters" role="tabpanel" aria-labelledby="settings-tab-repeaters" hidden={activeSection !== 'repeaters'}>
	<div class="head">
		<h2>Repeaters</h2>
		<button
			class="primary"
			disabled={busy}
			onclick={() => {
				editingRepeater = 'new';
				repeaterForm = blankRepeaterForm();
			}}>Add repeater</button
		>
	</div>
	<p class="muted small">
		User-layer only: the seed file ships empty because repeater directory data may not be
		bundled or redistributed. Import CSV/<a href="/glossary#chirp">CHIRP</a> on the <a href="/repeaters">Repeaters page</a>,
		or fetch with your own token:
		<span class="mono">REPEATERBOOK_TOKEN=… bandscope fetch repeaters --country=Canada --state=Ontario</span>
	</p>

	{#if editingRepeater}
		<form
			class="edit-form"
			onsubmit={(e) => {
				e.preventDefault();
				saveRepeater();
			}}
		>
			<label>Callsign <input bind:value={repeaterForm.callsign} required placeholder="VE3TTT" /></label>
			<label>
				Slug
				<input bind:value={repeaterForm.slug} disabled={editingRepeater !== 'new'} placeholder="auto from callsign" />
			</label>
			<label>Output frequency (Hz) <input type="number" step="any" bind:value={repeaterForm.output_freq_hz} required placeholder="146940000" /></label>
			<label>Offset (Hz, signed) <input type="number" step="any" bind:value={repeaterForm.offset_hz} placeholder="-600000" /></label>
			<label><a href="/glossary#ctcss">CTCSS tone</a> (Hz, optional) <input type="number" step="any" bind:value={repeaterForm.tone_hz} placeholder="114.8" /></label>
			<label>Mode <input bind:value={repeaterForm.mode} placeholder="FM, DMR, D-STAR, C4FM…" /></label>
			<label>City <input bind:value={repeaterForm.city} /></label>
			<label>Province / State <input bind:value={repeaterForm.province_state} /></label>
			<label>Country <input bind:value={repeaterForm.country} /></label>
			<label>Sponsor <input bind:value={repeaterForm.sponsor} /></label>
			<label>
				Latitude (optional, for distance)
				<input type="number" step="any" min="-90" max="90" bind:value={repeaterForm.latitude} />
			</label>
			<label>
				Longitude (optional)
				<input type="number" step="any" min="-180" max="180" bind:value={repeaterForm.longitude} />
			</label>
			<label>
				Retired as of (optional)
				<input type="date" bind:value={repeaterForm.retired_as_of} />
			</label>
			<label class="wide">Notes <textarea bind:value={repeaterForm.notes} rows="2"></textarea></label>
			<div class="wide">
				<button class="primary" disabled={busy} type="submit">Save</button>
				<button disabled={busy} type="button" onclick={() => (editingRepeater = null)}>Cancel</button>
			</div>
		</form>
	{/if}

	<table>
		<thead>
			<tr><th>Output</th><th>Callsign</th><th>Mode</th><th>City</th><th>Origin</th><th></th></tr>
		</thead>
		<tbody>
			{#each repeaters as r (r.slug)}
				<tr class:tombstoned={r.deleted !== 0}>
					<td class="mono">{(r.output_freq_hz / 1e6).toFixed(4)} MHz</td>
					<td>{r.callsign}{#if r.retired_as_of}<br /><span class="muted small">retired {r.retired_as_of}</span>{/if}</td>
					<td>{r.mode}</td>
					<td>{r.city}<br /><span class="muted small">{r.province_state}</span></td>
					<td>
						{#if r.deleted !== 0}
							<span class="badge tomb">tombstoned</span>
						{:else}
							<span class="badge {r.source}">{r.source}</span>
						{/if}
					</td>
					<td class="actions">
						{#if r.deleted !== 0}
							<button
								disabled={busy}
								onclick={() =>
									run(async () => {
										await restoreRepeater(r.slug);
										return `Restored ${r.callsign}.`;
									})}>Restore</button
							>
						{:else}
							<button disabled={busy} onclick={() => startEditRepeater(r)}>Edit</button>
							<button
								class="danger"
								disabled={busy}
								onclick={() => {
									if (confirm(`Delete repeater ${r.callsign}?`)) {
										run(async () => {
											await deleteRepeater(r.slug);
											return `Deleted ${r.callsign}.`;
										});
									}
								}}>Delete</button
							>
						{/if}
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
	{#if repeaters.length === 0}<p class="muted small">No repeaters yet — import or fetch some, or add one above.</p>{/if}
</div>

<div class="panel" id="settings-panel-codes" role="tabpanel" aria-labelledby="settings-tab-codes" hidden={activeSection !== 'codes'}>
	<div class="head">
		<h2>Codes</h2>
		<button class="primary" disabled={busy} onclick={() => { editingCode = 'new'; codeForm = blankCodeForm(); }}>Add code</button>
	</div>
	<p class="muted small">
		Phonetic alphabet, Morse, Q codes, numeric sign-offs and ten-codes shown on the
		<a href="/codes">Codes page</a>. Editing a seed row is copy-on-write into the user layer.
	</p>
	<div class="head">
		<input type="search" placeholder="Search codes…" bind:value={codeSearch} />
		<select bind:value={codeKindFilter}>
			<option value="all">All kinds</option>
			<option value="phonetic">Phonetic</option>
			<option value="morse">Morse</option>
			<option value="qcode">Q codes</option>
			<option value="numeric">Numeric</option>
			<option value="tencode">10 codes</option>
		</select>
		<span class="muted small">{visibleCodes.length} of {codes.length}</span>
	</div>
	{#if editingCode}
		<form class="edit-form" onsubmit={(e) => { e.preventDefault(); saveCode(); }}>
			<label>Kind
				<select bind:value={codeForm.kind}>
					<option value="phonetic">Phonetic</option>
					<option value="morse">Morse</option>
					<option value="qcode">Q code</option>
					<option value="numeric">Numeric</option>
					<option value="tencode">10 code</option>
				</select>
			</label>
			<label>Code <input bind:value={codeForm.code} required placeholder="QTH" /></label>
			<label>Slug <input bind:value={codeForm.slug} disabled={editingCode !== 'new'} placeholder="auto" /></label>
			<label>Sort order <input type="number" bind:value={codeForm.sort_order} /></label>
			<label class="wide">Meaning <textarea bind:value={codeForm.meaning} rows="3" required></textarea></label>
			<label class="wide">Detail (pronunciation / question form / note) <textarea bind:value={codeForm.detail} rows="3"></textarea></label>
			<div class="wide">
				<button class="primary" disabled={busy} type="submit">Save</button>
				<button disabled={busy} type="button" onclick={() => (editingCode = null)}>Cancel</button>
			</div>
		</form>
	{/if}
	<table>
		<thead><tr><th>Code</th><th>Kind</th><th>Meaning</th><th>Origin</th><th></th></tr></thead>
		<tbody>
			{#each visibleCodes as c (c.slug)}
				<tr class:tombstoned={c.deleted !== 0}>
					<td class="mono">{c.code}</td>
					<td>{c.kind}</td>
					<td>{c.meaning.slice(0, 80)}{c.meaning.length > 80 ? '…' : ''}</td>
					<td>{#if c.deleted !== 0}<span class="badge tomb">tombstoned</span>{:else}<span class="badge {c.source}">{c.source}</span>{/if}</td>
					<td class="actions">
						{#if c.deleted !== 0}
							<button disabled={busy} onclick={() => run(async () => { await restoreCode(c.slug); return `Restored ${c.code}.`; })}>Restore</button>
						{:else}
							<button disabled={busy} onclick={() => startEditCode(c)}>Edit</button>
							<button class="danger" disabled={busy} onclick={() => removeCode(c)}>Delete</button>
						{/if}
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
</div>

<div class="panel" id="settings-panel-links" role="tabpanel" aria-labelledby="settings-tab-links" hidden={activeSection !== 'links'}>
	<div class="head">
		<h2>External links</h2>
		<button class="primary" disabled={busy} onclick={() => { editingReference = 'new'; referenceForm = blankReferenceForm(); }}>Add link</button>
	</div>
	<p class="muted small">
		Shown under <a href="/codes?tab=links">Codes → External Links</a> (regulators also on the
		Regions page). Links only — Bandscope does not scrape these sites.
	</p>
	{#if editingReference}
		<form class="edit-form" onsubmit={(e) => { e.preventDefault(); saveReference(); }}>
			<label>Title <input bind:value={referenceForm.title} required /></label>
			<label>Publisher <input bind:value={referenceForm.publisher} /></label>
			<label>Slug <input bind:value={referenceForm.slug} disabled={editingReference !== 'new'} placeholder="auto from title" /></label>
			<label>Category
				<select bind:value={referenceForm.category}>
					{#each REFERENCE_CATEGORIES as c (c.id)}<option value={c.id}>{c.label}</option>{/each}
				</select>
			</label>
			<label class="wide">URL <input bind:value={referenceForm.url} required placeholder="https://…" /></label>
			<label class="wide">What it's for <textarea bind:value={referenceForm.authority} rows="4"></textarea></label>
			<label>Last checked <input bind:value={referenceForm.last_checked} placeholder="2026-12-18" /></label>
			<div class="wide">
				<button class="primary" disabled={busy} type="submit">Save</button>
				<button disabled={busy} type="button" onclick={() => (editingReference = null)}>Cancel</button>
			</div>
		</form>
	{/if}
	<table>
		<thead><tr><th>Link</th><th>Category</th><th>Origin</th><th></th></tr></thead>
		<tbody>
			{#each references as r (r.slug)}
				<tr class:tombstoned={r.deleted !== 0}>
					<td>
						<a href={r.url} target="_blank" rel="noopener noreferrer">{r.title}</a>
						<br /><span class="muted small">{r.publisher} · checked {r.last_checked}</span>
					</td>
					<td>{REFERENCE_CATEGORIES.find((c) => c.id === r.category)?.label ?? r.category}</td>
					<td>{#if r.deleted !== 0}<span class="badge tomb">tombstoned</span>{:else}<span class="badge {r.source}">{r.source}</span>{/if}</td>
					<td class="actions">
						{#if r.deleted !== 0}
							<button disabled={busy} onclick={() => run(async () => { await restoreReference(r.slug); return `Restored ${r.title}.`; })}>Restore</button>
						{:else}
							<button disabled={busy} onclick={() => startEditReference(r)}>Edit</button>
							<button class="danger" disabled={busy} onclick={() => removeReference(r)}>Delete</button>
						{/if}
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
</div>


<div class="panel" id="settings-panel-database" role="tabpanel" aria-labelledby="settings-tab-database" hidden={activeSection !== 'database'}>
	<h2>Database backend</h2>
	<p class="muted small">
		Move Bandscope's data to a different database — typically from the SQLite starting point to
		your own PostgreSQL. The wizard tests and migrates, then tells you what to update; Bandscope
		never writes <span class="mono">.env</span> (in Kubernetes that value is a Helm secret).
		Sessions do not migrate: everyone logs in again on the new backend. Seed and
		<span class="mono">*-user.csv</span> overlay files are untouched, and Reload seed data keeps
		working after the switch. CLI twin: <span class="mono">bandscope test-db / migrate-db</span>.
	</p>
	{#if backendStatus}
		<p>
			<strong>Current backend:</strong> <span class="mono">{backendStatus.current.display}</span>
			{#if backendStatus.maintenance}<span class="badge dirty">maintenance mode</span>{/if}
		</p>
	{/if}
	{#if backendError}<p class="error">{backendError}</p>{/if}
	{#if backendTestResult}<p class="notice">{backendTestResult}</p>{/if}
	<form
		class="edit-form"
		onsubmit={(e) => {
			e.preventDefault();
			backendRunMigrate();
		}}
	>
		<label>
			Database type
			<select bind:value={backendForm.kind}>
				<option value="postgres">PostgreSQL (your own server)</option>
				<option value="sqlite">SQLite file</option>
			</select>
		</label>
		{#if backendForm.kind === 'postgres'}
			<label>Host <input bind:value={backendForm.host} autocomplete="off" /></label>
			<label>Port <input type="number" bind:value={backendForm.port} /></label>
			<label>Database name <input bind:value={backendForm.database} autocomplete="off" /></label>
			<label>
				Schema (inside the database; blank = public)
				<input bind:value={backendForm.schema} autocomplete="off" />
			</label>
			<label>Username <input bind:value={backendForm.username} autocomplete="off" /></label>
			<label>
				Password
				<input type="password" bind:value={backendForm.password} autocomplete="new-password" />
			</label>
			<p class="muted small wide">
				From inside Docker, <span class="mono">host.docker.internal</span> reaches PostgreSQL
				running on the host. The database and user must already exist. Least privilege: have a
				Postgres admin pre-create the schema owned by the app user
				(<span class="mono">CREATE SCHEMA bandscope AUTHORIZATION bandscope;</span>) — then the
				app user needs only CONNECT on the database plus ownership of its schema, nothing
				more, and Bandscope only ever touches tables inside it, safe in a shared database
				like <span class="mono">app_dev</span>. (If the schema is missing, Migrate can create
				it only when the app user also has CREATE on the database.)
			</p>
		{:else}
			<label class="wide">
				SQLite file path (inside the container / on the server)
				<input bind:value={backendForm.sqlite_path} autocomplete="off" />
			</label>
		{/if}
		<label class="wide">
			<span>
				<input type="checkbox" bind:checked={backendWipe} style="width:auto" />
				Wipe the target first if it is non-empty (destroys its data)
			</span>
		</label>
		{#if backendWipe}
			<label>
				Type WIPE to confirm
				<input bind:value={backendConfirm} autocomplete="off" placeholder="WIPE" />
			</label>
		{/if}
		<div class="wide">
			<button type="button" disabled={backendBusy !== ''} onclick={backendTestConnect}>
				{backendBusy === 'test' ? 'Testing…' : 'Test connect'}
			</button>
			<button
				class="primary"
				type="submit"
				disabled={backendBusy !== '' || (backendWipe && backendConfirm.trim() !== 'WIPE')}
			>
				{backendBusy === 'migrate' ? 'Migrating… (writes paused)' : 'Migrate'}
			</button>
		</div>
		<p class="muted small wide">
			Migration pauses writes (maintenance mode, 503) while it copies, verifies row counts, and
			leaves the old database untouched as a fallback. A non-empty target is refused unless you
			confirm the wipe above.
		</p>
	</form>
	{#if backendResult}
		<h3>Database migration complete</h3>
		<p>Copied to <span class="mono">{backendResult.target}</span>:</p>
		<table>
			<thead><tr><th>Table</th><th>Rows</th></tr></thead>
			<tbody>
				{#each backendResult.counts as c (c.table)}
					<tr><td class="mono">{c.table}</td><td>{c.rows}</td></tr>
				{/each}
			</tbody>
		</table>
		<p>Please update your environment to:</p>
		<pre class="secret">{backendReveal
				? backendResult.env_assignment
				: backendResult.env_assignment_masked}</pre>
		<div>
			<button type="button" onclick={() => (backendReveal = !backendReveal)}>
				{backendReveal ? 'Hide' : 'Reveal'}
			</button>
			<button type="button" onclick={backendCopyEnv}>
				{backendCopied ? 'Copied ✓' : 'Copy'}
			</button>
		</div>
		<ul class="muted small">
			{#each backendResult.warnings as w (w)}
				<li>{w}</li>
			{/each}
		</ul>
	{/if}
</div>

	</div>
</div>

{/if}

<style>
	.settings-layout {
		display: grid;
		grid-template-columns: 220px minmax(0, 1fr);
		gap: 1.25rem;
		align-items: start;
	}
	.settings-nav {
		display: flex;
		flex-direction: column;
		gap: 0.35rem;
		position: sticky;
		top: 1rem;
	}
	.settings-nav button {
		text-align: left;
	}
	.settings-nav button.active {
		background: var(--accent-dark);
		border-color: var(--accent);
		color: #a5f3fc;
		font-weight: 600;
	}
	.settings-content {
		min-width: 0;
	}
	.settings-content [hidden] {
		display: none;
	}
	@media (max-width: 820px) {
		.settings-layout {
			grid-template-columns: minmax(0, 1fr);
		}
		.settings-nav {
			flex-direction: row;
			overflow-x: auto;
			position: static;
			padding-bottom: 0.25rem;
		}
		.settings-nav button {
			white-space: nowrap;
		}
	}
	.settings-content .panel {
		margin-bottom: 1.25rem;
	}
	.head {
		display: flex;
		justify-content: space-between;
		align-items: center;
	}
	.small {
		font-size: 0.82rem;
	}
	.actions {
		white-space: nowrap;
	}
	.actions button {
		margin-right: 0.35rem;
		margin-bottom: 0.35rem;
	}
	.badge {
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0.1rem 0.55rem;
		font-size: 0.78rem;
	}
	.badge.dirty {
		color: #fbbf24;
		border-color: #92400e;
	}
	.badge.clean {
		color: #34d399;
	}
	.badge.user {
		color: var(--accent);
	}
	.badge.tomb {
		color: var(--danger);
	}
	tr.tombstoned {
		opacity: 0.55;
	}
	.error {
		color: var(--danger);
	}
	.notice {
		color: #34d399;
	}
	.edit-form {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
		gap: 0.8rem;
		margin-bottom: 1rem;
	}
	.edit-form label {
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
		font-size: 0.88rem;
		color: var(--muted);
	}
	.edit-form .wide {
		grid-column: 1 / -1;
	}
	.secret {
		white-space: pre-wrap;
		word-break: break-all;
		border: 1px solid var(--border);
		border-radius: 6px;
		padding: 0.6rem 0.8rem;
	}
	button.danger {
		color: var(--danger);
	}
</style>
