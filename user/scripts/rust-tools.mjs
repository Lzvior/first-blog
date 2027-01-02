#!/usr/bin/env node
/**
 * 调用 Rust 原生工具（rust/blog-cli）。构建期工具在发布时预编译，
 * 日常重建只执行二进制；找不到时明确失败，不静默退回另一套索引实现。
 *
 * 用法：node scripts/rust-tools.mjs <search-build|palette|audio-probe|typst> ...
 * 二进制查找顺序：BLOG_CLI_BIN → rust/target/release → rust/target/debug
 */
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const args = process.argv.slice(2);
const exe = process.platform === "win32" ? "blog-cli.exe" : "blog-cli";
const candidates = [
	process.env.BLOG_CLI_BIN,
	path.resolve("..", "rust", "target", "release", exe),
	path.resolve("..", "rust", "target", "debug", exe),
].filter(Boolean);
const binary = candidates.find((candidate) => fs.existsSync(candidate));
if (!binary) {
	console.error(
		"[rust-tools] 未找到 blog-cli 二进制。请先安装 Rust 工具链并运行 `cargo build --release -p blog-cli`（在 rust/ 目录），或通过 BLOG_CLI_BIN 指定路径。",
	);
	process.exit(1);
}
const result = spawnSync(binary, args, { stdio: "inherit" });
if (result.error) {
	console.error(`[rust-tools] 启动 ${binary} 失败：${result.error.message}`);
	process.exit(1);
}
process.exit(result.status ?? 1);
