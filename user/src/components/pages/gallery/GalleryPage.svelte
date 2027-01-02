<script lang="ts">
import { onMount, tick } from "svelte";
import type { GalleryCategory, GalleryWork } from "@/types/features";
import { copyText, extractPalette } from "@/utils/gallery-palette";
import GalleryBookPage from "./GalleryBookPage.svelte";

export let works: GalleryWork[] = [];
export let labels: {
	all: string;
	ai: string;
	game: string;
	book: string;
	wall: string;
	empty: string;
	slideshow: string;
	pause: string;
	previous: string;
	next: string;
	close: string;
	palette: string;
	paletteUnavailable: string;
	copied: string;
	copyFailed: string;
} = {
	all: "全部图片",
	ai: "AI绘图",
	game: "游戏插画",
	book: "翻页画册",
	wall: "美术馆墙",
	empty: "还没有挂上作品",
	slideshow: "开始放映",
	pause: "暂停放映",
	previous: "上一幅",
	next: "下一幅",
	close: "关闭灯箱",
	palette: "画作五色",
	paletteUnavailable: "这张图片不允许读取像素，无法提取色板",
	copied: "已复制色值",
	copyFailed: "复制失败，请手动选择色值",
};

type FilterId = "all" | GalleryCategory;
type ViewId = "book" | "wall";
type TurnState = { from: number; to: number; direction: -1 | 1 };

const filters: Array<{ id: FilterId; key: "all" | "ai" | "game" }> = [
	{ id: "all", key: "all" },
	{ id: "ai", key: "ai" },
	{ id: "game", key: "game" },
];
const categoryLabel = (category: GalleryCategory) =>
	category === "ai" ? labels.ai : labels.game;
const prefersReducedMotion = () =>
	typeof window !== "undefined" &&
	window.matchMedia("(prefers-reduced-motion: reduce)").matches;

let filter: FilterId = "all";
let view: ViewId = "book";
let perPage = 1;
let spread = 0;
let turning: TurnState | null = null;
let turnData: {
	left?: GalleryWork;
	right?: GalleryWork;
	leafFront?: GalleryWork;
	leafBack?: GalleryWork;
} | null = null;
let turnTimer: number | null = null;
let lightboxIndex = -1;
let palette: string[] = [];
let paletteLoading = false;
let paletteMessage = "";
let slideshow = false;
let hoveringLightbox = false;
let lightboxTimer: number | null = null;
let closeButton: HTMLButtonElement | undefined;
let pointerStart: { x: number; y: number; id: number } | null = null;
let lastFocus: HTMLElement | null = null;
let mounted = false;
let copiedColor = "";

$: filtered = works.filter(
	(work) => filter === "all" || work.category === filter,
);
$: pageCount = Math.max(1, Math.ceil(filtered.length / perPage));
$: if (mounted && spread > pageCount - 1) spread = Math.max(0, pageCount - 1);
$: currentWorks = filtered.slice(spread * perPage, spread * perPage + perPage);
$: currentLightbox = lightboxIndex >= 0 ? filtered[lightboxIndex] : undefined;
$: counts = {
	all: works.length,
	ai: works.filter((work) => work.category === "ai").length,
	game: works.filter((work) => work.category === "game").length,
};

const workAt = (
	targetSpread: number,
	offset: number,
): GalleryWork | undefined => filtered[targetSpread * perPage + offset];

function buildTurnData(next: TurnState): NonNullable<typeof turnData> {
	const currentLeft = workAt(next.from, 0);
	const currentRight = perPage === 2 ? workAt(next.from, 1) : undefined;
	const targetLeft = workAt(next.to, 0);
	const targetRight = perPage === 2 ? workAt(next.to, 1) : undefined;
	if (next.direction === 1) {
		return perPage === 2
			? {
					left: currentLeft,
					right: targetRight,
					leafFront: currentRight,
					leafBack: targetLeft,
				}
			: { right: targetLeft, leafFront: currentLeft, leafBack: targetLeft };
	}
	return perPage === 2
		? {
				left: targetLeft,
				right: currentRight,
				leafFront: currentLeft,
				leafBack: targetRight,
			}
		: { right: targetLeft, leafFront: currentLeft, leafBack: targetLeft };
}

function clearTurnTimer() {
	if (turnTimer !== null) {
		window.clearTimeout(turnTimer);
		turnTimer = null;
	}
}

function syncUrl() {
	if (!mounted) return;
	const url = new URL(window.location.href);
	url.searchParams.set("view", view);
	if (filter !== "all") url.searchParams.set("filter", filter);
	else url.searchParams.delete("filter");
	const work = currentLightbox;
	if (work) url.searchParams.set("work", work.id);
	else url.searchParams.delete("work");
	window.history.replaceState(
		window.history.state,
		"",
		`${url.pathname}${url.search}${url.hash}`,
	);
}

function goTo(target: number) {
	if (turning || target < 0 || target >= pageCount || target === spread) return;
	if (prefersReducedMotion()) {
		spread = target;
		syncUrl();
		return;
	}
	const next: TurnState = {
		from: spread,
		to: target,
		direction: target > spread ? 1 : -1,
	};
	clearTurnTimer();
	turnData = buildTurnData(next);
	turning = next;
	turnTimer = window.setTimeout(() => {
		spread = next.to;
		turning = null;
		turnData = null;
		turnTimer = null;
		syncUrl();
	}, 640);
}

