const MAX_UPLOAD_BYTES = 3 * 1024 * 1024;
const MAX_SOURCE_BYTES = 20 * 1024 * 1024;
const MAX_EDGE = 1920;
const QUALITY_STEPS = [0.85, 0.75, 0.65, 0.55];
const EDGE_STEPS = [MAX_EDGE, 1280, 960];

function isGif(file: File): boolean {
	return file.type === "image/gif" || /\.gif$/i.test(file.name);
}

function readAsDataUrl(blob: Blob): Promise<string> {
	return new Promise((resolve, reject) => {
		const reader = new FileReader();
		reader.onload = () => resolve(String(reader.result || ""));
		reader.onerror = () => reject(new Error("读取图片失败"));
		reader.readAsDataURL(blob);
	});
}

async function encodeWebp(
	bitmap: ImageBitmap,
	edge: number,
	quality: number,
): Promise<Blob | null> {
	const scale = Math.min(1, edge / Math.max(bitmap.width, bitmap.height));
	const width = Math.max(1, Math.round(bitmap.width * scale));
	const height = Math.max(1, Math.round(bitmap.height * scale));
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const context = canvas.getContext("2d");
	if (!context) return null;
	context.drawImage(bitmap, 0, 0, width, height);
	return new Promise((resolve) => {
		canvas.toBlob((blob) => resolve(blob), "image/webp", quality);
	});
}

/** 普通图片允许较大的原始文件；GIF 保留动画，不做重编码。 */
export function imageSourceLimit(file: File): number {
	return isGif(file) ? MAX_UPLOAD_BYTES : MAX_SOURCE_BYTES;
}

/**
 * 本地图片上传前压缩：转成 WebP，最长边不超过 1920px，
 * 优先保留较高画质，超过 3 MiB 时自动降质量、降尺寸重试。
 */
export async function compressImageForUpload(file: File): Promise<string> {
	const originalDataUrl = await readAsDataUrl(file);
	if (isGif(file) || typeof createImageBitmap !== "function") {
		return originalDataUrl;
	}

	let bitmap: ImageBitmap | null = null;
	try {
		bitmap = await createImageBitmap(file);
		let best: Blob | null = null;
		for (const edge of EDGE_STEPS) {
			for (const quality of QUALITY_STEPS) {
				const blob = await encodeWebp(bitmap, edge, quality);
				if (!blob || blob.type !== "image/webp") continue;
				if (!best || blob.size < best.size) best = blob;
				if (blob.size <= MAX_UPLOAD_BYTES) break;
			}
			if (best && best.size <= MAX_UPLOAD_BYTES) break;
		}

		if (best && (best.size < file.size || file.size > MAX_UPLOAD_BYTES)) {
			if (best.size > MAX_UPLOAD_BYTES) {
				throw new Error("图片压缩后仍超过 3 MiB，请换一张更小的图片");
			}
			return readAsDataUrl(best);
		}
		if (file.size > MAX_UPLOAD_BYTES) {
			throw new Error("图片压缩后仍超过 3 MiB，请换一张更小的图片");
		}
		return originalDataUrl;
	} catch (error) {
		if (error instanceof Error && error.message.includes("3 MiB")) throw error;
		if (file.size > MAX_UPLOAD_BYTES) {
			throw new Error("图片压缩失败或压缩后仍超过 3 MiB，请换一张更小的图片");
		}
		return originalDataUrl;
	} finally {
		bitmap?.close();
	}
}
