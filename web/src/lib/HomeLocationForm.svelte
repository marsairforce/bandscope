<script lang="ts">
	// Shared home-location form: My home location (personal) and
	// Settings → Default home location (admin) are the same fields
	// with different owners, so they share one component. Parents
	// remount it with {#key ...} when the saved value changes.
	import { untrack } from 'svelte';
	import type { HomeInput, HomeLocation } from './api';

	let {
		initial,
		saveLabel,
		clearLabel,
		showPublic = false,
		onSave,
		onClear
	}: {
		initial: HomeLocation | null;
		saveLabel: string;
		clearLabel?: string;
		showPublic?: boolean;
		onSave: (input: HomeInput) => Promise<void>;
		onClear?: () => Promise<void>;
	} = $props();

	let label = $state(untrack(() => initial?.label ?? ''));
	let latitude = $state<number | null>(untrack(() => initial?.latitude ?? null));
	let longitude = $state<number | null>(untrack(() => initial?.longitude ?? null));
	let grid = $state(untrack(() => initial?.grid ?? ''));
	let isPublic = $state(untrack(() => initial?.is_public ?? false));
	let busy = $state(false);
	let error = $state('');

	async function submit() {
		busy = true;
		error = '';
		try {
			await onSave({
				label,
				latitude,
				longitude,
				grid: grid.trim() ? grid.trim() : null,
				is_public: showPublic ? isPublic : false
			});
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		} finally {
			busy = false;
		}
	}

	async function clear() {
		if (!onClear) return;
		busy = true;
		error = '';
		try {
			await onClear();
			label = '';
			latitude = null;
			longitude = null;
			grid = '';
			isPublic = false;
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		} finally {
			busy = false;
		}
	}
</script>

<form
	class="home-form"
	onsubmit={(e) => {
		e.preventDefault();
		submit();
	}}
>
	<label>Label <input bind:value={label} placeholder="Home" /></label>
	<label>
		Latitude
		<input type="number" step="any" min="-90" max="90" bind:value={latitude} placeholder="45.4215" />
	</label>
	<label>
		Longitude
		<input
			type="number"
			step="any"
			min="-180"
			max="180"
			bind:value={longitude}
			placeholder="-75.6972"
		/>
	</label>
	<label>
		<a href="/glossary#maidenhead">Maidenhead grid</a>
		<input bind:value={grid} placeholder="FN25ch" />
	</label>
	{#if showPublic}
		<label class="wide public-toggle">
			<input type="checkbox" bind:checked={isPublic} />
			Public reference point — show this default to anonymous visitors (guide solar times and
			the regions map pin). Leave off unless these coordinates are safe to publish; personal
			homes are never public.
		</label>
	{/if}
	<div class="wide">
		<button class="primary" disabled={busy} type="submit">{saveLabel}</button>
		{#if initial && onClear}
			<button disabled={busy} type="button" onclick={clear}>{clearLabel ?? 'Clear'}</button>
		{/if}
		{#if initial}
			<span class="muted small">
				Current: {initial.label || initial.grid} — {initial.latitude.toFixed(4)},
				{initial.longitude.toFixed(4)} ({initial.grid})
			</span>
		{/if}
	</div>
	{#if error}<p class="error wide">{error}</p>{/if}
</form>

<style>
	.home-form {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
		gap: 0.8rem;
		align-items: end;
	}
	.home-form label {
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
		font-size: 0.88rem;
		color: var(--muted);
	}
	.home-form .wide {
		grid-column: 1 / -1;
	}
	.home-form .public-toggle {
		flex-direction: row;
		align-items: flex-start;
		gap: 0.5rem;
	}
	.small {
		font-size: 0.85rem;
	}
	.error {
		color: var(--danger);
	}
</style>
