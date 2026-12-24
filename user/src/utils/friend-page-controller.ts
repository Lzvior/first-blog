import { adminBaseUrl, apiBaseUrl } from "@/config/adminConfig";
import type { FriendStatusReport } from "@/utils/friend-editor";
import { applyFriendStatusReport } from "@/utils/friend-status-client";

const COOLDOWN_MS = 20 * 1000;
const LAST_SUBMIT_KEY = "lzvior:friend-apply:last";
const FAILURE_MAP_KEY = "lzvior:friend-failures:v1";

type FailureRecord = { count: number; lastCheckedAt: string | null };

function readFailureMap(): Record<string, FailureRecord> {
	try {
		const parsed = JSON.parse(localStorage.getItem(FAILURE_MAP_KEY) || "{}");
		return parsed && typeof parsed === "object" ? parsed : {};
	} catch {
		return {};
	}
}

function writeFailureMap(map: Record<string, FailureRecord>): void {
	try {
		localStorage.setItem(FAILURE_MAP_KEY, JSON.stringify(map));
	} catch {
		// 存储不可用时分区仅在本次页面有效
	}
}

async function copyText(text: string): Promise<boolean> {
	try {
		if (navigator.clipboard?.writeText) {
			await navigator.clipboard.writeText(text);
			return true;
		}
	} catch {
		// 剪贴板权限被拒或不可用时返回失败，由调用方保留原内容
	}
	return false;
}

