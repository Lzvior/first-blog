import { fileURLToPath } from "node:url";
import { svelte, vitePreprocess } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

// 独立后台：部署在独立域名根路径（https://admin.mourn.top/），由 Node 进程静态托管。
// 本地开发时 /api 代理到 127.0.0.1:8788（先 `node dev/dev-server.mjs` 启动 API 开发服务）。
export default defineConfig({
	base: "/",
	plugins: [
		svelte({ preprocess: [vitePreprocess({ script: true })] }),
		tailwindcss(),
	],
	resolve: {
		alias: {
			"@": fileURLToPath(new URL("./src", import.meta.url)),
		},
	},
	server: {
		proxy: {
			"/api": "http://127.0.0.1:8788",
		},
	},
	build: {
		outDir: "dist",
	},
});
