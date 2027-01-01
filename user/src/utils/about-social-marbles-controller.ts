/**
 * 关于页「发现站长」2D 弹珠交互。
 *
 * 生命周期：
 *   1. 容器完整进入视口后，4 个图标从容器上缘平滑落到预设位置（不做物理、不弹跳、不互撞）；
 *   2. 全部落位后才启用物理循环与拖拽；
 *   3. 图标之间、图标与四边之间做弹性碰撞，边界碰撞触发 1s 水波纹；
 *   4. 拖拽期间小球每帧直接钉到最新指针位置（无插值无追赶）；
 *   5. 松手按最近 ~120ms 指针轨迹计算速度向量进入惯性滑行，每帧受摩擦力
 *      （等效 velocity *= friction）自然减速，低于阈值立即归零；
 *   6. 指针位移 < 5px 视为点击，继续走原生链接跳转；≥ 5px 视为拖拽并拦截 click。
 *
 * 返回的清理函数会回收 IntersectionObserver、rAF、指针监听、定时器和 DOM 波纹。
 */

interface Marble {
	slot: HTMLElement;
	link: HTMLAnchorElement;
	x: number;
	y: number;
	vx: number;
	vy: number;
	angle: number;
	angularVelocity: number;
	size: number;
	dragging: boolean;
	pointerId: number | null;
	dragOffsetX: number;
	dragOffsetY: number;
	dragStartX: number;
	dragStartY: number;
	suppressClick: boolean;
	/** 拖拽期间的指针轨迹采样，用于松手时计算释放速度 */
	samples: { x: number; y: number; t: number }[];
	lastPointerX: number;
	lastPointerY: number;
}

interface Point {
	x: number;
	y: number;
}

const RESTITUTION = 0.9;
/* 每秒摩擦系数：等效每帧 velocity *= exp(-2.2/60) ≈ 0.964，滑行约 1~2s 自然停下 */
const LINEAR_DAMPING_PER_SECOND = 2.2;
const ANGULAR_DAMPING_PER_SECOND = 0.9;
const MAX_SPEED = 1600;
const CLICK_THRESHOLD = 5;
/* 释放速度取松手前这一小段轨迹的位移/时间；滑行速度低于阈值直接归零 */
const RELEASE_WINDOW_MS = 120;
const RELEASE_MIN_DISTANCE = 3;
const STOP_SPEED = 24;

function clamp(value: number, min: number, max: number): number {
	return Math.min(Math.max(value, min), max);
}

