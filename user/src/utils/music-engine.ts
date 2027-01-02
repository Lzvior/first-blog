/**
 * 冬日音乐屋播放引擎（Rust/WASM 核心 + 浏览器 Web Audio）。
 *
 * 设计：
 * - 歌词解析/当前行定位、播放队列步进、EQ 预设来自 Rust/WASM（public/wasm/blog_wasm.js）；
 * - 浏览器只负责音频元素与 Web Audio 节点连接；
 * - 保持 window.__fireflyMusic 单例与 fm:* 事件不变，动态岛、移动底栏、悬浮歌词无需改动；
 * - 同源/CORS 允许的音频才接入 Web Audio 图；跨域无 CORS 的音源直接播放并停用 EQ/频谱。
 */
import { url as formatUrl } from "@/utils/url-utils";

interface EngineTrack {
	id?: string;
	name: string;
	artist: string;
	url: string;
	pic?: string;
	lrc?: string;
	translation?: string;
}

interface MetingConfig {
	api?: string;
	server: string;
	type: string;
	id: string;
	auth?: string;
	fallbackApis?: string[];
}

interface ManagerConfig {
	mode: string;
	meting?: MetingConfig;
	localPlaylist?: EngineTrack[];
	managedPlaylist?: EngineTrack[];
	volume: number;
	playMode: string;
	i18n: { noSongs: string; error: string };
}

interface LyricLine {
	time: number;
	text: string;
	translation?: string;
}

interface EqPreset {
	id: string;
	low_hz: number;
	low_gain: number;
	mid_hz: number;
	mid_q: number;
	mid_gain: number;
	high_hz: number;
	high_gain: number;
}

interface EqBands {
	low: number;
	mid: number;
	high: number;
}

interface WasmModule {
	default: () => Promise<unknown>;
	lrc_parse: (original: string, translation: string) => string;
	lrc_active_index: (linesJson: string, timeMs: number) => number;
	music_queue_step: (
		inputJson: string,
		action: string,
		auto: boolean,
		rand: number,
	) => string;
	music_eq_presets: () => string;
}

interface MusicState {
	playlist: EngineTrack[];
	currentIndex: number;
	isPlaying: boolean;
	playMode: number;
	volume: number;
	isMuted: boolean;
	lyrics: LyricLine[];
	lyricsStatus: "loading" | "loaded" | "none" | "failed";
	currentLrcIndex: number;
	initialized: boolean;
	initializing: boolean;
	error: string | null;
	eqPreset: string;
	eqBands: EqBands;
	graphAvailable: boolean;
}

const STORAGE_STATE = "firefly-music-state-v1";
const STORAGE_EQ = "firefly-music-eq-v1";
const SIXTEEN = 16;

function clamp(value: number, min: number, max: number): number {
	return Math.max(min, Math.min(max, value));
}

function formatTime(seconds: number): string {
	if (!Number.isFinite(seconds) || seconds < 0) return "0:00";
	const min = Math.floor(seconds / 60);
	const sec = Math.floor(seconds % 60);
	return `${min}:${String(sec).padStart(2, "0")}`;
}

function readConfig(): ManagerConfig {
	const el = document.getElementById("music-manager-config");
	if (el?.textContent) {
		try {
			return JSON.parse(el.textContent) as ManagerConfig;
		} catch {
			// 配置损坏时使用空配置，由 init 报 noSongs。
		}
	}
	return {
		mode: "local",
		volume: 0.7,
		playMode: "list",
		localPlaylist: [],
		i18n: { noSongs: "暂无歌曲", error: "播放器错误" },
	};
}

const TRANSLATION_MARKER_RE =
	/\b(instrumental|interlude|acoustic|version|remix|live|feat|prod|inst|ver|edit|cover|demo|bonus|intro|outro|solo|short|long|tv\s*size)\b|和声|伴奏|纯音乐|间奏|合唱|念白/i;
const PAREN_TAIL_RE = /\s*[（(]([^（）()]+)[)）]\s*$/;

function scriptFamily(str: string): string {
	if (/[\u3040-\u30ff\u31f0-\u31ff]/.test(str)) return "ja";
	if (/[\uac00-\ud7af]/.test(str)) return "ko";
	if (/[\u3400-\u9fff]/.test(str)) return "zh";
	if (/[a-z]/i.test(str)) return "latin";
	return "other";
}

