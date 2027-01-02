#!/usr/bin/env node
/**
 * 重新生成 public/wasm 下的 Rust/WASM 产物：
 *   cargo build -p blog-wasm --target wasm32-unknown-unknown --release
 *   wasm-bindgen --target web --out-dir public/wasm --out-name blog_wasm
 * 需要 Rust 工具链、wasm32-unknown-unknown target 与匹配版本的 wasm-bindgen CLI。
 */
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const userDir = path.resolve(here, "..");
const rustDir = path.resolve(userDir, "..", "rust");
const cargoBin = path.join(homedir(), ".cargo", "bin");
const env = {
	...process.env,
	PATH: `${cargoBin}${path.delimiter}${process.env.PATH ?? ""}`,
};

function run(command, args, cwd) {
	const result = spawnSync(command, args, { cwd, env, stdio: "inherit" });
	if (result.error) {
		console.error(`[wasm] 无法执行 ${command}：${result.error.message}`);
		process.exit(1);
	}
	if (result.status !== 0) process.exit(result.status ?? 1);
}

if (!existsSync(rustDir)) {
	console.error(`[wasm] 未找到 Rust workspace：${rustDir}`);
	process.exit(1);
}
run(
	"cargo",
	[
		"build",
		"-p",
		"blog-wasm",
		"--target",
		"wasm32-unknown-unknown",
		"--release",
	],
	rustDir,
);
run(
	"wasm-bindgen",
	[
		"--target",
		"web",
		"--out-dir",
		path.join(userDir, "public", "wasm"),
		"--out-name",
		"blog_wasm",
		path.join(
			rustDir,
			"target",
			"wasm32-unknown-unknown",
			"release",
			"blog_wasm.wasm",
		),
	],
	rustDir,
);
console.log("[wasm] 已更新 public/wasm/blog_wasm.js 与 blog_wasm_bg.wasm");
