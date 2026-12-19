<script lang="ts">
	// Notification bell beside the user chip (Travis's balloon with
	// a number, 2026-12-19): unread badge, dropdown inbox, click a
	// notification to mark it read and go where it points. Polls
	// modestly (60 s, on focus/visibility, and after club actions
	// via a window event) — no websocket machinery for a club inbox.
	// Janus mode + personal role only; standalone hides it entirely.
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { canUsePersonal, currentUser, isJanus } from './auth.svelte';
	import {
		deleteNotification,
		fetchNotifications,
		markAllNotificationsRead,
		markNotificationRead,
		type NotificationItem
	} from './api';

	let open = $state(false);
	let items = $state<NotificationItem[]>([]);
	let unread = $state(0);
	let loaded = $state(false);
	let loadFailed = $state(false);
	let busy = $state(false);
	let wrapEl = $state<HTMLElement | null>(null);
	let bellButton = $state<HTMLButtonElement | null>(null);

	const visible = $derived(isJanus() && !!currentUser() && canUsePersonal());
	const badge = $derived(unread > 99 ? '99+' : String(unread));

	async function refresh() {
		if (!visible) return;
		try {
			const data = await fetchNotifications(30, 0);
			items = data.notifications;
			unread = data.unread_count;
			loadFailed = false;
		} catch {
			loadFailed = true;
		}
		loaded = true;
	}

	onMount(() => {
		void refresh();
		const timer = setInterval(() => void refresh(), 60_000);
		const onFocus = () => void refresh();
		const onVisibility = () => {
			if (document.visibilityState === 'visible') void refresh();
		};
		const onRefreshEvent = () => void refresh();
		window.addEventListener('focus', onFocus);
		document.addEventListener('visibilitychange', onVisibility);
		window.addEventListener('bandscope:notifications-refresh', onRefreshEvent);
		return () => {
			clearInterval(timer);
			window.removeEventListener('focus', onFocus);
			document.removeEventListener('visibilitychange', onVisibility);
			window.removeEventListener('bandscope:notifications-refresh', onRefreshEvent);
		};
	});

	// Auth state arrives after mount (/api/me); refresh once the
	// user becomes known, and close on navigation.
	$effect(() => {
		if (visible && !loaded) void refresh();
	});
	$effect(() => {
		void page.url.pathname;
		open = false;
	});

	function toggle() {
		open = !open;
		if (open) void refresh();
	}

	function onWindowClick(e: MouseEvent) {
		if (open && wrapEl && !wrapEl.contains(e.target as Node)) open = false;
	}
	function onWindowKeydown(e: KeyboardEvent) {
		if (open && e.key === 'Escape') {
			open = false;
			bellButton?.focus();
		}
	}

	async function openNotification(e: MouseEvent, item: NotificationItem) {
		// Mark read first, then navigate — a plain link would race
		// the POST against page unload. Modified clicks (new tab)
		// keep native behaviour and still mark read in background.
		if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) {
			void markRead(item);
			return;
		}
		e.preventDefault();
		await markRead(item);
		open = false;
		location.href = item.link_url || '/';
	}

	async function markRead(item: NotificationItem) {
		if (item.read_at !== null) return;
		try {
			const data = await markNotificationRead(item.id);
			items = items.map((n) => (n.id === item.id ? data.notification : n));
			unread = data.unread_count;
		} catch {
			/* badge resyncs on next poll */
		}
	}

	async function markAll() {
		if (busy || unread === 0) return;
		busy = true;
		try {
			await markAllNotificationsRead();
			const now = Math.floor(Date.now() / 1000);
			items = items.map((n) => ({ ...n, read_at: n.read_at ?? now }));
			unread = 0;
		} catch {
			loadFailed = true;
		}
		busy = false;
	}

	async function remove(item: NotificationItem) {
		try {
			await deleteNotification(item.id);
			items = items.filter((n) => n.id !== item.id);
			if (item.read_at === null) unread = Math.max(0, unread - 1);
		} catch {
			loadFailed = true;
		}
	}

	function when(unix: number): string {
		const secs = Math.max(0, Math.floor(Date.now() / 1000) - unix);
		if (secs < 60) return 'just now';
		if (secs < 3600) return `${Math.floor(secs / 60)}m ago`;
		if (secs < 86_400) return `${Math.floor(secs / 3600)}h ago`;
		if (secs < 7 * 86_400) return `${Math.floor(secs / 86_400)}d ago`;
		return new Date(unix * 1000).toLocaleDateString();
	}
</script>

<svelte:window onclick={onWindowClick} onkeydown={onWindowKeydown} />

