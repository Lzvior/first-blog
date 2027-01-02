<script lang="ts">
import { onMount } from "svelte";
import type {
	MascotConfig,
	MascotExpression,
	MascotPortalTarget,
} from "@/types/features";
import { navigateToPage } from "@/utils/navigation-utils";
import SnowDragon from "./SnowDragon.svelte";

export let config: MascotConfig;
export let labels = {
	pat: "摸摸雪龙娘",
	feed: "投喂小鱼干",
	portal: "推开任意门",
	favor: "好感度",
	hide: "暂时收起看板娘",
	patCooldown: "让我缓一缓嘛……",
	feedCooldown: "还饱着呢，等会儿再吃。",
};

type StoredState = {
	favor: number;
	hidden?: boolean;
};

const STORAGE_KEY = "snow-dragon-mascot-v1";
const DEFAULT_LINES: Record<
	"greet" | "pat" | "patMax" | "feed" | "portal" | "rest",
	string[]
> = {
	greet: ["你回来啦，今天也一起慢慢走吧。", "窗外的雪停了一会儿，要听首歌吗？"],
	pat: [
		"唔……再摸一下也可以。",
		"头发会乱的啦。",
		"今天的风有点冷，你的手好暖。",
	],
	patMax: ["最喜欢你了。", "今天的雪，好像也没那么冷了。"],
	feed: ["小鱼干！谢谢你。", "这个味道，和我记忆里的冬天一样。"],
	portal: ["门后面是哪一站呢？", "跨过去之前，先把音乐留在身后吧。"],
	rest: ["那就先休息一下。", "一会儿再来找我。"],
};

let favor = 0;
let hidden = false;
let mounted = false;
let expression: MascotExpression = "idle";
let expressionTimer: number | null = null;
let bubble = "";
let bubbleTimer: number | null = null;
let lastPatAt = 0;
let rapidPats = 0;
let lastFeedAt = 0;
let lastPortalUrl = "";
let gazeX = 0;
let gazeY = 0;
let gazeFrame = 0;
let reducedMotion = false;
let characterElement: HTMLButtonElement | undefined;

$: anchors = config.anchor ?? "bottom-right";
$: size = Math.max(140, Math.min(420, config.size ?? 240));
$: level = Math.min(5, Math.floor(favor / 20) + 1);
$: favorPercent = Math.max(0, Math.min(100, favor));
$: interactions = {
	gaze: config.interactions?.gaze !== false,
	pat: config.interactions?.pat !== false,
	feed: config.interactions?.feed !== false,
	portal: Boolean(config.interactions?.portal),
};
$: portalTargets = (config.portalTargets ?? []).filter(isSafePortal);
$: canPortal = interactions.portal && portalTargets.length > 0;
$: customImageAvailable =
	config.mode === "custom" && Boolean(config.customImage?.trim());
$: if (!config.enabled) hidden = true;
$: if (mounted) {
	if (interactions.gaze && !reducedMotion && !hidden) startGaze();
	else stopGaze();
}

function isSafePortal(target: MascotPortalTarget): boolean {
	if (
		!target ||
		typeof target.url !== "string" ||
		typeof target.label !== "string"
	)
		return false;
	const url = target.url.trim();
	if (url.startsWith("/")) return !url.startsWith("//");
	try {
		const parsed = new URL(url);
		return parsed.protocol === "https:" || parsed.protocol === "http:";
	} catch {
		return false;
	}
}

function linesFor(kind: keyof typeof DEFAULT_LINES): string[] {
	const configured = config.lines?.[kind];
	return Array.isArray(configured) && configured.length > 0
		? configured
				.filter((line) => typeof line === "string" && line.trim())
				.map((line) => line.trim())
		: DEFAULT_LINES[kind];
}

function pickLine(kind: keyof typeof DEFAULT_LINES): string {
	const lines = linesFor(kind);
	return lines[Math.floor(Math.random() * lines.length)] ?? "……";
}

function readStorage() {
	try {
		const raw = window.localStorage.getItem(STORAGE_KEY);
		if (!raw) return;
		const parsed = JSON.parse(raw) as Partial<StoredState>;
		if (typeof parsed.favor === "number" && Number.isFinite(parsed.favor))
			favor = Math.max(0, Math.min(100, parsed.favor));
		if (typeof parsed.hidden === "boolean") hidden = parsed.hidden;
	} catch {
		// 浏览记录损坏时从零开始，不阻止看板娘出现。
	}
}

