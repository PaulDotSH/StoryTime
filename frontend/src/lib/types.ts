/** Shapes returned by the backend API. */

export type Role = 'unconfirmed' | 'user' | 'admin';
export type StoryStatus = 'open' | 'finished' | 'abandoned' | 'removed' | 'pending';
export type Sort = 'hot' | 'new' | 'top' | 'closing' | 'finished';

export interface Me {
	id: number;
	username: string;
	email: string;
	role: Role;
	karma: number;
	plot_points: number;
	created_at: string;
}

export interface PlaceSummary {
	slug: string;
	description: string;
}

export interface Tag {
	id: number;
	name: string;
}

export interface Place {
	slug: string;
	description: string;
	rules: string;
	owner: string;
	require_approval: boolean;
	created_at: string;
	open_stories: number;
	tags: Tag[];
	moderators: string[];
	my_perms: number;
}

export interface StoryCard {
	id: string;
	title: string;
	place: string;
	author: string;
	status: StoryStatus;
	parts: number;
	max_parts: number;
	next_canon_at: string | null;
	score: number;
	comments: number;
	excerpt: string;
	candidates: number;
	tags: string[];
}

export interface Page<T, C = string> {
	items: T[];
	next: C | null;
}

export interface Part {
	id: string;
	author: string;
	body: string;
	depth: number;
	score: number;
	is_final: boolean;
	created_at: string;
	edited_at: string | null;
	comments: number;
	removed: boolean;
	my_vote: number | null;
}

export interface StoryView {
	id: string;
	title: string;
	place: string;
	author: string;
	status: StoryStatus;
	created_at: string | null;
	score: number;
	comments: number;
	tags: string[];
	canon: Part[];
	max_parts: number;
	ending_allowed_from_part: number;
	next_canon_at: string | null;
	round_part: number | null;
	candidates: number;
}

export interface Comment {
	id: string;
	author: string | null;
	body: string | null;
	deleted: boolean;
	score: number;
	replies: number;
	created_at: string;
	edited_at: string | null;
	my_vote: number | null;
}

export type NotificationKind =
	| 'comment_reply'
	| 'snippet_canon'
	| 'story_finished'
	| 'place_transferred'
	| 'badge_earned'
	| 'snippet_comment'
	| 'post_approved'
	| 'post_rejected'
	| 'content_removed'
	| 'moderator_added'
	| 'place_banned'
	| 'plot_points_bought'
	| 'refund_flagged';

export interface Notification {
	id: number;
	kind: NotificationKind;
	data: Record<string, unknown>;
	read_at: string | null;
	created_at: string;
}

export interface Badge {
	id: number;
	name: string;
	image: string;
	description: string;
	color: string;
}

export interface ShopBadge extends Badge {
	price: number | null;
	shop_description: string;
}

export interface PlotPointPack {
	id: string;
	points: number;
	/** In the currency's minor unit (cents). */
	price: number;
}

export interface PlotPointPacks {
	enabled: boolean;
	currency: string;
	packs: PlotPointPack[];
}

export interface CheckoutStatus {
	credited: boolean;
	points: number | null;
	plot_points: number;
}

export interface Profile {
	username: string;
	is_admin: boolean;
	karma: number;
	created_at: string;
	stories: number;
	canon_parts: number;
	badges: (Badge & { earned_at: string })[];
	owned_places: string[];
}

export interface WrittenPart {
	id: string;
	story_id: string;
	story_title: string;
	place: string;
	part: number;
	excerpt: string;
	score: number;
	is_canon: boolean;
	is_final: boolean;
	comments: number;
	created_at: string;
}

export interface WrittenComment {
	id: string;
	snippet_id: string;
	story_id: string;
	story_title: string;
	body: string;
	score: number;
	created_at: string;
}

export interface LedgerEntry {
	id: number;
	delta: number;
	reason: 'purchase' | 'badge' | 'award' | 'refund' | 'admin';
	ref: string | null;
	created_at: string;
}

export interface QueueItem {
	snippet_id: string;
	story_id: string;
	story_title: string;
	kind: 'story' | 'continuation';
	author: string;
	body: string;
	created_at: string;
}

export interface Moderator {
	username: string;
	perms: number;
}

export interface Ban {
	username: string;
	until: string | null;
	reason: string;
}

/** Moderator permission bitflags (src/places.rs). */
export const PERMS = {
	EDIT_PLACE: 1,
	MANAGE_TAGS: 2,
	REMOVE_CONTENT: 4,
	BAN_USERS: 8,
	APPROVE_POSTS: 16
} as const;
export const PERM_LABELS: [number, string][] = [
	[PERMS.EDIT_PLACE, 'Edit description and rules'],
	[PERMS.MANAGE_TAGS, 'Manage tags'],
	[PERMS.REMOVE_CONTENT, 'Remove posts and comments'],
	[PERMS.BAN_USERS, 'Ban users'],
	[PERMS.APPROVE_POSTS, 'Approve posts']
];
