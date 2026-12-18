<script lang="ts">
	import { onMount } from 'svelte';
	import { LANES, fetchAllocations, laneColor, type Allocation } from '../../lib/api';
	import { fmtFreq, ituDesignation } from '../../lib/format';

	let allocations = $state<Allocation[]>([]);
	let q = $state('');
	let error = $state('');

	onMount(async () => {
		try {
			allocations = await fetchAllocations();
		} catch (e) {
			error = e instanceof Error ? e.message : String(e);
		}
	});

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

<h1>Band Reference</h1>
<p class="muted">
	The curated allocation list behind the spectrum view, grouped by service lane. Canadian / ITU
	Region 2 edges where they differ from the rest of the world; anything approximate says so.
</p>

<div class="toolbar">
	<input type="search" placeholder="Search bands, modes, descriptions…" bind:value={q} />
	<span class="muted">{filtered.length} of {allocations.length} allocations</span>
</div>

{#if error}<p class="error">{error}</p>{/if}

{#each LANES as lane (lane.id)}
	{@const rows = filtered.filter((a) => a.lane === lane.id)}
	{#if rows.length}
		<section class="panel">
			<h2><span class="dot" style="background:{laneColor(lane.id)}"></span> {lane.label}</h2>
			<div class="table-wrap">
				<table>
					<thead>
						<tr>
							<th>Allocation</th>
							<th>Range</th>
							<th>ITU</th>
							<th>Modes</th>
							<th>What it is</th>
							<th>Region</th>
						</tr>
					</thead>
					<tbody>
						{#each rows as a (a.id)}
							<tr>
								<td><strong>{a.name}</strong></td>
								<td class="mono nowrap">{fmtFreq(a.freq_low_hz)} – {fmtFreq(a.freq_high_hz)}</td>
								<td class="nowrap muted">{ituDesignation(a.freq_low_hz)}</td>
								<td class="nowrap">{a.modes}</td>
								<td>{a.description}</td>
								<td class="muted">{a.region}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		</section>
	{/if}
{/each}

<style>
	.toolbar {
		display: flex;
		gap: 1rem;
		align-items: center;
		margin-bottom: 1rem;
		flex-wrap: wrap;
	}

	.toolbar input {
		min-width: 300px;
	}

	section {
		margin-bottom: 1rem;
	}

	.table-wrap {
		overflow-x: auto;
	}

	.nowrap {
		white-space: nowrap;
	}
</style>
