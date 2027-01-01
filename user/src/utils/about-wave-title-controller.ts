/**
 * 关于页章节标题的积雪交互：
 * - 雪地由 CSS 动画在 20 秒内从薄到厚慢慢堆积；
 * - 鼠标移到雪地上时，以指针为中心铲掉约 1.2em 宽的一块；
 * - 鼠标移开后，被铲掉的区域用 5 秒慢慢重新积雪填平。
 */

interface SnowGround {
	ground: HTMLElement;
	hole: HTMLElement;
}

export function initWaveTitles(roots: HTMLElement[]): () => void {
	const controller = new AbortController();
	const { signal } = controller;
	const grounds: SnowGround[] = [];

	for (const root of roots) {
		const ground = root.querySelector<HTMLElement>(
			".about-wave-title__snow-ground",
		);
		if (!ground) continue;

		const hole = document.createElement("span");
		hole.className = "about-wave-title__snow-hole";
		hole.setAttribute("aria-hidden", "true");
		ground.appendChild(hole);
		grounds.push({ ground, hole });

		const shovelAt = (event: PointerEvent): void => {
			const rect = ground.getBoundingClientRect();
			if (rect.width < 1) return;
			const x = Math.min(Math.max(event.clientX - rect.left, 0), rect.width);
			hole.style.left = `${x}px`;
			hole.classList.add("is-shoveling");
		};

		const stopShoveling = (): void => {
			hole.classList.remove("is-shoveling");
		};

		ground.addEventListener("pointerenter", shovelAt, { signal });
		ground.addEventListener("pointermove", shovelAt, { signal });
		ground.addEventListener("pointerdown", shovelAt, { signal });
		ground.addEventListener("pointerleave", stopShoveling, { signal });
		ground.addEventListener("pointercancel", stopShoveling, { signal });
	}

	return () => {
		controller.abort();
		for (const entry of grounds) entry.hole.remove();
	};
}
