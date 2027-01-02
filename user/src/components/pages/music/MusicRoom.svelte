<script lang="ts">
import { onMount, tick } from "svelte";

interface Track {
	id?: string;
	name: string;
	artist: string;
	url: string;
	pic?: string;
	lrc?: string;
	translation?: string;
}

interface LyricLine {
	time: number;
	text: string;
	translation?: string;
}

interface EqPreset {
	id: string;
	low_gain: number;
	mid_gain: number;
	high_gain: number;
}

interface MusicState {
	playlist: Track[];
	currentIndex: number;
	track: Track | null;
	isPlaying: boolean;
	playMode: number;
	volume: number;
	isMuted: boolean;
	currentTime: number;
	duration: number;
	progress: number;
	currentTimeStr: string;
	durationStr: string;
	lyrics: LyricLine[];
	lyricsStatus?: "loading" | "loaded" | "none" | "failed";
	currentLrcIndex: number;
	initialized: boolean;
	error: string | null;
	eqPreset?: string;
	eqBands?: { low: number; mid: number; high: number };
	graphAvailable?: boolean;
}

const EMPTY_STATE: MusicState = {
	playlist: [],
	currentIndex: 0,
	track: null,
	isPlaying: false,
	playMode: 0,
	volume: 0.7,
	isMuted: false,
	currentTime: 0,
	duration: 0,
	progress: 0,
	currentTimeStr: "0:00",
	durationStr: "0:00",
	lyrics: [],
	lyricsStatus: "none",
	currentLrcIndex: -1,
	initialized: false,
	error: null,
	eqPreset: "crystal",
	eqBands: { low: 0, mid: 0, high: 0 },
	graphAvailable: false,
};

const PRESET_LABELS: Record<string, string> = {
	crystal: "冰晶",
	hall: "空厅",
	lofi: "暖噪",
};
const BAND_LABELS: Array<{
	key: "low" | "mid" | "high";
	label: string;
	hint: string;
}> = [
	{ key: "low", label: "低频", hint: "低架 · 暖底" },
	{ key: "mid", label: "中频", hint: "峰值 · 人声" },
	{ key: "high", label: "高频", hint: "高架 · 空气" },
];
const MODE_LABELS = ["列表循环", "单曲循环", "随机播放"];

let state: MusicState = { ...EMPTY_STATE };
let eq = {
	preset: "crystal",
	bands: { low: 0, mid: 0, high: 0 },
	graphAvailable: false,
	presets: [] as EqPreset[],
};
let spectrum = new Array<number>(16).fill(0);
let canvas: HTMLCanvasElement | undefined;
let lyricsContainer: HTMLDivElement | undefined;
let mounted = false;
let wasmSpectrumAvailable = false;

function engine(): Window["__fireflyMusic"] | undefined {
	return window.__fireflyMusic;
}

function refreshState() {
	const mgr = engine();
	if (!mgr) return;
	const next = mgr.getState() as unknown as MusicState;
	state = { ...EMPTY_STATE, ...next };
	const nextEq = mgr.getEq?.();
	if (nextEq) {
		eq = {
			preset: nextEq.preset,
			bands: { ...nextEq.bands },
			graphAvailable: nextEq.graphAvailable,
			presets: nextEq.presets ?? [],
		};
		wasmSpectrumAvailable = typeof mgr.getSpectrum === "function";
	}
}

function onEvent() {
	refreshState();
}

async function scrollActiveLyric() {
	await tick();
	if (!lyricsContainer) return;
	const active = lyricsContainer.querySelector<HTMLElement>(
		"[data-active='true']",
	);
	if (!active) return;
	const target =
		active.offsetTop -
		lyricsContainer.clientHeight / 2 +
		active.clientHeight / 2;
	lyricsContainer.scrollTo({ top: Math.max(0, target), behavior: "smooth" });
}