function turn(direction: -1 | 1) {
	goTo(spread + direction);
}

function setFilter(next: FilterId) {
	if (filter === next && spread === 0) return;
	clearTurnTimer();
	turning = null;
	turnData = null;
	filter = next;
	spread = 0;
	lightboxIndex = -1;
	syncUrl();
}

function setView(next: ViewId) {
	if (view === next) return;
	view = next;
	syncUrl();
}

function openLightbox(index: number) {
	if (index < 0 || index >= filtered.length) return;
	lastFocus =
		document.activeElement instanceof HTMLElement
			? document.activeElement
			: null;
	lightboxIndex = index;
	slideshow = false;
	palette = [];
	paletteMessage = "";
	void loadPalette(filtered[index]);
	void tick().then(() => closeButton?.focus());
	syncUrl();
}

function closeLightbox() {
	lightboxIndex = -1;
	slideshow = false;
	palette = [];
	paletteMessage = "";
	lastFocus?.focus();
	syncUrl();
}

function stepLightbox(direction: -1 | 1) {
	if (!filtered.length || lightboxIndex < 0) return;
	const next = (lightboxIndex + direction + filtered.length) % filtered.length;
	lightboxIndex = next;
	palette = [];
	paletteMessage = "";
	void loadPalette(filtered[next]);
	syncUrl();
}

function loadPalette(work: GalleryWork) {
	palette = [];
	paletteLoading = true;
	const image = new Image();
	let sameOrigin = true;
	try {
		sameOrigin =
			new URL(work.src, window.location.href).origin === window.location.origin;
	} catch {
		sameOrigin = false;
	}
	if (!sameOrigin) image.crossOrigin = "anonymous";
	image.onload = () => {
		void (async () => {
			const colors = await extractPalette(image);
			if (currentLightbox?.id !== work.id) return;
			palette = colors;
			paletteLoading = false;
		})();
	};
	image.onerror = () => {
		if (currentLightbox?.id !== work.id) return;
		paletteLoading = false;
	};
	image.src = work.src;
}

async function copyColor(color: string) {
	const ok = await copyText(color);
	copiedColor = color;
	paletteMessage = ok ? labels.copied : labels.copyFailed;
	window.setTimeout(() => {
		if (copiedColor === color) copiedColor = "";
	}, 1800);
}

function toggleSlideshow() {
	if (filtered.length < 2) return;
	slideshow = !slideshow;
}

function onPointerDown(event: PointerEvent) {
	if (lightboxIndex >= 0 || turning) return;
	pointerStart = { x: event.clientX, y: event.clientY, id: event.pointerId };
}

function onPointerUp(event: PointerEvent) {
	if (
		!pointerStart ||
		pointerStart.id !== event.pointerId ||
		lightboxIndex >= 0 ||
		turning
	)
		return;
	const dx = event.clientX - pointerStart.x;
	const dy = event.clientY - pointerStart.y;
	pointerStart = null;
	if (Math.abs(dx) < 46 || Math.abs(dx) < Math.abs(dy)) return;
	turn(dx < 0 ? 1 : -1);
}

function onKeydown(event: KeyboardEvent) {
	const tag = (event.target as HTMLElement | null)?.tagName;
	if (
		tag === "INPUT" ||
		tag === "TEXTAREA" ||
		(event.target as HTMLElement | null)?.isContentEditable
	)
		return;
	if (event.key === "Escape" && lightboxIndex >= 0) {
		event.preventDefault();
		closeLightbox();
		return;
	}
	if (lightboxIndex >= 0) {
		if (event.key === "ArrowLeft") {
			event.preventDefault();
			stepLightbox(-1);
		} else if (event.key === "ArrowRight") {
			event.preventDefault();
			stepLightbox(1);
		} else if (event.key === " ") {
			event.preventDefault();
			toggleSlideshow();
		}
		return;
	}
	if (event.key === "ArrowLeft") {
		event.preventDefault();
		turn(-1);
	} else if (event.key === "ArrowRight") {
		event.preventDefault();
		turn(1);
	}
}

function onResize() {
	const nextPerPage = window.innerWidth >= 900 ? 2 : 1;
	if (nextPerPage === perPage) return;
	const firstVisible = spread * perPage;
	perPage = nextPerPage;
	spread = Math.floor(firstVisible / perPage);
	clearTurnTimer();
	turning = null;
	turnData = null;
}

onMount(() => {
	mounted = true;
	const params = new URLSearchParams(window.location.search);
	const requestedView = params.get("view");
	const requestedFilter = params.get("filter");
	if (requestedView === "wall" || requestedView === "book")
		view = requestedView;
	if (
		requestedFilter === "ai" ||
		requestedFilter === "game" ||
		requestedFilter === "all"
	)
		filter = requestedFilter;
	onResize();
	const requestedWork = params.get("work");
	if (requestedWork) {
		const index = filtered.findIndex((work) => work.id === requestedWork);
		if (index >= 0) openLightbox(index);
	}
	window.addEventListener("keydown", onKeydown);
	window.addEventListener("resize", onResize);
	lightboxTimer = window.setInterval(() => {
		if (
			!slideshow ||
			lightboxIndex < 0 ||
			hoveringLightbox ||
			filtered.length < 2
		)
			return;
		stepLightbox(1);
	}, 4800);
	return () => {
		mounted = false;
		clearTurnTimer();
		if (lightboxTimer !== null) window.clearInterval(lightboxTimer);
		window.removeEventListener("keydown", onKeydown);
		window.removeEventListener("resize", onResize);
		document.body.style.removeProperty("overflow");
	};
});

