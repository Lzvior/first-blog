<script lang="ts">
import { onMount } from "svelte";
import type { AcgData, AcgEntry, AcgStatus } from "@/types/features";
import { countdownTo, formatCountdown } from "@/utils/acg-time";

export let data: AcgData = { schemaVersion: 1, anime: [], games: [] };
export let labels: {
	anime: string;
	games: string;
	emptyAnime: string;
	emptyGames: string;
	nextEpisode: string;
	dailyReset: string;
	resetReady: string;
	rating: string;
	progress: string;
	hours: string;
	view: string;
} = {
	anime: "追番",
	games: "游戏",
	emptyAnime: "这一季还没有正在追的番剧",
	emptyGames: "没有正在游玩的游戏记录",
	nextEpisode: "下一集",
	dailyReset: "日常刷新",
	resetReady: "即将刷新",
	rating: "个人评分",
	progress: "当前进度",
	hours: "游玩时长",
	view: "查看作品",
};

const statusLabels: Record<AcgStatus, string> = {
	watching: "正在追",
	completed: "已看完",
	planned: "想看",
	paused: "暂搁",
	playing: "正在玩",
	"on-hold": "暂搁",
	dropped: "弃坑",
};
const statusTone: Record<AcgStatus, string> = {
	watching: "live",
	completed: "done",
	planned: "plan",
	paused: "muted",
	playing: "live",
	"on-hold": "muted",
	dropped: "muted",
};

let now = Date.now();
let mounted = false;
let activeSection: "anime" | "games" = "anime";
let brokenCovers = new Set<string>();
let resetTargets: Record<string, string | null> = {};
let refreshingReset = false;

interface AcgWasm {
	default: () => Promise<unknown>;
	acg_countdown: (
		timezone: string,
		hour: number,
		minute: number,
		nowMs: number,
	) => string;
}
let acgWasmPromise: Promise<AcgWasm> | null = null;
function loadAcgWasm(): Promise<AcgWasm> {
	if (!acgWasmPromise) {
		acgWasmPromise = (async () => {
			const wasmUrl = "/wasm/blog_wasm.js";
			const mod = (await import(
				/* @vite-ignore */ wasmUrl
			)) as unknown as AcgWasm;
			await mod.default();
			return mod;
		})();
		acgWasmPromise.catch(() => {
			acgWasmPromise = null;
		});
	}
	return acgWasmPromise;
}
async function refreshResetTargets() {
	if (refreshingReset) return;
	const entries = games.filter((entry) => entry.reset);
	if (entries.length === 0) return;
	refreshingReset = true;
	try {
		const wasm = await loadAcgWasm();
		const stamp = Date.now();
		const next: Record<string, string | null> = {};
		for (const entry of entries) {
			if (!entry.reset) continue;
			try {
				const out = JSON.parse(
					wasm.acg_countdown(
						entry.reset.timezone,
						entry.reset.hour,
						entry.reset.minute,
						stamp,
					),
				) as { target_iso: string | null };
				next[entry.id] = out.target_iso ?? null;
			} catch {
				next[entry.id] = null;
			}
		}
		resetTargets = next;
	} catch {
		// WASM 不可用时隐藏倒计时，仍保留进度与评分卡片。
	} finally {
		refreshingReset = false;
	}
}

$: anime = data.anime ?? [];
$: games = data.games ?? [];
$: sections = [
	{ id: "anime" as const, label: labels.anime, count: anime.length },
	{ id: "games" as const, label: labels.games, count: games.length },
];

function progressPercent(entry: AcgEntry): number {
	if (
		typeof entry.current !== "number" ||
		typeof entry.total !== "number" ||
		entry.total <= 0
	)
		return 0;
	return Math.max(0, Math.min(100, (entry.current / entry.total) * 100));
}

function resetTarget(entry: AcgEntry): Date | null {
	const iso = resetTargets[entry.id];
	if (!iso) return null;
	const parsed = new Date(iso);
	return Number.isNaN(parsed.getTime()) ? null : parsed;
}

