/**
 * 独立后台的站点级常量。
 *
 * 原实现里这些值来自 Astro 站点的 expressiveCodeConfig / siteConfig
 * （src/pages/admin.astro 传给 AdminDashboard 的 props）；抽离后改为构建期
 * 环境变量（VITE_*），缺省值与 first-blog 前台保持一致：
 *   - 前台部署在 EdgeOne，域名 mourn.top
 *   - 代码高亮主题沿用 Expressive Code 的 github-dark / github-light
 */
const env = import.meta.env as Record<string, string | undefined>;

function withTrailingSlash(value: string): string {
	return value.endsWith("/") ? value : `${value}/`;
}

const siteUrl =
	(env.VITE_SITE_URL || "https://mourn.top/").replace(/\/?$/, "") + "/";

export const adminConfig = {
	/** 前台（EdgeOne）站点地址，管理面板「返回博客」入口 */
	siteUrl,
	/** 站点 Logo：沿用前台构建产物里的资源路径 */
	avatarUrl: env.VITE_ADMIN_AVATAR || `${siteUrl}assets/images/logo-nocticur.png`,
	/** Expressive Code 深色/浅色主题名（同步 documentElement[data-theme]） */
	darkTheme: env.VITE_ADMIN_DARK_THEME || "github-dark",
	lightTheme: env.VITE_ADMIN_LIGHT_THEME || "github-light",
};

export { withTrailingSlash };
