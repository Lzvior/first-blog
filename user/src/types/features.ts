export type GalleryCategory = "ai" | "game";

export interface GalleryWork {
	id: string;
	title: string;
	alt: string;
	caption?: string;
	src: string;
	category: GalleryCategory;
	date: string;
	tags?: string[];
	width?: number;
	height?: number;
	accent?: string;
}

export interface GalleryData {
	schemaVersion: number;
	works: GalleryWork[];
}

export interface MusicLyrics {
	original: string;
	translation?: string;
}

export interface MusicTrack {
	id: string;
	title: string;
	artist: string;
	album?: string;
	source?: string;
	audioUrl: string;
	cover?: string;
	duration?: number;
	lyrics?: MusicLyrics;
	tags?: string[];
}

export interface MusicPlaylist {
	id: string;
	title: string;
	description?: string;
	cover?: string;
	order?: number;
	tracks?: MusicTrack[];
	provider?: "managed" | "meting";
	meting?: {
		server: string;
		type: string;
		id: string;
	};
}

export interface MusicData {
	schemaVersion: number;
	playlists: MusicPlaylist[];
}

export type AcgStatus =
	| "watching"
	| "completed"
	| "planned"
	| "paused"
	| "playing"
	| "on-hold"
	| "dropped";

export interface AcgEntry {
	id: string;
	title: string;
	originalTitle?: string;
	cover?: string;
	status: AcgStatus;
	current?: number;
	total?: number;
	unit?: string;
	rating?: number;
	comment?: string;
	tags?: string[];
	link?: string;
	platform?: string;
	hours?: number;
	updatedAt?: string;
	nextEpisodeAt?: string;
	reset?: {
		timezone: string;
		hour: number;
		minute: number;
	};
}

export interface AcgData {
	schemaVersion: number;
	anime: AcgEntry[];
	games: AcgEntry[];
}

export type MascotMode = "snow-dragon" | "custom";
export type MascotExpression =
	| "idle"
	| "happy"
	| "shy"
	| "pout"
	| "surprised"
	| "tired"
	| "proud"
	| "eating";

export interface MascotPortalTarget {
	label: string;
	url: string;
}

export interface MascotLines {
	greet?: string[];
	pat?: string[];
	patMax?: string[];
	feed?: string[];
	portal?: string[];
	rest?: string[];
}

export interface MascotConfig {
	enabled: boolean;
	mode: MascotMode;
	customImage?: string;
	anchor?: "bottom-right" | "bottom-left" | "top-right" | "top-left";
	offsetX?: number;
	offsetY?: number;
	size?: number;
	lines?: MascotLines;
	interactions?: {
		gaze?: boolean;
		pat?: boolean;
		feed?: boolean;
		portal?: boolean;
	};
	portalTargets?: MascotPortalTarget[];
	cooldowns?: {
		patMs?: number;
		feedMs?: number;
	};
}
