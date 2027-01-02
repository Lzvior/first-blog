/**
 * 富文本语法（.md 与 .mdx 共用）：
 * - 行内指令：:ruby[汉字]{rt="hànzì"}、:rainbow[文字]、:underline[文字]、:mark[文字]、:blank[文字](地址) / {href="..."}
 * - 音乐卡片：::music{server="netease" id="..."}（叶子指令，客户端由常驻音乐引擎解析播放）
 * - 加密块：:::encrypt{password="..."} ... :::（先生成占位元素，由 rehype-encrypt-block 在构建期加密）
 * - Typst 代码块：```typst ... ```（构建期调用官方 Typst CLI 输出 SVG，以内联 data URL 图片呈现）
 * 生成的节点通过 data.hName/hProperties 输出标准 HTML，因此不依赖 MDX 显式 import。
 */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
	existsSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { visit } from "unist-util-visit";

const INLINE_CLASSES = {
	rainbow: "mdx-rainbow",
	underline: "mdx-underline",
	mark: "mdx-mark",
};

const SONG_URLS = {
	netease: (id) => `https://music.163.com/#/song?id=${encodeURIComponent(id)}`,
	tencent: (id) =>
		`https://y.qq.com/n/ryqq/songDetail/${encodeURIComponent(id)}`,
	kugou: (id) => `https://www.kugou.com/song/#hash=${encodeURIComponent(id)}`,
	kuwo: (id) => `https://www.kuwo.cn/play_detail/${encodeURIComponent(id)}`,
	baidu: (id) => `https://music.taihe.com/song/${encodeURIComponent(id)}`,
};

function wrapper(tag, properties, children) {
	return {
		type: "paragraph",
		data: { hName: tag, hProperties: properties },
		children,
	};
}

function labelChildren(node) {
	if (Array.isArray(node.children) && node.children.length > 0)
		return node.children;
	const label = typeof node.label === "string" ? node.label : "";
	return label ? [{ type: "text", value: label }] : [];
}

function buildMusicCard(node) {
	const attrs = node.attributes ?? {};
	const server = String(attrs.server ?? "netease")
		.trim()
		.toLowerCase();
	const id = String(attrs.id ?? "").trim();
	const urlBuilder = SONG_URLS[server];
	const title = attrs.title ? String(attrs.title) : "";
	const children = [
		wrapper(
			"span",
			{ className: ["mdx-music-card__icon"], ariaHidden: "true" },
			[{ type: "text", value: "♪" }],
		),
		wrapper("span", { className: ["mdx-music-card__meta"] }, [
			wrapper("strong", { className: ["mdx-music-card__title"] }, [
				{ type: "text", value: title || `音乐卡片 · ${server}` },
			]),
			wrapper("small", { className: ["mdx-music-card__id"] }, [
				{ type: "text", value: `${server} · ${id || "未填写 ID"}` },
			]),
		]),
	];
	if (urlBuilder && id) {
		children.push(
			wrapper(
				"a",
				{
					className: ["mdx-music-card__link"],
					href: urlBuilder(id),
					target: "_blank",
					rel: "noopener noreferrer",
				},
				[{ type: "text", value: "平台页面 ↗" }],
			),
		);
		children.push(
			wrapper(
				"button",
				{
					type: "button",
					className: ["mdx-music-card__play"],
					dataMusicCardPlay: "true",
					dataMusicServer: server,
					dataMusicId: id,
					dataMusicTitle: title,
				},
				[{ type: "text", value: "播放" }],
			),
		);
	}
	return wrapper(
		"div",
		{
			className: ["mdx-music-card"],
			dataMusicCard: "true",
			dataMusicServer: server,
			dataMusicId: id,
		},
		children,
	);
}

