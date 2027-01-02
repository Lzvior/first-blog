<script lang="ts">
import { marked } from "marked";
import { onMount } from "svelte";
import {
	getTabBufferKey,
	loadLocalBuffer,
	removeLocalBuffer,
	saveLocalBuffer,
} from "@/utils/admin-editor-state";
import { sanitizeMarkdownHtml } from "@/utils/admin-markdown-preview";
import { contentModules, isContentModule } from "@/utils/admin-modules";
import {
	parseRecordSource,
	recordDateInput,
	replaceRecordBody,
	updateRecordFields,
} from "@/utils/content-editor";
import FriendsEditor from "./FriendsEditor.svelte";
import FriendApplications from "./FriendApplications.svelte";

export let authenticated = false;
export let selectedModule = "dynamic";
export let embedded = false;
export let isActive = true;
export let onsessionexpired: (() => void) | undefined = undefined;

interface Reply {
	file?: string;
	source: string;
	version: string;
	items: { file: string }[];
	image?: string;
	commit?: { url?: string };
	error?: string;
}

let module = isContentModule(selectedModule) ? selectedModule : "dynamic";
let items: { file: string }[] = [];
let file = "";
let source = "";
let version = "";
let opened = false;
let busy = false;
let message = "";
let commitUrl = "";
let dirty = false;
let album = "";
let uploaded = "";
let localStatus = "";
let conflict = false;
let repository: Reply | null = null;
let previousLocal = "";
let lastSelectedModule = selectedModule;
let mounted = false;
let initialized = false;
let friendsTab: "list" | "apply" = "list";
let bodyTextarea: HTMLTextAreaElement | undefined;
let friendsEditorKey = 0;

const labels: Record<string, string> = {
	dynamic: "动态内容",
	notebooks: "笔记正文（支持 Markdown）",
	routines: "规划详情（支持 Markdown）",
	places: "足迹说明（支持 Markdown）",
};
const moduleHint: Record<string, string> = {
	routines: "管理你的计划与待办，可直接修改状态、日期和正文。",
	notebooks: "按条记录笔记内容，支持标签、照片与 Markdown 正文。",
	dynamic: "发布碎碎念与近况，填写正文和日期即可发布。",
	places: "记录旅行足迹、地点与经纬度，保存后在足迹页展示。",
	navigation: "按分类整理工具网站，直接修改名称、链接、图标与描述。",
	gallery: "管理相册基本信息；相册内图片放到 public/gallery/<相册ID>/ 目录。",
	music: "维护 src/data/music.json：歌单、曲目直链、封面与双语歌词（LRC 原文/译文）。保存后触发站点重建。",
	acg: "维护 src/data/acg.json：追番进度、游戏进度、评分与刷新时间。时区使用 IANA 名称（如 Asia/Shanghai）。",
	mascot: "维护 src/data/mascot.json：雪龙娘开关、位置尺寸、台词与任意门目标。",
	sponsors: "管理赞助者名单与金额、日期。",
	feeds: "管理朋友圈订阅源（RSS / 博客首页地址）。",
};

$: requestedModule = isContentModule(selectedModule) ? selectedModule : "dynamic";
$: moduleTransition = busy && embedded && requestedModule !== module;
$: requestedLabel = contentModules.find((item) => item.id === requestedModule)?.label || "内容管理";
$: moduleLabel = contentModules.find((item) => item.id === module)?.label || "内容管理";
$: isList = contentModules.find((item) => item.id === module)?.isList === true;
$: isJsonObject = contentModules.find((item) => item.id === module)?.jsonObject === true;

let recordData: Record<string, unknown> = {};
let listRows: Record<string, unknown>[] = [];
let bodyText = "";
let previewHtml = "";
let previewError = "";
let isJsonObject = false;

$: {
	try {
		if (isJsonObject) {
			const parsed = JSON.parse(source || "{}");
			if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
				throw new Error("该模块需要一个 JSON 对象");
			}
			listRows = [];
			recordData = {};
			bodyText = "";
			previewHtml = "";
			previewError = "";
		} else if (isList) {
			const rows = JSON.parse(source || "[]");
			if (!Array.isArray(rows) || rows.some((row) => !row || typeof row !== "object" || Array.isArray(row))) {
				throw new Error("列表内容结构异常");
			}
			listRows = rows;
			recordData = {};
			bodyText = "";
			previewHtml = "";
		} else {
			const parsed = source ? parseRecordSource(source) : { data: {}, body: "" };
			recordData = parsed.data;
			bodyText = parsed.body.replace(/^\n+/, "");
			listRows = [];
			previewHtml = bodyText.trim() ? sanitizeMarkdownHtml(marked.parse(bodyText, { async: false })) : "";
		}
		previewError = "";
	} catch (error) {
		previewError = error instanceof Error ? error.message : String(error);
	}
}

const asText = (value: unknown): string => (value === undefined || value === null ? "" : String(value));
const asList = (value: unknown): string[] => (Array.isArray(value) ? value.map(String) : []);
const today = () => new Date().toISOString().slice(0, 10);
const titleOf = (row: Record<string, unknown>) => asText(row.title || row.name) || "未命名记录";

// 响应式初始化：选中模块变化或重新登录时自动加载，无需手动点“打开内容管理”
$: if (embedded && !authenticated && !opened) initialized = false;
$: if (
	mounted &&
	authenticated &&
	isActive &&
	!busy &&
	(selectedModule !== lastSelectedModule || !initialized)
) {
	lastSelectedModule = selectedModule;
	initialized = true;
	void action(async () => {
		if (requestedModule !== module) await choose(requestedModule);
		else if (!opened) await load();
	});
}
$: if (opened && dirty) persist(file, source, version, previousLocal);

const bufferKey = (currentFile: string) =>
	getTabBufferKey(sessionStorage, "content:" + module + ":" + (currentFile || "__new__"));