function isLikelyTranslation(main: string, inner: string): boolean {
	const outer = scriptFamily(main);
	const innerFamily = scriptFamily(inner);
	if (innerFamily === "other" || innerFamily === outer) return false;
	if (outer === "ja") return innerFamily === "zh";
	if (outer === "ko") return innerFamily === "zh" || innerFamily === "ja";
	return true;
}

/** Meting 常见把译文放在行尾括号里；先拆成原文/译文两份 LRC，再交给 Rust 按时间对齐。 */
function splitInlineTranslations(raw: string): {
	original: string;
	translation: string;
} {
	const originals: string[] = [];
	const translations: string[] = [];
	const timeReg = /\[(\d{2}):(\d{2})(?:[.:](\d{2,3}))?\]/g;
	for (const line of raw.split(/\r?\n/)) {
		const times = [...line.matchAll(timeReg)].map((m) => m[0]);
		if (times.length === 0) continue;
		const body = line.replace(timeReg, "").trim();
		if (!body) continue;
		const match = body.match(PAREN_TAIL_RE);
		let main = body;
		let translation = "";
		if (match) {
			const inner = match[1].trim();
			const candidate = body.slice(0, match.index).trim();
			if (
				candidate &&
				inner &&
				!TRANSLATION_MARKER_RE.test(inner) &&
				isLikelyTranslation(candidate, inner)
			) {
				main = candidate;
				translation = inner;
			}
		}
		const prefix = times.join("");
		originals.push(`${prefix}${main}`);
		if (translation) translations.push(`${prefix}${translation}`);
	}
	return {
		original: originals.join("\n"),
		translation: translations.join("\n"),
	};
}

