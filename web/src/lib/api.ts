export type Lane = 'amateur' | 'broadcast' | 'aviation_marine' | 'time_space' | 'utility';

export interface Allocation {
	id: number;
	name: string;
	lane: Lane;
	freq_low_hz: number;
	freq_high_hz: number;
	modes: string;
	description: string;
	region: string;
}

export interface ReceiverRange {
	label: string;
	freq_low_hz: number;
	freq_high_hz: number;
}

export interface Receiver {
	id: number;
	name: string;
	notes: string;
	ranges: ReceiverRange[];
}

export interface LogEntry {
	id: number;
	heard_at: string;
	freq_hz: number;
	mode: string;
	station: string;
	rst: string;
	receiver: string;
	antenna: string;
	notes: string;
}

export type LogInput = Omit<LogEntry, 'id'>;

export const LANES: { id: Lane; label: string; color: string }[] = [
	{ id: 'amateur', label: 'Amateur Radio', color: '#22d3ee' },
	{ id: 'broadcast', label: 'Broadcast (AM / SW / FM / TV)', color: '#f59e0b' },
	{ id: 'aviation_marine', label: 'Aviation & Marine', color: '#60a5fa' },
	{ id: 'time_space', label: 'Time, Weather & Space', color: '#34d399' },
	{ id: 'utility', label: 'Utility, Land Mobile & ISM', color: '#a78bfa' }
];

export function laneColor(lane: Lane): string {
	return LANES.find((l) => l.id === lane)?.color ?? '#94a3b8';
}

export function laneLabel(lane: Lane): string {
	return LANES.find((l) => l.id === lane)?.label ?? lane;
}

async function getJson<T>(url: string): Promise<T> {
	const res = await fetch(url);
	if (!res.ok) throw new Error(`${url}: ${res.status} ${await res.text()}`);
	return (await res.json()) as T;
}

export const fetchAllocations = () => getJson<Allocation[]>('/api/allocations');
export const fetchReceivers = () => getJson<Receiver[]>('/api/receivers');

export function fetchLog(params: { q?: string; mode?: string } = {}): Promise<LogEntry[]> {
	const qs = new URLSearchParams();
	if (params.q) qs.set('q', params.q);
	if (params.mode) qs.set('mode', params.mode);
	const suffix = qs.toString() ? `?${qs}` : '';
	return getJson<LogEntry[]>(`/api/log${suffix}`);
}

async function sendJson<T>(url: string, method: string, body?: unknown): Promise<T> {
	const res = await fetch(url, {
		method,
		headers: { 'content-type': 'application/json' },
		body: body === undefined ? undefined : JSON.stringify(body)
	});
	if (!res.ok) {
		let message = `${res.status}`;
		try {
			const data = (await res.json()) as { error?: string };
			if (data.error) message = data.error;
		} catch {
			/* keep status */
		}
		throw new Error(message);
	}
	if (res.status === 204) return undefined as T;
	return (await res.json()) as T;
}

export const createLog = (input: LogInput) => sendJson<LogEntry>('/api/log', 'POST', input);
export const updateLog = (id: number, input: LogInput) =>
	sendJson<LogEntry>(`/api/log/${id}`, 'PUT', input);
export const deleteLog = (id: number) => sendJson<void>(`/api/log/${id}`, 'DELETE');