function persist(
	currentFile = file,
	currentSource = source,
	currentVersion = version,
	comparison = previousLocal,
) {
	if (!opened || !dirty) return;
	try {
		const result = saveLocalBuffer(localStorage, bufferKey(currentFile), {
			file: currentFile,
			source: currentSource,
			version: currentVersion,
			previousLocal: comparison,
		});
		if (result.ok) {
			saveLocalBuffer(localStorage, getTabBufferKey(sessionStorage, "content:" + module + ":active"), currentFile);
			localStatus = "输入已自动暂存到本机浏览器";
		}
	} catch {
		localStatus = "本机暂存不可用，请及时点击保存。";
	}
}

function restore(next?: string) {
	try {
		const active = loadLocalBuffer<string>(localStorage, getTabBufferKey(sessionStorage, "content:" + module + ":active"));
		const target = next ?? active.value;
		if (typeof target !== "string") return;
		const value = loadLocalBuffer<BufferData>(localStorage, bufferKey(target)).value;
		if (!value || typeof value.source !== "string") return;
		file = value.file;
		source = value.source;
		version = value.version;
		previousLocal = value.previousLocal || "";
		dirty = true;
		localStatus = "已恢复上次未保存的本机编辑内容";
	} catch { /* 忽略不可用的浏览器存储 */ }
}

interface BufferData {
	file: string;
	source: string;
	version: string;
	previousLocal: string;
}

function clearBuffer() {
	try {
		removeLocalBuffer(localStorage, bufferKey(file));
		localStatus = "";
	} catch { /* ignore */ }
}

async function request(method: string, body?: object, suffix = ""): Promise<Reply> {
	const targetModule = module;
	const response = await fetch(
		"/api/writing/content/" + targetModule + (suffix.startsWith("?") ? "/" + suffix : suffix + "/"),
		{
			method,
			headers: { "Content-Type": "application/json" },
			cache: "no-store",
			...(body ? { body: JSON.stringify(body) } : {}),
		},
	);
	if (response.status === 401) {
		persist();
		onsessionexpired?.();
		throw new Error("登录已过期，输入已保留，请重新登录。");
	}
	const data: Reply = await response.json().catch(() => ({ source: "", version: "", items: [], error: "返回数据格式错误" }));
	if (!response.ok) {
		if (response.status === 409) conflict = true;
		throw new Error(data.error || `请求失败（HTTP ${response.status}）`);
	}
	return data;
}

async function action(fn: () => Promise<void>): Promise<boolean> {
	if (busy || (embedded && (!authenticated || !isActive))) return false;
	busy = true;
	message = "";
	try {
		await fn();
		return true;
	} catch (error) {
		message = error instanceof Error ? error.message : String(error);
		return false;
	} finally {
		busy = false;
	}
}

const mayLeave = () => !dirty || confirm("当前修改尚未保存，确定离开吗？（本机暂存仍会保留）");

async function load() {
	commitUrl = "";
	const data = await request("GET");
	if (isList || isJsonObject) {
		file = "list.json";
		source = data.source;
		version = data.version;
		items = [];
	} else {
		items = data.items || [];
		file = "";
		source = "";
		version = "";
	}
	dirty = false;
	opened = true;
	conflict = false;
	repository = null;
	previousLocal = "";
	localStatus = "";
	restore(isList ? "list.json" : undefined);
	if (!isList && !file && items.length > 0 && !dirty) await read(items[0].file);
}

async function choose(next: string) {
	if (!isContentModule(next) || next === module) return;
	if (!mayLeave()) {
		selectedModule = module;
		return;
	}
	persist();
	module = next;
	selectedModule = next;
	isList = contentModules.find((item) => item.id === module)?.isList === true;
	opened = false;
	dirty = false;
	file = "";
	source = "";
	version = "";
	items = [];
	previousLocal = "";
	conflict = false;
	album = "";
	uploaded = "";
	await load();
}

async function read(next: string) {
	if (next !== file && !mayLeave()) return;
	persist();
	const data = await request("GET", undefined, "?file=" + encodeURIComponent(next));
	file = next;
	source = data.source;
	version = data.version;
	dirty = false;
	conflict = false;
	previousLocal = "";
	localStatus = "";
}

function create() {
	if (!mayLeave()) return;
	commitUrl = "";
	persist();
	file = "";
	version = "";
	const base =
		module === "dynamic"
			? `published: ${today()}\ndraft: true\ntags: []\n`
			: `title: ""\ndate: ${today()}\ndraft: true\ntags: []\ndescription: ""\n` +
				(module === "routines" ? "status: todo\ntime: \"\"\n" : module === "places" ? "location: \"\"\nphotos: []\n" : "");
	source = `---\n${base}---\n`;
	previousLocal = "";
	conflict = false;
	repository = null;
	dirty = true;
}

async function save() {
	if (isList && previewError) throw new Error(previewError);
	persist();
	if (!isList && !file) {
		const rand = Math.random().toString(36).slice(2, 6);
		file = `${module}-${today()}-${rand}.md`;
	}
	const method = isList || isJsonObject ? "PUT" : version ? "PUT" : "POST";
	const data = await request(method, { file, source, version });
	version = data.version || version;
	dirty = false;
	conflict = false;
	repository = null;
	previousLocal = "";
	clearBuffer();
	commitUrl = data.commit?.url || "";
	if (isList) {
		try {
			const fresh = await request("GET");
			version = fresh.version;
			source = fresh.source;
			friendsEditorKey += 1;
		} catch { /* 保留已保存状态 */ }
	} else {
		const list = await request("GET");
		items = list.items || [];
	}
	message = data.commit
		? "已提交到远程平台仓库，平台将自动构建更新前台。"
		: "已保存到服务器本地文件，前台将在自动构建后更新（草稿不会公开显示）。";
}

