<script lang="ts">
import type { GalleryWork } from "@/types/features";

export let work: GalleryWork | undefined;
export let side: "left" | "right" | "single" | "cover" = "single";
export let sheet = false;
export let emptyLabel = "留白";

let broken = false;
$: if (work?.src) broken = false;
</script>

<div class:list={["gallery-book-page", `gallery-book-page--${side}`, { "is-sheet": sheet, "is-empty": !work }]}>
	{#if work}
		<figure class="gallery-book-page__figure">
			<div class="gallery-book-page__image-wrap" class:is-broken={broken}>
				{#if broken}
					<span class="gallery-book-page__fallback">图片暂时无法展开</span>
				{:else}
					<img
						class="gallery-book-page__image"
						src={work.src}
						alt={work.alt || work.title}
						loading="lazy"
						decoding="async"
						width={work.width}
						height={work.height}
						on:error={() => (broken = true)}
					/>
				{/if}
			</div>
			<figcaption class="gallery-book-page__caption">
				<span class="gallery-book-page__index">{work.category === "ai" ? "AI 绘图" : "游戏插画"}</span>
				<strong>{work.title}</strong>
				{#if work.caption}<p>{work.caption}</p>{/if}
				<small>{work.date}</small>
			</figcaption>
		</figure>
	{:else}
		<div class="gallery-book-page__blank" aria-hidden="true">
			<span>{emptyLabel}</span>
		</div>
	{/if}
</div>

<style>
	.gallery-book-page {
		position: relative;
		display: flex;
		min-width: 0;
		min-height: 0;
		overflow: hidden;
		color: var(--deep-text, #182126);
		background:
			linear-gradient(90deg, rgba(30, 54, 68, 0.07), transparent 12%, transparent 88%, rgba(30, 54, 68, 0.09)),
			#f7f5ef;
	}
	.gallery-book-page--left {
		border-radius: 0.35rem 0 0 0.35rem;
	}
	.gallery-book-page--right {
		border-radius: 0 0.35rem 0.35rem 0;
	}
	.gallery-book-page.is-sheet {
		width: 100%;
		height: 100%;
		backface-visibility: hidden;
	}
	.gallery-book-page__figure {
		display: flex;
		flex-direction: column;
		width: 100%;
		height: 100%;
		margin: 0;
		padding: clamp(0.9rem, 2.2vw, 1.8rem);
		gap: 0.85rem;
	}
	.gallery-book-page__image-wrap {
		display: grid;
		flex: 1;
		min-height: 0;
		place-items: center;
		border-radius: 0.2rem;
		background: rgba(255, 255, 255, 0.55);
		box-shadow: inset 0 0 0 1px rgba(43, 68, 80, 0.08);
	}
	.gallery-book-page__image {
		display: block;
		max-width: 100%;
		max-height: 100%;
		object-fit: contain;
		filter: drop-shadow(0 12px 18px rgba(28, 45, 55, 0.18));
	}
	.gallery-book-page__fallback {
		padding: 2rem 1rem;
		font-size: 0.8rem;
		color: var(--content-meta, #5b6770);
	}
	.gallery-book-page__caption {
		display: grid;
		gap: 0.3rem;
		padding: 0 0.1rem;
	}
	.gallery-book-page__caption strong {
		font-family: var(--font-serif, Georgia, "Noto Serif SC", serif);
		font-size: clamp(1rem, 1.5vw, 1.25rem);
		line-height: 1.35;
		letter-spacing: 0.02em;
	}
	.gallery-book-page__caption p {
		margin: 0;
		overflow: hidden;
		font-size: 0.76rem;
		line-height: 1.6;
		color: var(--content-meta, #58656c);
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 2;
	}
	.gallery-book-page__caption small {
		font-size: 0.65rem;
		letter-spacing: 0.12em;
		color: color-mix(in oklab, var(--content-meta, #58656c) 78%, transparent);
	}
	.gallery-book-page__index {
		font-size: 0.62rem;
		font-weight: 700;
		letter-spacing: 0.16em;
		color: color-mix(in oklab, var(--link-color, #167c85) 86%, #0c4e56);
		text-transform: uppercase;
	}
	.gallery-book-page__blank {
		display: grid;
		width: 100%;
		height: 100%;
		place-items: center;
		background:
			repeating-linear-gradient(180deg, transparent 0 2.1rem, rgba(55, 80, 92, 0.045) 2.1rem 2.15rem);
	}
	.gallery-book-page__blank span {
		font-family: var(--font-serif, Georgia, serif);
		font-size: 0.78rem;
		font-style: italic;
		color: color-mix(in oklab, var(--content-meta, #58656c) 50%, transparent);
	}
	:global(.dark) .gallery-book-page {
		color: #e9eef1;
		background:
			linear-gradient(90deg, rgba(180, 225, 240, 0.07), transparent 12%, transparent 88%, rgba(180, 225, 240, 0.08)),
			#192329;
	}
	:global(.dark) .gallery-book-page__image-wrap {
		background: rgba(7, 13, 17, 0.35);
		box-shadow: inset 0 0 0 1px rgba(193, 233, 240, 0.12);
	}
	@media (max-width: 700px) {
		.gallery-book-page__figure {
			padding: 1rem;
		}
	}
</style>
