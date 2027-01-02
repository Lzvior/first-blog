const MAX_SAMPLE_SIDE = 72;

interface PaletteWasm {
	default: () => Promise<unknown>;
	palette_extract: (rgba: Uint8Array, width: number, height: number) => string;
}

let paletteWasm: Promise<PaletteWasm> | null = null;

function loadPaletteWasm(): Promise<PaletteWasm> {
	if (!paletteWasm) {
		paletteWasm = (async () => {
			const wasmUrl = "/wasm/blog_wasm.js";
			const mod = (await import(
				/* @vite-ignore */ wasmUrl
			)) as unknown as PaletteWasm;
			await mod.default();
			return mod;
		})();
		paletteWasm.catch(() => {
			paletteWasm = null;
		});
	}
	return paletteWasm;
}

/**
 * 从已解码图片中提取五种主色。图片可能来自不允许 canvas 读取的远程源，
 * 此时返回空数组，由调用方退回到作品配置的主色。
 */
export async function extractPalette(
	image: HTMLImageElement,
): Promise<string[]> {
	if (!image.complete || image.naturalWidth === 0) return [];
	const scale = Math.min(
		1,
		MAX_SAMPLE_SIDE / Math.max(image.naturalWidth, image.naturalHeight),
	);
	const width = Math.max(1, Math.round(image.naturalWidth * scale));
	const height = Math.max(1, Math.round(image.naturalHeight * scale));
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const context = canvas.getContext("2d", { willReadFrequently: true });
	if (!context) return [];
	context.drawImage(image, 0, 0, width, height);
	let data: Uint8ClampedArray;
	try {
		data = context.getImageData(0, 0, width, height).data;
	} catch {
		return [];
	}
	try {
		const wasm = await loadPaletteWasm();
		const palette = JSON.parse(
			wasm.palette_extract(new Uint8Array(data.buffer), width, height),
		) as string[];
		return Array.isArray(palette) ? palette.slice(0, 5) : [];
	} catch {
		// WASM 不可用或像素读取失败时，由调用方显示主题色占位。
		return [];
	}
}

export async function copyText(text: string): Promise<boolean> {
	try {
		if (navigator.clipboard?.writeText) {
			await navigator.clipboard.writeText(text);
			return true;
		}
	} catch {
		// 权限被拒时继续尝试兼容路径。
	}
	const textarea = document.createElement("textarea");
	textarea.value = text;
	textarea.setAttribute("readonly", "");
	textarea.style.position = "fixed";
	textarea.style.opacity = "0";
	document.body.append(textarea);
	textarea.select();
	let copied = false;
	try {
		copied = document.execCommand("copy");
	} catch {
		copied = false;
	}
	textarea.remove();
	return copied;
}
