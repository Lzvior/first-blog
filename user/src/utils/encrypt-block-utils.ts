const ENCRYPT_BLOCK_RE = /^:::encrypt(?:\{[^\n]*\})?[^\n]*\n[\s\S]*?^:::\s*$/gm;
const PLACEHOLDER = "\n\n> 本段包含加密内容，请前往网站查看。\n\n";

/**
 * 机器可读产物（RSS、llm/wiki、摘要）只拿到原始 Markdown，没有经过 rehype 加密插件，
 * 因此必须在输出前把 :::encrypt 容器整体移除，避免明文泄漏。
 */
export function stripEncryptBlocks(markdown: string): string {
	if (!markdown?.includes(":::encrypt")) return markdown;
	return markdown.replace(ENCRYPT_BLOCK_RE, PLACEHOLDER);
}
