import announcementsData from "../data/announcements.json";
import type { AnnouncementConfig, AnnouncementItem } from "../types/config";

// 公告后台保存到 src/data/announcements.json，前台统一从这里读取（服务器模式下指向 CONTENT_ROOT）
const data = announcementsData as {
	title?: string;
	closable?: boolean;
	items?: Array<Record<string, unknown>>;
};
const rawItems = Array.isArray(data.items) ? data.items : [];
const items: AnnouncementItem[] = rawItems
	.filter((item) => item && item.enabled !== false)
	.map((item, index) => ({
		tag: String(item.tag ?? ""),
		title: String(item.title ?? ""),
		content: String(item.content ?? ""),
		time: String(item.time ?? ""),
		sort:
			typeof item.sort === "number" && Number.isFinite(item.sort)
				? item.sort
				: index + 1,
		...(typeof item.link === "string" && item.link.trim()
			? { link: item.link.trim() }
			: {}),
	}));

export const announcementConfig: AnnouncementConfig = {
	title: String(data.title || "公告"),
	closable: Boolean(data.closable),
	items,
};
