/**
 * 构建期正文加密块：把 :::encrypt 渲染出的子树序列化为 HTML，
 * 用与文章加密相同的 AES-256-GCM + PBKDF2-SHA256 格式加密，正文只输出密文占位。
 * 浏览器端由 Rust/WASM 解密（见 EncryptedBlockManager.svelte），不在此保留明文。
 */
import { createCipheriv, pbkdf2Sync, randomBytes } from "node:crypto";
import { visit } from "unist-util-visit";

const PBKDF2_ITERATIONS = 100000;
const SALT_LENGTH = 16;
const IV_LENGTH = 12;
const KEY_LENGTH = 32;
const FORMAT_HEADER = Buffer.from([0x46, 0x46, 0x45, 0x01]);
const VOID_TAGS = new Set([
	"area",
	"base",
	"br",
	"col",
	"embed",
	"hr",
	"img",
	"input",
	"link",
	"meta",
	"param",
	"source",
	"track",
	"wbr",
]);

function escapeHtml(value) {
	return String(value)
		.replaceAll("&", "&amp;")
		.replaceAll("<", "&lt;")
		.replaceAll(">", "&gt;")
		.replaceAll('"', "&quot;");
}

function attrName(key) {
	if (key === "className") return "class";
	if (key === "htmlFor") return "for";
	return key
		.replace(/^data([A-Z])/, (_, c) => `data-${c.toLowerCase()}`)
		.replace(/^aria([A-Z])/, (_, c) => `aria-${c.toLowerCase()}`)
		.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);
}

function serialize(node) {
	if (!node) return "";
	if (node.type === "text") return escapeHtml(node.value ?? "");
	if (node.type === "raw") return node.value ?? "";
	if (node.type === "root")
		return (node.children ?? []).map(serialize).join("");
	if (node.type !== "element")
		return (node.children ?? []).map(serialize).join("");
	const tag = node.tagName;
	const attrs = Object.entries(node.properties ?? {})
		.map(([key, value]) => {
			if (value === null || value === undefined || value === false) return "";
			const name = attrName(key);
			if (value === true) return ` ${name}`;
			if (Array.isArray(value)) {
				if (key === "className")
					return ` ${name}="${escapeHtml(value.join(" "))}"`;
				return ` ${name}="${escapeHtml(value.join(","))}"`;
			}
			return ` ${name}="${escapeHtml(String(value))}"`;
		})
		.join("");
	if (VOID_TAGS.has(tag)) return `<${tag}${attrs}>`;
	return `<${tag}${attrs}>${(node.children ?? []).map(serialize).join("")}</${tag}>`;
}

function encryptBlock(html, password) {
	const salt = randomBytes(SALT_LENGTH);
	const iv = randomBytes(IV_LENGTH);
	const key = pbkdf2Sync(
		password,
		salt,
		PBKDF2_ITERATIONS,
		KEY_LENGTH,
		"sha256",
	);
	const cipher = createCipheriv("aes-256-gcm", key, iv);
	const encrypted = Buffer.concat([
		cipher.update(html, "utf8"),
		cipher.final(),
	]);
	const tag = cipher.getAuthTag();
	return Buffer.concat([FORMAT_HEADER, salt, iv, tag, encrypted]).toString(
		"base64",
	);
}

function buildPlaceholder(payload) {
	return {
		type: "element",
		tagName: "div",
		properties: {
			className: ["mdx-encrypt-block", "is-locked"],
			dataEncryptBlock: "locked",
			dataEncrypted: payload,
		},
		children: [
			{
				type: "element",
				tagName: "div",
				properties: { className: ["mdx-encrypt-block__head"] },
				children: [
					{
						type: "element",
						tagName: "strong",
						properties: {},
						children: [{ type: "text", value: "正文中的加密段落" }],
					},
					{
						type: "element",
						tagName: "small",
						properties: {},
						children: [
							{ type: "text", value: "输入密码后在本机解密，不会上传。" },
						],
					},
				],
			},
			{
				type: "element",
				tagName: "form",
				properties: {
					className: ["mdx-encrypt-block__form"],
					dataEncryptForm: "true",
				},
				children: [
					{
						type: "element",
						tagName: "input",
						properties: {
							type: "password",
							name: "password",
							className: ["mdx-encrypt-block__input"],
							placeholder: "输入密码",
							autocomplete: "off",
							"aria-label": "加密段落密码",
							required: true,
						},
						children: [],
					},
					{
						type: "element",
						tagName: "button",
						properties: {
							type: "submit",
							className: ["mdx-encrypt-block__unlock"],
						},
						children: [{ type: "text", value: "解锁段落" }],
					},
				],
			},
			{
				type: "element",
				tagName: "p",
				properties: {
					className: ["mdx-encrypt-block__status"],
					role: "status",
				},
				children: [],
			},
			{
				type: "element",
				tagName: "div",
				properties: { className: ["mdx-encrypt-block__content"], hidden: true },
				children: [],
			},
		],
	};
}

export function rehypeEncryptBlock() {
	return (tree) => {
		visit(tree, "element", (node, index, parent) => {
			if (!parent || typeof index !== "number") return;
			const props = node.properties ?? {};
			if (!props.dataEncryptBlock) return;
			const password = String(props.dataEncryptPassword ?? "").trim();
			if (!password) {
				throw new Error(
					'[encrypt] 正文加密块缺少 password 属性，例如 :::encrypt{password="..."}',
				);
			}
			const html = serialize(node);
			const payload = encryptBlock(html, password);
			parent.children[index] = buildPlaceholder(payload);
			return "skip";
		});
	};
}
