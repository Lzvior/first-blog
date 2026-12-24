<script lang="ts">
import { onMount } from "svelte";

export let active = true;
export let onapproved: (() => void) | undefined = undefined;

type Application = {
	id: string;
	title: string;
	desc: string;
	siteurl: string;
	imgurl?: string;
	email?: string;
	message?: string;
	status: "pending" | "approved" | "rejected";
	createdAt?: string;
	rejectReason?: string;
};

let items: Application[] = [];
let pendingCount = 0;
let filter: "all" | "pending" | "approved" | "rejected" = "pending";
let loading = false;
let busyId = "";
let message = "";
let loaded = false;

$: visible = items.filter(item => filter === "all" || item.status === filter);

async function load() {
	loading = true;
	message = "";
	try {
		const response = await fetch("/api/writing/friend-applications/", { cache: "no-store" });
		const data = await response.json();
		if (!response.ok) throw new Error(data.error || "读取失败");
		items = Array.isArray(data.applications) ? data.applications : [];
		pendingCount = Number(data.pendingCount || 0);
		loaded = true;
	} catch (error) {
		message = error instanceof Error ? error.message : String(error);
	} finally {
		loading = false;
	}
}

async function review(action: "approve" | "reject", id: string) {
	if (busyId) return;
	const rejectReason = action === "reject" ? (prompt("拒绝原因（可选）：") || "") : "";
	busyId = id;
	message = "";
	try {
		const response = await fetch("/api/writing/friend-applications/", {
			method: "POST",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ action, id, rejectReason }),
		});
		const data = await response.json();
		if (!response.ok) throw new Error(data.error || "操作失败");
		await load();
		if (action === "approve") onapproved?.();
		message = action === "approve" ? "已通过申请并加入友链列表，前台将按部署方式更新。" : "已拒绝该申请。";
	} catch (error) {
		message = error instanceof Error ? error.message : String(error);
	} finally {
		busyId = "";
	}
}

async function remove(id: string) {
	if (busyId || !confirm("删除这条申请记录？")) return;
	busyId = id;
	try {
		const response = await fetch(`/api/writing/friend-applications/?id=${encodeURIComponent(id)}`, { method: "DELETE" });
		const data = await response.json();
		if (!response.ok) throw new Error(data.error || "删除失败");
		await load();
	} catch (error) {
		message = error instanceof Error ? error.message : String(error);
	} finally {
		busyId = "";
	}
}

onMount(() => { void load(); });
$: if (active && loaded === false) void load();
</script>