{#if visible}
	<div class="bell-wrap" bind:this={wrapEl}>
		<button
			class="bell"
			bind:this={bellButton}
			aria-haspopup="dialog"
			aria-expanded={open}
			aria-label={unread > 0 ? `Notifications, ${unread} unread` : 'Notifications'}
			title="Notifications"
			onclick={toggle}
		>
			<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true" fill="none"
				stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
				<path d="M18 8a6 6 0 0 0-12 0c0 7-3 9-3 9h18s-3-2-3-9" />
				<path d="M13.7 21a2 2 0 0 1-3.4 0" />
			</svg>
			{#if unread > 0}
				<span class="badge" aria-hidden="true">{badge}</span>
			{/if}
		</button>
		{#if open}
			<div class="panel" role="dialog" aria-label="Notifications">
				<div class="panel-head">
					<strong>Notifications</strong>
					{#if unread > 0}
						<button class="mark-all" disabled={busy} onclick={markAll}>Mark all read</button>
					{/if}
				</div>
				{#if loadFailed}
					<p class="empty">Could not load notifications. <button class="retry" onclick={refresh}>Retry</button></p>
				{:else if !loaded}
					<p class="empty">Loading…</p>
				{:else if items.length === 0}
					<p class="empty">Nothing yet. Club join requests and membership changes will land here.</p>
				{:else}
					<ul class="list">
						{#each items as item (item.id)}
							<li class:unread={item.read_at === null}>
								<a
									class="item"
									href={item.link_url || '/'}
									onclick={(e) => openNotification(e, item)}
								>
									<span class="item-title">
										{#if item.read_at === null}<span class="dot" aria-hidden="true"></span>{/if}
										{item.title}
									</span>
									{#if item.body}<span class="item-body">{item.body}</span>{/if}
									<span class="item-when">{when(item.created_at)}</span>
								</a>
								<button
									class="remove"
									aria-label={`Delete notification: ${item.title}`}
									title="Delete"
									onclick={() => remove(item)}
								>×</button>
							</li>
						{/each}
					</ul>
				{/if}
			</div>
		{/if}
	</div>
{/if}

<style>
	.bell-wrap {
		position: relative;
		flex: none;
	}
	.bell {
		position: relative;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 2.1rem;
		height: 2.1rem;
		border-radius: 999px;
		background: var(--panel);
		border: 1px solid var(--border);
		color: var(--text);
		cursor: pointer;
		font: inherit;
	}
	.bell:hover,
	.bell:focus-visible {
		background: var(--panel-2);
		outline: none;
	}
	.badge {
		position: absolute;
		top: -0.3rem;
		right: -0.35rem;
		min-width: 1.1rem;
		height: 1.1rem;
		padding: 0 0.25rem;
		border-radius: 999px;
		background: #e11d48;
		color: #fff;
		font-size: 0.65rem;
		font-weight: 700;
		line-height: 1.1rem;
		text-align: center;
		pointer-events: none;
	}
	.panel {
		position: absolute;
		right: 0;
		top: calc(100% + 0.4rem);
		width: min(22rem, calc(100vw - 2rem));
		max-height: min(28rem, calc(100vh - 6rem));
		overflow-y: auto;
		background: var(--panel);
		border: 1px solid var(--border);
		border-radius: 0.6rem;
		padding: 0.5rem;
		z-index: 50;
		box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45);
	}
	.panel-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 0.3rem 0.5rem 0.5rem;
	}
	.mark-all,
	.retry {
		background: none;
		border: none;
		color: var(--accent);
		cursor: pointer;
		font: inherit;
		font-size: 0.85rem;
		padding: 0.2rem 0.3rem;
	}
	.mark-all:hover,
	.retry:hover {
		text-decoration: underline;
	}
	.empty {
		color: var(--muted);
		padding: 0.5rem;
		margin: 0;
		font-size: 0.9rem;
	}
	.list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
	}
	.list li {
		position: relative;
		border-radius: 0.45rem;
	}
	.list li:hover,
	.list li:focus-within {
		background: var(--panel-2);
	}
	.item {
		display: flex;
		flex-direction: column;
		gap: 0.15rem;
		padding: 0.55rem 1.8rem 0.55rem 0.6rem;
		color: var(--text);
	}
	.item:hover {
		text-decoration: none;
	}
	.item:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: -2px;
		border-radius: 0.45rem;
	}
	.item-title {
		font-size: 0.92rem;
	}
	li.unread .item-title {
		font-weight: 700;
	}
	.dot {
		display: inline-block;
		width: 0.5rem;
		height: 0.5rem;
		border-radius: 50%;
		background: #e11d48;
		margin-right: 0.35rem;
		vertical-align: middle;
	}
	.item-body {
		color: var(--muted);
		font-size: 0.85rem;
	}
	.item-when {
		color: var(--muted);
		font-size: 0.75rem;
	}
	.remove {
		position: absolute;
		top: 0.35rem;
		right: 0.35rem;
		width: 1.4rem;
		height: 1.4rem;
		border: none;
		border-radius: 0.35rem;
		background: none;
		color: var(--muted);
		cursor: pointer;
		font: inherit;
		line-height: 1;
	}
	.remove:hover,
	.remove:focus-visible {
		color: var(--text);
		background: var(--panel);
		outline: none;
	}
</style>
