import { canUsePersonal, ensureAuth, isNoAccess } from './auth.svelte';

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

export type BandRating = 'poor' | 'fair' | 'good' | 'excellent';

export interface ShortwaveBand {
	id: number;
	name: string;
	freq_low_hz: number;
	freq_high_hz: number;
	mode: string;
	note: string;
	day_rating: BandRating;
	night_rating: BandRating;
	propagation_note: string;
}

export interface SunspotMonth {
	year: number;
	month: number;
	value: number;
	definitive: boolean;
}

export interface CurrentConditions {
	sfi: number | null;
	sfi_time: string | null;
	sunspot_number: number | null;
	sunspot_month: string | null;
	kp: number | null;
	kp_time: string | null;
	a_index: number | null;
	a_time: string | null;
	interpretation: string[];
}

export interface PropagationReport {
	sunspots: SunspotMonth[];
	sunspot_source: string;
	current: CurrentConditions | null;
	fetched_at_unix: number | null;
	stale: boolean;
	error: string | null;
}

export interface SolarState {
	at_unix: number;
	latitude: number;
	longitude: number;
	elevation_deg: number;
	azimuth_deg: number;
	phase: 'day' | 'night' | 'greyline';
	is_day: boolean;
	greyline: boolean;
	sunrise_unix: number | null;
	sunset_unix: number | null;
}

export type NotableCategory = 'amateur' | 'time_space' | 'aviation_marine' | 'utility';

export interface NotableFrequency {
	id: number;
	slug: string;
	name: string;
	freq_hz: number;
	mode: string;
	category: NotableCategory;
	location: string;
	description: string;
	schedule: string;
	/** Approximate transmitter location (WGS84), when known. */
	latitude: number | null;
	longitude: number | null;
	/** ISO yyyy-mm-dd the station left the air; null while live. */
	retired_as_of: string | null;
	/** 'seed' = from data/notable.csv; 'user' = overlay/CRUD layer. */
	source: string;
	locked: number;
	deleted: number;
}

export interface Mode {
	id: number;
	slug: string;
	name: string;
	abbreviation: string;
	category: string;
	bandwidth: string;
	where_used: string;
	description: string;
	demodulator: string;
	notes: string;
	source: string;
	locked: number;
	deleted: number;
}

export type ReferenceCategory = 'callsign' | 'regulators' | 'propagation' | 'listening' | 'software';

export const REFERENCE_CATEGORIES: { id: ReferenceCategory; label: string }[] = [
	{ id: 'callsign', label: 'Callsign lookup' },
	{ id: 'regulators', label: 'Regulators & band plans' },
	{ id: 'propagation', label: 'Propagation & space weather' },
	{ id: 'listening', label: 'Listening online' },
	{ id: 'software', label: 'Software & directories' }
];

export function referenceCategoryLabel(category: string): string {
	return REFERENCE_CATEGORIES.find((c) => c.id === category)?.label ?? category;
}

export interface ExternalReference {
	id: number;
	slug: string;
	title: string;
	publisher: string;
	url: string;
	authority: string;
	last_checked: string;
	category: ReferenceCategory;
	source: string;
	locked: number;
	deleted: number;
}

export interface Country {
	id: number;
	code: string;
	name: string;
	region: string;
	regulator: string;
	reference_url: string;
	notes: string;
	source: string;
	locked: number;
	deleted: number;
}

export type GlossaryCategory =
	| 'radio-basics'
	| 'modes-signals'
	| 'antennas-propagation'
	| 'digital-software'
	| 'geography';

export const GLOSSARY_CATEGORIES: { id: GlossaryCategory; label: string }[] = [
	{ id: 'radio-basics', label: 'Radio basics' },
	{ id: 'modes-signals', label: 'Modes & signals' },
	{ id: 'antennas-propagation', label: 'Antennas & propagation' },
	{ id: 'digital-software', label: 'Digital & software' },
	{ id: 'geography', label: 'Geography' }
];

export function glossaryCategoryLabel(category: string): string {
	return GLOSSARY_CATEGORIES.find((c) => c.id === category)?.label ?? category;
}