export function bootMusicManager(): void {
	const scope = window as unknown as {
		__fireflyMusic?: Record<string, unknown>;
	};
	if (scope.__fireflyMusic) return;
	const config = readConfig();

	const state: MusicState = {
		playlist: [],
		currentIndex: 0,
		isPlaying: false,
		playMode:
			config.playMode === "random" ? 2 : config.playMode === "one" ? 1 : 0,
		volume: (() => {
			const stored = localStorage.getItem("music-player-volume");
			const parsed = stored === null ? Number.NaN : Number.parseFloat(stored);
			return Number.isFinite(parsed)
				? clamp(parsed, 0, 1)
				: clamp(config.volume ?? 0.7, 0, 1);
		})(),
		isMuted: false,
		lyrics: [],
		lyricsStatus: "loading",
		currentLrcIndex: -1,
		initialized: false,
		initializing: false,
		error: null,
		eqPreset: "crystal",
		eqBands: { low: 0, mid: 0, high: 0 },
		graphAvailable: false,
	};
	try {
		const storedEq = localStorage.getItem(STORAGE_EQ);
		if (storedEq) {
			const parsed = JSON.parse(storedEq) as Partial<{
				preset: string;
				bands: Partial<EqBands>;
			}>;
			if (parsed.preset) state.eqPreset = parsed.preset;
			if (parsed.bands) {
				state.eqBands = {
					low: clamp(Number(parsed.bands.low ?? 0), -12, 12),
					mid: clamp(Number(parsed.bands.mid ?? 0), -12, 12),
					high: clamp(Number(parsed.bands.high ?? 0), -12, 12),
				};
			}
		}
	} catch {
		// 本地 EQ 记录损坏时回退默认预设。
	}

	// ── Rust/WASM ────────────────────────────────────────────
	let wasm: WasmModule | null = null;
	let presets: EqPreset[] = [];
	let wasmReady: Promise<void> | null = null;

	function ensureWasm(): Promise<void> {
		if (wasmReady) return wasmReady;
		wasmReady = (async () => {
			const wasmUrl = formatUrl("/wasm/blog_wasm.js");
			const mod = (await import(
				/* @vite-ignore */ wasmUrl
			)) as unknown as WasmModule;
			await mod.default();
			wasm = mod;
			try {
				presets = JSON.parse(mod.music_eq_presets()) as EqPreset[];
			} catch {
				presets = [];
			}
		})();
		wasmReady.catch(() => {
			wasmReady = null;
		});
		return wasmReady;
	}

	// ── 音频元素 ─────────────────────────────────────────────
	function ensureAudioElement(id: string): HTMLAudioElement {
		let element = document.getElementById(id) as HTMLAudioElement | null;
		if (!element) {
			element = document.createElement("audio");
			element.id = id;
			element.style.display = "none";
			element.preload = "metadata";
			document.body.appendChild(element);
		}
		return element;
	}
	const directAudio = ensureAudioElement("firefly-music-audio");
	let graphAudio: HTMLAudioElement | null = null;
	let activeAudio: HTMLAudioElement = directAudio;
	let audioCtx: AudioContext | null = null;
	let lowShelf: BiquadFilterNode | null = null;
	let peaking: BiquadFilterNode | null = null;
	let highShelf: BiquadFilterNode | null = null;
	let analyser: AnalyserNode | null = null;
	let freqData: Uint8Array<ArrayBuffer> | null = null;

	function isGraphEligible(trackUrl: string): boolean {
		if (!trackUrl) return false;
		try {
			return (
				new URL(trackUrl, window.location.href).origin ===
				window.location.origin
			);
		} catch {
			return false;
		}
	}

	function applyEqToGraph(): void {
		if (!audioCtx || !lowShelf || !peaking || !highShelf) return;
		const preset = presets.find((item) => item.id === state.eqPreset);
		const now = audioCtx.currentTime;
		const lowHz = preset?.low_hz ?? 220;
		const midHz = preset?.mid_hz ?? 1200;
		const highHz = preset?.high_hz ?? 5200;
		lowShelf.frequency.setTargetAtTime(lowHz, now, 0.05);
		lowShelf.gain.setTargetAtTime(state.eqBands.low, now, 0.05);
		peaking.frequency.setTargetAtTime(midHz, now, 0.05);
		peaking.Q.setTargetAtTime(preset?.mid_q ?? 0.9, now, 0.05);
		peaking.gain.setTargetAtTime(state.eqBands.mid, now, 0.05);
		highShelf.frequency.setTargetAtTime(highHz, now, 0.05);
		highShelf.gain.setTargetAtTime(state.eqBands.high, now, 0.05);
	}

	function ensureGraph(): boolean {
		if (audioCtx && graphAudio && analyser) return true;
		try {
			const legacy = window as unknown as {
				webkitAudioContext?: typeof AudioContext;
			};
			const Ctor = window.AudioContext ?? legacy.webkitAudioContext;
			if (!Ctor) return false;
			graphAudio =
				graphAudio ?? ensureAudioElement("firefly-music-graph-audio");
			graphAudio.crossOrigin = "anonymous";
			audioCtx = new Ctor();
			const source = audioCtx.createMediaElementSource(graphAudio);
			lowShelf = audioCtx.createBiquadFilter();
			lowShelf.type = "lowshelf";
			peaking = audioCtx.createBiquadFilter();
			peaking.type = "peaking";
			highShelf = audioCtx.createBiquadFilter();
			highShelf.type = "highshelf";
			analyser = audioCtx.createAnalyser();
			analyser.fftSize = 512;
			analyser.smoothingTimeConstant = 0.78;
			analyser.minDecibels = -90;
			analyser.maxDecibels = -10;
			source.connect(lowShelf);
			lowShelf.connect(peaking);
			peaking.connect(highShelf);
			highShelf.connect(analyser);
			analyser.connect(audioCtx.destination);
			freqData = new Uint8Array(analyser.frequencyBinCount);
			applyEqToGraph();
			state.graphAvailable = true;
			return true;
		} catch {
			audioCtx = null;
			analyser = null;
			freqData = null;
			state.graphAvailable = false;
			return false;
		}
	}

	// ── 事件 ────────────────────────────────────────────────
	function emit(name: string, detail?: unknown): void {
		window.dispatchEvent(new CustomEvent(name, { detail: detail ?? {} }));
	}
	function emitEq(): void {
		emit("fm:eq", {
			preset: state.eqPreset,
			bands: { ...state.eqBands },
			graphAvailable: state.graphAvailable,
		});
	}

	// ── 歌词 ────────────────────────────────────────────────
	let lyricsJson = "[]";
	let lyricsToken = 0;

	function applyLyrics(original: string, translation: string): void {
		if (!wasm) return;
		try {
			const lines = JSON.parse(wasm.lrc_parse(original, translation)) as Array<{
				time_ms: number;
				text: string;
				translation?: string;
			}>;
			state.lyrics = lines.map((line) => ({
				time: line.time_ms / 1000,
				text: line.text,
				...(line.translation ? { translation: line.translation } : {}),
			}));
			lyricsJson = JSON.stringify(lines);
			state.lyricsStatus = state.lyrics.length > 0 ? "loaded" : "none";
		} catch {
			state.lyrics = [];
			lyricsJson = "[]";
			state.lyricsStatus = "failed";
		}
		state.currentLrcIndex = -1;
		emit("fm:lyrics", { lyrics: state.lyrics, status: state.lyricsStatus });
	}

	function isUrlLike(value: string): boolean {
		return (
			/^(https?:)?\/\//.test(value) ||
			value.startsWith("/") ||
			/\.(lrc|txt)(\?|#|$)/i.test(value)
		);
	}

	async function loadLyrics(track: EngineTrack): Promise<void> {
		const token = ++lyricsToken;
		state.lyrics = [];
		state.lyricsStatus = "loading";
		state.currentLrcIndex = -1;
		if (!track.lrc) {
			state.lyricsStatus = "none";
			emit("fm:lyrics", { lyrics: [], status: "none" });
			return;
		}
		try {
			const originalRaw = isUrlLike(track.lrc)
				? await fetch(track.lrc).then((res) => {
						if (!res.ok) throw new Error(`lyrics ${res.status}`);
						return res.text();
					})
				: track.lrc;
			let translationRaw = "";
			if (track.translation) {
				translationRaw = isUrlLike(track.translation)
					? await fetch(track.translation).then((res) =>
							res.ok ? res.text() : "",
						)
					: track.translation;
			}
			if (token !== lyricsToken) return;
			const split = splitInlineTranslations(originalRaw);
			const mergedTranslation = [split.translation, translationRaw]
				.filter(Boolean)
				.join("\n");
			applyLyrics(split.original, mergedTranslation);
		} catch {
			if (token !== lyricsToken) return;
			state.lyrics = [];
			lyricsJson = "[]";
			state.lyricsStatus = "failed";
			emit("fm:lyrics", { lyrics: [], status: "failed" });
		}
	}

	function updateLyricIndex(time: number): void {
		if (!wasm || state.lyrics.length === 0) return;
		const index = wasm.lrc_active_index(lyricsJson, Math.max(0, time) * 1000);
		if (index !== state.currentLrcIndex) {
			state.currentLrcIndex = index;
			emit("fm:lrc-index", { index });
		}
	}

	// ── 状态持久化 ──────────────────────────────────────────
	let persistTimer: number | null = null;
	function persistState(immediate = false): void {
		const write = () => {
			persistTimer = null;
			const track = state.playlist[state.currentIndex];
			if (!track) return;
			try {
				localStorage.setItem(
					STORAGE_STATE,
					JSON.stringify({
						url: track.url,
						time: activeAudio.currentTime || 0,
						playMode: state.playMode,
					}),
				);
			} catch {
				// 存储不可用时忽略
			}
		};
		if (immediate) {
			if (persistTimer !== null) window.clearTimeout(persistTimer);
			write();
		} else if (persistTimer === null) {
			persistTimer = window.setTimeout(write, 1000);
		}
	}

	function persistEq(): void {
		try {
			localStorage.setItem(
				STORAGE_EQ,
				JSON.stringify({ preset: state.eqPreset, bands: state.eqBands }),
			);
		} catch {
			// 忽略
		}
	}

	// ── 播放控制 ────────────────────────────────────────────
	function syncVolume(): void {
		const value = state.isMuted ? 0 : state.volume;
		directAudio.volume = value;
		if (graphAudio) graphAudio.volume = value;
	}

	async function playActive(): Promise<void> {
		if (audioCtx?.state === "suspended") {
			try {
				await audioCtx.resume();
			} catch {
				// 自动播放限制：等待用户手势
			}
		}
		try {
			await activeAudio.play();
			state.isPlaying = true;
			state.error = null;
			emit("fm:play-state", { isPlaying: true });
		} catch {
			state.isPlaying = false;
			emit("fm:play-state", { isPlaying: false });
			emit("fm:error", { message: config.i18n.error });
		}
	}

	function loadTrack(index: number, autoPlay: boolean): void {
		const track = state.playlist[index];
		if (!track) return;
		if (!activeAudio.paused) activeAudio.pause();
		state.currentIndex = index;
		const useGraph = isGraphEligible(track.url) && ensureGraph();
		activeAudio = useGraph && graphAudio ? graphAudio : directAudio;
		if (graphAudio && activeAudio !== graphAudio && !graphAudio.paused)
			graphAudio.pause();
		activeAudio.src = track.url;
		activeAudio.currentTime = 0;
		syncVolume();
		void loadLyrics(track);
		emit("fm:track", { index, track, autoPlay });
		emitEq();
		if (autoPlay) void playActive();
		else {
			state.isPlaying = false;
			emit("fm:play-state", { isPlaying: false });
		}
		persistState(true);
	}

	function togglePlay(): void {
		if (!state.playlist.length) return;
		if (activeAudio.paused) void playActive();
		else {
			activeAudio.pause();
			state.isPlaying = false;
			emit("fm:play-state", { isPlaying: false });
		}
	}

	function stepQueue(action: "next" | "prev" | "cycle", auto = false): number {
		const modeStr =
			state.playMode === 1 ? "one" : state.playMode === 2 ? "random" : "list";
		if (!wasm) return state.currentIndex;
		try {
			const result = JSON.parse(
				wasm.music_queue_step(
					JSON.stringify({
						len: state.playlist.length,
						index: state.currentIndex,
						mode: modeStr,
					}),
					action,
					auto,
					Math.random(),
				),
			) as { index: number | null; mode: string };
			const mode = result.mode === "one" ? 1 : result.mode === "random" ? 2 : 0;
			if (mode !== state.playMode) {
				state.playMode = mode;
				emit("fm:mode", { playMode: mode });
			}
			return result.index ?? state.currentIndex;
		} catch {
			return state.currentIndex;
		}
	}

	function playNext(auto = false): void {
		if (!state.playlist.length) return;
		const wasOne = state.playMode === 1 && auto;
		const next = stepQueue("next", auto);
		if (wasOne) {
			activeAudio.currentTime = 0;
			void playActive();
			return;
		}
		loadTrack(next, true);
	}

	function playPrev(): void {
		if (!state.playlist.length) return;
		loadTrack(stepQueue("prev"), true);
	}

	function cyclePlayMode(): void {
		stepQueue("cycle");
	}

	function setVolume(value: number): void {
		state.volume = clamp(value, 0, 1);
		state.isMuted = false;
		syncVolume();
		try {
			localStorage.setItem("music-player-volume", String(state.volume));
		} catch {
			// 忽略
		}
		emit("fm:volume", { volume: state.volume, isMuted: false });
	}

	function toggleMute(): void {
		state.isMuted = !state.isMuted;
		syncVolume();
		emit("fm:volume", { volume: state.volume, isMuted: state.isMuted });
	}

	function seek(percent: number): void {
		const duration = activeAudio.duration;
		if (!Number.isFinite(duration) || duration <= 0) return;
		activeAudio.currentTime = clamp(percent, 0, 1) * duration;
	}

	function seekToTime(time: number): void {
		const duration = activeAudio.duration;
		if (!Number.isFinite(duration) || duration <= 0) return;
		activeAudio.currentTime = clamp(time, 0, duration);
	}

	function playTrackByIndex(index: number): void {
		if (index < 0 || index >= state.playlist.length) return;
		if (index === state.currentIndex && !activeAudio.paused) togglePlay();
		else loadTrack(index, true);
	}

	// ── 音频事件 ────────────────────────────────────────────
	function attachAudioEvents(audio: HTMLAudioElement): void {
		audio.addEventListener("timeupdate", () => {
			if (audio !== activeAudio) return;
			const current = audio.currentTime;
			const duration = audio.duration;
			if (!Number.isFinite(duration)) return;
			emit("fm:time", {
				currentTime: current,
				duration,
				progress: duration > 0 ? (current / duration) * 100 : 0,
				currentTimeStr: formatTime(current),
				durationStr: formatTime(duration),
			});
			updateLyricIndex(current);
			persistState();
		});
		audio.addEventListener("ended", () => {
			if (audio !== activeAudio) return;
			playNext(true);
		});
		let errorCount = 0;
		audio.addEventListener("error", () => {
			if (audio !== activeAudio) return;
			state.error = config.i18n.error;
			emit("fm:error", { message: config.i18n.error });
			errorCount += 1;
			if (errorCount <= 3 && state.playlist.length > 1) {
				window.setTimeout(() => {
					if (audio === activeAudio) playNext(true);
				}, 700);
			}
		});
		audio.addEventListener("playing", () => {
			if (audio !== activeAudio) return;
			errorCount = 0;
		});
	}
	attachAudioEvents(directAudio);

	// ── 外部来源 ────────────────────────────────────────────
	async function fetchMetingData(): Promise<EngineTrack[]> {
		const m = config.meting;
		if (!m) return [];
		const apis = [m.api, ...(m.fallbackApis ?? [])].filter(Boolean) as string[];
		for (const baseApi of apis) {
			try {
				let fetchUrl = baseApi
					.replace(":server", m.server)
					.replace(":type", m.type)
					.replace(":id", m.id)
					.replace(":r", String(Math.random()));
				if (m.auth) fetchUrl += `&auth=${m.auth}`;
				const res = await fetch(fetchUrl);
				if (!res.ok) throw new Error(`HTTP ${res.status}`);
				const data = (await res.json()) as Array<Record<string, unknown>>;
				if (Array.isArray(data) && data.length > 0) {
					return data.map((item) => ({
						name: String(item.title ?? item.name ?? "Unknown"),
						artist: String(item.author ?? item.artist ?? "Unknown"),
						url: String(item.url ?? ""),
						pic: String(item.pic ?? item.cover ?? ""),
						lrc: item.lrc ? String(item.lrc) : undefined,
					}));
				}
			} catch {
				// 尝试下一个备用源
			}
		}
		return [];
	}

	async function resolvePlaylist(): Promise<EngineTrack[]> {
		if (config.managedPlaylist && config.managedPlaylist.length > 0)
			return config.managedPlaylist;
		if (config.mode === "meting" && config.meting) return fetchMetingData();
		return config.localPlaylist ?? [];
	}

	async function init(): Promise<void> {
		if (state.initialized || state.initializing) return;
		state.initializing = true;
		try {
			await ensureWasm();
			state.playlist = await resolvePlaylist();
			state.initialized = true;
			if (state.playlist.length === 0) {
				emit("fm:init", {
					playlist: [],
					playMode: state.playMode,
					volume: state.volume,
					isMuted: state.isMuted,
				});
				emit("fm:error", { message: config.i18n.noSongs });
				return;
			}
			let startIndex = 0;
			let resumeTime = 0;
			try {
				const stored = JSON.parse(
					localStorage.getItem(STORAGE_STATE) ?? "null",
				) as { url?: string; time?: number } | null;
				if (stored?.url) {
					const found = state.playlist.findIndex(
						(track) => track.url === stored.url,
					);
					if (found >= 0) {
						startIndex = found;
						resumeTime = Number(stored.time) || 0;
					}
				}
			} catch {
				// 忽略
			}
			syncVolume();
			emit("fm:init", {
				playlist: state.playlist,
				playMode: state.playMode,
				volume: state.volume,
				isMuted: state.isMuted,
			});
			loadTrack(startIndex, false);
			if (resumeTime > 1) {
				const restore = () => {
					if (activeAudio.duration > 0)
						activeAudio.currentTime = Math.min(
							resumeTime,
							activeAudio.duration - 1,
						);
					activeAudio.removeEventListener("loadedmetadata", restore);
				};
				activeAudio.addEventListener("loadedmetadata", restore);
			}
			emitEq();
		} catch {
			state.initialized = true;
			emit("fm:init", {
				playlist: [],
				playMode: state.playMode,
				volume: state.volume,
				isMuted: state.isMuted,
			});
			emit("fm:error", { message: config.i18n.error });
		} finally {
			state.initializing = false;
		}
	}

	function getPeak(): number {
		if (!analyser || !freqData || !state.isPlaying) return 0;
		analyser.getByteFrequencyData(freqData);
		let sum = 0;
		const n = Math.min(freqData.length, 48);
		for (let i = 0; i < n; i += 1) sum += freqData[i];
		return n ? Math.min(1, sum / n / 150) : 0;
	}

	/** 16 段对数频谱：把 FFT bin 归并到 16 个频段，返回 0..1。 */
	function getSpectrum(): number[] {
		const bars = new Array<number>(SIXTEEN).fill(0);
		if (!analyser || !freqData || !state.isPlaying) return bars;
		analyser.getByteFrequencyData(freqData);
		const bins = freqData.length;
		const sampleRate = audioCtx?.sampleRate ?? 48000;
		const nyquist = sampleRate / 2;
		const minHz = 40;
		const maxHz = Math.min(16000, nyquist);
		for (let i = 0; i < SIXTEEN; i += 1) {
			const f0 = minHz * (maxHz / minHz) ** (i / SIXTEEN);
			const f1 = minHz * (maxHz / minHz) ** ((i + 1) / SIXTEEN);
			const b0 = Math.max(1, Math.floor((f0 / nyquist) * bins));
			const b1 = Math.min(
				bins - 1,
				Math.max(b0, Math.ceil((f1 / nyquist) * bins) - 1),
			);
			let sum = 0;
			let count = 0;
			for (let b = b0; b <= b1; b += 1) {
				sum += freqData[b];
				count += 1;
			}
			const value = count ? sum / count / 255 : 0;
			bars[i] = clamp(value ** 1.15 * 1.08, 0, 1);
		}
		return bars;
	}

	function setEqPreset(id: string): void {
		const preset = presets.find((item) => item.id === id);
		if (!preset) return;
		state.eqPreset = preset.id;
		state.eqBands = {
			low: preset.low_gain,
			mid: preset.mid_gain,
			high: preset.high_gain,
		};
		applyEqToGraph();
		persistEq();
		emitEq();
	}

	function setEqBand(band: keyof EqBands, gain: number): void {
		state.eqBands = { ...state.eqBands, [band]: clamp(gain, -12, 12) };
		applyEqToGraph();
		persistEq();
		emitEq();
	}

	function getEq(): {
		preset: string;
		bands: EqBands;
		graphAvailable: boolean;
		presets: EqPreset[];
	} {
		return {
			preset: state.eqPreset,
			bands: { ...state.eqBands },
			graphAvailable: state.graphAvailable,
			presets,
		};
	}

	function getState(): Record<string, unknown> {
		const track = state.playlist[state.currentIndex] ?? null;
		const duration = Number.isFinite(activeAudio.duration)
			? activeAudio.duration
			: 0;
		return {
			playlist: state.playlist,
			currentIndex: state.currentIndex,
			track,
			isPlaying: state.isPlaying,
			playMode: state.playMode,
			volume: state.volume,
			isMuted: state.isMuted,
			currentTime: activeAudio.currentTime || 0,
			duration,
			progress: duration ? (activeAudio.currentTime / duration) * 100 : 0,
			currentTimeStr: formatTime(activeAudio.currentTime),
			durationStr: formatTime(duration),
			lyrics: state.lyrics,
			lyricsStatus: state.lyricsStatus,
			currentLrcIndex: state.currentLrcIndex,
			initialized: state.initialized,
			error: state.error,
			eqPreset: state.eqPreset,
			eqBands: state.eqBands,
			graphAvailable: state.graphAvailable,
		};
	}

	function resync(): void {
		if (!state.initialized) return;
		document.querySelectorAll(".music-player-widget").forEach((widget) => {
			const sync = (widget as HTMLElement & { __musicSync?: () => void })
				.__musicSync;
			if (typeof sync === "function") {
				try {
					sync();
				} catch {
					// 单个组件同步失败不影响其他组件
				}
			}
		});
	}

	const api = {
		init,
		getPeak,
		getSpectrum,
		getEq,
		setEqPreset,
		setEqBand,
		playExternal: async (track: {
			name: string;
			artist?: string;
			url: string;
			pic?: string;
			lrc?: string;
		}) => {
			await ensureWasm();
			if (!state.initialized) await init();
			if (!track.url) return;
			let index = state.playlist.findIndex((item) => item.url === track.url);
			if (index < 0) {
				state.playlist = [
					...state.playlist,
					{
						name: track.name,
						artist: track.artist ?? "",
						url: track.url,
						pic: track.pic,
						lrc: track.lrc,
					},
				];
				index = state.playlist.length - 1;
				emit("fm:init", {
					playlist: state.playlist,
					playMode: state.playMode,
					volume: state.volume,
					isMuted: state.isMuted,
				});
			}
			loadTrack(index, true);
		},
		getState,
		togglePlay,
		playNext: () => playNext(false),
		playPrev,
		cyclePlayMode,
		setVolume,
		toggleMute,
		seek,
		seekToTime,
		playTrackByIndex,
		loadTrack,
		resync,
	};
	scope.__fireflyMusic = api;

	// 供外部组件直接播放指定曲目（音乐屋页面、文章音乐卡片）
	window.addEventListener("fm:select-track", (event) => {
		const detail = (event as CustomEvent<{ index?: number; url?: string }>)
			.detail;
		if (!detail) return;
		if (typeof detail.index === "number") playTrackByIndex(detail.index);
		else if (detail.url) {
			const index = state.playlist.findIndex(
				(track) => track.url === detail.url,
			);
			if (index >= 0) playTrackByIndex(index);
		}
	});

	document.addEventListener("astro:page-load", () => {
		window.setTimeout(resync, 100);
	});

	// 文章音乐卡片：解析 Meting 歌曲 → 加入当前队列并播放（与音乐屋共用同一引擎）。
	const resolvingCards = new WeakSet<HTMLButtonElement>();
	document.addEventListener("click", (event) => {
		const button = (event.target as Element | null)?.closest<HTMLButtonElement>(
			"[data-music-card-play]",
		);
		if (!button || resolvingCards.has(button)) return;
		const server = button.dataset.musicServer ?? "";
		const id = button.dataset.musicId ?? "";
		if (!server || !id) return;
		const meting = config.meting;
		const template =
			meting?.api ||
			"https://api.qijieya.cn/meting/?server=:server&type=:type&id=:id";
		const fetchUrl = template
			.replace(":server", server)
			.replace(":type", "song")
			.replace(":id", encodeURIComponent(id))
			.replace(":r", String(Math.random()));
		resolvingCards.add(button);
		const originalLabel = button.textContent;
		button.textContent = "解析中…";
		button.disabled = true;
		void (async () => {
			try {
				const res = await fetch(fetchUrl);
				if (!res.ok) throw new Error(`HTTP ${res.status}`);
				const data = (await res.json()) as Array<Record<string, unknown>>;
				const item = Array.isArray(data) ? data[0] : null;
				const audioUrl = item ? String(item.url ?? "") : "";
				if (!item || !audioUrl) throw new Error("empty");
				const apiWithExtras = scope.__fireflyMusic as
					| {
							playExternal?: (track: {
								name: string;
								artist?: string;
								url: string;
								pic?: string;
								lrc?: string;
							}) => Promise<void>;
					  }
					| undefined;
				await apiWithExtras?.playExternal?.({
					name: String(
						item.title ?? item.name ?? button.dataset.musicTitle ?? "音乐卡片",
					),
					artist: String(item.author ?? item.artist ?? ""),
					url: audioUrl,
					pic:
						item.pic || item.cover ? String(item.pic ?? item.cover) : undefined,
					lrc: item.lrc ? String(item.lrc) : undefined,
				});
				button.textContent = "已加入播放";
			} catch {
				button.textContent = "解析失败，请前往平台";
				button.disabled = false;
				resolvingCards.delete(button);
				window.setTimeout(() => {
					button.textContent = originalLabel;
				}, 3200);
				return;
			}
			window.setTimeout(() => {
				button.textContent = originalLabel;
				button.disabled = false;
				resolvingCards.delete(button);
			}, 2200);
		})();
	});
}