async function saveRecordWithDraft(draftValue: boolean) {
	patchRecord({ draft: draftValue });
	await action(save);
}

async function removeRecord() {
	if (!version || !confirm("确认删除「" + (titleOf(recordData) === "未命名记录" ? file : titleOf(recordData)) + "」？删除后不可恢复。")) return;
	await request("DELETE", { file, version });
	dirty = false;
	clearBuffer();
	await load();
	message = "已删除该记录，前台将在自动重建后更新。";
}

async function compare() {
	repository = await request("GET", undefined, isList ? "" : "?file=" + encodeURIComponent(file));
}
function useRepository() {
	if (!repository) return;
	previousLocal = source;
	source = repository.source;
	version = repository.version;
	conflict = false;
	message = "已载入服务器/仓库版本作为基础，原本机内容保留在下方供核对。";
	dirty = true;
	persist();
}

function patchRecord(fields: Record<string, unknown>) {
	try {
		source = updateRecordFields(source || "---\ntitle: \"\"\n---\n", fields);
		dirty = true;
	} catch (error) {
		message = error instanceof Error ? error.message : String(error);
	}
}
function patchBody(nextBody: string) {
	try {
		source = replaceRecordBody(source || "---\ndraft: true\n---\n", nextBody);
		dirty = true;
	} catch (error) {
		message = error instanceof Error ? error.message : String(error);
	}
}
function commitRows(next: Record<string, unknown>[]) {
	source = `${JSON.stringify(next, null, 2)}\n`;
	dirty = true;
}
function updateRow(index: number, fields: Record<string, unknown>) {
	commitRows(listRows.map((row, i) => (i === index ? { ...row, ...fields } : row)));
}
function removeRow(index: number, name: string) {
	if (!confirm(`确认删除「${name || `第 ${index + 1} 项`}」？点击保存后生效。`)) return;
	commitRows(listRows.filter((_, i) => i !== index));
}
function moveRow(index: number, delta: number) {
	const target = index + delta;
	if (target < 0 || target >= listRows.length) return;
	const next = listRows.map((row) => ({ ...row }));
	[next[index], next[target]] = [next[target], next[index]];
	commitRows(next);
}
function addFlatRow() {
	const templates: Record<string, Record<string, unknown>> = {
		gallery: { id: `album-${Date.now().toString(36)}`, name: "", description: "", location: "", date: today(), tags: [] },
		sponsors: { name: "", amount: "¥", date: today(), message: "" },
		feeds: { name: "", url: "", avatar: "", enabled: true },
	};
	commitRows([...listRows, { ...(templates[module] || { name: "" }) }]);
}

type NavLink = { name: string; url: string; description: string; icon?: string; enabled: boolean };
const navLinks = (row: Record<string, unknown>): Record<string, unknown>[] =>
	Array.isArray(row.items) ? (row.items as Record<string, unknown>[]) : [];
function addNavCategory() {
	commitRows([...listRows, { category: "新分类", description: "", items: [] }]);
}
function addNavLink(index: number) {
	const link: NavLink = { name: "", url: "", description: "", icon: "", enabled: true };
	updateRow(index, { items: [...navLinks(listRows[index]), link] });
}
function updateNavLink(catIndex: number, linkIndex: number, fields: Partial<NavLink>) {
	const items = navLinks(listRows[catIndex]).map((item, i) => (i === linkIndex ? { ...item, ...fields } : item));
	updateRow(catIndex, { items });
}
function removeNavLink(catIndex: number, linkIndex: number) {
	updateRow(catIndex, { items: navLinks(listRows[catIndex]).filter((_, i) => i !== linkIndex) });
}

function wrapMarkdown(before: string, after: string, placeholder: string) {
	const start = bodyTextarea?.selectionStart ?? bodyText.length;
	const end = bodyTextarea?.selectionEnd ?? bodyText.length;
	const selected = bodyText.slice(start, end) || placeholder;
	const next = bodyText.slice(0, start) + before + selected + after + bodyText.slice(end);
	patchBody(next);
	requestAnimationFrame(() => {
		if (bodyTextarea) {
			bodyTextarea.focus();
			const pos = start + before.length + selected.length;
			bodyTextarea.setSelectionRange(pos, pos);
		}
	});
}

async function readDataUrl(image: File): Promise<string> {
	if (image.size > 3 * 1024 * 1024) throw new Error("图片不能超过 3 MiB");
	return new Promise<string>((resolve, reject) => {
		const reader = new FileReader();
		reader.onload = () => resolve(String(reader.result));
		reader.onerror = () => reject(new Error("图片读取失败"));
		reader.readAsDataURL(image);
	});
}

async function upload(event: Event) {
	const input = event.target as HTMLInputElement;
	const image = input.files?.[0];
	if (!image) return;
	try {
		const dataUrl = await readDataUrl(image);
		uploaded = (await request("POST", { dataUrl, album }, "/images")).image || "";
		message = "图片已上传成功。";
	} finally {
		input.value = "";
	}
}

async function uploadIntoField(field: string, event: Event) {
	const input = event.target as HTMLInputElement;
	const image = input.files?.[0];
	if (!image) return;
	try {
		const dataUrl = await readDataUrl(image);
		const path = (await request("POST", { dataUrl, album }, "/images")).image || "";
		if (field === "body") patchBody(`${bodyText}\n\n![图片](${path})\n`);
		else if (field === "photos") patchRecord({ photos: [...asList(recordData.photos), path] });
		else patchRecord({ [field]: path });
		message = "图片已上传并填入表单。";
	} catch (error) {
		message = error instanceof Error ? error.message : String(error);
	} finally {
		input.value = "";
	}
}

