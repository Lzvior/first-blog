<script lang="ts">
/**
 * 正文加密块的客户端解锁：Rust/WASM 负责 AES-256-GCM + PBKDF2 解密，
 * 密文来自构建期 rehype-encrypt-block，明文从未进入静态 HTML、RSS 或搜索索引。
 */
import { onMount } from "svelte";

interface WasmCrypto {
	default: () => Promise<unknown>;
	decrypt_content: (payload: string, password: string) => string;
}

let wasmPromise: Promise<WasmCrypto> | null = null;

async function loadWasm(): Promise<WasmCrypto> {
	if (!wasmPromise) {
		wasmPromise = (async () => {
			const wasmUrl = "/wasm/blog_wasm.js";
			const mod = (await import(
				/* @vite-ignore */ wasmUrl
			)) as unknown as WasmCrypto;
			await mod.default();
			return mod;
		})();
		wasmPromise.catch(() => {
			wasmPromise = null;
		});
	}
	return wasmPromise;
}

async function unlock(block: HTMLElement, form: HTMLFormElement) {
	const payload = block.dataset.encrypted ?? "";
	const input = form.querySelector<HTMLInputElement>('input[name="password"]');
	const status = block.querySelector<HTMLElement>(".mdx-encrypt-block__status");
	const content = block.querySelector<HTMLElement>(
		".mdx-encrypt-block__content",
	);
	const submit = form.querySelector<HTMLButtonElement>("button[type=submit]");
	if (!input || !payload || !status || !content) return;
	const password = input.value;
	if (!password) {
		status.textContent = "请输入密码。";
		input.focus();
		return;
	}
	if (submit) submit.disabled = true;
	status.textContent = "正在本机解密…";
	try {
		const wasm = await loadWasm();
		const html = wasm.decrypt_content(payload, password);
		content.innerHTML = html;
		content.hidden = false;
		form.hidden = true;
		block.dataset.encryptBlock = "unlocked";
		block.classList.remove("is-locked");
		status.textContent = "已解锁。";
		status.hidden = true;
		input.value = "";
	} catch {
		status.textContent = "密码不正确，或密文已损坏。";
		input.select();
	} finally {
		if (submit) submit.disabled = false;
	}
}

onMount(() => {
	const onSubmit = (event: Event) => {
		const form = (event.target as HTMLElement | null)?.closest<HTMLFormElement>(
			"form[data-encrypt-form]",
		);
		if (!form) return;
		const block = form.closest<HTMLElement>('[data-encrypt-block="locked"]');
		if (!block) return;
		event.preventDefault();
		void unlock(block, form);
	};
	document.addEventListener("submit", onSubmit);
	return () => document.removeEventListener("submit", onSubmit);
});
</script>