export interface GlossaryTerm {
	id: number;
	slug: string;
	term: string;
	category: GlossaryCategory;
	definition: string;
	/** Semicolon-separated slugs of related terms. */
	see_also: string;
	source: string;
	locked: number;
	deleted: number;
}

export type GlossaryInput = Omit<GlossaryTerm, 'id' | 'source' | 'locked' | 'deleted'>;

export type CodeKind = 'phonetic' | 'morse' | 'qcode' | 'numeric' | 'tencode';

export interface CodeEntry {
	id: number;
	slug: string;
	kind: CodeKind;
	code: string;
	meaning: string;
	detail: string;
	sort_order: number;
	source: string;
	locked: number;
	deleted: number;
}

export type CodeInput = Omit<CodeEntry, 'id' | 'source' | 'locked' | 'deleted'>;
export type ReferenceInput = Omit<ExternalReference, 'id' | 'source' | 'locked' | 'deleted'>;

export type NotableInput = Omit<NotableFrequency, 'id' | 'source' | 'locked' | 'deleted'>;

export interface HomeLocation {
	label: string;
	latitude: number;
	longitude: number;
	grid: string;
	/** Which layer answered: the viewer's own home, or the
	 * instance default they inherit when they have not set one. */
	source: 'personal' | 'default';
	/** Default only: admin opt-in to show it to anonymous
	 * visitors as a public reference point. Personal homes are
	 * never public. */
	is_public: boolean;
}

export interface HomeInput {
	label: string;
	latitude: number | null;
	longitude: number | null;
	grid: string | null;
	is_public?: boolean;
}

/** GET /api/me/home: personal, instance default, and effective
 * (personal ?? default) so the UI can label an inherited fallback. */
export interface MyHomeState {
	personal: HomeLocation | null;
	default: HomeLocation | null;
	effective: HomeLocation | null;
	source: 'personal' | 'default' | null;
}

export interface Repeater {
	id: number;
	slug: string;
	callsign: string;
	output_freq_hz: number;
	offset_hz: number;
	input_freq_hz: number;
	tone_hz: number | null;
	mode: string;
	city: string;
	province_state: string;
	country: string;
	latitude: number | null;
	longitude: number | null;
	sponsor: string;
	notes: string;
	retired_as_of: string | null;
	source: string;
	locked: number;
	deleted: number;
	/** From home location, when both home and coordinates are set. */
	distance_km: number | null;
	bearing_deg: number | null;
}

export type RepeaterInput = Omit<
	Repeater,
	'id' | 'input_freq_hz' | 'source' | 'locked' | 'deleted' | 'distance_km' | 'bearing_deg'
>;

export interface RepeaterImportResult {
	format: string;
	added: number;
	updated: number;
	skipped: number;
	errors: string[];
}

export interface CollectionStatus {
	name: string;
	file: string;
	overlay_file: string;
	rows: number;
	user_rows: number;
	tombstoned: number;
	differing_rows: number;
	dirty: boolean;
	last_export_unix: number | null;
	last_reload_unix: number | null;
}

export interface CollectionDiff {
	added: string[];
	updated: string[];
	removed: string[];
	unchanged: number;
}

export const NOTABLE_CATEGORIES: { id: NotableCategory; label: string; color: string }[] = [
	{ id: 'amateur', label: 'Amateur Radio', color: '#22d3ee' },
	{ id: 'time_space', label: 'Time & Satellites', color: '#34d399' },
	{ id: 'aviation_marine', label: 'Aviation & Marine', color: '#60a5fa' },
	{ id: 'utility', label: 'Utility & ISM', color: '#a78bfa' }
];

export function notableCategoryLabel(category: NotableCategory): string {
	return NOTABLE_CATEGORIES.find((c) => c.id === category)?.label ?? category;
}

export function notableCategoryColor(category: NotableCategory): string {
	return NOTABLE_CATEGORIES.find((c) => c.id === category)?.color ?? '#94a3b8';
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
	latitude: number | null;
	longitude: number | null;
	/** null = personal entry; set = club logbook entry (Phase B). */
	club_id: number | null;
	author_sub: string | null;
	/** Present on club/shared log responses. */
	author_username?: string;
	author_display_name?: string;
}

export type LogInput = Omit<
	LogEntry,
	'id' | 'club_id' | 'author_sub' | 'author_username' | 'author_display_name'
