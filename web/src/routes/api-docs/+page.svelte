<svelte:head><title>Logbook API · Bandscope</title></svelte:head>

<script lang="ts">
	import { auth, isJanus } from '../../lib/auth.svelte';

	const issuer = $derived(auth.me?.issuer_url ?? '');
	const origin = $derived(typeof location !== 'undefined' ? location.origin : 'http://localhost:8080');
</script>

<h1>Logbook API</h1>
<p class="muted">
	REST access to <em>your personal</em> station logbook for ham station software — log from your
	rig software, sync ADIF in and out, script against your own entries. Club logbooks are not in
	the API (yet). Base path: <span class="mono">/api/v1/logbook</span>.
</p>

{#if auth.loaded && !isJanus()}
	<section class="panel warn">
		<h2>Standalone mode: this API is open</h2>
		<p>
			This Bandscope runs standalone (single local user, no Janus), so the logbook API needs no
			key — exactly like the rest of standalone. That is fine on your LAN and a bad idea on the
			public internet: anyone who can reach this instance can read and write the logbook. For
			keys and per-user logs, run <span class="mono">AUTH_MODE=janus</span>.
		</p>
	</section>
{:else}
	<section class="panel">
		<h2>Authentication: Janus API key</h2>
		<ol>
			<li>
				You need the <strong><span class="mono">api</span> role</strong> for Bandscope (granted in
				Janus by the app admin), plus <span class="mono">read</span>/<span class="mono">login</span>
				for read-only access or <span class="mono">edit</span>/<span class="mono">admin</span> to write.
			</li>
			<li>
				Create a key in Janus: <strong>Profile → API keys</strong>
				{#if issuer}(<a href="{issuer}/profile#api-keys">open it</a>){/if}, choose the Bandscope
				application. The key (<span class="mono">janus_…</span>) is shown once — store it like a
				password in your station software's config, never in git.
			</li>
			<li>Send it as a bearer token on every request. Bandscope verifies it with Janus; revoking the key or removing the <span class="mono">api</span> role stops it (within about a minute — verification results are cached for 60 seconds).</li>
		</ol>
		<p class="muted">
			Two different credentials, do not mix them up: your <strong>API key</strong>
			(<span class="mono">janus_…</span>, yours, goes in the <span class="mono">Authorization</span>
			header below) vs the Bandscope <strong>client secret</strong> (the app's credential for talking
			to Janus, lives only in Bandscope's server <span class="mono">.env</span> — station software
			never sees or needs it).
		</p>
		<p class="muted">
			A logged-in browser session also works on these endpoints (you act as yourself, no
			<span class="mono">api</span> role needed), which is handy for trying things from the browser.
		</p>
	</section>
{/if}

<section class="panel">
	<h2>Examples</h2>
	<pre>{`# List your entries (newest first, paginated)
curl -H "Authorization: Bearer janus_YOUR_KEY" \\
  "${origin}/api/v1/logbook?limit=50&band=40m&mode=FT8"

# Search by callsign, date range
curl -H "Authorization: Bearer janus_YOUR_KEY" \\
  "${origin}/api/v1/logbook?q=VE3&from=2026-12-01&to=2026-12-31"

# Log a contact
curl -X POST -H "Authorization: Bearer janus_YOUR_KEY" \\
  -H "Content-Type: application/json" \\
  -d '{"heard_at":"2026-12-19T01:30:00Z","freq_hz":7074000,
       "mode":"FT8","station":"VE3ABC","rst":"-12"}' \\
  "${origin}/api/v1/logbook"

# ADIF export / import (import dedupes on callsign+datetime+band+mode)
curl -H "Authorization: Bearer janus_YOUR_KEY" \\
  "${origin}/api/v1/logbook/export.adi" -o log.adi
curl -X POST -H "Authorization: Bearer janus_YOUR_KEY" \\
  -H "Content-Type: text/plain" --data-binary @log.adi \\
  "${origin}/api/v1/logbook/import.adi"`}</pre>
</section>

<section class="panel">
	<h2>Endpoints</h2>
	<div class="table-wrap">
		<table>
			<thead>
				<tr><th>Method &amp; path</th><th>What</th><th>Scope</th></tr>
			</thead>
			<tbody>
				<tr>
					<td class="mono">GET /api/v1/logbook</td>
					<td>
						List own entries, newest first. Query: <span class="mono">limit</span> (default 100,
						max 1000), <span class="mono">offset</span>, <span class="mono">from</span>/<span class="mono">to</span>
						(date or RFC 3339; a bare <span class="mono">to</span> date means the whole day),
						<span class="mono">band</span> (160m…70cm), <span class="mono">mode</span>,
						<span class="mono">q</span> (callsign search). Returns
						<span class="mono">{'{'}entries, total, limit, offset{'}'}</span>.
					</td>
					<td>read</td>
				</tr>
				<tr>
					<td class="mono">GET /api/v1/logbook/{'{id}'}</td>
					<td>One own entry (someone else's id is a 404).</td>
					<td>read</td>
				</tr>
				<tr>
					<td class="mono">POST /api/v1/logbook</td>
					<td>Create. JSON: <span class="mono">heard_at</span> (RFC 3339), <span class="mono">freq_hz</span>, <span class="mono">mode</span>, <span class="mono">station</span> (callsign), <span class="mono">rst</span>, <span class="mono">receiver</span>, <span class="mono">antenna</span>, <span class="mono">notes</span>, optional <span class="mono">latitude</span>+<span class="mono">longitude</span>.</td>
					<td>write</td>
				</tr>
				<tr>
					<td class="mono">PUT /api/v1/logbook/{'{id}'}</td>
					<td>Replace an own entry (same JSON as create).</td>
					<td>write</td>
				</tr>
				<tr>
					<td class="mono">DELETE /api/v1/logbook/{'{id}'}</td>
					<td>Delete an own entry.</td>
					<td>write</td>
				</tr>
				<tr>
					<td class="mono">GET /api/v1/logbook/export.adi</td>
					<td>Whole personal logbook as ADIF 3.1.0.</td>
					<td>read</td>
				</tr>
				<tr>
					<td class="mono">GET /api/v1/logbook/export.csv</td>
					<td>Whole personal logbook as CSV.</td>
					<td>read</td>
				</tr>
				<tr>
					<td class="mono">POST /api/v1/logbook/import.adi</td>
					<td>
						Import ADIF text (raw body, or JSON <span class="mono">{'{'}adif: "…"{'}'}</span>).
						Duplicates (same callsign + datetime + band + mode) are skipped. Returns
						<span class="mono">{'{'}imported, skipped, errors{'}'}</span>.
					</td>
					<td>write</td>
				</tr>
			</tbody>
		</table>
	</div>
	<p class="muted">
		Errors are JSON (<span class="mono">{'{'}error: "…"{'}'}</span>): 401 no/invalid key, 403
		read-only key writing (or missing role), 404 not your entry, 429 rate limit.
	</p>
</section>

<section class="panel">
	<h2>ADIF notes &amp; limits</h2>
	<ul>
		<li>
			Export fields: <span class="mono">CALL, QSO_DATE, TIME_ON, FREQ</span> (MHz),
			<span class="mono">MODE, RST_RCVD, GRIDSQUARE</span> (from coordinates),
			<span class="mono">COMMENT</span> (notes, with <span class="mono">[rx: …] [ant: …]</span>
			suffixes that import parses back into receiver/antenna).
		</li>
		<li>
			Import requires <span class="mono">CALL</span>, <span class="mono">QSO_DATE</span>, and
			<span class="mono">FREQ</span> (MHz) or a usable <span class="mono">BAND</span> (band-only
			records land mid-band — the exact frequency was never recorded).
			<span class="mono">TIME_ON</span> may be HHMM or HHMMSS; <span class="mono">GRIDSQUARE</span>
			becomes coordinates.
		</li>
		<li>Rate limit: 120 requests/minute per API key and per client IP (per user for sessions). Beyond that: 429 with <span class="mono">Retry-After: 60</span>.</li>
		<li>Personal logbook only — club entries never appear here, and import never creates club entries.</li>
	</ul>
</section>

<style>
	section.panel {
		margin-bottom: 1rem;
	}
	.warn {
		border-color: #b45309;
	}
	pre {
		background: var(--panel-2);
		border: 1px solid var(--border);
		border-radius: 8px;
		padding: 1rem;
		overflow-x: auto;
		font-family: var(--mono);
		font-size: 0.85rem;
		line-height: 1.5;
	}
	.table-wrap {
		overflow-x: auto;
	}
	td.mono {
		white-space: nowrap;
	}
</style>
