/** Format a frequency in Hz with a sensible unit, e.g. 7.074 MHz. */
export function fmtFreq(hz: number): string {
	if (hz < 1000) return `${trim(hz, hz < 100 ? 2 : 1)} Hz`;
	if (hz < 1e6) return `${trim(hz / 1e3, hz < 100e3 ? 2 : 1)} kHz`;
	if (hz < 1e9) return `${trim(hz / 1e6, hz < 100e6 ? 3 : 2)} MHz`;
	return `${trim(hz / 1e9, 3)} GHz`;
}

function trim(v: number, digits: number): string {
	return v
		.toFixed(digits)
		.replace(/\.?0+$/, '');
}

/** VFO-style readout: MHz with the kHz group spaced, like a radio dial. */
export function fmtVfo(hz: number): { main: string; unit: string } {
	if (hz < 1e6) return { main: trim(hz / 1e3, 3), unit: 'kHz' };
	const mhz = hz / 1e6;
	const whole = Math.floor(mhz);
	const frac = Math.round((mhz - whole) * 1e6)
		.toString()
		.padStart(6, '0');
	return { main: `${whole}.${frac.slice(0, 3)} ${frac.slice(3)}`, unit: 'MHz' };
}

const C = 299_792_458;

export function wavelength(hz: number): string {
	const m = C / hz;
	if (m >= 1000) return `${trim(m / 1000, 2)} km`;
	if (m >= 1) return `${trim(m, 2)} m`;
	return `${trim(m * 100, 1)} cm`;
}

const ITU_BANDS: { name: string; abbr: string; low: number; high: number }[] = [
	{ name: 'ELF', abbr: 'Band 1', low: 3, high: 30 },
	{ name: 'SLF', abbr: 'Band 2', low: 30, high: 300 },
	{ name: 'ULF', abbr: 'Band 3', low: 300, high: 3000 },
	{ name: 'VLF', abbr: 'Band 4', low: 3000, high: 30000 },
	{ name: 'LF', abbr: 'Band 5', low: 30000, high: 300000 },
	{ name: 'MF', abbr: 'Band 6', low: 300000, high: 3e6 },
	{ name: 'HF', abbr: 'Band 7', low: 3e6, high: 30e6 },
	{ name: 'VHF', abbr: 'Band 8', low: 30e6, high: 300e6 },
	{ name: 'UHF', abbr: 'Band 9', low: 300e6, high: 3e9 }
];

export const ITU_STRIP = ITU_BANDS;

export function ituDesignation(hz: number): string {
	const band = ITU_BANDS.find((b) => hz >= b.low && hz < b.high);
	return band ? `${band.name} · ${band.abbr}` : '—';
}

export function fmtDateTime(iso: string): string {
	const d = new Date(iso);
	if (Number.isNaN(d.getTime())) return iso;
	return d.toLocaleString(undefined, {
		year: 'numeric',
		month: 'short',
		day: 'numeric',
		hour: '2-digit',
		minute: '2-digit'
	});
}

/** datetime-local input value (local time) for an ISO timestamp. */
export function toLocalInput(iso: string): string {
	const d = new Date(iso);
	if (Number.isNaN(d.getTime())) return '';
	const pad = (n: number) => n.toString().padStart(2, '0');
	return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
