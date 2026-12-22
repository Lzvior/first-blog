/**
 * 前台（本仓库，EdgeOne 静态托管）与后台（独立项目 ../admin，服务器部署）的连接点。
 *
 * 后台已从本仓库抽离：管理界面、`/api/writing` 内容管理、`/api/friend-status`
 * 均由服务器上的后台 Node 服务提供。前台只保留「调用后台」所需的地址配置，
 * 不再包含任何后台代码或凭据。
 *
 * 地址来源（构建期环境变量，缺省值即当前线上形态）：
 *   PUBLIC_ADMIN_BASE_URL  后台站点地址，缺省 https://admin.mourn.top
 *   PUBLIC_API_BASE_URL    前台调用后台接口的基地址，缺省空字符串（同源相对路径）
 *
 * 同源相对路径优先：若在 EdgeOne 上把 /api/* 反代到后台，
 * 前端无需任何改动即可工作；跨域部署时把 PUBLIC_API_BASE_URL 设为后台域名。
 */
const env = import.meta.env as Record<string, string | undefined>;

function normalizeBase(value: string | undefined): string {
	const trimmed = String(value || "").trim();
	if (!trimmed) return "";
	return trimmed.replace(/\/+$/, "");
}

/** 后台站点根地址（管理界面入口、后台构建产物的部署位置） */
export const adminBaseUrl = normalizeBase(
	env.PUBLIC_ADMIN_BASE_URL || "https://admin.mourn.top",
);

/**
 * 后台接口基地址。空字符串表示与前台同源（相对路径），
 * 这样在 EdgeOne 反代 /api 与「后台独立域名」两种部署下都不必改代码。
 */
export const apiBaseUrl = normalizeBase(env.PUBLIC_API_BASE_URL);

/** 拼出后台接口地址；空 apiBaseUrl 时返回站内相对路径 */
export function backendApi(path: string): string {
	const normalized = path.startsWith("/") ? path : `/${path}`;
	return apiBaseUrl ? `${apiBaseUrl}${normalized}` : normalized;
}

/** 后台管理界面入口（如 https://admin.mourn.top/admin/） */
export function adminUrl(path = ""): string {
	const base = adminBaseUrl || "";
	const suffix = path ? (path.startsWith("/") ? path : `/${path}`) : "/admin/";
	return `${base}${suffix}`;
}