async function saveFriends(rows: Record<string, unknown>[]) {
	if (busy || (embedded && (!authenticated || !isActive))) return false;
	const originalSource = source;
	const attemptedSource = JSON.stringify(rows, null, 2) + "\n";
	source = attemptedSource;
	dirty = true;
	const saved = await action(save);
	if (!saved) {
		source = originalSource;
		previousLocal = attemptedSource;
		persist();
	}
	return saved;
}
async function uploadFriendAvatar(image: File): Promise<string> {
	let result = "";
	const ok = await action(async () => {
		const dataUrl = await readDataUrl(image);
		result = (await request("POST", { dataUrl }, "/images")).image || "";
		if (!result) throw new Error("图片上传接口未返回地址");
	});
	if (!ok) throw new Error(message || "图片上传失败");
	return result;
}

onMount(() => {
	mounted = true;
	const flush = () => persist();
	window.addEventListener("beforeunload", flush);
	return () => {
		persist();
		window.removeEventListener("beforeunload", flush);
	};
});
</script>

<section class="cm-root">
  <div class="cm-head">
    <div>
      <h2>{moduleLabel}</h2>
      <p>{moduleHint[module] || ""}</p>
    </div>
    <div class="cm-head-actions">
      <button type="button" class="cm-btn" disabled={busy || !authenticated} onclick={() => action(load)}>{busy ? "处理中…" : "刷新"}</button>
      {#if module !== "friends" && !isList && !isJsonObject}
        <button type="button" class="cm-btn primary" disabled={busy} onclick={create}>＋ 新建记录</button>
      {/if}
      {#if (isList || isJsonObject) && module !== "friends"}
        <button type="button" class="cm-btn primary" disabled={busy || !opened} onclick={() => action(save)}>{busy ? "保存中…" : "保存全部更改"}</button>
      {/if}
    </div>
  </div>

  {#if moduleTransition}<p class="cm-note">正在切换至{requestedLabel}…</p>{/if}
  {#if message}<p class="cm-msg" class:cm-error={conflict || previewError} role="status">{message}</p>{/if}
  {#if commitUrl}<p class="cm-note"><a href={commitUrl} target="_blank" rel="noopener noreferrer">查看本次提交记录 ↗</a></p>{/if}

  {#if !authenticated}
    <div class="cm-card cm-empty">请先登录后台后再编辑内容。</div>
  {:else if module === "friends"}
    <div class="cm-tabs" role="group" aria-label="友链管理切换">
      <button type="button" aria-pressed={friendsTab === "list"} onclick={() => friendsTab = "list"}>友链列表（{listRows.length}）</button>
      <button type="button" aria-pressed={friendsTab === "apply"} onclick={() => friendsTab = "apply"}>友链申请审核</button>
    </div>
    {#if friendsTab === "apply"}
      <FriendApplications active={friendsTab === "apply"} onapproved={() => action(load)} />
    {:else}
      {#if previewError}
        <div class="cm-card cm-error">友链数据无法读取：{previewError}，点击右上角“刷新”重试。</div>
      {:else if opened}
        {#key friendsEditorKey}
          <FriendsEditor rows={listRows} {busy} onsave={saveFriends} onupload={uploadFriendAvatar} ondirty={() => dirty = true} />
        {/key}
      {:else}
        <div class="cm-card cm-empty">正在读取友链列表…</div>
      {/if}
    {/if}
    {#if conflict}
      <div class="cm-card cm-conflict"><p>保存内容已被其他修改更新，当前输入已保留。可读取最新版本比较合并。</p><button type="button" class="cm-btn" onclick={() => action(compare)}>读取最新版本</button></div>
    {/if}
    {#if repository}
      <div class="cm-card cm-conflict"><p>服务器/仓库上的最新版本：</p><pre>{repository.source}</pre><button type="button" class="cm-btn" onclick={useRepository}>以此版本为基础继续编辑</button></div>
    {/if}
  {:else if !opened}
    <div class="cm-card cm-empty">{busy ? "正在读取内容…" : "尚未加载内容"}</div>
  {:else if isJsonObject}
    <div class="cm-card cm-stack">
      <p class="cm-note">该模块以 JSON 对象保存，保存前会由后台校验字段；格式错误时不会提交。下方内容会实时校验。</p>
      {#if previewError}<p class="cm-msg cm-error" role="status">{previewError}</p>{/if}
      <label class="cm-field">JSON 内容
        <textarea class="cm-input cm-json-editor" spellcheck="false" rows="22" value={source} oninput={e => { source = e.currentTarget.value; dirty = true; }}></textarea>
      </label>
    </div>
  {:else if isList}
    <!-- 列表类模块：全部使用可视化表单卡片，不再显示原始 JSON -->
    {#if module === "navigation"}
      <div class="cm-stack">
        {#each listRows as cat, catIndex}
          <div class="cm-card cm-nav-cat">
            <div class="cm-card-title-row">
              <h3>分类 {catIndex + 1}：{asText(cat.category) || "未命名"}</h3>
              <div class="cm-row-actions">
                <button type="button" class="cm-mini" disabled={catIndex === 0} onclick={() => moveRow(catIndex, -1)}>上移</button>
                <button type="button" class="cm-mini" disabled={catIndex === listRows.length - 1} onclick={() => moveRow(catIndex, 1)}>下移</button>
                <button type="button" class="cm-mini danger" onclick={() => removeRow(catIndex, asText(cat.category))}>删除分类</button>
              </div>
            </div>
            <div class="cm-grid-2">
              <label class="cm-field">分类名称<input class="cm-input" value={asText(cat.category)} oninput={e => updateRow(catIndex, { category: e.currentTarget.value })} /></label>
              <label class="cm-field">分类说明<input class="cm-input" value={asText(cat.description)} oninput={e => updateRow(catIndex, { description: e.currentTarget.value })} placeholder="可选，一句话介绍该分类" /></label>
            </div>
            <div class="cm-nav-items">
              {#each navLinks(cat) as link, linkIndex}
                <div class="cm-nav-link">
                  <div class="cm-nav-link-top"><strong>工具 {linkIndex + 1}</strong><button type="button" class="cm-mini danger" onclick={() => removeNavLink(catIndex, linkIndex)}>删除</button></div>
                  <div class="cm-grid-3">
                    <label class="cm-field">网站名称 *<input class="cm-input" value={asText(link.name)} oninput={e => updateNavLink(catIndex, linkIndex, { name: e.currentTarget.value })} placeholder="例如：中科大测速" /></label>
                    <label class="cm-field">网站链接 *<input class="cm-input" value={asText(link.url)} oninput={e => updateNavLink(catIndex, linkIndex, { url: e.currentTarget.value })} placeholder="https://…" /></label>
                    <label class="cm-field">图标链接<input class="cm-input" value={asText(link.icon)} oninput={e => updateNavLink(catIndex, linkIndex, { icon: e.currentTarget.value })} placeholder="https://…/favicon.ico（可留空）" /></label>
                  </div>
                  <div class="cm-link-bottom">
                    <label class="cm-field flex-1">一句话描述 *<input class="cm-input" value={asText(link.description)} oninput={e => updateNavLink(catIndex, linkIndex, { description: e.currentTarget.value })} /></label>
                    <label class="cm-check"><input type="checkbox" checked={link.enabled !== false} onchange={e => updateNavLink(catIndex, linkIndex, { enabled: e.currentTarget.checked })} /> 启用</label>
                  </div>
                </div>
              {/each}
            </div>
            <button type="button" class="cm-btn" onclick={() => addNavLink(catIndex)}>＋ 添加工具链接</button>
          </div>
        {/each}
        {#if listRows.length === 0}<div class="cm-card cm-empty">暂无导航分类，点击下方按钮新增第一个分类。</div>{/if}
        <div><button type="button" class="cm-btn" onclick={addNavCategory}>＋ 新增分类</button></div>
      </div>
    {:else}
      <div class="cm-stack">
        {#each listRows as row, index}
          <div class="cm-card">
            <div class="cm-card-title-row">
              <h3>{module === "gallery" ? "相册" : module === "sponsors" ? "赞助记录" : "订阅源"} {index + 1}：{asText(row.name) || asText(row.id) || "未命名"}</h3>
              <div class="cm-row-actions">
                <button type="button" class="cm-mini" disabled={index === 0} onclick={() => moveRow(index, -1)}>上移</button>
                <button type="button" class="cm-mini" disabled={index === listRows.length - 1} onclick={() => moveRow(index, 1)}>下移</button>
                <button type="button" class="cm-mini danger" onclick={() => removeRow(index, asText(row.name || row.id))}>删除</button>
              </div>
            </div>
            {#if module === "gallery"}
              <div class="cm-grid-3">
                <label class="cm-field">相册 ID（英文唯一目录名）<input class="cm-input" value={asText(row.id)} oninput={e => updateRow(index, { id: e.currentTarget.value })} placeholder="travel-2026" /></label>
                <label class="cm-field">相册名称 *<input class="cm-input" value={asText(row.name)} oninput={e => updateRow(index, { name: e.currentTarget.value })} /></label>
                <label class="cm-field">拍摄日期<input class="cm-input" type="date" value={recordDateInput(row.date)} oninput={e => updateRow(index, { date: e.currentTarget.value })} /></label>
                <label class="cm-field">地点<input class="cm-input" value={asText(row.location)} oninput={e => updateRow(index, { location: e.currentTarget.value })} /></label>
                <label class="cm-field">标签（逗号分隔）<input class="cm-input" value={asList(row.tags).join(", ")} onchange={e => updateRow(index, { tags: e.currentTarget.value.split(/[,，]/).map(v => v.trim()).filter(Boolean) })} /></label>
                <label class="cm-field">封面图路径（可选）<input class="cm-input" value={asText(row.cover)} oninput={e => updateRow(index, { cover: e.currentTarget.value })} placeholder="留空自动取第一张图" /></label>
              </div>
              <label class="cm-field">相册简介<textarea class="cm-input" rows="2" value={asText(row.description)} oninput={e => updateRow(index, { description: e.currentTarget.value })}></textarea></label>
              <div class="cm-upload-line">
                <label>上传图片到此相册（需先保存相册信息）<input type="file" accept="image/*" onchange={e => { album = asText(row.id); void action(() => upload(e)); }} /></label>
                {#if uploaded}<span class="cm-note">最近上传：{uploaded}</span>{/if}
              </div>
            {:else if module === "sponsors"}
              <div class="cm-grid-3">
                <label class="cm-field">昵称 *<input class="cm-input" value={asText(row.name)} oninput={e => updateRow(index, { name: e.currentTarget.value })} /></label>
                <label class="cm-field">金额（文本，如 ¥20）<input class="cm-input" value={asText(row.amount)} oninput={e => updateRow(index, { amount: e.currentTarget.value })} /></label>
                <label class="cm-field">日期<input class="cm-input" type="date" value={recordDateInput(row.date)} oninput={e => updateRow(index, { date: e.currentTarget.value })} /></label>
              </div>
              <label class="cm-field">留言<input class="cm-input" value={asText(row.message || row.desc)} oninput={e => updateRow(index, { message: e.currentTarget.value })} /></label>
            {:else if module === "feeds"}
              <div class="cm-grid-3">
                <label class="cm-field">站点名称 *<input class="cm-input" value={asText(row.name)} oninput={e => updateRow(index, { name: e.currentTarget.value })} /></label>
                <label class="cm-field">博客 / 订阅链接 *<input class="cm-input" value={asText(row.url)} oninput={e => updateRow(index, { url: e.currentTarget.value })} placeholder="https://example.com" /></label>
                <label class="cm-field">头像 URL<input class="cm-input" value={asText(row.avatar)} oninput={e => updateRow(index, { avatar: e.currentTarget.value })} /></label>
              </div>
              <label class="cm-check"><input type="checkbox" checked={row.enabled !== false} onchange={e => updateRow(index, { enabled: e.currentTarget.checked })} /> 启用该订阅</label>
            {/if}
          </div>
        {/each}
        {#if listRows.length === 0}<div class="cm-card cm-empty">当前列表为空，点击下方“添加”创建第一条。</div>{/if}
        <div class="cm-bottom-bar">
          <button type="button" class="cm-btn" onclick={addFlatRow}>＋ 添加一项</button>
          <button type="button" class="cm-btn primary" disabled={busy} onclick={() => action(save)}>{busy ? "保存中…" : "保存全部更改"}</button>
        </div>
      </div>
    {/if}
    {#if conflict}
      <div class="cm-card cm-conflict"><p>列表已被修改（版本冲突），当前表单内容已保留。</p><button type="button" class="cm-btn" onclick={() => action(compare)}>读取最新版本比较</button></div>
    {/if}
    {#if repository}
      <div class="cm-card cm-conflict"><pre>{repository.source}</pre><button type="button" class="cm-btn" onclick={useRepository}>以最新版本覆盖当前编辑</button></div>
    {/if}
  {:else}
    <!-- Markdown 记录模块：左列表 + 右直观表单与编辑器，与新建文章一致 -->
    <div class="cm-record-layout">
      <aside class="cm-card cm-record-nav">
        <button type="button" class="cm-btn primary full" onclick={create}>＋ 新建</button>
        <div class="cm-record-items">
          {#each items as item}
            <button type="button" class="cm-record-item" class:active={file === item.file} disabled={busy} onclick={() => action(() => read(item.file))}>
              <span>{item.file}</span>
            </button>
          {:else}
            <p class="cm-empty small">暂无记录，点击上方“新建”。</p>
          {/each}
        </div>
      </aside>

      <div class="cm-card cm-record-editor">
        <div class="cm-card-title-row">
          <h3>{file ? titleOf(recordData) : "新建记录"}</h3>
          <span class="cm-note">{dirty ? "有未保存修改" : version ? "已同步最新版本" : "未保存的新记录"}</span>
        </div>

        <div class="cm-form-section">
          <div class="cm-grid-2">
            {#if module !== "dynamic"}
              <label class="cm-field">标题 *<input class="cm-input" value={asText(recordData.title)} oninput={e => patchRecord({ title: e.currentTarget.value })} placeholder="记录标题" /></label>
            {/if}
            <label class="cm-field">日期 *<input class="cm-input" type="date" value={recordDateInput(recordData[module === "dynamic" ? "published" : "date"])} oninput={e => patchRecord({ [module === "dynamic" ? "published" : "date"]: e.currentTarget.value || undefined })} /></label>
            {#if module === "routines"}
              <label class="cm-field">完成状态<select class="cm-input" value={asText(recordData.status) || "todo"} onchange={e => patchRecord({ status: e.currentTarget.value })}><option value="todo">待办</option><option value="active">进行中</option><option value="done">已完成</option></select></label>
            {/if}
            <label class="cm-field">标签（逗号分隔）<input class="cm-input" value={asList(recordData.tags).join(", ")} onchange={e => patchRecord({ tags: e.currentTarget.value.split(/[,，]/).map(v => v.trim()).filter(Boolean) })} placeholder="生活, 随记" /></label>
          </div>

          {#if module === "places"}
            <div class="cm-grid-3">
              <label class="cm-field">地点名称<input class="cm-input" value={asText(recordData.location || recordData.name)} oninput={e => patchRecord({ location: e.currentTarget.value })} /></label>
              <label class="cm-field">纬度（-90～90）<input class="cm-input" type="number" step="any" value={asText(recordData.lat)} onchange={e => patchRecord({ lat: e.currentTarget.value ? Number(e.currentTarget.value) : undefined })} /></label>
              <label class="cm-field">经度（-180～180）<input class="cm-input" type="number" step="any" value={asText(recordData.lng)} onchange={e => patchRecord({ lng: e.currentTarget.value ? Number(e.currentTarget.value) : undefined })} /></label>
            </div>
          {/if}

          <label class="cm-field">简介 / 摘要<textarea class="cm-input" rows="2" value={asText(recordData.description)} oninput={e => patchRecord({ description: e.currentTarget.value })} placeholder="一句话概括这条记录（可选）"></textarea></label>

          <div class="cm-grid-2">
            <label class="cm-field">封面图 URL<input class="cm-input" value={asText(recordData.cover)} oninput={e => patchRecord({ cover: e.currentTarget.value })} placeholder="可留空或点击上传" /></label>
            <label class="cm-field">文件名（英文/中文路径，留空自动生成）<input class="cm-input" value={file} oninput={e => { file = e.currentTarget.value; dirty = true; }} disabled={Boolean(version)} placeholder="my-note.md" /></label>
          </div>

          <div class="cm-upload-line">
            <label>上传封面<input type="file" accept="image/*" onchange={e => void uploadIntoField("cover", e)} /></label>
            <label>上传并添加照片到照片列表<input type="file" accept="image/*" onchange={e => void uploadIntoField("photos", e)} /></label>
          </div>
          {#if asList(recordData.photos).length > 0}
            <div class="cm-photos">
              {#each asList(recordData.photos) as photo, pIndex}
                <span class="cm-photo-chip">{photo}<button type="button" onclick={() => patchRecord({ photos: asList(recordData.photos).filter((_, i) => i !== pIndex) })}>×</button></span>
              {/each}
            </div>
          {/if}
          <label class="cm-check"><input type="checkbox" checked={recordData.draft === true} onchange={e => patchRecord({ draft: e.currentTarget.checked })} /> 保存为草稿（草稿不会在前台公开显示）</label>
        </div>

        <div class="cm-body-section">
          <div class="cm-editor-head">
            <strong>{labels[module] || "正文"}</strong>
            <div class="cm-toolbar">
              <button type="button" onclick={() => wrapMarkdown("**", "**", "加粗文字")}><b>B</b></button>
              <button type="button" onclick={() => wrapMarkdown("*", "*", "斜体文字")}><i>I</i></button>
              <button type="button" onclick={() => wrapMarkdown("[", "](https://)", "链接文字")}>链接</button>
              <button type="button" onclick={() => wrapMarkdown("\n&gt; ", "\n", "引用内容")}>引用</button>
              <button type="button" onclick={() => wrapMarkdown("`", "`", "code")}>代码</button>
              <button type="button" onclick={() => wrapMarkdown("\n- ", "\n", "列表项")}>列表</button>
              <label class="cm-upload-btn">传图<input type="file" accept="image/*" onchange={e => void uploadIntoField("body", e)} /></label>
            </div>
          </div>
          <div class="cm-md-grid">
            <textarea bind:this={bodyTextarea} class="cm-md-input" placeholder="在这里输入 Markdown 正文…" value={bodyText} oninput={e => patchBody(e.currentTarget.value)} spellcheck="false"></textarea>
            <div class="cm-md-preview custom-md prose">
              {#if bodyText.trim()}{@html previewHtml}{:else}<p class="cm-note">右侧实时预览正文效果。</p>{/if}
            </div>
          </div>
          {#if previewError}<p class="cm-error small">{previewError}</p>{/if}
        </div>

        <div class="cm-bottom-bar">
          <button type="button" class="cm-btn primary" disabled={busy} onclick={() => action(() => saveRecordWithDraft(recordData.draft === true))}>{busy ? "保存中…" : "保存"}</button>
          {#if recordData.draft === true}
            <button type="button" class="cm-btn" disabled={busy} onclick={() => void saveRecordWithDraft(false)}>立即发布</button>
          {:else}
            <button type="button" class="cm-btn" disabled={busy} onclick={() => void saveRecordWithDraft(true)}>撤下为草稿</button>
          {/if}
          {#if version}<button type="button" class="cm-btn danger" disabled={busy} onclick={() => action(removeRecord)}>删除记录</button>{/if}
          {#if conflict}<button type="button" class="cm-btn" onclick={() => action(compare)}>版本冲突：读取最新版</button>{/if}
        </div>
        {#if repository}
          <div class="cm-conflict-inline"><pre>{repository.source}</pre><button type="button" class="cm-btn" onclick={useRepository}>以服务器最新版本继续编辑</button></div>
        {/if}
        {#if previousLocal}<pre class="cm-prev-local">{previousLocal}</pre>{/if}
      </div>
    </div>
  {/if}
  {#if localStatus}<p class="cm-note local-status" role="status">{localStatus}</p>{/if}
</section>

<style>
  .cm-root { color: var(--a-text, var(--deep-text, inherit)); margin-top: 1rem; min-width: 0; }
  .cm-head { display: flex; justify-content: space-between; align-items: flex-start; flex-wrap: wrap; gap: .8rem; margin-bottom: 1rem; }
  .cm-head h2 { margin: 0 0 .3rem; font-size: 1.15rem; }
  .cm-head p { margin: 0; font-size: .82rem; color: var(--a-muted, var(--content-meta, #888)); }
  .cm-head-actions, .cm-row-actions, .cm-bottom-bar { display: flex; flex-wrap: wrap; align-items: center; gap: .5rem; }
  .cm-card { border: 1px solid var(--a-border, #2b3038); border-radius: .85rem; background: var(--a-panel, var(--card-bg, #191c22)); padding: 1.15rem; min-width: 0; margin-bottom: .9rem; }
  .cm-card h3 { margin: 0; font-size: .95rem; }
  .cm-card-title-row { display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: .5rem; margin-bottom: .9rem; }
  .cm-empty { text-align: center; color: var(--a-muted, #999); padding: 2rem 1rem; font-size: .88rem; }
  .cm-empty.small { padding: .8rem .4rem; font-size: .8rem; }
  .cm-stack { display: flex; flex-direction: column; gap: .3rem; }
  .cm-grid-2, .cm-grid-3 { display: grid; gap: .8rem; margin-bottom: .8rem; }
  .cm-grid-2 { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .cm-grid-3 { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .cm-field { display: flex; flex-direction: column; gap: .35rem; font-size: .8rem; color: var(--a-muted, #9aa4b2); min-width: 0; }
  .cm-input { width: 100%; box-sizing: border-box; border: 1px solid var(--a-border, #2b3038); border-radius: .55rem; background: var(--a-input, #14171c); color: var(--a-text, #eceff4); padding: .58rem .75rem; font: inherit; font-size: .86rem; }
  .cm-input:focus { outline: none; border-color: var(--a-accent, #88bbee); }
  textarea.cm-input { resize: vertical; line-height: 1.6; }
  .cm-btn { display: inline-flex; align-items: center; justify-content: center; gap: .3rem; border: 1px solid var(--a-border, #2b3038); border-radius: .55rem; background: var(--a-panel, #191c22); color: var(--a-text, #eceff4); padding: .52rem .95rem; font-size: .82rem; cursor: pointer; }
  .cm-btn:hover:not(:disabled) { border-color: var(--a-accent, #88bbee); }
  .cm-btn.primary { background: var(--a-accent, #88bbee); color: #101216; border-color: transparent; font-weight: 600; }
  .cm-btn.danger, .cm-mini.danger { color: #e08080; }
  .cm-btn:disabled, .cm-mini:disabled { opacity: .5; cursor: not-allowed; }
  .cm-btn.full { width: 100%; }
  .cm-mini { border: 1px solid var(--a-border, #2b3038); background: transparent; color: var(--a-muted, #9aa4b2); border-radius: .4rem; padding: .25rem .55rem; font-size: .75rem; cursor: pointer; }
  .cm-check { display: inline-flex; align-items: center; gap: .45rem; font-size: .82rem; color: var(--a-text, #eceff4); margin-bottom: .6rem; }
  .cm-note { font-size: .78rem; color: var(--a-muted, #9aa4b2); margin: .2rem 0; }
  .cm-msg { padding: .7rem .95rem; border-radius: .6rem; background: var(--a-selected, #263d5b); color: var(--a-text, #eceff4); font-size: .84rem; }
  .cm-error { color: #f08b8b !important; font-size: .82rem; }
  .cm-error:not(.small) { background: rgba(240,139,139,.1); }
  .cm-tabs { display: flex; gap: .5rem; margin-bottom: 1rem; }
  .cm-tabs button { border: 1px solid var(--a-border, #2b3038); background: var(--a-panel, #191c22); color: var(--a-muted, #9aa4b2); border-radius: .55rem; padding: .5rem 1rem; font-size: .83rem; cursor: pointer; }
  .cm-tabs button[aria-pressed="true"] { background: var(--a-selected, #263d5b); color: var(--a-text, #eceff4); border-color: var(--a-accent, #88bbee); }
  .cm-nav-cat { display: flex; flex-direction: column; gap: .4rem; }
  .cm-nav-items { display: flex; flex-direction: column; gap: .7rem; margin: .4rem 0 .8rem; }
  .cm-nav-link { border: 1px solid var(--a-border, #2b3038); border-radius: .65rem; padding: .8rem; background: var(--a-bg, #101216); }
  .cm-nav-link-top { display: flex; justify-content: space-between; align-items: center; margin-bottom: .6rem; font-size: .82rem; }
  .cm-link-bottom { display: flex; align-items: flex-end; gap: 1rem; flex-wrap: wrap; }
  .flex-1 { flex: 1; min-width: 200px; }
  .cm-upload-line { display: flex; flex-wrap: wrap; gap: 1rem; align-items: center; font-size: .78rem; color: var(--a-muted, #9aa4b2); margin: .4rem 0 .8rem; }
  .cm-upload-line input[type="file"] { display: block; margin-top: .35rem; font-size: .78rem; color: var(--a-muted, #9aa4b2); }
  .cm-photos { display: flex; flex-wrap: wrap; gap: .4rem; margin-bottom: .8rem; }
  .cm-photo-chip { display: inline-flex; align-items: center; gap: .3rem; padding: .2rem .55rem; border-radius: 99px; background: var(--a-input, #14171c); border: 1px solid var(--a-border, #2b3038); font-size: .74rem; }
  .cm-photo-chip button { border: 0; background: transparent; color: inherit; cursor: pointer; font-size: .95rem; }
  .cm-record-layout { display: grid; grid-template-columns: 14rem minmax(0, 1fr); gap: 1rem; align-items: start; }
  .cm-record-items { display: flex; flex-direction: column; gap: .3rem; margin-top: .7rem; max-height: 60vh; overflow-y: auto; }
  .cm-record-item { text-align: left; border: 1px solid transparent; background: transparent; color: var(--a-muted, #9aa4b2); border-radius: .45rem; padding: .5rem .6rem; font-size: .78rem; word-break: break-all; cursor: pointer; }
  .cm-record-item:hover, .cm-record-item.active { background: var(--a-input, #14171c); color: var(--a-text, #eceff4); }
  .cm-record-item.active { border-color: var(--a-accent, #88bbee); }
  .cm-form-section { border-bottom: 1px solid var(--a-border, #2b3038); padding-bottom: .8rem; margin-bottom: 1rem; }
  .cm-editor-head { display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: .6rem; margin-bottom: .6rem; font-size: .85rem; }
  .cm-toolbar { display: flex; flex-wrap: wrap; gap: .3rem; }
  .cm-toolbar button, .cm-upload-btn { border: 1px solid var(--a-border, #2b3038); background: var(--a-input, #14171c); color: var(--a-text, #eceff4); border-radius: .4rem; padding: .25rem .55rem; font-size: .75rem; cursor: pointer; }
  .cm-upload-btn input { display: none; }
  .cm-md-grid { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: .8rem; }
  .cm-md-input { min-height: 20rem; width: 100%; box-sizing: border-box; border: 1px solid var(--a-border, #2b3038); border-radius: .6rem; background: var(--a-input, #14171c); color: var(--a-text, #eceff4); padding: .85rem; font-family: ui-monospace, SFMono-Regular, Consolas, monospace; font-size: .85rem; line-height: 1.65; resize: vertical; }
  .cm-md-preview { min-height: 20rem; max-height: 38rem; overflow-y: auto; border: 1px solid var(--a-border, #2b3038); border-radius: .6rem; background: var(--a-bg, #101216); padding: .85rem 1rem; font-size: .88rem; line-height: 1.7; overflow-wrap: anywhere; }
  .cm-conflict pre, .cm-conflict-inline pre, .cm-prev-local { max-height: 16rem; overflow: auto; white-space: pre-wrap; font-size: .75rem; background: var(--a-input, #14171c); padding: .7rem; border-radius: .5rem; }
  .cm-bottom-bar { margin-top: .9rem; }
  .local-status { margin-top: .6rem; }
  @media (max-width: 1100px) { .cm-md-grid { grid-template-columns: 1fr; } .cm-md-preview { min-height: 8rem; } .cm-grid-3 { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
  @media (max-width: 760px) { .cm-record-layout { grid-template-columns: 1fr; } .cm-grid-2, .cm-grid-3 { grid-template-columns: 1fr; } .cm-record-items { max-height: 14rem; } }
</style>