function drawSpectrum() {
	if (!canvas) return;
	const context = canvas.getContext("2d");
	if (!context) return;
	const dpr = Math.min(window.devicePixelRatio || 1, 2);
	const width = canvas.clientWidth || 320;
	const height = canvas.clientHeight || 72;
	if (
		canvas.width !== Math.round(width * dpr) ||
		canvas.height !== Math.round(height * dpr)
	) {
		canvas.width = Math.round(width * dpr);
		canvas.height = Math.round(height * dpr);
	}
	context.setTransform(dpr, 0, 0, dpr, 0, 0);
	context.clearRect(0, 0, width, height);
	const gap = 3;
	const barWidth = (width - gap * 15) / 16;
	for (let i = 0; i < 16; i += 1) {
		const value = Math.max(0.04, spectrum[i] ?? 0);
		const barHeight = Math.max(3, value * (height - 4));
		const x = i * (barWidth + gap);
		const gradient = context.createLinearGradient(
			0,
			height,
			0,
			height - barHeight,
		);
		gradient.addColorStop(0, "#3d8fa3");
		gradient.addColorStop(1, "#a9e3ec");
		context.fillStyle = gradient;
		context.beginPath();
		const radius = Math.min(barWidth / 2, 3);
		context.roundRect(x, height - barHeight, barWidth, barHeight, radius);
		context.fill();
	}
}

onMount(() => {
	mounted = true;
	const events = [
		"fm:init",
		"fm:track",
		"fm:play-state",
		"fm:time",
		"fm:volume",
		"fm:mode",
		"fm:lyrics",
		"fm:lrc-index",
		"fm:error",
		"fm:eq",
	];
	events.forEach((name) => {
		window.addEventListener(name, onEvent);
	});
	refreshState();
	const mgr = engine();
	if (mgr && !mgr.getState().initialized) void mgr.init();
	const tickTimer = window.setInterval(() => {
		if (!document.hidden) refreshState();
	}, 500);
	let raf = 0;
	const frame = () => {
		raf = window.requestAnimationFrame(frame);
		if (document.hidden) return;
		const current = engine();
		if (!current) return;
		const s = current.getState();
		if (s.isPlaying && typeof current.getSpectrum === "function") {
			spectrum = current.getSpectrum();
			drawSpectrum();
		} else if (spectrum.some((value) => value > 0)) {
			spectrum = new Array<number>(16).fill(0);
			drawSpectrum();
		}
	};
	raf = window.requestAnimationFrame(frame);
	return () => {
		mounted = false;
		events.forEach((name) => {
			window.removeEventListener(name, onEvent);
		});
		window.clearInterval(tickTimer);
		window.cancelAnimationFrame(raf);
	};
});

$: if (mounted && state.currentLrcIndex >= 0) void scrollActiveLyric();
$: if (mounted) void state.currentIndex;

function formatLyricTime(seconds: number): string {
	if (!Number.isFinite(seconds)) return "";
	const m = Math.floor(seconds / 60);
	const s = Math.floor(seconds % 60);
	return `${m}:${String(s).padStart(2, "0")}`;
}

function selectTrack(index: number) {
	engine()?.playTrackByIndex(index);
}

function seek(event: Event) {
	const value = Number((event.currentTarget as HTMLInputElement).value);
	engine()?.seek(value);
}

function setVolume(event: Event) {
	const value = Number((event.currentTarget as HTMLInputElement).value);
	engine()?.setVolume(value);
}

function setEqBand(band: "low" | "mid" | "high", value: number) {
	engine()?.setEqBand?.(band, value);
	refreshState();
}

function selectPreset(id: string) {
	engine()?.setEqPreset?.(id);
	refreshState();
}
</script>

