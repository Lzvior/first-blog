/**
 * 关于页「魔改流水账」时间线交互：
 * - 默认收起：蓝色详情完全折叠（grid 0fr），只显示标题与标签；
 * - 点击展开：五角星（--rice-reveal 0→1）先从卡片左缘翻滚推进，正文每个字带独立阈值
 *   （--char-at，由该字在详情盒内的横向位置决定），前沿未到就保持隐藏；
 * - 再次点击收起：星体按原路回退，文字随同一公式同步减弱直至完全隐藏，
 *   高度折叠与回退并行，全程无跳变；
 * - 鼠标移入卡片时大白饭贴图晃动一次（1.5s），停留期间不重复，收起时不晃动；
 * - 视口宽度变化时对展开中的条目重新测量字位。
 *
 * 所有监听、rAF 与定时器都由返回的清理函数统一回收，供 Swup 卸载时调用。
 */

interface RiceTimelineElements {
	item: HTMLElement;
	trigger: HTMLButtonElement;
	bowl: HTMLElement | null;
	body: HTMLElement | null;
	chars: HTMLElement[];
	/** 测量字位时的详情盒宽度，用于判断是否需要重测 */
	measuredWidth: number;
	/** 当前 --rice-reveal 值（0~1），收起/展开动画的起点 */
	reveal: number;
}

const REVEAL_DURATION_MS = 5000;
const RETREAT_DURATION_MS = 520;
const WOBBLE_DURATION_MS = 1500;

function easeInOutCubic(t: number): number {
	return t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2;
}

function clamp01(value: number): number {
	return Math.min(1, Math.max(0, value));
}

