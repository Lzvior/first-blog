import { mount } from "svelte";
import AdminDashboard from "./pages/AdminDashboard.svelte";
import { adminConfig } from "./config";
import "./global.css";

// 独立后台入口：原 Astro 站点 src/pages/admin.astro 的等价物。
// 主题默认深色（管理面板 .admin-shell 固定深色外壳）；
// 站点外壳与返回入口由 adminConfig.siteUrl 决定。
document.documentElement.classList.add("dark");

mount(AdminDashboard, {
	target: document.getElementById("admin")!,
	props: {
		avatarUrl: adminConfig.avatarUrl,
		siteUrl: adminConfig.siteUrl,
		darkTheme: adminConfig.darkTheme,
		lightTheme: adminConfig.lightTheme,
	},
});