$: if (mounted) {
	document.body.style.overflow = lightboxIndex >= 0 ? "hidden" : "";
}
$: if (!slideshow) hoveringLightbox = false;

$: turnData = turning ? buildTurnData(turning) : null;
</script>

<section
	class="gallery-experience"
	data-view={view}
	data-filter={filter}
	aria-label="视觉相册"
>
	<header class="gallery-toolbar">
		<div class="gallery-toolbar__filters" role="tablist" aria-label="作品分类">
			{#each filters as item}
				<button
					type="button"
					role="tab"
					aria-selected={filter === item.id}
					class:is-active={filter === item.id}
					class="gallery-pill"
					on:click={() => setFilter(item.id)}
				>
					{labels[item.key]}
					<span>{counts[item.id]}</span>
				</button>
			{/each}
		</div>
		<div class="gallery-toolbar__views" role="group" aria-label="浏览方式">
			<button
				type="button"
				class:is-active={view === "book"}
				class="gallery-view-button"
				aria-pressed={view === "book"}
				on:click={() => setView("book")}
			>
				<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 5.5c2.7-.8 5.3-.4 8 1.2 2.7-1.6 5.3-2 8-1.2v13c-2.7-.8-5.3-.4-8 1.2-2.7-1.6-5.3-2-8-1.2zM12 6.7v13" /></svg>
				{labels.book}
			</button>
			<button
				type="button"
				class:is-active={view === "wall"}
				class="gallery-view-button"
				aria-pressed={view === "wall"}
				on:click={() => setView("wall")}
			>
				<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 4h7v7H4zM13 4h7v5h-7zM4 13h6v7H4zM12 11h8v9h-8z" /></svg>
				{labels.wall}
			</button>
		</div>
	</header>

	{#if filtered.length === 0}
		<div class="gallery-empty">
			<div class="gallery-empty__frame" aria-hidden="true">
				<span></span>
			</div>
			<h2>{labels.empty}</h2>
			<p>在后台「相册」添加作品，或把图片放进 <code>public/gallery</code> 后重新构建。</p>
		</div>
	{:else if view === "book"}
		<div class="gallery-book-shell">
			<div class="gallery-book-heading">
				<p class="gallery-eyebrow">The Winter Folio</p>
				<span>第 {spread + 1} / {pageCount} 幅跨页</span>
			</div>
			<div class="gallery-book-stage">
				<button
					type="button"
					class="gallery-book-turn gallery-book-turn--prev"
					aria-label={labels.previous}
					disabled={spread <= 0 || Boolean(turning)}
					on:click={() => turn(-1)}
				>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m14.5 5-7 7 7 7" /></svg>
				</button>
				<div
					class:list={["gallery-book", `gallery-book--${perPage === 2 ? "spread" : "single"}`, { "is-turning": Boolean(turning) }]}
					role="group"
					aria-roledescription="画册"
					aria-label={`第 ${spread + 1} 页，共 ${pageCount} 页`}
					on:pointerdown={onPointerDown}
					on:pointerup={onPointerUp}
					on:pointercancel={() => (pointerStart = null)}
				>
					{#if turning && turnData && perPage === 2}
						<div class="gallery-book__spread" aria-hidden="true">
							<GalleryBookPage work={turnData.left} side="left" />
							<GalleryBookPage work={turnData.right} side="right" />
						</div>
						<div class:list={["gallery-book__leaf", `gallery-book__leaf--${turning.direction === 1 ? "next" : "prev"}`]}>
							<div class="gallery-book__leaf-face gallery-book__leaf-face--front">
								<GalleryBookPage work={turnData.leafFront} side={turning.direction === 1 ? "right" : "left"} sheet />
							</div>
							<div class="gallery-book__leaf-face gallery-book__leaf-face--back">
								<GalleryBookPage work={turnData.leafBack} side={turning.direction === 1 ? "left" : "right"} sheet />
							</div>
						</div>
					{:else if turning && turnData && perPage === 1}
						<div class="gallery-book__single-under" aria-hidden="true">
							<GalleryBookPage work={turnData.right} side="single" />
						</div>
						<div class:list={["gallery-book__leaf", "gallery-book__leaf--single", `gallery-book__leaf--${turning.direction === 1 ? "next" : "prev"}`]}>
							<div class="gallery-book__leaf-face gallery-book__leaf-face--front">
								<GalleryBookPage work={turnData.leafFront} side="single" sheet />
							</div>
							<div class="gallery-book__leaf-face gallery-book__leaf-face--back">
								<GalleryBookPage work={turnData.leafBack} side="single" sheet />
							</div>
						</div>
					{:else if perPage === 2}
						<div class="gallery-book__spread">
							<button type="button" class="gallery-book__page-button" aria-label={`${labels.previous}: ${currentWorks[0]?.title ?? ""}`} on:click={() => openLightbox(spread * perPage)}>
								<GalleryBookPage work={currentWorks[0]} side="left" />
							</button>
							<button type="button" class="gallery-book__page-button" aria-label={`${labels.next}: ${currentWorks[1]?.title ?? ""}`} on:click={() => openLightbox(spread * perPage + 1)} disabled={!currentWorks[1]}>
								<GalleryBookPage work={currentWorks[1]} side="right" />
							</button>
						</div>
					{:else}
						<div class="gallery-book__single-under">
							<button type="button" class="gallery-book__page-button" aria-label={currentWorks[0]?.title ?? ""} on:click={() => openLightbox(spread)}>
								<GalleryBookPage work={currentWorks[0]} side="single" />
							</button>
						</div>
					{/if}
				</div>
				<button
					type="button"
					class="gallery-book-turn gallery-book-turn--next"
					aria-label={labels.next}
					disabled={spread >= pageCount - 1 || Boolean(turning)}
					on:click={() => turn(1)}
				>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m9.5 5 7 7-7 7" /></svg>
				</button>
			</div>
			<div class="gallery-book-dots" aria-hidden="true">
				{#each Array(pageCount) as _, index}
					<span class:is-active={index === spread}></span>
				{/each}
			</div>
			<p class="gallery-book-hint">点击某一页打开灯箱，左右拖动或使用方向键翻页</p>
		</div>
	{:else}
		<div class="gallery-wall">
			<div class="gallery-wall__rail" aria-hidden="true"></div>
			{#each filtered as work, index}
				<button type="button" class="gallery-painting" on:click={() => openLightbox(index)} aria-label={`${labels.palette}: ${work.title}`}>
					<span class="gallery-painting__frame">
						<span class="gallery-painting__mat">
							<img
								src={work.src}
								alt={work.alt || work.title}
								loading="lazy"
								decoding="async"
								width={work.width}
								height={work.height}
							/>
						</span>
					</span>
					<span class="gallery-painting__plaque">
						<strong>{work.title}</strong>
						<small>{categoryLabel(work.category)} · {work.date}</small>
					</span>
				</button>
			{/each}
		</div>
	{/if}
</section>

{#if currentLightbox}
	<div
		class="gallery-lightbox"
		role="dialog"
		aria-modal="true"
		aria-label={currentLightbox.title}
		on:pointerenter={() => (hoveringLightbox = true)}
		on:pointerleave={() => (hoveringLightbox = false)}
		on:focusin={() => (hoveringLightbox = true)}
		on:focusout={() => (hoveringLightbox = false)}
	>
		<button type="button" class="gallery-lightbox__scrim" aria-label={labels.close} on:click={closeLightbox}></button>
		<div class="gallery-lightbox__frame">
			<header class="gallery-lightbox__top">
				<div>
					<p class="gallery-eyebrow">{categoryLabel(currentLightbox.category)} / {currentLightbox.date}</p>
					<h2>{currentLightbox.title}</h2>
				</div>
				<button type="button" class="gallery-lightbox__icon" bind:this={closeButton} aria-label={labels.close} on:click={closeLightbox}>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18" /></svg>
				</button>
			</header>
			<div class="gallery-lightbox__stage">
				<button type="button" class="gallery-lightbox__nav" aria-label={labels.previous} on:click={() => stepLightbox(-1)} disabled={filtered.length < 2}>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m14.5 5-7 7 7 7" /></svg>
				</button>
				<figure class="gallery-lightbox__figure">
					<img
						class="gallery-lightbox__image"
						src={currentLightbox.src}
						alt={currentLightbox.alt || currentLightbox.title}
						decoding="async"
					/>
					{#if currentLightbox.caption}<figcaption>{currentLightbox.caption}</figcaption>{/if}
				</figure>
				<button type="button" class="gallery-lightbox__nav" aria-label={labels.next} on:click={() => stepLightbox(1)} disabled={filtered.length < 2}>
					<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m9.5 5 7 7-7 7" /></svg>
				</button>
			</div>
			<footer class="gallery-lightbox__bottom">
				<div class="gallery-lightbox__palette" aria-label={labels.palette}>
					<span class="gallery-lightbox__label">{labels.palette}</span>
					{#if palette.length > 0}
						<div class="gallery-swatches">
							{#each palette as color}
								<button
									type="button"
									class="gallery-swatch"
									style={`--swatch:${color}`}
									title={color}
									aria-label={`${color}`}
									on:click={() => copyColor(color)}
								>
									<span>{color}</span>
								</button>
							{/each}
						</div>
					{:else if paletteLoading}
						<span class="gallery-lightbox__hint">正在读取画作颜色…</span>
					{:else}
						<span class="gallery-lightbox__hint">{labels.paletteUnavailable}</span>
					{/if}
					<span class="gallery-lightbox__status" aria-live="polite">{paletteMessage}</span>
				</div>
				<div class="gallery-lightbox__actions">
					<button
						type="button"
						class:is-active={slideshow}
						class="gallery-slideshow"
						disabled={filtered.length < 2}
						aria-pressed={slideshow}
						on:click={toggleSlideshow}
					>
						{#if slideshow}
							<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5v14M16 5v14" /></svg>
							{labels.pause}
						{:else}
							<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m8 5 11 7-11 7z" /></svg>
							{labels.slideshow}
						{/if}
					</button>
					<span>{lightboxIndex + 1} / {filtered.length}</span>
				</div>
			</footer>
		</div>
	</div>
{/if}

<style>
	.gallery-experience {
		--gallery-ink: var(--deep-text, #142026);
		--gallery-muted: var(--content-meta, #5e6c75);
		--gallery-line: color-mix(in oklab, var(--gallery-ink) 14%, transparent);
		--gallery-accent: var(--link-color, #1c7984);
		display: grid;
		gap: 1.35rem;
	}
	.gallery-toolbar {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 0.8rem;
	}
	.gallery-toolbar__filters,
	.gallery-toolbar__views {
		display: flex;
		flex-wrap: wrap;
		gap: 0.35rem;
		padding: 0.25rem;
		border: 1px solid var(--gallery-line);
		border-radius: 999px;
		background: color-mix(in oklab, var(--card-bg, transparent) 70%, var(--page-bg, #fff) 30%);
	}
	.gallery-pill,
	.gallery-view-button {
		display: inline-flex;
		align-items: center;
		gap: 0.45rem;
		min-height: 2.4rem;
		padding: 0.4rem 0.9rem;
		border: 0;
		border-radius: 999px;
		background: transparent;
		color: var(--gallery-muted);
		font: inherit;
		font-size: 0.82rem;
		cursor: pointer;
		transition: color 180ms ease, background 180ms ease, transform 180ms ease;
	}
	.gallery-pill span {
		display: inline-grid;
		min-width: 1.35rem;
		height: 1.35rem;
		padding: 0 0.3rem;
		place-items: center;
		border-radius: 999px;
		background: color-mix(in oklab, currentColor 12%, transparent);
		font-size: 0.65rem;
		font-variant-numeric: tabular-nums;
	}
	.gallery-pill.is-active,
	.gallery-view-button.is-active {
		color: var(--gallery-ink);
		background: color-mix(in oklab, var(--gallery-accent) 18%, transparent);
		box-shadow: inset 0 0 0 1px color-mix(in oklab, var(--gallery-accent) 32%, transparent);
	}
	.gallery-pill:hover,
	.gallery-view-button:hover {
		color: var(--gallery-ink);
	}
	.gallery-view-button svg,
	.gallery-book-turn svg,
	.gallery-lightbox__icon svg,
	.gallery-lightbox__nav svg,
	.gallery-slideshow svg {
		width: 1.05rem;
		height: 1.05rem;
		fill: none;
		stroke: currentColor;
		stroke-width: 1.6;
		stroke-linecap: round;
		stroke-linejoin: round;
	}
	.gallery-eyebrow {
		margin: 0;
		color: var(--gallery-accent);
		font-size: 0.64rem;
		font-weight: 700;
		letter-spacing: 0.18em;
		text-transform: uppercase;
	}
	.gallery-empty {
		display: grid;
		min-height: 26rem;
		place-items: center;
		align-content: center;
		gap: 0.75rem;
		padding: 3rem 1rem;
		border: 1px dashed var(--gallery-line);
		border-radius: 1.25rem;
		text-align: center;
		background:
			radial-gradient(circle at 50% 10%, color-mix(in oklab, var(--gallery-accent) 10%, transparent), transparent 48%);
	}
	.gallery-empty h2 {
		margin: 0.4rem 0 0;
		font-family: var(--font-serif, Georgia, "Noto Serif SC", serif);
		font-size: 1.35rem;
		font-weight: 500;
	}
	.gallery-empty p {
		max-width: 30rem;
		margin: 0;
		color: var(--gallery-muted);
		font-size: 0.84rem;
		line-height: 1.7;
	}
	.gallery-empty code {
		padding: 0.12rem 0.34rem;
		border-radius: 0.3rem;
		background: color-mix(in oklab, var(--gallery-ink) 8%, transparent);
		font-size: 0.76rem;
	}
	.gallery-empty__frame {
		display: grid;
		width: 5.5rem;
		height: 6.8rem;
		padding: 0.55rem;
		place-items: center;
		border: 0.42rem solid #74848c;
		background: #f6f3ed;
		box-shadow: 0 14px 35px rgba(20, 38, 47, 0.16);
		transform: rotate(-3deg);
	}
	.gallery-empty__frame span {
		width: 100%;
		height: 100%;
		background:
			linear-gradient(140deg, #b5d9e2 0 45%, #89b7c5 45% 52%, #e7f2f4 52%);
	}
	.gallery-book-shell {
		display: grid;
		gap: 0.85rem;
	}
	.gallery-book-heading {
		display: flex;
		align-items: baseline;
		justify-content: space-between;
		gap: 1rem;
		color: var(--gallery-muted);
		font-size: 0.72rem;
	}
	.gallery-book-stage {
		position: relative;
		display: grid;
		grid-template-columns: auto minmax(0, 1fr) auto;
		align-items: center;
		gap: clamp(0.4rem, 1.4vw, 1.1rem);
		padding: clamp(0.8rem, 2vw, 1.6rem);
		border: 1px solid var(--gallery-line);
		border-radius: 1.3rem;
		background:
			radial-gradient(ellipse at 50% 0%, color-mix(in oklab, var(--gallery-accent) 11%, transparent), transparent 55%),
			color-mix(in oklab, var(--card-bg, transparent) 82%, #eae5da 18%);
		perspective: 1800px;
		overflow: hidden;
	}
	.gallery-book-stage::before {
		position: absolute;
		inset: auto 12% 1.1rem;
		height: 1.2rem;
		border-radius: 50%;
		background: rgba(16, 34, 44, 0.2);
		content: "";
		filter: blur(18px);
		pointer-events: none;
	}
	.gallery-book {
		position: relative;
		width: min(100%, 1080px);
		height: clamp(26rem, 58vh, 38rem);
		margin: auto;
		transform-style: preserve-3d;
	}
	.gallery-book--spread {
		display: block;
	}
	.gallery-book__spread {
		position: absolute;
		inset: 0;
		display: grid;
		grid-template-columns: 1fr 1fr;
		overflow: hidden;
		border-radius: 0.5rem;
		box-shadow:
			0 28px 45px -24px rgba(15, 34, 43, 0.55),
			0 2px 0 rgba(255, 255, 255, 0.38),
			-12px 0 16px -14px rgba(15, 34, 43, 0.18),
			12px 0 16px -14px rgba(15, 34, 43, 0.18);
	}
	.gallery-book__spread::after {
		position: absolute;
		top: 0;
		bottom: 0;
		left: 50%;
		width: 1.1rem;
		background: linear-gradient(90deg, transparent, rgba(21, 37, 45, 0.18) 45%, rgba(255, 255, 255, 0.45) 52%, transparent);
		content: "";
		pointer-events: none;
		transform: translateX(-50%);
	}
	.gallery-book__page-button {
		display: block;
		min-width: 0;
		padding: 0;
		border: 0;
		background: none;
		text-align: inherit;
		cursor: zoom-in;
	}
	.gallery-book__page-button:disabled {
		cursor: default;
	}
	.gallery-book--single {
		width: min(100%, 36rem);
	}
	.gallery-book__single-under {
		position: absolute;
		inset: 0;
		overflow: hidden;
		border-radius: 0.45rem;
		box-shadow: 0 28px 45px -24px rgba(15, 34, 43, 0.55);
	}
	.gallery-book__leaf {
		position: absolute;
		top: 0;
		width: 50%;
		height: 100%;
		transform-style: preserve-3d;
		z-index: 3;
	}
	.gallery-book__leaf--next {
		right: 0;
		transform-origin: left center;
		animation: gallery-leaf-next 640ms cubic-bezier(0.3, 0.05, 0.25, 1) both;
	}
	.gallery-book__leaf--prev {
		left: 0;
		transform-origin: right center;
		animation: gallery-leaf-prev 640ms cubic-bezier(0.3, 0.05, 0.25, 1) both;
	}
	.gallery-book__leaf--single {
		left: 0;
		width: 100%;
	}
	.gallery-book__leaf-face {
		position: absolute;
		inset: 0;
		backface-visibility: hidden;
		box-shadow: 0 18px 28px -20px rgba(15, 34, 43, 0.45);
	}
	.gallery-book__leaf-face--back {
		transform: rotateY(180deg);
	}
	@keyframes gallery-leaf-next {
		from { transform: rotateY(0); }
		to { transform: rotateY(-180deg); }
	}
	@keyframes gallery-leaf-prev {
		from { transform: rotateY(0); }
		to { transform: rotateY(180deg); }
	}
	.gallery-book-turn {
		position: relative;
		display: grid;
		width: 2.4rem;
		height: 2.4rem;
		place-items: center;
		border: 1px solid var(--gallery-line);
		border-radius: 999px;
		background: color-mix(in oklab, var(--card-bg, #fff) 80%, transparent);
		color: var(--gallery-ink);
		cursor: pointer;
		z-index: 4;
	}
	.gallery-book-turn:disabled {
		opacity: 0.3;
		cursor: default;
	}
	.gallery-book-dots {
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: 0.32rem;
	}
	.gallery-book-dots span {
		width: 0.38rem;
		height: 0.38rem;
		border-radius: 999px;
		background: color-mix(in oklab, var(--gallery-ink) 18%, transparent);
		transition: width 180ms ease, background 180ms ease;
	}
	.gallery-book-dots span.is-active {
		width: 1.3rem;
		background: var(--gallery-accent);
	}
	.gallery-book-hint {
		margin: 0;
		color: var(--gallery-muted);
		font-size: 0.7rem;
		text-align: center;
	}
	.gallery-wall {
		position: relative;
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(100%, 15rem), 1fr));
		align-items: start;
		gap: clamp(1.4rem, 3vw, 2.6rem);
		padding: clamp(1rem, 3vw, 2.2rem) clamp(0.4rem, 1vw, 1rem) 2rem;
		border-radius: 1.2rem;
		background:
			linear-gradient(180deg, color-mix(in oklab, var(--gallery-accent) 8%, transparent), transparent 32%),
			color-mix(in oklab, var(--card-bg, transparent) 55%, var(--page-bg, #fff) 45%);
	}
	.gallery-wall__rail {
		position: absolute;
		top: 1.6rem;
		right: 5%;
		left: 5%;
		height: 1px;
		background: linear-gradient(90deg, transparent, color-mix(in oklab, var(--gallery-ink) 18%, transparent), transparent);
	}
	.gallery-painting {
		position: relative;
		display: grid;
		gap: 0.75rem;
		min-width: 0;
		padding: 0;
		border: 0;
		background: none;
		color: inherit;
		cursor: zoom-in;
		text-align: left;
	}
	.gallery-painting__frame {
		display: block;
		padding: clamp(0.55rem, 1.2vw, 0.85rem);
		border-radius: 0.15rem;
		background:
			linear-gradient(130deg, #6e777a, #d7d6ce 18%, #777e7e 42%, #c5c8c4 63%, #5d686a 100%);
		box-shadow:
			0 18px 30px -18px rgba(15, 31, 39, 0.6),
			inset 0 0 0 1px rgba(255, 255, 255, 0.28);
		transition: transform 260ms ease, box-shadow 260ms ease;
	}
	.gallery-painting:hover .gallery-painting__frame {
		box-shadow:
			0 25px 40px -20px rgba(15, 31, 39, 0.65),
			inset 0 0 0 1px rgba(255, 255, 255, 0.4);
		transform: translateY(-4px) rotate(-0.2deg);
	}
	.gallery-painting:nth-child(even) .gallery-painting__frame {
		transform: rotate(0.45deg);
	}
	.gallery-painting:nth-child(even):hover .gallery-painting__frame {
		transform: translateY(-4px) rotate(0deg);
	}
	.gallery-painting__mat {
		display: block;
		padding: clamp(0.8rem, 2.2vw, 1.6rem);
		background: #f3f0e9;
		box-shadow: inset 0 0 0 1px rgba(35, 47, 51, 0.11);
	}
	.gallery-painting__mat img {
		display: block;
		width: 100%;
		height: auto;
		max-height: 27rem;
		object-fit: contain;
		box-shadow: 0 10px 20px -14px rgba(22, 34, 38, 0.5);
	}
	.gallery-painting__plaque {
		display: grid;
		gap: 0.14rem;
		width: min(100%, 16rem);
		margin: 0 auto;
		padding: 0.5rem 0.8rem;
		border: 1px solid var(--gallery-line);
		border-radius: 0.25rem;
		background: color-mix(in oklab, var(--card-bg, #fff) 90%, #fff 10%);
		box-shadow: 0 5px 12px -9px rgba(19, 31, 38, 0.4);
		text-align: center;
	}
	.gallery-painting__plaque strong {
		overflow: hidden;
		font-family: var(--font-serif, Georgia, "Noto Serif SC", serif);
		font-size: 0.86rem;
		font-weight: 600;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.gallery-painting__plaque small {
		color: var(--gallery-muted);
		font-size: 0.64rem;
		letter-spacing: 0.05em;
	}
	.gallery-lightbox {
		position: fixed;
		inset: 0;
		display: grid;
		place-items: center;
		padding: clamp(0.6rem, 2.4vw, 2rem);
		z-index: 10000;
	}
	.gallery-lightbox__scrim {
		position: absolute;
		inset: 0;
		border: 0;
		background: rgba(7, 14, 18, 0.9);
		backdrop-filter: blur(12px);
		cursor: zoom-out;
	}
	.gallery-lightbox__frame {
		position: relative;
		display: grid;
		grid-template-rows: auto minmax(0, 1fr) auto;
		width: min(1220px, 100%);
		height: min(90vh, 900px);
		overflow: hidden;
		border: 1px solid rgba(214, 232, 236, 0.16);
		border-radius: 1.35rem;
		background:
			linear-gradient(160deg, rgba(225, 240, 243, 0.08), transparent 25%),
			#10191e;
		color: #f2f6f7;
		box-shadow: 0 40px 100px -30px rgba(0, 0, 0, 0.85);
	}
	.gallery-lightbox__top {
		display: flex;
		align-items: flex-start;
		justify-content: space-between;
		gap: 1rem;
		padding: 1rem clamp(1rem, 2.4vw, 1.8rem);
		border-bottom: 1px solid rgba(226, 240, 243, 0.1);
	}
	.gallery-lightbox__top h2 {
		margin: 0.26rem 0 0;
		font-family: var(--font-serif, Georgia, "Noto Serif SC", serif);
		font-size: clamp(1.15rem, 2vw, 1.55rem);
		font-weight: 500;
		letter-spacing: 0.02em;
	}
	.gallery-lightbox__top .gallery-eyebrow {
		color: #8ed2d8;
	}
	.gallery-lightbox__icon,
	.gallery-lightbox__nav {
		display: grid;
		width: 2.4rem;
		height: 2.4rem;
		place-items: center;
		border: 1px solid rgba(226, 240, 243, 0.15);
		border-radius: 999px;
		background: rgba(240, 249, 250, 0.06);
		color: #f2f6f7;
		cursor: pointer;
		transition: background 180ms ease, transform 180ms ease;
	}
	.gallery-lightbox__icon:hover,
	.gallery-lightbox__nav:hover {
		background: rgba(240, 249, 250, 0.14);
	}
	.gallery-lightbox__stage {
		display: grid;
		grid-template-columns: auto minmax(0, 1fr) auto;
		align-items: center;
		gap: clamp(0.5rem, 1.6vw, 1.2rem);
		min-height: 0;
		padding: clamp(0.5rem, 1.5vw, 1rem) clamp(0.5rem, 1.8vw, 1.4rem);
		overflow: auto;
	}
	.gallery-lightbox__nav:disabled {
		opacity: 0.25;
		cursor: default;
	}
	.gallery-lightbox__figure {
		display: grid;
		justify-items: center;
		gap: 0.65rem;
		min-width: 0;
		margin: 0;
	}
	.gallery-lightbox__image {
		display: block;
		max-width: 100%;
		max-height: min(62vh, 680px);
		object-fit: contain;
		border-radius: 0.2rem;
		box-shadow: 0 24px 55px -26px rgba(0, 0, 0, 0.85);
	}
	.gallery-lightbox__figure figcaption {
		max-width: 45rem;
		color: rgba(226, 240, 243, 0.75);
		font-size: 0.78rem;
		line-height: 1.6;
		text-align: center;
	}
	.gallery-lightbox__bottom {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 0.8rem;
		padding: 0.85rem clamp(1rem, 2.4vw, 1.8rem);
		border-top: 1px solid rgba(226, 240, 243, 0.1);
	}
	.gallery-lightbox__palette {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.6rem;
		min-width: 0;
	}
	.gallery-lightbox__label {
		font-size: 0.64rem;
		font-weight: 700;
		letter-spacing: 0.14em;
		color: rgba(226, 240, 243, 0.56);
	}
	.gallery-swatches {
		display: flex;
		flex-wrap: wrap;
		gap: 0.3rem;
	}
	.gallery-swatch {
		display: grid;
		width: 2.2rem;
		height: 2.2rem;
		padding: 0;
		place-items: center;
		border: 0;
		border-radius: 0.35rem;
		background: var(--swatch);
		box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.18);
		cursor: copy;
	}
	.gallery-swatch span {
		padding: 0.18rem 0.25rem;
		border-radius: 0.2rem;
		background: rgba(7, 14, 18, 0.5);
		color: #f7fbfc;
		font-size: 0.48rem;
		letter-spacing: 0.02em;
		opacity: 0;
		transition: opacity 160ms ease;
	}
	.gallery-swatch:hover span,
	.gallery-swatch:focus-visible span {
		opacity: 1;
	}
	.gallery-lightbox__hint {
		color: rgba(226, 240, 243, 0.55);
		font-size: 0.7rem;
	}
	.gallery-lightbox__status {
		min-height: 1rem;
		color: #9adce2;
		font-size: 0.68rem;
	}
	.gallery-lightbox__actions {
		display: flex;
		align-items: center;
		gap: 0.75rem;
		color: rgba(226, 240, 243, 0.56);
		font-size: 0.7rem;
		font-variant-numeric: tabular-nums;
	}
	.gallery-slideshow {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		min-height: 2.1rem;
		padding: 0.3rem 0.8rem;
		border: 1px solid rgba(226, 240, 243, 0.16);
		border-radius: 999px;
		background: rgba(240, 249, 250, 0.06);
		color: #e9f6f8;
		font: inherit;
		font-size: 0.7rem;
		cursor: pointer;
	}
	.gallery-slideshow.is-active {
		border-color: rgba(142, 210, 216, 0.5);
		background: rgba(77, 173, 185, 0.2);
	}
	.gallery-slideshow:disabled {
		opacity: 0.4;
		cursor: default;
	}
	@media (max-width: 899px) {
		.gallery-book {
			height: clamp(25rem, 62vh, 36rem);
		}
		.gallery-book-stage {
			grid-template-columns: minmax(0, 1fr);
			padding: 0.8rem;
		}
		.gallery-book-turn {
			position: absolute;
			top: 50%;
			transform: translateY(-50%);
		}
		.gallery-book-turn--prev { left: 0.4rem; }
		.gallery-book-turn--next { right: 0.4rem; }
		.gallery-book-dots { display: none; }
		.gallery-lightbox__frame {
			height: min(92vh, 900px);
		}
		.gallery-lightbox__stage {
			grid-template-columns: minmax(0, 1fr);
			padding: 0.5rem 0.7rem;
		}
		.gallery-lightbox__nav {
			position: absolute;
			top: 50%;
			z-index: 2;
			transform: translateY(-50%);
		}
		.gallery-lightbox__nav:first-child { left: 0.5rem; }
		.gallery-lightbox__nav:last-child { right: 0.5rem; }
		.gallery-lightbox__bottom {
			align-items: flex-start;
		}
	}
	@media (max-width: 620px) {
		.gallery-toolbar {
			align-items: stretch;
		}
		.gallery-toolbar__filters,
		.gallery-toolbar__views {
			border-radius: 1rem;
		}
		.gallery-pill,
		.gallery-view-button {
			flex: 1;
			justify-content: center;
			padding: 0.4rem 0.65rem;
			font-size: 0.75rem;
		}
		.gallery-book-heading {
			font-size: 0.68rem;
		}
		.gallery-wall {
			grid-template-columns: 1fr;
		}
		.gallery-painting__mat img {
			max-height: 22rem;
		}
		.gallery-lightbox__top {
			padding: 0.85rem;
		}
		.gallery-lightbox__bottom {
			gap: 0.6rem;
			padding: 0.75rem 0.85rem;
		}
		.gallery-lightbox__actions {
			width: 100%;
			justify-content: space-between;
		}
		.gallery-swatch {
			width: 2rem;
			height: 2rem;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.gallery-book__leaf {
			animation-duration: 1ms !important;
		}
		.gallery-pill,
		.gallery-view-button,
		.gallery-painting__frame {
			transition: none;
		}
	}
</style>