export function initRiceTimeline(root: HTMLElement): () => void {
	const controller = new AbortController();
	const { signal } = controller;
	const reducedMotion = window.matchMedia(
		"(prefers-reduced-motion: reduce)",
	).matches;

	const elements: RiceTimelineElements[] = Array.from(
		root.querySelectorAll<HTMLElement>("[data-rice-item]"),
	).flatMap((item) => {
		const trigger = item.querySelector<HTMLButtonElement>("[data-rice-toggle]");
		if (!trigger) return [];
		return [
			{
				item,
				trigger,
				bowl: item.querySelector<HTMLElement>(".rice-timeline__bowl"),
				body: item.querySelector<HTMLElement>(".rice-timeline__detail-body"),
				chars: [],
				measuredWidth: 0,
				reveal: 0,
			},
		];
	});

	const revealFrames = new Map<HTMLElement, number>();
	const revealTimers = new Map<HTMLElement, number>();
	const wobbleTimers = new Map<HTMLElement, number>();

	function cancelReveal(item: HTMLElement): void {
		const frame = revealFrames.get(item);
		if (frame !== undefined) {
			cancelAnimationFrame(frame);
			revealFrames.delete(item);
		}
		const timer = revealTimers.get(item);
		if (timer !== undefined) {
			window.clearTimeout(timer);
			revealTimers.delete(item);
		}
	}

	function applyReveal(entry: RiceTimelineElements, value: number): void {
		entry.reveal = value;
		entry.item.style.setProperty("--rice-reveal", String(value));
	}

	/**
	 * 测量每个字的显现阈值：字中心相对详情盒左缘的横向比例。
	 * 星体前沿位于 reveal × 盒宽处，前沿越过阈值该字才开始显现。
	 */
	function measureChars(entry: RiceTimelineElements): void {
		const { body } = entry;
		if (!body) return;
		if (entry.chars.length === 0) {
			entry.chars = Array.from(
				body.querySelectorAll<HTMLElement>(".rice-timeline__char"),
			);
		}
		if (entry.chars.length === 0) return;
		const bodyRect = body.getBoundingClientRect();
		if (bodyRect.width < 1) return;
		entry.measuredWidth = bodyRect.width;
		for (const char of entry.chars) {
			const rect = char.getBoundingClientRect();
			const center = rect.left + rect.width / 2 - bodyRect.left;
			char.style.setProperty(
				"--char-at",
				clamp01(center / bodyRect.width).toFixed(4),
			);
		}
	}

	function stopWobble(entry: RiceTimelineElements): void {
		const existing = wobbleTimers.get(entry.item);
		if (existing !== undefined) {
			window.clearTimeout(existing);
			wobbleTimers.delete(entry.item);
		}
		entry.bowl?.classList.remove("is-wobbling");
	}

	function restartWobble(entry: RiceTimelineElements): void {
		if (reducedMotion || !entry.bowl) return;
		stopWobble(entry);
		// 强制回流，保证连续触发时动画能从头播放，结束时贴图回到正位。
		void entry.bowl.offsetWidth;
		entry.bowl.classList.add("is-wobbling");
		const timer = window.setTimeout(() => {
			entry.bowl?.classList.remove("is-wobbling");
			wobbleTimers.delete(entry.item);
		}, WOBBLE_DURATION_MS);
		wobbleTimers.set(entry.item, timer);
	}

	function closeItem(entry: RiceTimelineElements): void {
		cancelReveal(entry.item);
		stopWobble(entry);
		entry.item.removeAttribute("data-open");
		entry.item.classList.remove("is-revealed");
		entry.trigger.setAttribute("aria-expanded", "false");

		if (reducedMotion) {
			entry.item.classList.remove("is-revealing");
			applyReveal(entry, 0);
			return;
		}

		// 星体回退期间保持前沿可见，文字随同一阈值公式同步减弱。
		entry.item.classList.add("is-revealing");
		const start = performance.now();
		const from = entry.reveal;
		const tick = (now: number): void => {
			const progress = Math.min(1, (now - start) / RETREAT_DURATION_MS);
			applyReveal(entry, from * (1 - easeInOutCubic(progress)));
			if (progress < 1) {
				revealFrames.set(entry.item, requestAnimationFrame(tick));
				return;
			}
			revealFrames.delete(entry.item);
			// 回退结束必须精确归零，不允许残留半显示状态。
			applyReveal(entry, 0);
			entry.item.classList.remove("is-revealing");
		};
		revealFrames.set(entry.item, requestAnimationFrame(tick));
	}

	function openItem(entry: RiceTimelineElements): void {
		cancelReveal(entry.item);
		entry.item.classList.remove("is-revealed");
		entry.item.setAttribute("data-open", "");
		entry.trigger.setAttribute("aria-expanded", "true");
		applyReveal(entry, reducedMotion ? 1 : 0);

		if (reducedMotion) return;

		// 先量字位再推进星体：布局在设置 data-open 后立即确定，无闪烁窗口。
		measureChars(entry);
		entry.item.classList.add("is-revealing");
		const start = performance.now();
		const from = entry.reveal;
		const tick = (now: number): void => {
			const progress = Math.min(1, (now - start) / REVEAL_DURATION_MS);
			applyReveal(entry, from + (1 - from) * easeInOutCubic(progress));
			if (progress < 1) {
				revealFrames.set(entry.item, requestAnimationFrame(tick));
				return;
			}
			revealFrames.delete(entry.item);
			entry.item.classList.remove("is-revealing");
			entry.item.classList.add("is-revealed");
			const timer = window.setTimeout(() => {
				entry.item.classList.remove("is-revealed");
				revealTimers.delete(entry.item);
			}, 280);
			revealTimers.set(entry.item, timer);
		};
		revealFrames.set(entry.item, requestAnimationFrame(tick));
	}

	for (const entry of elements) {
		let hoverLocked = false;

		entry.trigger.addEventListener(
			"mouseenter",
			() => {
				if (hoverLocked) return;
				hoverLocked = true;
				restartWobble(entry);
			},
			{ signal },
		);

		entry.trigger.addEventListener(
			"mouseleave",
			() => {
				hoverLocked = false;
			},
			{ signal },
		);

		entry.trigger.addEventListener(
			"click",
			() => {
				const isOpen = entry.item.hasAttribute("data-open");
				if (isOpen) {
					closeItem(entry);
					return;
				}
				openItem(entry);
				restartWobble(entry);
			},
			{ signal },
		);
	}

	// 展开期间视口宽度变化：字位阈值随布局重算，星体与文字保持对齐。
	window.addEventListener(
		"resize",
		() => {
			for (const entry of elements) {
				if (!entry.item.hasAttribute("data-open") || !entry.body) continue;
				if (
					entry.chars.length > 0 &&
					Math.abs(entry.body.clientWidth - entry.measuredWidth) < 1
				) {
					continue;
				}
				measureChars(entry);
			}
		},
		{ signal },
	);

	return () => {
		controller.abort();
		for (const frame of revealFrames.values()) cancelAnimationFrame(frame);
		revealFrames.clear();
		for (const timer of revealTimers.values()) window.clearTimeout(timer);
		revealTimers.clear();
		for (const timer of wobbleTimers.values()) window.clearTimeout(timer);
		wobbleTimers.clear();
		for (const entry of elements) {
			entry.item.classList.remove("is-revealing", "is-revealed");
			entry.item.style.removeProperty("--rice-reveal");
			entry.bowl?.classList.remove("is-wobbling");
		}
	};
}