function persist() {
	if (!mounted) return;
	try {
		window.localStorage.setItem(
			STORAGE_KEY,
			JSON.stringify({ favor, hidden } satisfies StoredState),
		);
	} catch {
		// 私密模式下可能不能写入，状态仍保留在当前页面。
	}
}

function setExpression(next: MascotExpression, duration = 1900) {
	expression = next;
	if (expressionTimer !== null) window.clearTimeout(expressionTimer);
	expressionTimer = window.setTimeout(() => {
		expression = "idle";
		expressionTimer = null;
	}, duration);
}

function say(message: string, duration = 3600) {
	bubble = message;
	if (bubbleTimer !== null) window.clearTimeout(bubbleTimer);
	bubbleTimer = window.setTimeout(() => {
		bubble = "";
		bubbleTimer = null;
	}, duration);
}

function pat() {
	if (!config.enabled || hidden || !interactions.pat) return;
	const now = Date.now();
	const cooldown = config.cooldowns?.patMs ?? 900;
	if (now - lastPatAt < cooldown) {
		rapidPats += 1;
		if (rapidPats >= 2) {
			setExpression("pout", 1700);
			say(pickLine("rest"), 1800);
			rapidPats = 0;
		}
		return;
	}
	lastPatAt = now;
	rapidPats = 0;
	favor = Math.min(100, favor + 5);
	persist();
	if (favor >= 100) {
		setExpression("shy", 2200);
		say(pickLine("patMax"), 3800);
	} else if (favor >= 45) {
		setExpression("shy", 2000);
		say(pickLine("pat"), 3600);
	} else {
		setExpression("happy", 1900);
		say(pickLine("pat"), 3600);
	}
}

function feed() {
	if (!config.enabled || hidden || !interactions.feed) return;
	const now = Date.now();
	const cooldown = config.cooldowns?.feedMs ?? 60000;
	if (now - lastFeedAt < cooldown) {
		setExpression("pout", 1400);
		say(labels.feedCooldown, 2200);
		return;
	}
	lastFeedAt = now;
	favor = Math.min(100, favor + 12);
	persist();
	setExpression("eating", 2200);
	say(pickLine("feed"), 3800);
	window.setTimeout(() => {
		if (expression === "eating") setExpression("happy", 1600);
	}, 1800);
}

function portal() {
	if (!canPortal) return;
	const candidates = portalTargets.filter(
		(target) => target.url !== lastPortalUrl,
	);
	const pool = candidates.length > 0 ? candidates : portalTargets;
	const target = pool[Math.floor(Math.random() * pool.length)];
	if (!target) return;
	lastPortalUrl = target.url;
	setExpression("surprised", 1300);
	say(pickLine("portal"));
	window.setTimeout(() => {
		if (target.url.startsWith("/")) navigateToPage(target.url);
		else window.open(target.url, "_blank", "noopener,noreferrer");
	}, 260);
}

function onPointerMove(event: PointerEvent) {
	if (gazeFrame || !characterElement) return;
	const clientX = event.clientX;
	const clientY = event.clientY;
	gazeFrame = window.requestAnimationFrame(() => {
		gazeFrame = 0;
		if (!characterElement || hidden) return;
		const rect = characterElement.getBoundingClientRect();
		const centerX = rect.left + rect.width * 0.5;
		const centerY = rect.top + rect.height * 0.34;
		const radius = Math.max(window.innerWidth, window.innerHeight) * 0.45;
		gazeX = Math.max(-1, Math.min(1, (clientX - centerX) / radius));
		gazeY = Math.max(-1, Math.min(1, (clientY - centerY) / radius));
	});
}

function resetGaze() {
	gazeX = 0;
	gazeY = 0;
}

function startGaze() {
	if (mounted) {
		window.addEventListener("pointermove", onPointerMove, { passive: true });
		window.addEventListener("blur", resetGaze);
	}
}

function stopGaze() {
	if (typeof window === "undefined") return;
	window.removeEventListener("pointermove", onPointerMove);
	window.removeEventListener("blur", resetGaze);
	if (gazeFrame) window.cancelAnimationFrame(gazeFrame);
	gazeFrame = 0;
	resetGaze();
}

function hideMascot() {
	hidden = true;
	persist();
}

function greet() {
	if (!config.enabled || hidden) return;
	setExpression("idle");
	say(pickLine("greet"), 4600);
}

