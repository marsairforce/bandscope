/**
 * Cross-links between reference pages: allocation rows link their
 * frequency range to the Explorer, their modes to /modes#<slug>, and
 * their region to /regions?region=N. The URL is the inter-page API.
 */

/** Map a mode label as written in allocation/notable data to a mode slug. */
const MODE_SLUGS: Record<string, string> = {
	cw: 'cw',
	qrss: 'cw',
	ssb: 'ssb',
	usb: 'usb',
	lsb: 'lsb',
	am: 'am',
	fm: 'fm',
	nfm: 'fm',
	ft8: 'ft8',
	wspr: 'wspr',
	rtty: 'rtty',
	data: 'data',
	digital: 'data',
	psk31: 'psk31',
	js8: 'js8',
	sstv: 'sstv',
	aprs: 'aprs',
	'afsk packet': 'aprs',
	packet: 'aprs',
	dmr: 'dmr',
	c4fm: 'c4fm',
	fusion: 'c4fm',
	nxdn: 'nxdn',
	'd-star': 'd-star',
	navtex: 'navtex',
	'sitor-b': 'sitor-b',
	wefax: 'weather-fax',
	'weather fax': 'weather-fax',
	'ads-b': 'ads-b',
	'mode s': 'ads-b',
	lora: 'lora',
	fsk: 'fsk',
	msk: 'msk',
	apt: 'apt',
	lrpt: 'apt',
	atv: 'atv',
	cdma: 'cdma',
	'time code': 'time-code',
	'am voice + ticks': 'time-code',
	'am/fsk voice': 'time-code',
	'am/psk time code': 'time-code'
};

export interface ModeChip {
	label: string;
	slug: string | null;
}

/** Split an allocation modes string ("CW, SSB, FT8") into linkable chips. */
export function modeChips(modes: string): ModeChip[] {
	return modes
		.split(/[,/]/)
		.map((s) => s.trim())
		.filter(Boolean)
		.map((label) => {
			const key = label.toLowerCase().replace(/\s*\(historical\)\s*/, '');
			return { label, slug: MODE_SLUGS[key] ?? MODE_SLUGS[label.toLowerCase()] ?? null };
		});
}

export function modeUrl(slug: string): string {
	return `/modes#${slug}`;
}

/**
 * Which ITU region an allocation's region text points at, for the
 * /regions link. Canadian context defaults to Region 2; explicit
 * Region 1/3 text wins; "Global" links to the map unhighlighted (0).
 */
export function regionNumber(region: string): number {
	const text = region.toLowerCase();
	if (/region 1/.test(text) && !/region 2/.test(text)) return 1;
	if (/region 3/.test(text) && !/region 2/.test(text)) return 3;
	if (/europe/.test(text)) return 1;
	if (/global/.test(text) && !/canada|north america|region 2/.test(text)) return 0;
	return 2;
}

export function regionUrl(region: string): string {
	const n = regionNumber(region);
	return n === 0 ? '/regions' : `/regions?region=${n}`;
}

export function regionBadge(region: string): string {
	const n = regionNumber(region);
	return n === 0 ? 'Global' : `Region ${n}`;
}

/** Map pin deep links: /regions?notable=<slug>, ?log=<id>, or a bare
 * coordinate ?pin=<lat>,<lon>&label=<text>. The map highlights the pin
 * and opens its card; the target layer is forced visible. */
export function notablePinUrl(slug: string): string {
	return `/regions?notable=${encodeURIComponent(slug)}`;
}

export function logPinUrl(id: number): string {
	return `/regions?log=${id}`;
}

export function coordinatePinUrl(latitude: number, longitude: number, label?: string): string {
	const qs = new URLSearchParams({ pin: `${latitude},${longitude}` });
	if (label) qs.set('label', label);
	return `/regions?${qs}`;
}

/** "45.295° N, 75.758° W" */
export function fmtCoordinate(latitude: number, longitude: number): string {
	const lat = `${Math.abs(latitude).toFixed(3)}° ${latitude >= 0 ? 'N' : 'S'}`;
	const lon = `${Math.abs(longitude).toFixed(3)}° ${longitude >= 0 ? 'E' : 'W'}`;
	return `${lat}, ${lon}`;
}
