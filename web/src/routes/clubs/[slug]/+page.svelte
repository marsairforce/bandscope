<svelte:head><title>{club ? `${club.name} · Clubs · Bandscope` : 'Club · Bandscope'}</title></svelte:head>

<script lang="ts">
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { auth, canUsePersonal, currentUser, ensureAuth, isJanus, isNoAccess } from '../../../lib/auth.svelte';
	import NoAccess from '../../../lib/NoAccess.svelte';
	import {
		addClubMember,
		decideJoinRequest,
		deleteClub,
		fetchClub,
		fetchClubUsers,
		leaveClub,
		removeClubMember,
		requestToJoin,
		setClubMemberStatus,
		setClubShare,
		updateClub,
		type ClubDetail,
		type ClubUser
	} from '../../../lib/api';

	const slug = $derived(page.params.slug ?? '');
	let club = $state<ClubDetail | null>(null);
	let error = $state('');
	let notice = $state('');
	let joinMessage = $state('');
	let busy = $state(false);

	// Owner management state
	let editName = $state('');
	let editAbout = $state('');
	let editWebsite = $state('');
	let showEdit = $state(false);
	let pickerUsers = $state<ClubUser[]>([]);
	let pickerSub = $state('');
	let pickerSince = $state('');

	const me = $derived(currentUser());
	const mine = $derived(club?.my_membership ?? null);
	const isOwner = $derived(mine?.role === 'owner');
	const isActive = $derived(mine?.status === 'active');
	const nonMembers = $derived(
		pickerUsers.filter((u) => !club?.members.some((m) => m.user_sub === u.sub))
	);

	async function load() {
		try {
			club = await fetchClub(slug);
			editName = club.name;
			editAbout = club.about;
			editWebsite = club.website_url;
			error = '';
			if (club.my_membership?.role === 'owner') {
				pickerUsers = await fetchClubUsers().catch(() => []);
			}
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
	}

	onMount(async () => {
		await ensureAuth();
		if (!isJanus() || !canUsePersonal()) return;
		await load();
	});

	async function run(action: () => Promise<ClubDetail | void>, done?: string) {
		busy = true;
		error = '';
		notice = '';
		try {
			const result = await action();
			if (result) club = result;
			if (done) notice = done;
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		} finally {
			busy = false;
		}
	}

	async function submitJoin(event: SubmitEvent) {
		event.preventDefault();
		await run(async () => {
			await requestToJoin(slug, joinMessage.trim());
			joinMessage = '';
			return fetchClub(slug);
		}, 'Request sent — the club owner decides.');
	}

	async function submitEdit(event: SubmitEvent) {
		event.preventDefault();
		await run(
			() =>
				updateClub(slug, {
					name: editName.trim(),
					about: editAbout.trim(),
					website_url: editWebsite.trim()
				}),
			'Club info saved.'
		);
		showEdit = false;
	}

	async function submitAddMember(event: SubmitEvent) {
		event.preventDefault();
		if (!pickerSub) return;
		const chosen = nonMembers.find((u) => u.sub === pickerSub);
		const label = chosen ? memberLabel(chosen) : 'Member';
		await run(
			() => addClubMember(slug, pickerSub, pickerSince || undefined),
			`${label} added.`
		);
		pickerSub = '';
		pickerSince = '';
		pickerUsers = await fetchClubUsers().catch(() => pickerUsers);
	}

	async function confirmLeave() {
		if (!confirm(`Leave ${club?.name}? You lose access to the club logbook and shared logs.`))
			return;
		await run(async () => {
			await leaveClub(slug);
			location.href = '/clubs';
		});
	}

	async function confirmDelete() {
		if (
			!confirm(
				`Delete ${club?.name} and its club logbook? Personal logbooks are untouched. This cannot be undone.`
			)
		)
			return;
		await run(async () => {
			await deleteClub(slug);
			location.href = '/clubs';
		});
	}

	function memberLabel(m: { display_name: string; username: string }): string {
		return m.display_name || m.username || '(unknown)';
	}
</script>

{#if auth.loaded && !isJanus()}
	<h1>Clubs</h1>
	<p class="muted">Clubs require Janus mode; standalone Bandscope is single-user.</p>
{:else if isNoAccess()}
	<NoAccess feature="this club and its logbook" />
{:else if auth.loaded && !me}
	<h1>Login required</h1>
	<p class="muted">Log in with Janus to see this club.</p>
	<p><a class="btn primary" href="/auth/login">Log in with Janus</a></p>
{:else if club}
	<p class="muted"><a href="/clubs">← All clubs</a></p>
	<h1>{club.name}</h1>
	{#if club.about}<p>{club.about}</p>{/if}
	{#if club.website_url}
		<p><a href={club.website_url} target="_blank" rel="noopener noreferrer">{club.website_url}</a></p>
	{/if}

	{#if error}<p class="error">{error}</p>{/if}
	{#if notice}<p class="notice">{notice}</p>{/if}

	<div class="toolbar">
		{#if isActive}
			<a class="btn primary" href="/logbook?scope=club:{club.slug}">Club logbook</a>
			{#each club.shared_logbooks.filter((m) => m.user_sub !== me?.sub) as m (m.user_sub)}
				<a class="btn" href="/logbook?scope=shared:{club.slug}:{m.user_sub}">
					Shared: {memberLabel(m)}
				</a>
			{/each}
		{/if}
		{#if mine && !isOwner}
			<button class="danger" disabled={busy} onclick={confirmLeave}>Leave club</button>
		{/if}
	</div>

	{#if !mine}
		<section class="panel">
			<h2>Join this club</h2>
			{#if club.my_pending_request}
				<p class="muted">Your request is pending — the club owner decides.</p>
			{:else}
				<form onsubmit={submitJoin} class="join-form">
					<div class="grow">
						<label for="join-message">Message to the owner (optional)</label>
						<input id="join-message" bind:value={joinMessage} placeholder="Callsign, interests, how you found us…" />
					</div>
					<button type="submit" class="primary" disabled={busy}>Request to join</button>
				</form>
			{/if}
		</section>
	{:else}
		<section class="panel">
			<h2>My membership</h2>
			<p class="muted">
				{mine.role} · {mine.status} · member since {mine.member_since}
				{#if mine.status === 'inactive'}
					— inactive members cannot see the club logbook or shared logs; your personal logbook
					is unaffected.
				{/if}
			</p>
			<label class="share-toggle">
				<input
					type="checkbox"
					checked={mine.share_logbook ?? false}
					disabled={busy}
					onchange={(e) =>
						run(
							() => setClubShare(slug, (e.currentTarget as HTMLInputElement).checked),
							'Sharing preference saved for this club.'
						)}
				/>
				Share my personal logbook with this club (active members can read it; off by default,
				per club)
			</label>
		</section>
	{/if}

	<section class="panel">
		<h2>Members ({club.members.length})</h2>
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>Member</th>
						<th>Role</th>
						<th>Status</th>
						<th>Member since</th>
						{#if isActive || isOwner}<th>Shares logbook</th>{/if}
						{#if isOwner}<th></th>{/if}
					</tr>
				</thead>
				<tbody>
					{#each club.members as m (m.user_sub)}
						<tr>
							<td>
								<span class="dot" style="background:{m.colour}"></span>
								<strong>{memberLabel(m)}</strong>
								{#if m.username}<span class="muted">@{m.username}</span>{/if}
							</td>
							<td>{m.role}</td>
							<td>{m.status}</td>
							<td>{m.member_since}</td>
							{#if isActive || isOwner}
								<td>{m.share_logbook === null ? '—' : m.share_logbook ? 'yes' : 'no'}</td>
							{/if}
							{#if isOwner}
								<td class="nowrap actions">
									{#if m.role !== 'owner'}
										<button
											disabled={busy}
											onclick={() =>
												run(() =>
													setClubMemberStatus(
														slug,
														m.user_sub,
														m.status === 'active' ? 'inactive' : 'active'
													)
												)}
										>
											{m.status === 'active' ? 'Set inactive' : 'Set active'}
										</button>
										<button
											class="danger"
											disabled={busy}
											onclick={() => {
												if (confirm(`Remove ${memberLabel(m)} from ${club?.name}?`))
													run(() => removeClubMember(slug, m.user_sub));
											}}
										>
											Remove
										</button>
									{/if}
								</td>
							{/if}
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	</section>

	{#if isOwner}
		<section class="panel">
			<h2>Owner</h2>

			<h3>Join requests</h3>
			{#if club.join_requests.length === 0}
				<p class="muted">No pending requests.</p>
			{:else}
				<ul class="requests">
					{#each club.join_requests as r (r.id)}
						<li>
							<strong>{r.display_name || r.username || r.user_sub}</strong>
							{#if r.username}<span class="muted">@{r.username}</span>{/if}
							{#if r.message}<span>— {r.message}</span>{/if}
							<span class="spacer"></span>
							<button class="primary" disabled={busy} onclick={() => run(() => decideJoinRequest(slug, r.id, true))}>
								Approve
							</button>
							<button disabled={busy} onclick={() => run(() => decideJoinRequest(slug, r.id, false))}>
								Decline
							</button>
						</li>
					{/each}
				</ul>
			{/if}

			<h3>Add a member</h3>
			<p class="muted">Anyone who has logged in to Bandscope once can be added directly.</p>
			<form onsubmit={submitAddMember} class="join-form">
				<div class="grow">
					<label for="picker">User</label>
					<select id="picker" bind:value={pickerSub} required>
						<option value="">Choose a user…</option>
						{#each nonMembers as u (u.sub)}
							<option value={u.sub}>{u.display_name || u.username} (@{u.username})</option>
						{/each}
					</select>
				</div>
				<div>
					<label for="picker-since">Member since (optional)</label>
					<input id="picker-since" type="date" bind:value={pickerSince} />
				</div>
				<button type="submit" class="primary" disabled={busy || !pickerSub}>Add member</button>
			</form>

			<h3>Club info</h3>
			<button onclick={() => (showEdit = !showEdit)}>{showEdit ? 'Close editor' : 'Edit club info'}</button>
			{#if showEdit}
				<form onsubmit={submitEdit} class="edit-form">
					<div>
						<label for="edit-name">Club name</label>
						<input id="edit-name" bind:value={editName} required />
					</div>
					<div>
						<label for="edit-website">Website</label>
						<input id="edit-website" bind:value={editWebsite} placeholder="https://…" />
					</div>
					<div class="wide">
						<label for="edit-about">Hello / about</label>
						<textarea id="edit-about" rows="3" bind:value={editAbout}></textarea>
					</div>
					<div class="actions">
						<button type="submit" class="primary" disabled={busy}>Save</button>
					</div>
				</form>
			{/if}

			<h3>Danger zone</h3>
			<p class="muted">
				The owner cannot leave. Deleting the club deletes its club logbook; personal logbooks
				are untouched.
			</p>
			<button class="danger" disabled={busy} onclick={confirmDelete}>Delete club</button>
		</section>
	{/if}
{:else}
	<p class="muted">Loading club…</p>
	{#if error}<p class="error">{error}</p>{/if}
{/if}

<style>
	.toolbar {
		display: flex;
		gap: 0.6rem;
		flex-wrap: wrap;
		margin: 1rem 0;
	}
	section.panel {
		margin-bottom: 1rem;
	}
	.join-form {
		display: flex;
		gap: 0.8rem;
		align-items: flex-end;
		flex-wrap: wrap;
	}
	.join-form .grow {
		flex: 1;
		min-width: 240px;
	}
	.join-form input,
	.join-form select {
		width: 100%;
	}
	.share-toggle {
		display: flex;
		gap: 0.6rem;
		align-items: flex-start;
		font-size: 0.95rem;
		color: var(--text);
		cursor: pointer;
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
	.requests {
		list-style: none;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 0.6rem;
	}
	.requests li {
		display: flex;
		gap: 0.6rem;
		align-items: center;
		flex-wrap: wrap;
	}
	.spacer {
		flex: 1;
	}
	.edit-form {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
		gap: 0.9rem;
		margin-top: 1rem;
	}
	.edit-form .wide {
		grid-column: 1 / -1;
	}
	.edit-form input,
	.edit-form textarea {
		width: 100%;
	}
	.notice {
		color: var(--success);
	}
</style>