function nextEpisodeTarget(entry: AcgEntry): Date | null {
	if (!entry.nextEpisodeAt) return null;
	const parsed = new Date(entry.nextEpisodeAt);
	return Number.isNaN(parsed.getTime()) ? null : parsed;
}

function ratingWidth(entry: AcgEntry): number {
	const rating = Math.max(0, Math.min(10, entry.rating ?? 0));
	return (rating / 10) * 100;
}

function markBroken(entry: AcgEntry) {
	brokenCovers = new Set(brokenCovers).add(entry.id);
}

onMount(() => {
	mounted = true;
	const timer = window.setInterval(() => {
		if (!document.hidden) now = Date.now();
	}, 1000);
	return () => window.clearInterval(timer);
});
// 每次秒级 tick 触发时由 Rust/WASM 重新计算下一刷新时刻（时区与夏令时由 Rust 处理）。
$: if (mounted && activeSection === "games") {
	void now;
	void refreshResetTargets();
}
</script>

<section class="acg-shelf" aria-label="番剧与游戏进度">
	<header class="acg-shelf__tabs" role="tablist" aria-label="内容分类">
		{#each sections as section}
			<button
				type="button"
				role="tab"
				aria-selected={activeSection === section.id}
				class:is-active={activeSection === section.id}
				class="acg-shelf__tab"
				on:click={() => (activeSection = section.id)}
			>
				{section.label}
				<span>{section.count}</span>
			</button>
		{/each}
	</header>

	{#if activeSection === "anime"}
		{#if anime.length === 0}
			<div class="acg-empty">
				<span aria-hidden="true">◌</span>
				<p>{labels.emptyAnime}</p>
			</div>
		{:else}
			<div class="acg-grid">
				{#each anime as entry, index}
					{@const next = nextEpisodeTarget(entry)}
					{@const countdown = countdownTo(next, now)}
					<article class="acg-card acg-card--anime" style={`--acg-index:${index}`}>
						<div class="acg-card__visual">
							{#if entry.cover && !brokenCovers.has(entry.id)}
								<img
									src={entry.cover}
									alt={`${entry.title} 封面`}
									loading="lazy"
									decoding="async"
									on:error={() => markBroken(entry)}
								/>
							{:else}
								<span class="acg-card__fallback" aria-hidden="true">{entry.title.slice(0, 1)}</span>
							{/if}
							<span class="acg-card__status" data-tone={statusTone[entry.status]}>{statusLabels[entry.status]}</span>
						</div>
						<div class="acg-card__body">
							<div class="acg-card__heading">
								<div>
									<h2>{entry.title}</h2>
									{#if entry.originalTitle}<p>{entry.originalTitle}</p>{/if}
								</div>
								{#if typeof entry.rating === "number"}
									<div class="acg-rating" aria-label={`${labels.rating} ${entry.rating} / 10`}>
										<strong>{entry.rating.toFixed(1)}</strong>
										<span>/ 10</span>
									</div>
								{/if}
							</div>
							{#if typeof entry.current === "number" && typeof entry.total === "number" && entry.total > 0}
								<div class="acg-progress">
									<div class="acg-progress__label">
										<span>{labels.progress}</span>
										<strong>{entry.current} / {entry.total} {entry.unit ?? "集"}</strong>
									</div>
									<div class="acg-progress__track"><span style={`width:${progressPercent(entry)}%`}></span></div>
								</div>
							{/if}
							{#if countdown}
								<div class="acg-countdown">
									<span>{labels.nextEpisode}</span>
									<strong>{formatCountdown(countdown)}</strong>
									<small>{next?.toLocaleString("zh-CN", { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })}</small>
								</div>
							{/if}
							{#if entry.comment}<p class="acg-note">{entry.comment}</p>{/if}
							<footer class="acg-card__footer">
								<div class="acg-tags">
									{#each entry.tags ?? [] as tag}<span>#{tag}</span>{/each}
								</div>
								{#if entry.link}
									<a href={entry.link} target="_blank" rel="noopener noreferrer">{labels.view} <span aria-hidden="true">↗</span></a>
								{/if}
							</footer>
						</div>
					</article>
				{/each}
			</div>
		{/if}
	{:else if games.length === 0}
		<div class="acg-empty">
			<span aria-hidden="true">✧</span>
			<p>{labels.emptyGames}</p>
		</div>
	{:else}
		<div class="acg-grid">
			{#each games as entry, index}
				{@const target = resetTarget(entry)}
				{@const countdown = countdownTo(target, now)}
				<article class="acg-card acg-card--game" style={`--acg-index:${index}`}>
					<div class="acg-card__visual">
						{#if entry.cover && !brokenCovers.has(entry.id)}
							<img
								src={entry.cover}
								alt={`${entry.title} 封面`}
								loading="lazy"
								decoding="async"
								on:error={() => markBroken(entry)}
							/>
						{:else}
							<span class="acg-card__fallback" aria-hidden="true">{entry.title.slice(0, 1)}</span>
						{/if}
						<span class="acg-card__status" data-tone={statusTone[entry.status]}>{statusLabels[entry.status]}</span>
					</div>
					<div class="acg-card__body">
						<div class="acg-card__heading">
							<div>
								<h2>{entry.title}</h2>
								{#if entry.platform}<p>{entry.platform}</p>{/if}
							</div>
							{#if typeof entry.rating === "number"}
								<div class="acg-rating" aria-label={`${labels.rating} ${entry.rating} / 10`}>
									<strong>{entry.rating.toFixed(1)}</strong>
									<span>/ 10</span>
								</div>
							{/if}
						</div>
						{#if typeof entry.current === "number" && typeof entry.total === "number" && entry.total > 0}
							<div class="acg-progress">
								<div class="acg-progress__label">
									<span>{labels.progress}</span>
									<strong>{entry.current} / {entry.total} {entry.unit ?? "%"}</strong>
								</div>
								<div class="acg-progress__track"><span style={`width:${progressPercent(entry)}%`}></span></div>
							</div>
						{/if}
						{#if typeof entry.hours === "number"}
							<p class="acg-hours"><span>{labels.hours}</span><strong>{entry.hours.toFixed(1)} h</strong></p>
						{/if}
						{#if countdown}
							<div class="acg-countdown acg-countdown--daily">
								<span>{labels.dailyReset}</span>
								<strong>{formatCountdown(countdown)}</strong>
								{#if countdown.totalMs === 0}<small>{labels.resetReady}</small>{/if}
							</div>
						{/if}
						{#if entry.comment}<p class="acg-note">{entry.comment}</p>{/if}
						<footer class="acg-card__footer">
							<div class="acg-tags">
								{#each entry.tags ?? [] as tag}<span>#{tag}</span>{/each}
							</div>
							{#if entry.link}
								<a href={entry.link} target="_blank" rel="noopener noreferrer">{labels.view} <span aria-hidden="true">↗</span></a>
							{/if}
						</footer>
					</div>
				</article>
			{/each}
		</div>
	{/if}
</section>

<style>
	.acg-shelf {
		display: grid;
		gap: 1.4rem;
	}
	.acg-shelf__tabs {
		display: inline-flex;
		justify-self: start;
		gap: 0.25rem;
		padding: 0.28rem;
		border: 1px solid color-mix(in oklab, var(--deep-text, #142026) 12%, transparent);
		border-radius: 999px;
		background: color-mix(in oklab, var(--card-bg, transparent) 72%, var(--page-bg, #fff) 28%);
	}
	.acg-shelf__tab {
		display: inline-flex;
		align-items: center;
		gap: 0.45rem;
		min-height: 2.35rem;
		padding: 0.35rem 1rem;
		border: 0;
		border-radius: 999px;
		background: transparent;
		color: var(--content-meta, #5b6770);
		font: inherit;
		font-size: 0.82rem;
		cursor: pointer;
	}
	.acg-shelf__tab span {
		display: inline-grid;
		min-width: 1.3rem;
		height: 1.3rem;
		padding: 0 0.25rem;
		place-items: center;
		border-radius: 999px;
		background: color-mix(in oklab, currentColor 12%, transparent);
		font-size: 0.62rem;
	}
	.acg-shelf__tab.is-active {
		color: var(--deep-text, #162328);
		background: color-mix(in oklab, var(--link-color, #167c85) 16%, transparent);
		box-shadow: inset 0 0 0 1px color-mix(in oklab, var(--link-color, #167c85) 30%, transparent);
	}
	.acg-grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(100%, 21rem), 1fr));
		gap: 1.1rem;
	}
	.acg-card {
		position: relative;
		display: grid;
		grid-template-columns: 9rem minmax(0, 1fr);
		overflow: hidden;
		border: 1px solid color-mix(in oklab, var(--deep-text, #142026) 10%, transparent);
		border-radius: 1.15rem;
		background:
			linear-gradient(135deg, color-mix(in oklab, var(--link-color, #167c85) 6%, transparent) 0 38%, transparent 38%),
			color-mix(in oklab, var(--card-bg, transparent) 86%, var(--page-bg, #fff) 14%);
		box-shadow: 0 18px 38px -30px rgba(19, 36, 44, 0.5);
		transition: transform 220ms ease, border-color 220ms ease, box-shadow 220ms ease;
	}
	.acg-card:hover {
		border-color: color-mix(in oklab, var(--link-color, #167c85) 38%, transparent);
		box-shadow: 0 22px 42px -28px rgba(19, 36, 44, 0.52);
		transform: translateY(-3px);
	}
	.acg-card__visual {
		position: relative;
		min-height: 100%;
		overflow: hidden;
		background:
			radial-gradient(circle at 30% 20%, rgba(174, 223, 232, 0.5), transparent 46%),
			linear-gradient(160deg, #2c4856, #172a34 65%, #1f3c48);
	}
	.acg-card__visual img {
		width: 100%;
		height: 100%;
		min-height: 13rem;
		object-fit: cover;
		transition: transform 600ms cubic-bezier(0.2, 0.7, 0.2, 1);
	}
	.acg-card:hover .acg-card__visual img {
		transform: scale(1.035);
	}
	.acg-card__fallback {
		display: grid;
		height: 100%;
		min-height: 13rem;
		place-items: center;
		color: rgba(232, 246, 249, 0.88);
		font-family: var(--font-serif, Georgia, "Noto Serif SC", serif);
		font-size: 2.5rem;
	}
	.acg-card__status {
		position: absolute;
		top: 0.55rem;
		left: 0.55rem;
		padding: 0.24rem 0.55rem;
		border-radius: 999px;
		background: rgba(8, 20, 26, 0.62);
		color: #effafa;
		font-size: 0.62rem;
		letter-spacing: 0.05em;
		backdrop-filter: blur(8px);
	}
	.acg-card__status[data-tone="live"] {
		box-shadow: inset 0 0 0 1px rgba(111, 221, 226, 0.38);
	}
	.acg-card__status[data-tone="done"] {
		box-shadow: inset 0 0 0 1px rgba(233, 199, 130, 0.36);
	}
	.acg-card__body {
		display: flex;
		flex-direction: column;
		gap: 0.72rem;
		min-width: 0;
		padding: 1rem;
	}
	.acg-card__heading {
		display: flex;
		align-items: flex-start;
		justify-content: space-between;
		gap: 0.6rem;
	}
	.acg-card__heading h2 {
		margin: 0;
		overflow-wrap: anywhere;
		font-family: var(--font-serif, Georgia, "Noto Serif SC", serif);
		font-size: 1.08rem;
		font-weight: 600;
		line-height: 1.35;
	}
	.acg-card__heading p {
		margin: 0.25rem 0 0;
		color: var(--content-meta, #5b6770);
		font-size: 0.68rem;
	}
	.acg-rating {
		display: grid;
		flex: 0 0 auto;
		justify-items: end;
		padding-left: 0.5rem;
		border-left: 1px solid color-mix(in oklab, var(--deep-text, #142026) 12%, transparent);
	}
	.acg-rating strong {
		color: var(--link-color, #167c85);
		font-family: var(--font-serif, Georgia, "Noto Serif SC", serif);
		font-size: 1.35rem;
		font-weight: 600;
		line-height: 1;
		font-variant-numeric: tabular-nums;
	}
	.acg-rating span {
		margin-top: 0.15rem;
		color: var(--content-meta, #5b6770);
		font-size: 0.55rem;
	}
	.acg-progress {
		display: grid;
		gap: 0.35rem;
	}
	.acg-progress__label,
	.acg-hours {
		display: flex;
		align-items: baseline;
		justify-content: space-between;
		gap: 0.5rem;
		margin: 0;
		color: var(--content-meta, #5b6770);
		font-size: 0.66rem;
	}
	.acg-progress__label strong,
	.acg-hours strong {
		color: var(--deep-text, #142026);
		font-size: 0.7rem;
		font-variant-numeric: tabular-nums;
	}
	.acg-progress__track {
		height: 0.38rem;
		overflow: hidden;
		border-radius: 999px;
		background: color-mix(in oklab, var(--deep-text, #142026) 9%, transparent);
	}
	.acg-progress__track span {
		display: block;
		height: 100%;
		border-radius: inherit;
		background: linear-gradient(90deg, color-mix(in oklab, var(--link-color, #167c85) 75%, #fff), #8bcbd3);
	}
	.acg-countdown {
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		gap: 0.35rem 0.55rem;
		padding: 0.55rem 0.65rem;
		border: 1px solid color-mix(in oklab, var(--link-color, #167c85) 18%, transparent);
		border-radius: 0.7rem;
		background: color-mix(in oklab, var(--link-color, #167c85) 7%, transparent);
		color: var(--content-meta, #5b6770);
		font-size: 0.63rem;
	}
	.acg-countdown strong {
		color: var(--deep-text, #142026);
		font-family: var(--font-mono, "JetBrains Mono", monospace);
		font-size: 0.82rem;
		font-variant-numeric: tabular-nums;
		letter-spacing: 0.02em;
	}
	.acg-countdown small {
		margin-left: auto;
		color: var(--content-meta, #5b6770);
		font-size: 0.58rem;
	}
	.acg-note {
		display: -webkit-box;
		margin: 0;
		overflow: hidden;
		color: var(--content-meta, #5b6770);
		font-size: 0.74rem;
		line-height: 1.65;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 3;
	}
	.acg-card__footer {
		display: flex;
		align-items: flex-end;
		justify-content: space-between;
		gap: 0.6rem;
		margin-top: auto;
	}
	.acg-tags {
		display: flex;
		flex-wrap: wrap;
		gap: 0.28rem;
	}
	.acg-tags span {
		padding: 0.12rem 0.42rem;
		border-radius: 999px;
		background: color-mix(in oklab, var(--deep-text, #142026) 6%, transparent);
		color: var(--content-meta, #5b6770);
		font-size: 0.58rem;
	}
	.acg-card__footer a {
		flex: 0 0 auto;
		color: var(--link-color, #167c85);
		font-size: 0.66rem;
		font-weight: 600;
		text-decoration: none;
	}
	.acg-empty {
		display: grid;
		min-height: 16rem;
		place-items: center;
		align-content: center;
		gap: 0.5rem;
		border: 1px dashed color-mix(in oklab, var(--deep-text, #142026) 15%, transparent);
		border-radius: 1rem;
		color: var(--content-meta, #5b6770);
		font-size: 0.8rem;
		text-align: center;
	}
	.acg-empty span {
		font-size: 2rem;
		opacity: 0.45;
	}
	.acg-empty p {
		margin: 0;
	}
	@media (max-width: 640px) {
		.acg-card {
			grid-template-columns: 6.6rem minmax(0, 1fr);
		}
		.acg-card__visual img,
		.acg-card__fallback {
			min-height: 100%;
		}
		.acg-card__fallback {
			font-size: 1.9rem;
		}
		.acg-card__body {
			padding: 0.85rem;
		}
		.acg-card__heading h2 {
			font-size: 0.98rem;
		}
		.acg-rating strong {
			font-size: 1.12rem;
		}
		.acg-countdown small {
			width: 100%;
			margin-left: 0;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.acg-card,
		.acg-card__visual img {
			transition: none;
		}
	}
</style>