<section class="fa-box">
  <div class="fa-bar">
    <div class="fa-tabs" role="group" aria-label="申请状态筛选">
      <button type="button" aria-pressed={filter === "pending"} onclick={() => filter = "pending"}>待审核（{pendingCount}）</button>
      <button type="button" aria-pressed={filter === "all"} onclick={() => filter = "all"}>全部（{items.length}）</button>
      <button type="button" aria-pressed={filter === "approved"} onclick={() => filter = "approved"}>已通过</button>
      <button type="button" aria-pressed={filter === "rejected"} onclick={() => filter = "rejected"}>已拒绝</button>
    </div>
    <button type="button" class="fa-btn" disabled={loading} onclick={() => void load()}>{loading ? "刷新中…" : "刷新申请"}</button>
  </div>
  {#if message}<p class="fa-msg" role="status">{message}</p>{/if}
  {#if loading && items.length === 0}
    <p class="fa-empty">正在读取申请…</p>
  {:else if visible.length === 0}
    <p class="fa-empty">当前分类下没有申请。访客可从博客友链页右上角「申请友链」提交。</p>
  {:else}
    <div class="fa-grid">
      {#each visible as item (item.id)}
        <article class="fa-card">
          <div class="fa-card-head">
            <div class="fa-site">
              {#if item.imgurl}<img src={item.imgurl} alt="" loading="lazy" />{/if}
              <div><strong>{item.title}</strong><a href={item.siteurl} target="_blank" rel="noopener noreferrer">{item.siteurl}</a></div>
            </div>
            <span class="fa-badge" data-status={item.status}>{item.status === "pending" ? "待审核" : item.status === "approved" ? "已通过" : "已拒绝"}</span>
          </div>
          <p class="fa-desc">{item.desc}</p>
          <div class="fa-meta">
            {#if item.email}<span>邮箱：{item.email}</span>{/if}
            {#if item.createdAt}<span>提交：{item.createdAt.slice(0, 16).replace("T", " ")}</span>{/if}
          </div>
          {#if item.message}<p class="fa-note">留言：{item.message}</p>{/if}
          <div class="fa-actions">
            {#if item.status === "pending"}
              <button type="button" class="fa-btn primary" disabled={Boolean(busyId)} onclick={() => void review("approve", item.id)}>通过并加入友链</button>
              <button type="button" class="fa-btn" disabled={Boolean(busyId)} onclick={() => void review("reject", item.id)}>拒绝</button>
            {:else}
              <button type="button" class="fa-btn danger" disabled={Boolean(busyId)} onclick={() => void remove(item.id)}>删除记录</button>
            {/if}
          </div>
        </article>
      {/each}
    </div>
  {/if}
</section>

<style>
  .fa-box { margin-bottom: 1.2rem; padding: 1rem; border: 1px solid var(--a-border, #2b3038); border-radius: .8rem; background: var(--a-bg, #101216); }
  .fa-bar { display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: .6rem; }
  .fa-tabs { display: flex; flex-wrap: wrap; gap: .4rem; }
  .fa-tabs button { border: 1px solid var(--a-border, #2b3038); background: transparent; color: var(--a-muted, #9aa4b2); padding: .42rem .8rem; border-radius: .5rem; font-size: .8rem; cursor: pointer; }
  .fa-tabs button[aria-pressed="true"] { background: var(--a-selected, #263d5b); color: var(--a-text, #eceff4); border-color: var(--a-accent, #88bbee); }
  .fa-msg { font-size: .8rem; color: var(--a-accent, #88bbee); margin: .7rem 0 0; }
  .fa-empty { padding: 1.4rem .4rem; text-align: center; font-size: .85rem; color: var(--a-muted, #9aa4b2); }
  .fa-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(280px, 1fr)); gap: .8rem; margin-top: .9rem; }
  .fa-card { display: flex; flex-direction: column; gap: .55rem; padding: .9rem; border: 1px solid var(--a-border, #2b3038); border-radius: .7rem; background: var(--a-panel, #191c22); }
  .fa-card-head { display: flex; justify-content: space-between; align-items: flex-start; gap: .6rem; }
  .fa-site { display: flex; gap: .6rem; align-items: center; min-width: 0; }
  .fa-site img { width: 2.4rem; height: 2.4rem; border-radius: 50%; object-fit: cover; flex-shrink: 0; }
  .fa-site strong { display: block; font-size: .9rem; color: var(--a-text, #eceff4); }
  .fa-site a { display: block; font-size: .75rem; color: var(--a-accent, #88bbee); overflow-wrap: anywhere; margin-top: .15rem; }
  .fa-badge { font-size: .7rem; padding: .2rem .5rem; border-radius: 99px; border: 1px solid var(--a-border, #2b3038); color: var(--a-muted, #9aa4b2); white-space: nowrap; }
  .fa-badge[data-status="pending"] { color: #d9a441; border-color: #d9a44155; }
  .fa-badge[data-status="approved"] { color: #60b985; border-color: #60b98555; }
  .fa-desc { margin: 0; font-size: .82rem; color: var(--a-text, #eceff4); line-height: 1.6; }
  .fa-meta { display: flex; flex-wrap: wrap; gap: .3rem .9rem; font-size: .73rem; color: var(--a-muted, #9aa4b2); }
  .fa-note { margin: 0; font-size: .78rem; color: var(--a-muted, #9aa4b2); background: var(--a-bg, #101216); padding: .5rem .6rem; border-radius: .45rem; }
  .fa-actions { display: flex; flex-wrap: wrap; gap: .5rem; margin-top: auto; padding-top: .3rem; }
  .fa-btn { display: inline-flex; align-items: center; gap: .3rem; border: 1px solid var(--a-border, #2b3038); background: var(--a-panel, #191c22); color: var(--a-text, #eceff4); padding: .42rem .8rem; border-radius: .5rem; font-size: .8rem; cursor: pointer; }
  .fa-btn:hover:not(:disabled) { border-color: var(--a-accent, #88bbee); }
  .fa-btn.primary { background: var(--a-accent, #88bbee); color: #101216; border-color: transparent; font-weight: 600; }
  .fa-btn.danger { color: #e08080; }
  .fa-btn:disabled { opacity: .55; cursor: not-allowed; }
</style>