onMount(() => {
	mounted = true;
	reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
	readStorage();
	if (config.enabled && !hidden) {
		const timer = window.setTimeout(greet, 1100);
		return () => {
			mounted = false;
			window.clearTimeout(timer);
			if (expressionTimer !== null) window.clearTimeout(expressionTimer);
			if (bubbleTimer !== null) window.clearTimeout(bubbleTimer);
			stopGaze();
		};
	}
	return () => {
		mounted = false;
		if (expressionTimer !== null) window.clearTimeout(expressionTimer);
		if (bubbleTimer !== null) window.clearTimeout(bubbleTimer);
		stopGaze();
	};
});
</script>

{#if config.enabled && !hidden}
	<div
		class:list={["mascot-host", `mascot-host--${anchors}`, { "mascot-host--custom": customImageAvailable }]}
		style={`--mascot-size:${size}px;--mascot-offset-x:${config.offsetX ?? 24}px;--mascot-offset-y:${config.offsetY ?? 88}px`}
		data-expression={expression}
		data-level={level}
	>
		<div class="mascot-host__bubble" class:is-visible={Boolean(bubble)} aria-live="polite" aria-atomic="true">
			{bubble || "\u00a0"}
		</div>
		<div class="mascot-host__meter" aria-hidden={!mounted}>
			<span>Lv.{level}</span>
			<div class="mascot-host__meter-track"><i style={`width:${favorPercent}%`}></i></div>
			<span>{favorPercent}</span>
		</div>
		<button
			type="button"
			class="mascot-character"
			bind:this={characterElement}
			on:click={pat}
			aria-label={labels.pat}
			title={labels.pat}
		>
			{#if customImageAvailable}
				<img
					class="mascot-character__custom"
					style={`transform: perspective(920px) rotateY(${(gazeX * 8).toFixed(2)}deg) rotateX(${(-gazeY * 5).toFixed(2)}deg)`}
					src={config.customImage}
					alt="自定义看板娘立绘"
					draggable="false"
				/>
			{:else}
				<SnowDragon {expression} gazeX={interactions.gaze ? gazeX : 0} gazeY={interactions.gaze ? gazeY : 0} />
			{/if}
		</button>
		<div class="mascot-host__controls" role="group" aria-label="看板娘互动">
			{#if interactions.feed}
				<button type="button" class="mascot-control" on:click={feed} aria-label={labels.feed} title={labels.feed}>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 12c3-5 9-7 15-4-2 2-3 4-3 6 4 0 5 2 5 4-4 1-9 1-13-1-2-1-3-3-4-5zM5 13l-2 2m15-6 3-1m-4 10 1 3" /></svg>
					<span>小鱼干</span>
				</button>
			{/if}
			{#if canPortal}
				<button type="button" class="mascot-control" on:click={portal} aria-label={labels.portal} title={labels.portal}>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 20V5a2 2 0 0 1 2-2h8v19M10 20h8M6 20h4M14 10h1M15 6l3 3-3 3" /></svg>
					<span>任意门</span>
				</button>
			{/if}
			<button type="button" class="mascot-control mascot-control--quiet" on:click={hideMascot} aria-label={labels.hide} title={labels.hide}>
				<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18" /></svg>
			</button>
		</div>
	</div>
{/if}

<style>
	.mascot-host {
		position: fixed;
		display: flex;
		flex-direction: column;
		align-items: center;
		width: min(var(--mascot-size), 72vw);
		pointer-events: none;
		z-index: 900;
	}
	.mascot-host--bottom-right { right: var(--mascot-offset-x); bottom: var(--mascot-offset-y); }
	.mascot-host--bottom-left { left: var(--mascot-offset-x); bottom: var(--mascot-offset-y); }
	.mascot-host--top-right { right: var(--mascot-offset-x); top: var(--mascot-offset-y); }
	.mascot-host--top-left { left: var(--mascot-offset-x); top: var(--mascot-offset-y); }
	.mascot-character {
		position: relative;
		display: block;
		width: 100%;
		padding: 0;
		border: 0;
		background: none;
		cursor: pointer;
		pointer-events: auto;
		touch-action: manipulation;
		-webkit-tap-highlight-color: transparent;
	}
	.mascot-character:focus-visible {
		outline: 2px solid var(--link-color, #2b8993);
		outline-offset: 6px;
		border-radius: 45% 45% 20% 20%;
	}
	.mascot-character__custom {
		display: block;
		width: 100%;
		height: auto;
		object-fit: contain;
		filter: drop-shadow(0 14px 16px rgba(13, 35, 47, 0.2));
		transition: transform 160ms ease-out;
		transform-origin: 50% 88%;
		user-select: none;
	}
	.mascot-host__bubble {
		max-width: min(17rem, 80vw);
		min-width: 4rem;
		margin-bottom: 0.35rem;
		padding: 0.55rem 0.8rem;
		border: 1px solid color-mix(in oklab, var(--link-color, #2b8993) 25%, transparent);
		border-radius: 0.95rem 0.95rem 0.2rem 0.95rem;
		background: color-mix(in oklab, var(--card-bg, #fff) 92%, #f2fbfc 8%);
		box-shadow: 0 12px 24px -16px rgba(13, 35, 47, 0.4);
		color: var(--deep-text, #18272f);
		font-size: 0.76rem;
		line-height: 1.55;
		opacity: 0;
		transform: translateY(6px) scale(0.96);
		transform-origin: bottom center;
		transition: opacity 180ms ease, transform 180ms ease;
		backdrop-filter: blur(12px);
	}
	.mascot-host__bubble.is-visible {
		opacity: 1;
		transform: translateY(0) scale(1);
	}
	.mascot-host__meter {
		display: flex;
		align-items: center;
		gap: 0.35rem;
		margin-bottom: 0.2rem;
		padding: 0.22rem 0.5rem;
		border-radius: 999px;
		background: color-mix(in oklab, var(--card-bg, #fff) 78%, transparent);
		color: var(--content-meta, #60727b);
		font-size: 0.56rem;
		font-variant-numeric: tabular-nums;
		backdrop-filter: blur(10px);
		pointer-events: none;
	}
	.mascot-host__meter-track {
		width: 3.6rem;
		height: 0.24rem;
		overflow: hidden;
		border-radius: 999px;
		background: color-mix(in oklab, var(--deep-text, #17242b) 10%, transparent);
	}
	.mascot-host__meter-track i {
		display: block;
		height: 100%;
		border-radius: inherit;
		background: linear-gradient(90deg, #57a9b5, #e7a7af);
		transition: width 350ms ease;
	}
	.mascot-host__controls {
		display: flex;
		align-items: center;
		gap: 0.25rem;
		margin-top: -1.4rem;
		padding: 0.25rem;
		border: 1px solid color-mix(in oklab, var(--deep-text, #17242b) 12%, transparent);
		border-radius: 999px;
		background: color-mix(in oklab, var(--card-bg, #fff) 82%, var(--page-bg, #fff) 18%);
		box-shadow: 0 10px 24px -17px rgba(16, 34, 44, 0.5);
		backdrop-filter: blur(12px);
		pointer-events: auto;
		z-index: 1;
	}
	.mascot-control {
		display: inline-flex;
		align-items: center;
		gap: 0.24rem;
		min-height: 1.8rem;
		padding: 0.2rem 0.5rem;
		border: 0;
		border-radius: 999px;
		background: transparent;
		color: var(--content-meta, #60727b);
		font: inherit;
		font-size: 0.58rem;
		cursor: pointer;
		transition: background 160ms ease, color 160ms ease;
	}
	.mascot-control:hover,
	.mascot-control:focus-visible {
		background: color-mix(in oklab, var(--link-color, #2b8993) 12%, transparent);
		color: var(--deep-text, #17242b);
	}
	.mascot-control svg {
		width: 0.9rem;
		height: 0.9rem;
		fill: none;
		stroke: currentColor;
		stroke-width: 1.55;
		stroke-linecap: round;
		stroke-linejoin: round;
	}
	.mascot-control--quiet {
		padding-inline: 0.4rem;
	}
	.mascot-control--quiet span {
		display: none;
	}
	:global(.dark) .mascot-host__bubble {
		background: rgba(17, 31, 40, 0.92);
	}
	:global(.dark) .mascot-host__controls,
	:global(.dark) .mascot-host__meter {
		background: rgba(17, 31, 40, 0.82);
	}
	@media (max-width: 720px) {
		.mascot-host {
			width: min(var(--mascot-size), 48vw);
		}
		.mascot-host--bottom-right { right: 0.4rem; bottom: 5.4rem; }
		.mascot-host--bottom-left { left: 0.4rem; bottom: 5.4rem; }
		.mascot-control span {
			display: none;
		}
		.mascot-control {
			padding: 0.28rem;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.mascot-host__bubble,
		.mascot-character__custom,
		.mascot-control {
			transition: none;
		}
	}
</style>
