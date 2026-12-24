import friendsData from "../data/friends.json";
import type { FriendLink, FriendsPageConfig } from "../types/config";
import { footerConfig } from "./footerConfig";
import { siteConfig } from "./siteConfig";

const siteOrigin = siteConfig.site_url.replace(/\/+$/, "");
const ownerAvatar = siteConfig.avatar.owner;
const email =
	footerConfig.socialLinks
		.find((link) => link.href?.startsWith("mailto:"))
		?.href.replace(/^mailto:/, "") || "";

// 友链页面配置
export const friendsPageConfig: FriendsPageConfig = {
	// 页面标题，如果留空则使用 i18n 中的翻译
	title: "",

	// 页面描述文本，如果留空则使用 i18n 中的翻译
	description: "",

	// 是否显示评论区，需要先在commentConfig.ts启用评论系统
	showComment: true,

	// 是否开启随机排序配置，如果开启，就会忽略权重，构建时进行一次随机排序
	randomizeSort: false,

	// 内置在线申请弹窗：不再跳外部 GitHub Issue；外链入口仍可在此填写（留空则用内置表单）
	applyLink: "",

	// 本站信息，展示在底部申请区供访客一键复制
	siteInfo: {
		name: siteConfig.title,
		desc: siteConfig.description || "",
		url: siteOrigin + "/",
		avatar: ownerAvatar.startsWith("http")
			? ownerAvatar
			: `${siteOrigin}${ownerAvatar}`,
		email,
	},

	// 注意事项，展示在底部全宽卡片中
	notes: [
		{
			title: "互换原则",
			content: "请先将本站添加到您的友链页面，确认后会添加您的友链",
		},
		{
			title: "链接维护",
			content: "友链网站长期无法访问或内容违规，将会被移除",
		},
		{
			title: "内容要求",
			content: "内容积极向上，不含有任何含色情/反动/暴力等违法违规内容",
		},
		{
			title: "站点要求",
			content: "支持 HTTPS，以原创内容为主，能够正常访问且有持续更新",
		},
	],

	chat: [],
};

// 直接读取后台维护的 friends.json（服务器部署时经 contentRootPlugin 指向 CONTENT_ROOT）
const rows: Array<Record<string, unknown>> = Array.isArray(friendsData)
	? (friendsData as Array<Record<string, unknown>>)
	: [];

export const friendsConfig: FriendLink[] = rows
	.filter(
		(row) =>
			row && typeof row.title === "string" && typeof row.siteurl === "string",
	)
	.map((row) => ({
		title: String(row.title),
		desc: String(row.desc ?? ""),
		siteurl: String(row.siteurl),
		imgurl: String(row.imgurl ?? ""),
		tags: Array.isArray(row.tags) ? row.tags.map(String) : [],
		weight:
			typeof row.weight === "number" && Number.isFinite(row.weight)
				? row.weight
				: 5,
		enabled: row.enabled !== false,
		...(row.featured === true ? { featured: true } : {}),
		...(typeof row.image === "string" && row.image ? { image: row.image } : {}),
		...(typeof row.linkpage === "string" && row.linkpage
			? { linkpage: row.linkpage }
			: {}),
	}));

// 获取启用的友链并进行排序
export const getEnabledFriends = (): FriendLink[] => {
	const friends = friendsConfig.filter((friend) => friend.enabled);

	if (friendsPageConfig.randomizeSort) {
		return friends.sort(() => Math.random() - 0.5);
	}

	return friends
		.map((friend, index) => ({ friend, index }))
		.sort((a, b) => b.friend.weight - a.friend.weight || a.index - b.index)
		.map(({ friend }) => friend);
};