>;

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

export class ApiError extends Error {
	constructor(
		public status: number,
		message: string
	) {
		super(message);
	}
}

async function getJson<T>(url: string): Promise<T> {
	const res = await fetch(url);
	if (!res.ok) throw new ApiError(res.status, `${url}: ${res.status} ${await res.text()}`);
	return (await res.json()) as T;
}

/** Banner text for a failed page load. A 401/403 means the
 * backend is up and correctly refusing — never claim it is down. */
export function loadErrorMessage(e: unknown): string {
	if (e instanceof ApiError && (e.status === 401 || e.status === 403)) {
		// Signed in but not granted Bandscope yet is not a login
		// problem: say so instead of sending them to sign in again.
		if (isNoAccess()) {
			return 'You have not been granted access to this application yet — an administrator must grant your account a Bandscope role in Janus. The public reference pages still work.';
		}
		return 'That data needs a login — sign in with Janus to see it.';
	}
	const detail = e instanceof Error ? e.message : String(e);
	return `Could not load from the API: ${detail}. Is the backend running?`;
}

export const fetchAllocations = () => getJson<Allocation[]>('/api/allocations');
export const fetchReceivers = () => getJson<Receiver[]>('/api/receivers');
export const fetchShortwaveBands = () => getJson<ShortwaveBand[]>('/api/shortwave-bands');
export const fetchPropagation = () => getJson<PropagationReport>('/api/propagation');
export const fetchSolar = (latitude: number, longitude: number) =>
	getJson<SolarState>(`/api/propagation/solar?latitude=${latitude}&longitude=${longitude}`);
export const fetchNotable = (includeDeleted = false) =>
	getJson<NotableFrequency[]>(`/api/notable${includeDeleted ? '?include_deleted=1' : ''}`);
export const fetchGlossary = (includeDeleted = false) =>
	getJson<GlossaryTerm[]>(`/api/glossary${includeDeleted ? '?include_deleted=1' : ''}`);
export const fetchModes = () => getJson<Mode[]>('/api/modes');
export const fetchCodes = (includeDeleted = false) =>
	getJson<CodeEntry[]>(`/api/codes${includeDeleted ? '?include_deleted=1' : ''}`);
export const fetchReferences = (includeDeleted = false) =>
	getJson<ExternalReference[]>(`/api/references${includeDeleted ? '?include_deleted=1' : ''}`);
export const fetchCountries = () => getJson<Country[]>('/api/countries');
export const fetchCollections = () => getJson<CollectionStatus[]>('/api/settings/collections');
/** The instance default home (Settings, admin-set). Anonymous
 * visitors receive it only when an admin marked it a public
 * reference point; otherwise the backend answers null. */
export async function fetchDefaultHome(): Promise<HomeLocation | null> {
	const res = await fetch('/api/settings/home');
	if (!res.ok) return null;
	return (await res.json()) as HomeLocation | null;
}

export const fetchMyHome = () => getJson<MyHomeState>('/api/me/home');

/** The viewer's effective home for guide/regions/repeaters:
 * personal ?? instance default. Anonymous visitors get the
 * default only when it is a public reference point, else null
 * (pages fall back to an estimate / no pin, no 401 noise). */
export async function fetchHome(): Promise<HomeLocation | null> {
	await ensureAuth();
	if (canUsePersonal()) {
		try {
			return (await fetchMyHome()).effective;
		} catch {
			return null;
		}
	}
	return fetchDefaultHome();
}
export const fetchRepeaters = (includeDeleted = false) =>
	getJson<Repeater[]>(`/api/repeaters${includeDeleted ? '?include_deleted=1' : ''}`);

/** Personal logbook for public pages (explorer markers, regions
 * pins): empty for anonymous Janus visitors instead of a 401.
 * The logbook page itself uses fetchLog and shows a login wall. */
export async function fetchPersonalLog(): Promise<LogEntry[]> {
	await ensureAuth();
	if (!canUsePersonal()) return [];
	return fetchLog();
}

export function fetchLog(params: { q?: string; mode?: string } = {}): Promise<LogEntry[]> {
	const qs = new URLSearchParams();
	if (params.q) qs.set('q', params.q);
	if (params.mode) qs.set('mode', params.mode);
	const suffix = qs.toString() ? `?${qs}` : '';
	return getJson<LogEntry[]>(`/api/log${suffix}`);
}