function parsePicItems(attrs) {
	const raw = attrs.items;
	if (typeof raw === "string" && raw.trim().startsWith("[")) {
		try {
			const parsed = JSON.parse(raw);
			if (Array.isArray(parsed)) {
				return parsed
					.map((item) => (typeof item === "string" ? { src: item } : item))
					.filter((item) => item && typeof item.src === "string" && item.src);
			}
		} catch {
			// 解析失败时退回单图
		}
	}
	if (typeof attrs.src === "string" && attrs.src) {
		return [{ src: attrs.src, alt: attrs.alt, caption: attrs.caption }];
	}
	return [];
}

function buildPic(node) {
	const attrs = node.attributes ?? {};
	const items = parsePicItems(attrs);
	if (items.length === 0) return null;
	const layout = ["duo", "feature", "stack"].includes(attrs.layout)
		? attrs.layout
		: "duo";
	const isStack = layout === "stack" && items.length > 1;
	const figures = items.map((item, index) =>
		wrapper(
			"figure",
			{
				className: [
					"mdx-pic-gallery__item",
					...(isStack && index === 0 ? ["is-active"] : []),
				],
				...(isStack
					? {
							dataPicItem: String(index),
							ariaHidden: index === 0 ? "false" : "true",
						}
					: {}),
			},
			[
				{
					type: "image",
					url: item.src,
					alt: item.alt || item.caption || "",
					title: null,
				},
				...(item.caption
					? [
							wrapper(
								"figcaption",
								{ className: ["mdx-pic-gallery__caption"] },
								[{ type: "text", value: item.caption }],
							),
						]
					: []),
			],
		),
	);
	if (items.length === 1) {
		return wrapper(
			"div",
			{ className: ["mdx-pic-gallery", `mdx-pic-gallery--${layout}`] },
			figures,
		);
	}
	const children = [...figures];
	if (isStack) {
		children.push(
			wrapper("div", { className: ["mdx-pic-stack__controls"] }, [
				wrapper(
					"button",
					{
						type: "button",
						className: ["mdx-pic-stack__btn"],
						dataPicPrev: "true",
						ariaLabel: "上一张",
					},
					[{ type: "text", value: "←" }],
				),
				wrapper(
					"span",
					{
						className: ["mdx-pic-stack__counter"],
						dataPicCounter: "true",
						ariaLive: "polite",
					},
					[{ type: "text", value: `1 / ${items.length}` }],
				),
				wrapper(
					"button",
					{
						type: "button",
						className: ["mdx-pic-stack__btn"],
						dataPicNext: "true",
						ariaLabel: "下一张",
					},
					[{ type: "text", value: "→" }],
				),
			]),
		);
	}
	return wrapper(
		"div",
		{
			className: [
				"mdx-pic-gallery",
				`mdx-pic-gallery--${layout}`,
				...(isStack ? ["mdx-pic-stack"] : []),
			],
			...(isStack
				? {
						dataPicStack: "true",
						dataPicIndex: "0",
						tabindex: "0",
						role: "region",
						ariaLabel: "堆叠图片轮播，使用左右方向键切换",
					}
				: {}),
		},
		children,
	);
}

