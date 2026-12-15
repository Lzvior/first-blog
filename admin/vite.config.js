import { fileURLToPath } from "node:url";
import { svelte, vitePreprocess } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

// 独立后台：构建产物以 /admin/ 为基路径，部署后由服务器 Node 进程在 /admin/ 下静态托管。
// 本地开发时 /api 代理到 127.0.0.1:8788（先 `node dev/dev-server.mjs` 启动 API 开发服务，
// 其内容根目录指向 first-blog 仓库，模拟线上「保存即提交仓库」的流程）。
export default defineConfig({
	base: "/admin/",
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
