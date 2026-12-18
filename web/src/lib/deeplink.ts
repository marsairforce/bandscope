/**
 * Spectrum Explorer deep links.
 *
 *   /?freq=7074000                     tune the VFO (Hz), default zoom window
 *   /?freq=7074000&low=7000000&high=7300000
 *                                      tune + set the visible window (Hz)
 *   /?freq=7074000&mode=FT8&station=FT8%20calling&log=1
 *                                      tune + open the log form prefilled
 *
 * All frequencies are plain Hz numbers. Invalid or out-of-range values
 * are ignored/clamped by the explorer rather than breaking the page.
 */

export interface ExplorerLink {
	freqHz?: number;
	lowHz?: number;
	highHz?: number;
	mode?: string;
	station?: string;
	openLog?: boolean;
}

/**
 * Zoom window for a single frequency: half a decade total (±0.25 in
 * log10). On the log spectrum that frames the containing band and its
 * neighbours without the marker vanishing into a 9-decade view or the
 * window collapsing to a featureless slice. Guide tiles pass their
 * exact band edges instead.
 */
export function windowAround(freqHz: number): { lowHz: number; highHz: number } {
	const factor = 10 ** 0.25;
	return { lowHz: Math.round(freqHz / factor), highHz: Math.round(freqHz * factor) };
}

export function explorerUrl(link: ExplorerLink): string {
	const qs = new URLSearchParams();
	if (link.freqHz) qs.set('freq', String(Math.round(link.freqHz)));
	if (link.lowHz) qs.set('low', String(Math.round(link.lowHz)));
	if (link.highHz) qs.set('high', String(Math.round(link.highHz)));
	if (link.mode) qs.set('mode', link.mode);
	if (link.station) qs.set('station', link.station);
	if (link.openLog) qs.set('log', '1');
	const suffix = qs.toString();
	return suffix ? `/?${suffix}` : '/';
}

/** Link that tunes the explorer to a frequency with a readable window. */
export function tuneUrl(freqHz: number): string {
	const { lowHz, highHz } = windowAround(freqHz);
	return explorerUrl({ freqHz, lowHz, highHz });
}

/** Parse explorer deep-link params from a query string. */
export function parseExplorerLink(search: string): ExplorerLink {
	const qs = new URLSearchParams(search);
	const num = (key: string): number | undefined => {
		const raw = qs.get(key);
		if (raw === null) return undefined;
		const value = Number(raw);
		return Number.isFinite(value) && value > 0 ? value : undefined;
	};
	return {
		freqHz: num('freq'),
		lowHz: num('low'),
		highHz: num('high'),
		mode: qs.get('mode') ?? undefined,
		station: qs.get('station') ?? undefined,
		openLog: qs.get('log') === '1'
	};
}