function transformChildren(parent, skipPic = false) {
	if (!Array.isArray(parent.children)) return;
	const next = [];
	for (let index = 0; index < parent.children.length; index += 1) {
		const child = parent.children[index];
		if (child.type === "textDirective") {
			const name = child.name;
			if (name === "ruby") {
				const rt = String(
					child.attributes?.rt ?? child.attributes?.text ?? "",
				).trim();
				const base = labelChildren(child);
				if (rt) {
					next.push(
						wrapper("ruby", { className: ["mdx-ruby"] }, [
							wrapper("span", { className: ["mdx-ruby__base"] }, base),
							wrapper("rt", {}, [{ type: "text", value: rt }]),
						]),
					);
				} else {
					next.push(...base);
				}
				continue;
			}
			if (name in INLINE_CLASSES) {
				next.push(
					wrapper(
						"span",
						{ className: [INLINE_CLASSES[name]] },
						labelChildren(child),
					),
				);
				continue;
			}
			if (name === "blank") {
				let href = String(child.attributes?.href ?? "").trim();
				// 兼容 :blank[文字](地址) 写法：消费紧随其后的括号地址文本。
				if (!href) {
					const sibling = parent.children[index + 1];
					if (
						sibling &&
						sibling.type === "text" &&
						typeof sibling.value === "string"
					) {
						const match = sibling.value.match(/^\s*\(\s*([^()\s]+)\s*\)/);
						if (match) {
							href = match[1];
							sibling.value = sibling.value.slice(match[0].length);
						}
					}
				}
				const base = labelChildren(child);
				if (href) {
					next.push({
						type: "link",
						url: href,
						title: null,
						children: base,
						data: {
							hProperties: { target: "_blank", rel: "noopener noreferrer" },
						},
					});
				} else {
					next.push(...base);
				}
				continue;
			}
		}
		if (child.type === "leafDirective" && child.name === "music") {
			next.push(buildMusicCard(child));
			continue;
		}
		if (child.type === "leafDirective" && child.name === "pic") {
			if (!skipPic) {
				const pic = buildPic(child);
				if (pic) next.push(pic);
			} else {
				next.push(child);
			}
			continue;
		}
		if (child.type === "containerDirective" && child.name === "encrypt") {
			const password = String(child.attributes?.password ?? "").trim();
			const placeholder = wrapper(
				"div",
				{
					className: ["mdx-encrypt-block"],
					dataEncryptBlock: "true",
					dataEncryptPassword: password,
				},
				Array.isArray(child.children) ? child.children : [],
			);
			// 继续处理块内的行内指令
			transformChildren(placeholder, skipPic);
			next.push(placeholder);
			continue;
		}
		if (Array.isArray(child.children)) transformChildren(child, skipPic);
		next.push(child);
	}
	parent.children = next;
}

export function remarkRichSyntax() {
	return (tree, file) => {
		// .mdx 的 ::pic 继续由 remarkMdxDirectiveComponents + Pic.astro 负责，避免两套实现冲突。
		const isMdx = Boolean(file?.path && String(file.path).endsWith(".mdx"));
		transformChildren(tree, isMdx);
	};
}

const typstCache = new Map();

function compileTypst(source, filePath) {
	const hash = createHash("sha256").update(source).digest("hex");
	if (typstCache.has(hash)) return typstCache.get(hash);
	const dir = mkdtempSync(path.join(tmpdir(), "firefly-typst-"));
	const input = path.join(dir, "diagram.typ");
	const output = path.join(dir, "diagram.svg");
	const cargoTypst = path.join(
		homedir(),
		".cargo",
		"bin",
		process.platform === "win32" ? "typst.exe" : "typst",
	);
	const binary =
		process.env.TYPST_BIN || (existsSync(cargoTypst) ? cargoTypst : "typst");
	try {
		writeFileSync(input, source, "utf8");
		execFileSync(binary, ["compile", input, output, "--format", "svg"], {
			stdio: ["ignore", "pipe", "pipe"],
			encoding: "utf8",
		});
		const svg = readFileSync(output, "utf8");
		const dataUrl = `data:image/svg+xml;base64,${Buffer.from(svg, "utf8").toString("base64")}`;
		typstCache.set(hash, dataUrl);
		return dataUrl;
	} catch (error) {
		const stderr = error?.stderr
			? String(error.stderr)
			: (error?.message ?? String(error));
		throw new Error(
			`[typst] 编译失败（${filePath}）。请安装固定版本 Typst CLI 或设置 TYPST_BIN。\n${stderr}`,
		);
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

export function remarkTypst() {
	return (tree, file) => {
		visit(tree, "code", (node, index, parent) => {
			if (!parent || typeof index !== "number") return;
			if (node.lang !== "typst" || !node.value?.trim()) return;
			const dataUrl = compileTypst(node.value, file?.path ?? "unknown");
			const figure = wrapper("figure", { className: ["mdx-typst"] }, [
				{
					type: "image",
					url: dataUrl,
					alt: node.meta || "Typst 图表",
					title: null,
				},
			]);
			parent.children[index] = figure;
		});
	};
}