export function bootFriendsPage(): () => void {
	const root = document.querySelector<HTMLElement>("[data-friends-page]");
	if (!root) return () => {};

	const controller = new AbortController();
	const { signal } = controller;
	const modal = root.querySelector<HTMLElement>("[data-friend-apply-modal]");
	const form = root.querySelector<HTMLFormElement>("[data-friend-apply-form]");
	const errorBox = root.querySelector<HTMLElement>("[data-friend-apply-error]");
	const successBox = root.querySelector<HTMLElement>(
		"[data-friend-apply-success]",
	);
	const submitBtn =
		form?.querySelector<HTMLButtonElement>('button[type="submit"]') || null;
	const submitLabel =
		form?.querySelector<HTMLElement>("[data-submit-label]") || null;
	let lastFocus: HTMLElement | null = null;
	let submitting = false;
	const copyTimers = new WeakMap<HTMLElement, number>();

	const apiBase = (apiBaseUrl || adminBaseUrl).replace(/\/+$/, "");
	const applyEndpoint = `${apiBase}/api/public/friend-apply`;

	function openModal(trigger?: HTMLElement | null) {
		if (!modal) return;
		lastFocus = trigger || (document.activeElement as HTMLElement | null);
		modal.hidden = false;
		requestAnimationFrame(() => modal.classList.add("is-open"));
		document.documentElement.classList.add("fl-modal-open");
		const firstInput = modal.querySelector<HTMLInputElement>(
			"input:not([name=website])",
		);
		setTimeout(() => firstInput?.focus(), 60);
	}

	function closeModal() {
		if (!modal || modal.hidden) return;
		modal.classList.remove("is-open");
		modal.hidden = true;
		document.documentElement.classList.remove("fl-modal-open");
		lastFocus?.focus?.();
	}

	function showFormError(text: string) {
		if (!errorBox) return;
		errorBox.textContent = text;
		errorBox.hidden = !text;
	}

	function resetToForm() {
		if (!form || !successBox) return;
		form.reset();
		form.hidden = false;
		successBox.hidden = true;
		showFormError("");
	}

	root.addEventListener(
		"click",
		(event) => {
			const target = (event.target as Element | null)?.closest<HTMLElement>(
				"[data-open-friend-apply], [data-close-friend-apply], [data-copy-text], [data-friend-apply-again]",
			);
			if (!target || !root.contains(target)) return;
			if (target.hasAttribute("data-open-friend-apply")) {
				event.preventDefault();
				openModal(target);
				return;
			}
			if (target.hasAttribute("data-close-friend-apply")) {
				event.preventDefault();
				closeModal();
				return;
			}
			if (target.hasAttribute("data-friend-apply-again")) {
				resetToForm();
				form?.querySelector<HTMLInputElement>("input")?.focus();
				return;
			}
			if (target.hasAttribute("data-copy-text")) {
				const text = target.dataset.copyText || "";
				if (!text) return;
				void copyText(text).then((ok) => {
					if (!ok) return;
					target.classList.add("is-copied");
					const prev = copyTimers.get(target);
					if (prev) window.clearTimeout(prev);
					copyTimers.set(
						target,
						window.setTimeout(() => target.classList.remove("is-copied"), 1500),
					);
				});
			}
		},
		{ signal },
	);

	document.addEventListener(
		"keydown",
		(event) => {
			if (event.key === "Escape") closeModal();
		},
		{ signal },
	);

	// 头像加载失败时回退到首字母圆形色块
	root.addEventListener(
		"error",
		(event) => {
			const img = event.target as HTMLImageElement | null;
			if (!img?.matches("[data-friend-avatar-img]")) return;
			const box = img.closest<HTMLElement>(".fl-card__avatar");
			const fallback = box?.querySelector<HTMLElement>(
				".fl-card__avatar-fallback",
			);
			img.style.display = "none";
			if (fallback) fallback.style.display = "grid";
		},
		{ capture: true, signal },
	);

	if (form) {
		form.addEventListener(
			"submit",
			(event) => {
				event.preventDefault();
				if (submitting) return;
				const fd = new FormData(form);
				const val = (key: string) => String(fd.get(key) || "").trim();
				const payload = {
					title: val("title"),
					desc: val("desc"),
					siteurl: val("siteurl"),
					imgurl: val("imgurl"),
					email: val("email"),
					message: String(fd.get("message") || "").trim(),
					website: val("website"),
				};

				if (!payload.title || !payload.desc || !payload.siteurl) {
					showFormError(form.dataset.msgRequired || "请完整填写必填项");
					return;
				}
				try {
					const u = new URL(payload.siteurl);
					if (u.protocol !== "http:" && u.protocol !== "https:")
						throw new Error();
				} catch {
					showFormError(form.dataset.msgUrl || "站点链接格式不正确");
					return;
				}
				if (
					payload.email &&
					!/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(payload.email)
				) {
					showFormError(form.dataset.msgEmail || "邮箱格式不正确");
					return;
				}

				try {
					const last = Number(localStorage.getItem(LAST_SUBMIT_KEY) || 0);
					if (Date.now() - last < COOLDOWN_MS) {
						showFormError(
							`提交太频繁，请 ${Math.ceil((COOLDOWN_MS - (Date.now() - last)) / 1000)} 秒后再试`,
						);
						return;
					}
				} catch {
					// localStorage 不可用时忽略前端冷却，由服务端限流兜底
				}

				submitting = true;
				if (submitBtn) submitBtn.disabled = true;
				if (submitLabel)
					submitLabel.textContent = form.dataset.labelSubmitting || "正在提交…";
				showFormError("");

				void fetch(applyEndpoint, {
					method: "POST",
					headers: {
						"Content-Type": "application/json",
						Accept: "application/json",
					},
					body: JSON.stringify(payload),
					signal,
				})
					.then(async (res) => {
						const data = (await res.json().catch(() => ({}))) as {
							error?: string;
						};
						if (!res.ok)
							throw new Error(
								data.error || form.dataset.msgNetwork || "提交失败",
							);
						try {
							localStorage.setItem(LAST_SUBMIT_KEY, String(Date.now()));
						} catch {
							// ignore
						}
						form.hidden = true;
						if (successBox) successBox.hidden = false;
					})
					.catch((err: unknown) => {
						if (signal.aborted) return;
						showFormError(
							err instanceof Error
								? err.message
								: form.dataset.msgNetwork || "提交失败",
						);
					})
					.finally(() => {
						submitting = false;
						if (submitBtn) submitBtn.disabled = false;
						if (submitLabel)
							submitLabel.textContent = form.dataset.labelSubmit || "提交申请";
					});
			},
			{ signal },
		);
	}

	// 悬停站点截图预览：portal 到 body，避开祖先 transform 造成的 fixed 定位偏移陷阱
	const preview = document.createElement("div");
	preview.className = "fl-hover-preview";
	preview.hidden = true;
	preview.innerHTML = '<img alt="" loading="lazy" />';
	document.body.appendChild(preview);
	const previewImg = preview.querySelector("img") as HTMLImageElement;
	const canHover = window.matchMedia(
		"(hover: hover) and (pointer: fine)",
	).matches;

	function positionPreview(card: HTMLElement) {
		const rect = card.getBoundingClientRect();
		const pw = Math.min(320, window.innerWidth * 0.4);
		preview.style.width = `${pw}px`;
		let left = rect.right + 16;
		if (left + pw > window.innerWidth - 12) left = rect.left - pw - 16;
		if (left < 12)
			left = Math.max(12, Math.min(rect.left, window.innerWidth - pw - 12));
		preview.style.left = `${left}px`;
		preview.style.top = `${Math.max(12, Math.min(rect.top - 20, window.innerHeight - 230))}px`;
	}

	root.addEventListener(
		"pointerover",
		(event) => {
			if (!canHover) return;
			const card = (event.target as Element | null)?.closest<HTMLElement>(
				".fl-card",
			);
			if (!card) return;
			const item = card.closest<HTMLElement>("[data-friend-card-item]");
			const url =
				item?.dataset.friendImage || item?.dataset.friendScreenshot || "";
			if (!url) return;
			if (previewImg.getAttribute("src") !== url) previewImg.src = url;
			positionPreview(card);
			preview.hidden = false;
		},
		{ signal },
	);
	root.addEventListener(
		"pointerout",
		(event) => {
			const card = (event.target as Element | null)?.closest<HTMLElement>(
				".fl-card",
			);
			if (
				card &&
				!(
					event.relatedTarget instanceof Node &&
					card.contains(event.relatedTarget)
				)
			) {
				preview.hidden = true;
			}
		},
		{ signal },
	);
	window.addEventListener(
		"scroll",
		() => {
			preview.hidden = true;
		},
		{ passive: true, signal },
	);

	// 后台状态报告：刷新右上角延迟徽标，并按连续失败次数划分暂存区与墓碑墙
	const base = (apiBaseUrl || adminBaseUrl).replace(/\/+$/, "");
	void fetch(`${base}/api/friend-status`, { signal, cache: "no-store" })
		.then((res) => (res.ok ? res.json() : null))
		.then((report: FriendStatusReport | null) => {
			if (!report || signal.aborted || !Array.isArray(report.results)) return;
			applyFriendStatusReport(root, report);

			const mainGrid = root.querySelector<HTMLElement>(
				"[data-friend-main-grid]",
			);
			const pendingZone = root.querySelector<HTMLElement>(
				"[data-friend-pending-zone]",
			);
			const graveyardZone = root.querySelector<HTMLElement>(
				"[data-friend-graveyard-zone]",
			);
			const pendingGrid =
				pendingZone?.querySelector<HTMLElement>("[data-zone-grid]");
			const graveyardGrid =
				graveyardZone?.querySelector<HTMLElement>("[data-zone-grid]");
			if (!mainGrid || !pendingGrid || !graveyardGrid) return;

			const map = readFailureMap();
			const checkedMap = new Map(report.results.map((r) => [r.url, r]));
			for (const item of mainGrid.querySelectorAll<HTMLElement>(
				"[data-friend-card-item]",
			)) {
				const url = item.dataset.friendUrl || "";
				const matched =
					report.results.find((r) => {
						try {
							return new URL(r.url).origin === new URL(url).origin;
						} catch {
							return r.url === url;
						}
					}) || checkedMap.get(url);
				if (!matched?.checkedAt) continue;
				const prev = map[url] || { count: 0, lastCheckedAt: null };
				let count = prev.count;
				if (matched.status === "error") {
					if (prev.lastCheckedAt !== matched.checkedAt) {
						count += 1;
						map[url] = { count, lastCheckedAt: matched.checkedAt };
					}
				} else {
					count = 0;
					map[url] = { count: 0, lastCheckedAt: matched.checkedAt };
				}
				if (count >= 7) {
					item.classList.add("fl-card-item--graveyard");
					graveyardGrid.appendChild(item);
				} else if (count >= 1) {
					pendingGrid.appendChild(item);
				}
			}
			writeFailureMap(map);
			if (pendingZone) pendingZone.hidden = pendingGrid.children.length === 0;
			if (graveyardZone)
				graveyardZone.hidden = graveyardGrid.children.length === 0;
		})
		.catch(() => {
			// 状态接口不可用时保留默认卡片展示
		});

	return () => {
		controller.abort();
		document.documentElement.classList.remove("fl-modal-open");
		preview.remove();
	};
}