function csrfHeader(): Record<string, string> {
	const match = document.cookie.match(/(?:^|;\s*)bandscope_csrf=([^;]*)/);
	return match ? { 'x-csrf-token': decodeURIComponent(match[1]) } : {};
}

async function sendJson<T>(url: string, method: string, body?: unknown): Promise<T> {
	const res = await fetch(url, {
		method,
		headers: { 'content-type': 'application/json', ...csrfHeader() },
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
	// Club actions can create notifications (for other people, and
	// occasionally clear the way for our own badge); nudge the bell
	// to refresh now instead of at its next poll.
	if (url.startsWith('/api/clubs')) {
		window.dispatchEvent(new CustomEvent('bandscope:notifications-refresh'));
	}
	if (res.status === 204) return undefined as T;
	return (await res.json()) as T;
}

export const createLog = (input: LogInput) => sendJson<LogEntry>('/api/log', 'POST', input);
export const updateLog = (id: number, input: LogInput) =>
	sendJson<LogEntry>(`/api/log/${id}`, 'PUT', input);
export const deleteLog = (id: number) => sendJson<void>(`/api/log/${id}`, 'DELETE');

export const createGlossary = (input: GlossaryInput) =>
	sendJson<GlossaryTerm>('/api/glossary', 'POST', input);
export const updateGlossary = (slug: string, input: GlossaryInput) =>
	sendJson<GlossaryTerm>(`/api/glossary/${encodeURIComponent(slug)}`, 'PUT', input);
export const deleteGlossary = (slug: string) =>
	sendJson<void>(`/api/glossary/${encodeURIComponent(slug)}`, 'DELETE');
export const restoreGlossary = (slug: string) =>
	sendJson<GlossaryTerm>(`/api/glossary/${encodeURIComponent(slug)}/restore`, 'POST');

export const createCode = (input: CodeInput) => sendJson<CodeEntry>('/api/codes', 'POST', input);
export const updateCode = (slug: string, input: CodeInput) =>
	sendJson<CodeEntry>(`/api/codes/${encodeURIComponent(slug)}`, 'PUT', input);
export const deleteCode = (slug: string) =>
	sendJson<void>(`/api/codes/${encodeURIComponent(slug)}`, 'DELETE');
export const restoreCode = (slug: string) =>
	sendJson<CodeEntry>(`/api/codes/${encodeURIComponent(slug)}/restore`, 'POST');

export const createReference = (input: ReferenceInput) =>
	sendJson<ExternalReference>('/api/references', 'POST', input);
export const updateReference = (slug: string, input: ReferenceInput) =>
	sendJson<ExternalReference>(`/api/references/${encodeURIComponent(slug)}`, 'PUT', input);
export const deleteReference = (slug: string) =>
	sendJson<void>(`/api/references/${encodeURIComponent(slug)}`, 'DELETE');
export const restoreReference = (slug: string) =>
	sendJson<ExternalReference>(`/api/references/${encodeURIComponent(slug)}/restore`, 'POST');

export const createNotable = (input: NotableInput) =>
	sendJson<NotableFrequency>('/api/notable', 'POST', input);
export const updateNotable = (slug: string, input: NotableInput) =>
	sendJson<NotableFrequency>(`/api/notable/${encodeURIComponent(slug)}`, 'PUT', input);
export const deleteNotable = (slug: string) =>
	sendJson<void>(`/api/notable/${encodeURIComponent(slug)}`, 'DELETE');
export const restoreNotable = (slug: string) =>
	sendJson<NotableFrequency>(`/api/notable/${encodeURIComponent(slug)}/restore`, 'POST');

/** Admin: set/clear the instance default home. */
export const setHome = (input: HomeInput) =>
	sendJson<HomeLocation>('/api/settings/home', 'PUT', input);
export const clearHome = () => sendJson<void>('/api/settings/home', 'DELETE');

/** Personal: set/clear my own home. Both answer the full state,
 * so clearing shows the default fallback immediately. */
export const setMyHome = (input: HomeInput) =>
	sendJson<MyHomeState>('/api/me/home', 'PUT', input);
export const clearMyHome = () => sendJson<MyHomeState>('/api/me/home', 'DELETE');

export const createRepeater = (input: RepeaterInput) =>
	sendJson<Repeater>('/api/repeaters', 'POST', input);
export const updateRepeater = (slug: string, input: RepeaterInput) =>
	sendJson<Repeater>(`/api/repeaters/${encodeURIComponent(slug)}`, 'PUT', input);
export const deleteRepeater = (slug: string) =>
	sendJson<void>(`/api/repeaters/${encodeURIComponent(slug)}`, 'DELETE');
export const restoreRepeater = (slug: string) =>
	sendJson<Repeater>(`/api/repeaters/${encodeURIComponent(slug)}/restore`, 'POST');
export const importRepeaters = (csv: string) =>
	sendJson<RepeaterImportResult>('/api/repeaters/import', 'POST', { csv });

export interface ReloadResult {
	results: { collection: string; preview: boolean; diff: CollectionDiff }[];
}
export const settingsReload = (collection: string | null, preview: boolean) =>
	sendJson<ReloadResult>('/api/settings/reload', 'POST', { collection, preview });
export const settingsReset = (collection: string | null) =>
	sendJson<{ results: { collection: string; rows: number }[] }>('/api/settings/reset', 'POST', {
		collection
	});
export const settingsExport = (collection: string | null, mode: 'overlay' | 'seed') =>
	sendJson<{ results: { collection: string; mode: string; path: string; rows_written: number; skipped?: boolean }[] }>(
		'/api/settings/export',
		'POST',
		{ collection, mode }
	);

// ---------- backend migration wizard (Settings; admin-only) ----------

export interface BackendStatus {
	current: { backend: string; display: string };
	maintenance: boolean;
}

export interface BackendTarget {
	kind: 'postgres' | 'sqlite';
	host: string;
	port: number;
	database: string;
	schema: string;
	username: string;
	password: string;
	sqlite_path: string;
}

export interface BackendMigrationResult {
	ok: boolean;
	counts: { table: string; rows: number }[];
	target: string;
	env_assignment: string;
	env_assignment_masked: string;
	warnings: string[];
}

export const fetchBackendStatus = () => getJson<BackendStatus>('/api/settings/backend');
export const backendTest = (target: BackendTarget) =>
	sendJson<{ ok: boolean; target: string }>('/api/settings/backend/test', 'POST', { target });
export const backendMigrate = (target: BackendTarget, wipe: boolean, confirm: string) =>
	sendJson<BackendMigrationResult>('/api/settings/backend/migrate', 'POST', {
		target,
		wipe,
		confirm
	});

// ---------- clubs (Phase B; Janus mode only) ----------

export interface ClubMember {
	user_sub: string;
	username: string;
	display_name: string;
	colour: string;
	role: 'owner' | 'member';
	status: 'active' | 'inactive';
	member_since: string;
	/** null when the viewer may not see it (not an active member). */
	share_logbook: boolean | null;
	joined_at: number;
}

export interface ClubSummary {
	id: number;
	slug: string;
	name: string;
	about: string;
	website_url: string;
	created_by_sub: string;
	created_at: number;
	member_count: number;
	active_member_count: number;
	my_role: 'owner' | 'member' | null;
	my_status: 'active' | 'inactive' | null;
	my_pending_request: boolean;
}

export interface JoinRequest {
	id: number;
	user_sub: string;
	message: string;
	created_at: number;
	username: string;
	display_name: string;
}

export interface ClubDetail extends Omit<ClubSummary, 'my_role' | 'my_status'> {
	members: ClubMember[];
	my_membership: ClubMember | null;
	shared_logbooks: ClubMember[];
	join_requests: JoinRequest[];
}

export interface ClubUser {
	sub: string;
	username: string;
	display_name: string;
	colour: string;
}

export const fetchClubs = () => getJson<ClubSummary[]>('/api/clubs');
export const fetchClub = (slug: string) =>
	getJson<ClubDetail>(`/api/clubs/${encodeURIComponent(slug)}`);
export const createClub = (input: {
	name: string;
	slug?: string;
	about: string;
	website_url: string;
}) => sendJson<ClubDetail>('/api/clubs', 'POST', input);
export const updateClub = (
	slug: string,
	input: { name: string; about: string; website_url: string }
) => sendJson<ClubDetail>(`/api/clubs/${encodeURIComponent(slug)}`, 'PUT', input);
export const deleteClub = (slug: string) =>
	sendJson<void>(`/api/clubs/${encodeURIComponent(slug)}`, 'DELETE');
export const requestToJoin = (slug: string, message: string) =>
	sendJson<{ id: number; status: string }>(
		`/api/clubs/${encodeURIComponent(slug)}/join-requests`,
		'POST',
		{ message }
	);
export const decideJoinRequest = (slug: string, id: number, approve: boolean) =>
	sendJson<ClubDetail>(
		`/api/clubs/${encodeURIComponent(slug)}/join-requests/${id}/${approve ? 'approve' : 'decline'}`,
		'POST'
	);
export const fetchClubUsers = () => getJson<ClubUser[]>('/api/club-users');
// Send the picker's stable user_sub, not the username: usernames
// can change or collide across identity sources, subs cannot.
export const addClubMember = (slug: string, userSub: string, memberSince?: string) =>
	sendJson<ClubDetail>(`/api/clubs/${encodeURIComponent(slug)}/members`, 'POST', {
		user_sub: userSub,
		member_since: memberSince || undefined
	});
export const removeClubMember = (slug: string, sub: string) =>
	sendJson<ClubDetail>(
		`/api/clubs/${encodeURIComponent(slug)}/members/${encodeURIComponent(sub)}`,
		'DELETE'
	);
export const setClubMemberStatus = (slug: string, sub: string, status: 'active' | 'inactive') =>
	sendJson<ClubDetail>(
		`/api/clubs/${encodeURIComponent(slug)}/members/${encodeURIComponent(sub)}`,
		'PUT',
		{ status }
	);
export const leaveClub = (slug: string) =>
	sendJson<void>(`/api/clubs/${encodeURIComponent(slug)}/leave`, 'POST');
export const setClubShare = (slug: string, shareLogbook: boolean) =>
	sendJson<ClubDetail>(`/api/clubs/${encodeURIComponent(slug)}/share`, 'PUT', {
		share_logbook: shareLogbook
	});
export const fetchClubLog = (slug: string) =>
	getJson<LogEntry[]>(`/api/clubs/${encodeURIComponent(slug)}/log`);
export const createClubLog = (slug: string, input: LogInput) =>
	sendJson<LogEntry>(`/api/clubs/${encodeURIComponent(slug)}/log`, 'POST', input);
export const updateClubLog = (slug: string, id: number, input: LogInput) =>
	sendJson<LogEntry>(`/api/clubs/${encodeURIComponent(slug)}/log/${id}`, 'PUT', input);
export const deleteClubLog = (slug: string, id: number) =>
	sendJson<void>(`/api/clubs/${encodeURIComponent(slug)}/log/${id}`, 'DELETE');
export const fetchSharedLog = (slug: string, sub: string) =>
	getJson<LogEntry[]>(
		`/api/clubs/${encodeURIComponent(slug)}/shared/${encodeURIComponent(sub)}/log`
	);

// ---------- notifications (bell inbox; Janus mode) ----------

export interface NotificationItem {
	id: number;
	kind: string;
	title: string;
	body: string;
	link_url: string;
	actor_sub: string | null;
	actor_name: string;
	club_id: number | null;
	read_at: number | null;
	created_at: number;
}

export interface NotificationPage {
	notifications: NotificationItem[];
	unread_count: number;
	total: number;
	limit: number;
	offset: number;
}

export const fetchNotifications = (limit = 30, offset = 0) =>
	getJson<NotificationPage>(`/api/notifications?limit=${limit}&offset=${offset}`);
export const markNotificationRead = (id: number) =>
	sendJson<{ notification: NotificationItem; unread_count: number }>(
		`/api/notifications/${id}/read`,
		'POST'
	);
export const markAllNotificationsRead = () =>
	sendJson<{ marked_read: number; unread_count: number }>('/api/notifications/read-all', 'POST');
export const deleteNotification = (id: number) =>
	sendJson<void>(`/api/notifications/${id}`, 'DELETE');