<section class="music-room" data-music-room>
	<div class="music-room__deck">
		<div class="music-room__cover-wrap">
			{#if state.track?.pic}
				<img class="music-room__cover" src={state.track.pic} alt={`${state.track.name} 封面`} loading="lazy" decoding="async" />
			{:else}
				<div class="music-room__cover music-room__cover--empty" aria-hidden="true">
					<svg viewBox="0 0 24 24"><path d="M9 18V5l11-2v13M9 9l11-2M9 18a3 3 0 1 1-3-3 3 3 0 0 1 3 3zM20 16a3 3 0 1 1-3-3 3 3 0 0 1 3 3z" /></svg>
				</div>
			{/if}
			<div class="music-room__disc" class:is-spinning={state.isPlaying} aria-hidden="true"></div>
		</div>

		<div class="music-room__main">
			<div class="music-room__eyebrow">
				<span>WINTER MUSIC ROOM</span>
				<span class="music-room__badge">{state.playlist.length} 首 · {MODE_LABELS[state.playMode] ?? "列表循环"}</span>
			</div>
			<h2 class="music-room__title">{state.track?.name ?? "冬日音乐屋"}</h2>
			<p class="music-room__artist">{state.track?.artist ?? "歌单为空时，可在后台「音乐」或 src/data/music.json 添加曲目。"}</p>

			<div class="music-room__progress">
				<span>{state.currentTimeStr}</span>
				<input
					type="range"
					min="0"
					max="100"
					step="0.1"
					value={state.progress}
					aria-label="播放进度"
					on:input={seek}
					disabled={!state.track || !state.duration}
				/>
				<span>{state.durationStr}</span>
			</div>

			<div class="music-room__controls">
				<button type="button" class="music-room__btn" aria-label="切换播放模式" title={MODE_LABELS[state.playMode] ?? ""} on:click={() => engine()?.cyclePlayMode()}>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 12a8 8 0 0 1 14-5M20 12a8 8 0 0 1-14 5M18 3v4h-4M6 21v-4h4" /></svg>
				</button>
				<button type="button" class="music-room__btn" aria-label="上一首" on:click={() => engine()?.playPrev()}>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 5v14M19 5 9 12l10 7z" /></svg>
				</button>
				<button type="button" class="music-room__play" aria-label={state.isPlaying ? "暂停" : "播放"} on:click={() => engine()?.togglePlay()}>
					{#if state.isPlaying}
						<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5v14M16 5v14" /></svg>
					{:else}
						<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m8 5 11 7-11 7z" /></svg>
					{/if}
				</button>
				<button type="button" class="music-room__btn" aria-label="下一首" on:click={() => engine()?.playNext()}>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M18 5v14M5 5l10 7-10 7z" /></svg>
				</button>
				<div class="music-room__volume">
					<button type="button" class="music-room__btn" aria-label={state.isMuted ? "取消静音" : "静音"} on:click={() => engine()?.toggleMute()}>
						<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 9v6h4l5 4V5L8 9zM16 8a6 6 0 0 1 0 8M19 5a10 10 0 0 1 0 14" /></svg>
					</button>
					<input type="range" min="0" max="1" step="0.01" value={state.isMuted ? 0 : state.volume} aria-label="音量" on:input={setVolume} />
				</div>
			</div>

			<div class="music-room__spectrum">
				<div class="music-room__spectrum-head">
					<span>16 段实时频谱</span>
					<small>{state.graphAvailable ? "Web Audio · FFT 512" : "当前音源未接入 Web Audio，频谱停用"}</small>
				</div>
				<canvas bind:this={canvas} class="music-room__canvas" aria-hidden="true"></canvas>
			</div>
		</div>
	</div>

	<div class="music-room__grid">
		<section class="music-room__panel music-room__eq" aria-label="三段均衡器">
			<header class="music-room__panel-head">
				<h3>三段声场</h3>
				<div class="music-room__presets">
					{#each eq.presets as preset}
						<button
							type="button"
							class:is-active={eq.preset === preset.id}
							class="music-room__preset"
							disabled={!eq.graphAvailable}
							on:click={() => selectPreset(preset.id)}
						>
							{PRESET_LABELS[preset.id] ?? preset.id}
						</button>
					{/each}
				</div>
			</header>
			{#if !eq.graphAvailable}
				<p class="music-room__hint">当前音源来自跨域且未允许 Web Audio 接入，均衡器已停用，播放不受影响。</p>
			{/if}
			<div class="music-room__bands">
				{#each BAND_LABELS as band}
					<label class="music-room__band">
						<span class="music-room__band-label">
							<strong>{band.label}</strong>
							<small>{band.hint}</small>
						</span>
						<input
							type="range"
							min="-12"
							max="12"
							step="0.5"
							value={eq.bands[band.key]}
							disabled={!eq.graphAvailable}
							aria-label={`${band.label}增益`}
							on:input={(event) => setEqBand(band.key, Number(event.currentTarget.value))}
						/>
						<output>{(eq.bands[band.key] > 0 ? "+" : "") + eq.bands[band.key].toFixed(1)} dB</output>
					</label>
				{/each}
			</div>
		</section>

		<section class="music-room__panel music-room__lyrics" aria-label="歌词">
			<header class="music-room__panel-head">
				<h3>歌词</h3>
				<span class="music-room__lyric-status">
					{state.lyricsStatus === "loaded" ? "LRC · 双语" : state.lyricsStatus === "loading" ? "加载中…" : state.lyricsStatus === "failed" ? "歌词加载失败" : "暂无歌词"}
				</span>
			</header>
			<div class="music-room__lyric-scroll" bind:this={lyricsContainer}>
				{#if state.lyrics.length > 0}
					{#each state.lyrics as line, index}
						<button
							type="button"
							class:is-active={index === state.currentLrcIndex}
							class="music-room__lyric-line"
							data-active={index === state.currentLrcIndex ? "true" : "false"}
							on:click={() => engine()?.seekToTime(line.time)}
						>
							<time>{formatLyricTime(line.time)}</time>
							<span>
								<strong>{line.text}</strong>
								{#if line.translation}<em>{line.translation}</em>{/if}
							</span>
						</button>
					{/each}
				{:else}
					<p class="music-room__hint music-room__hint--center">
						{state.lyricsStatus === "failed" ? "这份歌词没能读出来，可以换一首或检查 LRC 文件。" : "这首歌没有附歌词。可以在后台音乐管理里粘贴原文与译文 LRC。"}
					</p>
				{/if}
			</div>
		</section>

		<section class="music-room__panel music-room__playlist" aria-label="歌单">
			<header class="music-room__panel-head">
				<h3>歌单</h3>
				<span class="music-room__lyric-status">{state.playlist.length} 首</span>
			</header>
			{#if state.playlist.length === 0}
				<p class="music-room__hint">还没有曲目。后台「音乐」或 <code>src/data/music.json</code> 添加后，这里会显示歌单；配置为空时仍会尝试读取 <code>musicConfig</code> 的 Meting 歌单。</p>
			{:else}
				<ol class="music-room__track-list">
					{#each state.playlist as track, index}
						<li>
							<button
								type="button"
								class:is-active={index === state.currentIndex}
								class="music-room__track"
								on:click={() => selectTrack(index)}
							>
								<span class="music-room__track-index">
									{#if index === state.currentIndex && state.isPlaying}
										<i aria-hidden="true"></i><i aria-hidden="true"></i><i aria-hidden="true"></i>
									{:else}
										{String(index + 1).padStart(2, "0")}
									{/if}
								</span>
								<span class="music-room__track-info">
									<strong>{track.name}</strong>
									<small>{track.artist}</small>
								</span>
							</button>
						</li>
					{/each}
				</ol>
			{/if}
		</section>
	</div>

	{#if state.error}
		<p class="music-room__error" role="status">{state.error}</p>
	{/if}
</section>

<style>
	.music-room {
		display: grid;
		gap: 1.1rem;
		color: var(--deep-text, #152229);
	}
	.music-room__deck {
		display: grid;
		grid-template-columns: minmax(12rem, 17rem) minmax(0, 1fr);
		gap: clamp(1.2rem, 3vw, 2.4rem);
		align-items: center;
		padding: clamp(1.1rem, 2.8vw, 2rem);
		border: 1px solid color-mix(in oklab, var(--deep-text, #152229) 10%, transparent);
		border-radius: 1.5rem;
		background:
			radial-gradient(circle at 14% 12%, color-mix(in oklab, #6bb9c9 20%, transparent), transparent 42%),
			linear-gradient(140deg, color-mix(in oklab, var(--card-bg, transparent) 86%, #e9f4f6 14%), color-mix(in oklab, var(--card-bg, transparent) 92%, #f3f6f8 8%));
		box-shadow: 0 24px 55px -38px rgba(15, 34, 45, 0.5);
	}
	.music-room__cover-wrap {
		position: relative;
		display: grid;
		place-items: center;
		aspect-ratio: 1;
	}
	.music-room__cover {
		display: block;
		width: 100%;
		height: 100%;
		border-radius: 1.1rem;
		object-fit: cover;
		box-shadow: 0 22px 40px -24px rgba(12, 30, 40, 0.6);
	}
	.music-room__cover--empty {
		display: grid;
		place-items: center;
		background: linear-gradient(150deg, #233f54, #10202e);
		color: rgba(210, 238, 244, 0.7);
	}
	.music-room__cover--empty svg {
		width: 38%;
		height: 38%;
		fill: none;
		stroke: currentColor;
		stroke-width: 1.3;
		stroke-linecap: round;
		stroke-linejoin: round;
	}
	.music-room__disc {
		position: absolute;
		right: -0.9rem;
		bottom: -0.9rem;
		width: 5.2rem;
		height: 5.2rem;
		border-radius: 50%;
		border: 1px solid rgba(219, 240, 244, 0.5);
		background:
			radial-gradient(circle, #d6edf1 0 8%, #24455a 8% 13%, transparent 13% 24%, rgba(220, 244, 248, 0.35) 24% 26%, transparent 26% 38%, rgba(220, 244, 248, 0.25) 38% 40%, #172c3c 40% 100%);
		box-shadow: 0 12px 24px -14px rgba(8, 25, 36, 0.7);
	}
	.music-room__disc.is-spinning {
		animation: music-disc-spin 12s linear infinite;
	}
	@keyframes music-disc-spin {
		to { transform: rotate(360deg); }
	}
	.music-room__main {
		display: grid;
		gap: 0.85rem;
		min-width: 0;
	}
	.music-room__eyebrow {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.6rem;
		color: var(--link-color, #167c85);
		font-size: 0.62rem;
		font-weight: 700;
		letter-spacing: 0.18em;
	}
	.music-room__badge {
		padding: 0.18rem 0.5rem;
		border-radius: 999px;
		background: color-mix(in oklab, var(--link-color, #167c85) 12%, transparent);
		color: var(--content-meta, #586973);
		font-size: 0.58rem;
		font-weight: 600;
		letter-spacing: 0.04em;
	}
	.music-room__title {
		margin: 0;
		font-family: var(--font-serif, Georgia, "Noto Serif SC", serif);
		font-size: clamp(1.45rem, 3.2vw, 2.1rem);
		font-weight: 600;
		line-height: 1.25;
		letter-spacing: 0.01em;
		overflow-wrap: anywhere;
	}
	.music-room__artist {
		margin: 0;
		color: var(--content-meta, #586973);
		font-size: 0.82rem;
	}
	.music-room__progress {
		display: grid;
		grid-template-columns: 3rem minmax(0, 1fr) 3rem;
		align-items: center;
		gap: 0.6rem;
		color: var(--content-meta, #586973);
		font-size: 0.66rem;
		font-variant-numeric: tabular-nums;
	}
	.music-room__progress input,
	.music-room__volume input,
	.music-room__band input {
		accent-color: var(--link-color, #167c85);
		cursor: pointer;
	}
	.music-room__progress input:disabled {
		cursor: default;
		opacity: 0.45;
	}
	.music-room__controls {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.45rem;
	}
	.music-room__btn,
	.music-room__play {
		display: grid;
		width: 2.5rem;
		height: 2.5rem;
		place-items: center;
		border: 1px solid color-mix(in oklab, var(--deep-text, #152229) 12%, transparent);
		border-radius: 999px;
		background: color-mix(in oklab, var(--card-bg, #fff) 70%, transparent);
		color: var(--deep-text, #152229);
		cursor: pointer;
		transition: transform 160ms ease, background 160ms ease, border-color 160ms ease;
	}
	.music-room__btn:hover,
	.music-room__play:hover {
		border-color: color-mix(in oklab, var(--link-color, #167c85) 45%, transparent);
		transform: translateY(-1px);
	}
	.music-room__play {
		width: 3.2rem;
		height: 3.2rem;
		border: 0;
		background: linear-gradient(140deg, #2a8d9d, #175c6d);
		color: #f0fbfd;
		box-shadow: 0 12px 24px -12px rgba(23, 92, 109, 0.7);
	}
	.music-room__btn svg,
	.music-room__play svg {
		width: 1.15rem;
		height: 1.15rem;
		fill: none;
		stroke: currentColor;
		stroke-width: 1.7;
		stroke-linecap: round;
		stroke-linejoin: round;
	}
	.music-room__play svg {
		width: 1.35rem;
		height: 1.35rem;
	}
	.music-room__volume {
		display: flex;
		align-items: center;
		gap: 0.35rem;
		margin-left: auto;
	}
	.music-room__volume input {
		width: 6rem;
	}
	.music-room__spectrum {
		display: grid;
		gap: 0.35rem;
		padding: 0.7rem 0.85rem 0.6rem;
		border: 1px solid color-mix(in oklab, var(--link-color, #167c85) 16%, transparent);
		border-radius: 0.95rem;
		background: color-mix(in oklab, var(--link-color, #167c85) 5%, transparent);
	}
	.music-room__spectrum-head {
		display: flex;
		align-items: baseline;
		justify-content: space-between;
		gap: 0.6rem;
		color: var(--content-meta, #586973);
		font-size: 0.62rem;
	}
	.music-room__spectrum-head small {
		font-size: 0.56rem;
		opacity: 0.8;
	}
	.music-room__canvas {
		display: block;
		width: 100%;
		height: 4.4rem;
	}
	.music-room__grid {
		display: grid;
		grid-template-columns: minmax(0, 1.1fr) minmax(0, 0.9fr);
		gap: 1.1rem;
		align-items: stretch;
	}
	.music-room__panel {
		display: flex;
		flex-direction: column;
		min-width: 0;
		padding: 1.1rem 1.15rem;
		border: 1px solid color-mix(in oklab, var(--deep-text, #152229) 10%, transparent);
		border-radius: 1.15rem;
		background: color-mix(in oklab, var(--card-bg, transparent) 86%, var(--page-bg, #fff) 14%);
	}
	.music-room__panel-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 0.7rem;
		margin-bottom: 0.8rem;
	}
	.music-room__panel-head h3 {
		margin: 0;
		font-family: var(--font-serif, Georgia, "Noto Serif SC", serif);
		font-size: 1.02rem;
		font-weight: 600;
	}
	.music-room__lyric-status {
		color: var(--content-meta, #586973);
		font-size: 0.62rem;
	}
	.music-room__presets {
		display: flex;
		gap: 0.28rem;
	}
	.music-room__preset {
		min-height: 1.9rem;
		padding: 0.2rem 0.62rem;
		border: 1px solid color-mix(in oklab, var(--deep-text, #152229) 12%, transparent);
		border-radius: 999px;
		background: transparent;
		color: var(--content-meta, #586973);
		font: inherit;
		font-size: 0.66rem;
		cursor: pointer;
	}
	.music-room__preset.is-active {
		border-color: color-mix(in oklab, var(--link-color, #167c85) 45%, transparent);
		background: color-mix(in oklab, var(--link-color, #167c85) 14%, transparent);
		color: var(--deep-text, #152229);
	}
	.music-room__preset:disabled {
		opacity: 0.4;
		cursor: default;
	}
	.music-room__bands {
		display: grid;
		gap: 0.85rem;
	}
	.music-room__band {
		display: grid;
		grid-template-columns: 5.6rem minmax(0, 1fr) 4.2rem;
		align-items: center;
		gap: 0.7rem;
	}
	.music-room__band-label {
		display: grid;
		gap: 0.12rem;
	}
	.music-room__band-label strong {
		font-size: 0.76rem;
		font-weight: 600;
	}
	.music-room__band-label small {
		color: var(--content-meta, #586973);
		font-size: 0.58rem;
	}
	.music-room__band output {
		color: var(--content-meta, #586973);
		font-size: 0.66rem;
		font-variant-numeric: tabular-nums;
		text-align: right;
	}
	.music-room__lyrics {
		grid-column: 2;
		grid-row: 1 / span 2;
		max-height: 24rem;
	}
	.music-room__lyric-scroll {
		position: relative;
		display: grid;
		gap: 0.25rem;
		max-height: 19rem;
		overflow-y: auto;
		scrollbar-width: thin;
		padding-right: 0.35rem;
	}
	.music-room__lyric-line {
		display: grid;
		grid-template-columns: 2.6rem minmax(0, 1fr);
		gap: 0.6rem;
		align-items: baseline;
		padding: 0.45rem 0.5rem;
		border: 0;
		border-radius: 0.55rem;
		background: transparent;
		color: var(--content-meta, #586973);
		font: inherit;
		text-align: left;
		cursor: pointer;
		transition: background 160ms ease, color 160ms ease;
	}
	.music-room__lyric-line time {
		font-size: 0.56rem;
		font-variant-numeric: tabular-nums;
		opacity: 0.6;
	}
	.music-room__lyric-line span {
		display: grid;
		gap: 0.16rem;
	}
	.music-room__lyric-line strong {
		font-size: 0.82rem;
		font-weight: 500;
		line-height: 1.5;
	}
	.music-room__lyric-line em {
		font-size: 0.7rem;
		font-style: normal;
		opacity: 0.72;
	}
	.music-room__lyric-line.is-active {
		background: color-mix(in oklab, var(--link-color, #167c85) 10%, transparent);
		color: var(--deep-text, #152229);
	}
	.music-room__lyric-line.is-active strong {
		font-weight: 650;
	}
	.music-room__playlist {
		grid-column: 1;
	}
	.music-room__track-list {
		display: grid;
		gap: 0.25rem;
		max-height: 16rem;
		margin: 0;
		padding: 0;
		overflow-y: auto;
		list-style: none;
		scrollbar-width: thin;
	}
	.music-room__track {
		display: grid;
		grid-template-columns: 2.2rem minmax(0, 1fr);
		align-items: center;
		gap: 0.55rem;
		width: 100%;
		padding: 0.45rem 0.5rem;
		border: 0;
		border-radius: 0.6rem;
		background: transparent;
		color: var(--deep-text, #152229);
		font: inherit;
		text-align: left;
		cursor: pointer;
	}
	.music-room__track:hover {
		background: color-mix(in oklab, var(--deep-text, #152229) 5%, transparent);
	}
	.music-room__track.is-active {
		background: color-mix(in oklab, var(--link-color, #167c85) 11%, transparent);
	}
	.music-room__track-index {
		display: inline-flex;
		align-items: flex-end;
		justify-content: center;
		gap: 2px;
		height: 1.1rem;
		color: var(--content-meta, #586973);
		font-size: 0.62rem;
		font-variant-numeric: tabular-nums;
	}
	.music-room__track-index i {
		display: block;
		width: 2px;
		border-radius: 2px;
		background: var(--link-color, #167c85);
		animation: music-eq-bounce 0.9s ease-in-out infinite;
	}
	.music-room__track-index i:nth-child(1) { height: 40%; animation-delay: -0.2s; }
	.music-room__track-index i:nth-child(2) { height: 80%; animation-delay: -0.5s; }
	.music-room__track-index i:nth-child(3) { height: 55%; animation-delay: -0.1s; }
	@keyframes music-eq-bounce {
		0%, 100% { transform: scaleY(0.4); }
		50% { transform: scaleY(1); }
	}
	.music-room__track-info {
		display: grid;
		gap: 0.1rem;
		min-width: 0;
	}
	.music-room__track-info strong {
		overflow: hidden;
		font-size: 0.78rem;
		font-weight: 550;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.music-room__track-info small {
		overflow: hidden;
		color: var(--content-meta, #586973);
		font-size: 0.62rem;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.music-room__hint {
		margin: 0;
		color: var(--content-meta, #586973);
		font-size: 0.74rem;
		line-height: 1.7;
	}
	.music-room__hint--center {
		padding: 2rem 0.5rem;
		text-align: center;
	}
	.music-room__hint code {
		padding: 0.1rem 0.3rem;
		border-radius: 0.3rem;
		background: color-mix(in oklab, var(--deep-text, #152229) 7%, transparent);
		font-size: 0.68rem;
	}
	.music-room__error {
		margin: 0;
		padding: 0.55rem 0.8rem;
		border: 1px solid rgba(206, 112, 105, 0.35);
		border-radius: 0.7rem;
		background: rgba(206, 112, 105, 0.1);
		color: #b4544d;
		font-size: 0.74rem;
	}
	@media (max-width: 860px) {
		.music-room__deck {
			grid-template-columns: minmax(0, 1fr);
		}
		.music-room__cover-wrap {
			width: min(100%, 17rem);
			margin-inline: auto;
		}
		.music-room__grid {
			grid-template-columns: minmax(0, 1fr);
		}
		.music-room__lyrics {
			grid-column: 1;
			grid-row: auto;
			max-height: none;
		}
		.music-room__playlist {
			grid-column: 1;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.music-room__disc.is-spinning,
		.music-room__track-index i {
			animation: none;
		}
		.music-room__btn,
		.music-room__play,
		.music-room__lyric-line {
			transition: none;
		}
	}
</style>