export function initSocialMarbles(root: HTMLElement): () => void {
	const controller = new AbortController();
	const { signal } = controller;
	const fieldElement = root.querySelector<HTMLElement>(
		"[data-social-marbles-field]",
	);
	if (!fieldElement) {
		controller.abort();
		return () => {};
	}
	const field = fieldElement;

	const reducedMotion = window.matchMedia(
		"(prefers-reduced-motion: reduce)",
	).matches;

	const marbles: Marble[] = Array.from(
		field.querySelectorAll<HTMLElement>("[data-social-marble]"),
	).flatMap((slot) => {
		const link = slot.querySelector<HTMLAnchorElement>(
			"[data-social-marble-link]",
		);
		if (!link) return [];
		return [
			{
				slot,
				link,
				x: 0,
				y: 0,
				vx: 0,
				vy: 0,
				angle: 0,
				angularVelocity: 0,
				size: 0,
				dragging: false,
				pointerId: null,
				dragOffsetX: 0,
				dragOffsetY: 0,
				dragStartX: 0,
				dragStartY: 0,
				suppressClick: false,
				samples: [],
				lastPointerX: 0,
				lastPointerY: 0,
			},
		];
	});
	if (marbles.length === 0) {
		controller.abort();
		return () => {};
	}

	const marbleBySlot = new Map<HTMLElement, Marble>(
		marbles.map((marble) => [marble.slot, marble]),
	);
	const targets: Point[] = [];
	const rippleTimers = new Set<number>();

	let width = 0;
	let height = 0;
	let physicsEnabled = false;
	let entranceStarted = false;
	let disposed = false;
	let activePointerId: number | null = null;
	let physicsFrame = 0;
	let entranceFrame = 0;
	let lastPhysicsTime = 0;
	let observer: IntersectionObserver | null = null;

	function measure(): void {
		width = field.clientWidth;
		height = field.clientHeight;
		for (const marble of marbles) {
			marble.size = marble.slot.offsetWidth || 56;
		}
	}

	function render(marble: Marble): void {
		marble.slot.style.transform = `translate3d(${marble.x}px, ${marble.y}px, 0)`;
		marble.link.style.transform = `rotate(${marble.angle}deg)`;
	}

	function computeTargets(): void {
		const count = marbles.length;
		targets.length = 0;
		for (let i = 0; i < count; i++) {
			const marble = marbles[i];
			const maxX = Math.max(0, width - marble.size);
			const centerX = width * ((i + 0.5) / count);
			targets.push({
				x: clamp(centerX - marble.size / 2, 0, maxX),
				y: Math.max(0, height - marble.size),
			});
		}
	}

	function spawnRipple(x: number, y: number): void {
		if (disposed) return;
		if (field.querySelectorAll(".social-marbles__ripple").length >= 24) return;
		const ripple = document.createElement("span");
		ripple.className = "social-marbles__ripple";
		ripple.style.left = `${x}px`;
		ripple.style.top = `${y}px`;
		field.appendChild(ripple);
		const timer = window.setTimeout(() => {
			ripple.remove();
			rippleTimers.delete(timer);
		}, 1000);
		rippleTimers.add(timer);
	}

	function clampMarble(marble: Marble): void {
		marble.x = clamp(marble.x, 0, Math.max(0, width - marble.size));
		marble.y = clamp(marble.y, 0, Math.max(0, height - marble.size));
	}

	function resolveCollisions(): void {
		for (let i = 0; i < marbles.length; i++) {
			for (let j = i + 1; j < marbles.length; j++) {
				const a = marbles[i];
				const b = marbles[j];
				let dx = b.x - a.x;
				let dy = b.y - a.y;
				const minDistance = (a.size + b.size) / 2;
				let distance = Math.hypot(dx, dy);
				if (distance >= minDistance) continue;
				if (distance === 0) {
					dx = 1;
					dy = 0;
					distance = 1;
				}
				const nx = dx / distance;
				const ny = dy / distance;
				const overlap = minDistance - distance;

				// 拖拽中的图标视为无限质量，只把另一个图标推开。
				const invA = a.dragging ? 0 : 1;
				const invB = b.dragging ? 0 : 1;
				const invSum = invA + invB;
				if (invSum === 0) continue;

				a.x -= nx * (overlap * (invA / invSum));
				a.y -= ny * (overlap * (invA / invSum));
				b.x += nx * (overlap * (invB / invSum));
				b.y += ny * (overlap * (invB / invSum));

				const relativeVx = b.vx - a.vx;
				const relativeVy = b.vy - a.vy;
				const velocityAlongNormal = relativeVx * nx + relativeVy * ny;
				if (velocityAlongNormal >= 0) continue;

				const impulse = (-(1 + RESTITUTION) * velocityAlongNormal) / invSum;
				a.vx -= impulse * invA * nx;
				a.vy -= impulse * invA * ny;
				b.vx += impulse * invB * nx;
				b.vy += impulse * invB * ny;

				// 切向相对速度给一点平面旋转，让碰撞后的图标自然转动。
				const tangentX = -ny;
				const tangentY = nx;
				const relativeTangent = relativeVx * tangentX + relativeVy * tangentY;
				if (invA > 0) {
					a.angularVelocity = clamp(
						a.angularVelocity - relativeTangent * 0.01,
						-18,
						18,
					);
				}
				if (invB > 0) {
					b.angularVelocity = clamp(
						b.angularVelocity + relativeTangent * 0.01,
						-18,
						18,
					);
				}
			}
		}
		for (const marble of marbles) {
			if (!marble.dragging) clampMarble(marble);
		}
	}

	function step(now: number): void {
		if (disposed) return;
		const dt = Math.min(0.033, Math.max(0.001, (now - lastPhysicsTime) / 1000));
		lastPhysicsTime = now;

		for (const marble of marbles) {
			// 拖拽中的位置由 pointermove 直接写入并立即渲染，物理循环不参与，
			// 避免每帧回写旧采样导致小球跟手迟滞或“拖不动”。
			if (marble.dragging) continue;
			// 惯性滑行：每帧按摩擦系数衰减（等效 velocity *= friction）。
			const linearDamping = Math.exp(-LINEAR_DAMPING_PER_SECOND * dt);
			const angularDamping = Math.exp(-ANGULAR_DAMPING_PER_SECOND * dt);
			marble.vx *= linearDamping;
			marble.vy *= linearDamping;
			marble.angularVelocity *= angularDamping;

			if (Math.hypot(marble.vx, marble.vy) < STOP_SPEED) {
				marble.vx = 0;
				marble.vy = 0;
			}
			if (Math.abs(marble.angularVelocity) < 0.05) {
				marble.angularVelocity = 0;
			}

			marble.x += marble.vx * dt;
			marble.y += marble.vy * dt;
			marble.angle += marble.angularVelocity * dt;

			const radius = marble.size / 2;
			const maxX = Math.max(0, width - marble.size);
			const maxY = Math.max(0, height - marble.size);

			if (marble.x < 0) {
				marble.x = 0;
				if (marble.vx < 0) {
					const speed = -marble.vx;
					marble.vx = -marble.vx * RESTITUTION;
					if (speed > 10) spawnRipple(0, marble.y + radius);
				}
			} else if (marble.x > maxX) {
				marble.x = maxX;
				if (marble.vx > 0) {
					const speed = marble.vx;
					marble.vx = -marble.vx * RESTITUTION;
					if (speed > 10) spawnRipple(width, marble.y + radius);
				}
			}

			if (marble.y < 0) {
				marble.y = 0;
				if (marble.vy < 0) {
					const speed = -marble.vy;
					marble.vy = -marble.vy * RESTITUTION;
					if (speed > 10) spawnRipple(marble.x + radius, 0);
				}
			} else if (marble.y > maxY) {
				marble.y = maxY;
				if (marble.vy > 0) {
					const speed = marble.vy;
					marble.vy = -marble.vy * RESTITUTION;
					if (speed > 10) spawnRipple(marble.x + radius, height);
				}
			}
		}

		resolveCollisions();
		for (const marble of marbles) render(marble);
		physicsFrame = requestAnimationFrame(step);
	}

	function finishEntrance(): void {
		for (let i = 0; i < marbles.length; i++) {
			const marble = marbles[i];
			const target = targets[i];
			marble.x = target.x;
			marble.y = target.y;
			marble.vx = 0;
			marble.vy = 0;
			marble.angle = 0;
			marble.angularVelocity = 0;
			marble.slot.style.opacity = "1";
			render(marble);
		}
		root.classList.add("is-ready");
		if (physicsEnabled) return;
		physicsEnabled = true;
		lastPhysicsTime = performance.now();
		physicsFrame = requestAnimationFrame(step);
	}

	function beginEntrance(): void {
		if (entranceStarted || disposed) return;
		entranceStarted = true;
		measure();
		if (width < 1 || height < 1) {
			entranceStarted = false;
			return;
		}
		computeTargets();

		for (let i = 0; i < marbles.length; i++) {
			const marble = marbles[i];
			marble.x = targets[i].x;
			// 从容器上缘（引导文字下方）开始下落，落位前不做物理与碰撞。
			marble.y = 0;
			marble.vx = 0;
			marble.vy = 0;
			marble.angle = 0;
			marble.angularVelocity = 0;
			marble.slot.style.opacity = "0";
			render(marble);
		}

		if (reducedMotion) {
			finishEntrance();
			return;
		}

		const start = performance.now();
		const fallDuration = 720;
		const stagger = 90;
		const tick = (now: number): void => {
			if (disposed) return;
			let allLanded = true;
			for (let i = 0; i < marbles.length; i++) {
				const marble = marbles[i];
				const local = clamp((now - start - i * stagger) / fallDuration, 0, 1);
				if (local < 1) allLanded = false;
				const eased = 1 - (1 - local) ** 3;
				marble.x = targets[i].x;
				marble.y = targets[i].y * eased;
				marble.slot.style.opacity = String(Math.min(1, local * 4));
				render(marble);
			}
			if (!allLanded) {
				entranceFrame = requestAnimationFrame(tick);
				return;
			}
			finishEntrance();
		};
		entranceFrame = requestAnimationFrame(tick);
	}

	function findMarble(target: EventTarget | null): Marble | null {
		if (!(target instanceof Element)) return null;
		const slot = target.closest<HTMLElement>("[data-social-marble]");
		if (!slot) return null;
		return marbleBySlot.get(slot) ?? null;
	}

	function findDraggingMarble(pointerId: number): Marble | null {
		return marbles.find((marble) => marble.pointerId === pointerId) ?? null;
	}

	function onPointerDown(event: PointerEvent): void {
		if (!physicsEnabled || disposed) return;
		if (event.pointerType === "mouse" && event.button !== 0) return;
		const marble = findMarble(event.target);
		if (!marble || activePointerId !== null) return;

		const rect = field.getBoundingClientRect();
		const pointerX = event.clientX - rect.left;
		const pointerY = event.clientY - rect.top;

		activePointerId = event.pointerId;
		marble.dragging = true;
		marble.pointerId = event.pointerId;
		marble.dragOffsetX = pointerX - marble.x;
		marble.dragOffsetY = pointerY - marble.y;
		marble.dragStartX = pointerX;
		marble.dragStartY = pointerY;
		marble.lastPointerX = pointerX;
		marble.lastPointerY = pointerY;
		marble.samples = [{ x: pointerX, y: pointerY, t: performance.now() }];
		marble.vx = 0;
		marble.vy = 0;
		marble.angularVelocity = 0;
		marble.suppressClick = false;
		marble.slot.classList.add("is-dragging");
		try {
			marble.link.setPointerCapture(event.pointerId);
		} catch {
			/* 指针捕获失败时仍可由容器上的冒泡事件继续拖拽 */
		}
	}

	function onPointerMove(event: PointerEvent): void {
		if (activePointerId !== event.pointerId) return;
		const marble = findDraggingMarble(event.pointerId);
		if (!marble) return;
		const rect = field.getBoundingClientRect();
		const pointerX = event.clientX - rect.left;
		const pointerY = event.clientY - rect.top;
		const nextX = clamp(
			pointerX - marble.dragOffsetX,
			0,
			Math.max(0, width - marble.size),
		);
		const nextY = clamp(
			pointerY - marble.dragOffsetY,
			0,
			Math.max(0, height - marble.size),
		);
		const previousX = marble.x;
		marble.x = nextX;
		marble.y = nextY;
		marble.lastPointerX = pointerX;
		marble.lastPointerY = pointerY;
		const now = performance.now();
		marble.samples.push({ x: pointerX, y: pointerY, t: now });
		while (
			marble.samples.length > 12 ||
			(marble.samples.length > 0 &&
				now - marble.samples[0].t > RELEASE_WINDOW_MS)
		) {
			marble.samples.shift();
		}
		marble.vx = 0;
		marble.vy = 0;
		// 拖拽中只保留视觉滚动，惯性速度留到松手时按轨迹计算。
		marble.angularVelocity = clamp((nextX - previousX) * 1.2, -14, 14);
		if (
			Math.hypot(pointerX - marble.dragStartX, pointerY - marble.dragStartY) >=
			CLICK_THRESHOLD
		) {
			marble.suppressClick = true;
		}
		render(marble);
	}

	/**
	 * 松手速度：取最近 RELEASE_WINDOW_MS 内指针轨迹的首尾位移。
	 * 轨迹里没有明显移动就原地停下，不能自己乱飘。
	 */
	function computeReleaseVelocity(marble: Marble): { x: number; y: number } {
		const now = performance.now();
		const recent = marble.samples.filter((s) => now - s.t <= RELEASE_WINDOW_MS);
		const first = recent[0];
		const last = recent[recent.length - 1];
		if (!first || !last || recent.length < 2) {
			return { x: 0, y: 0 };
		}
		const dt = (last.t - first.t) / 1000;
		if (dt < 0.016) {
			return { x: 0, y: 0 };
		}
		const dx = last.x - first.x;
		const dy = last.y - first.y;
		if (Math.hypot(dx, dy) < RELEASE_MIN_DISTANCE) {
			return { x: 0, y: 0 };
		}
		const vx = dx / dt;
		const vy = dy / dt;
		const speed = Math.hypot(vx, vy);
		if (speed > MAX_SPEED) {
			const scale = MAX_SPEED / speed;
			return { x: vx * scale, y: vy * scale };
		}
		return { x: vx, y: vy };
	}

	function onPointerUp(event: PointerEvent): void {
		if (activePointerId !== event.pointerId) return;
		const marble = findDraggingMarble(event.pointerId);
		activePointerId = null;
		if (!marble) return;
		marble.dragging = false;
		marble.pointerId = null;
		marble.slot.classList.remove("is-dragging");
		try {
			marble.link.releasePointerCapture(event.pointerId);
		} catch {
			/* 指针捕获可能已由浏览器释放 */
		}
		if (event.type === "pointercancel") {
			marble.suppressClick = true;
		}
		if (marble.suppressClick) {
			// 拖拽结束：按最近轨迹计算释放速度，进入惯性滑行。
			const velocity = computeReleaseVelocity(marble);
			marble.vx = velocity.x;
			marble.vy = velocity.y;
			window.setTimeout(() => {
				marble.suppressClick = false;
			}, 800);
		} else {
			// 原地点击：不产生甩出速度，交给原生链接跳转。
			marble.vx = 0;
			marble.vy = 0;
			marble.angularVelocity = 0;
		}
		render(marble);
	}

	for (const marble of marbles) {
		marble.link.addEventListener(
			"click",
			(event) => {
				if (!marble.suppressClick) return;
				event.preventDefault();
				event.stopPropagation();
				marble.suppressClick = false;
			},
			{ signal },
		);
	}

	field.addEventListener("pointerdown", onPointerDown, { signal });
	field.addEventListener("pointermove", onPointerMove, { signal });
	field.addEventListener("pointerup", onPointerUp, { signal });
	field.addEventListener("pointercancel", onPointerUp, { signal });

	window.addEventListener(
		"resize",
		() => {
			measure();
			if (!physicsEnabled) return;
			for (const marble of marbles) {
				if (marble.dragging) continue;
				clampMarble(marble);
				render(marble);
			}
		},
		{ signal },
	);

	observer = new IntersectionObserver(
		(entries) => {
			for (const entry of entries) {
				if (!entry.isIntersecting) continue;
				const rect = field.getBoundingClientRect();
				const viewportHeight =
					window.innerHeight || document.documentElement.clientHeight;
				const fullyVisible = entry.intersectionRatio >= 0.999;
				// 容器比视口高时，1.0 永远无法满足：降级为「底部已进入视口」。
				const tallFallback =
					rect.height > viewportHeight && rect.bottom <= viewportHeight + 1;
				if (!fullyVisible && !tallFallback) continue;
				observer?.disconnect();
				observer = null;
				beginEntrance();
				break;
			}
		},
		{ threshold: [0, 0.25, 0.5, 0.75, 1] },
	);
	observer.observe(field);

	return () => {
		disposed = true;
		controller.abort();
		observer?.disconnect();
		observer = null;
		cancelAnimationFrame(entranceFrame);
		cancelAnimationFrame(physicsFrame);
		for (const timer of rippleTimers) window.clearTimeout(timer);
		rippleTimers.clear();
		field.querySelectorAll(".social-marbles__ripple").forEach((ripple) => {
			ripple.remove();
		});
		root.classList.remove("is-ready");
		for (const marble of marbles) {
			marble.slot.classList.remove("is-dragging");
			marble.slot.style.opacity = "";
			marble.slot.style.transform = "";
			marble.link.style.transform = "";
		}
	};
}
