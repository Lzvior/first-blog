import { createHash, randomUUID } from 'node:crypto';
import { mkdir, readFile, rename, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { friendUrlKey, friendWebUrl, isFriendImageUrl, normalizeFriendDraft } from '../../src/utils/friend-data.mjs';
import { loginClient } from './login-limiter.mjs';

const MAX_BODY_BYTES = 32 * 1024;
const MAX_RATE_BUCKETS = 5000;
const RATE_WINDOW_MS = 24 * 60 * 60 * 1000;
const RATE_MAX = 3;
const EMAIL_PATTERN = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

function fail(message, status = 400) {
  throw Object.assign(new Error(message), { status });
}

function queueFile(env) {
  const root = String(env.WRITING_SERVER_ROOT || env.CONTENT_ROOT || '').trim()
    || path.join(os.tmpdir(), 'blog-admin-data');
  return path.join(path.resolve(root), 'friend-applications.json');
}

function cleanText(value, max) {
  return String(value ?? '').replace(/[\r\n]+/g, ' ').trim().slice(0, max);
}

function clipMultiline(value, max) {
  return String(value ?? '').trim().slice(0, max);
}

async function readQueue(env) {
  try {
    const parsed = JSON.parse(await readFile(queueFile(env), 'utf8'));
    return Array.isArray(parsed) ? parsed : [];
  } catch (error) {
    if (error?.code === 'ENOENT') return [];
    throw error;
  }
}

const queueLocks = new Map();
async function withQueueLock(env, action) {
  const key = queueFile(env);
  const previous = queueLocks.get(key) || Promise.resolve();
  let release;
  const current = new Promise(resolve => { release = resolve; });
  queueLocks.set(key, current);
  await previous;
  try {
    return await action();
  } finally {
    release();
    if (queueLocks.get(key) === current) queueLocks.delete(key);
  }
}

async function writeQueue(env, items) {
  const file = queueFile(env);
  await mkdir(path.dirname(file), { recursive: true, mode: 0o750 });
  const tmp = `${file}.${randomUUID()}.tmp`;
  await writeFile(tmp, `${JSON.stringify(items, null, 2)}\n`, { encoding: 'utf8', mode: 0o600 });
  await rename(tmp, file);
}

const rateBuckets = new Map();
function clientIpKey(request, env, clientAddress) {
  const ip = loginClient(request, env, { clientAddress });
  return createHash('sha256').update(ip).digest('hex').slice(0, 32);
}

function checkRate(key) {
  const now = Date.now();
  for (const [bucketKey, rec] of rateBuckets) {
    if (now - rec.start >= RATE_WINDOW_MS) rateBuckets.delete(bucketKey);
  }
  const rec = rateBuckets.get(key);
  if (!rec && rateBuckets.size >= MAX_RATE_BUCKETS) {
    fail('当前提交请求较多，请稍后再试', 429);
  }
  if (rec && now - rec.start < RATE_WINDOW_MS && rec.count >= RATE_MAX) {
    fail('24 小时内提交次数过多，请稍后再试', 429);
  }
  return { key, now, start: rec && now - rec.start < RATE_WINDOW_MS ? rec.start : now, count: rec?.count || 0 };
}

async function notifyWebhook(env, app) {
  const webhook = String(env.FRIEND_APPLY_WEBHOOK || env.WECHAT_WORK_WEBHOOK || '').trim();
  if (!webhook) return;
  let parsedWebhook;
  try {
    parsedWebhook = new URL(webhook);
    if (!['https:', 'http:'].includes(parsedWebhook.protocol)) return;
  } catch {
    return;
  }
  const content = [
    '## 新的友链申请',
    `> **站点：** ${app.title}`,
    `> **描述：** ${app.desc}`,
    `> **链接：** ${app.siteurl}`,
    `> **邮箱：** ${app.email || '未填写'}`,
    `> **留言：** ${app.message || '无'}`,
  ].join('\n');
  try {
    await fetch(parsedWebhook.href, {
      method: 'POST',
      headers: { 'content-type': 'application/json; charset=utf-8' },
      body: JSON.stringify({ msgtype: 'markdown', markdown: { content } }),
      redirect: 'error',
      signal: AbortSignal.timeout(8000),
    });
  } catch (error) {
    console.warn('[blog-admin] 友链申请 webhook 通知失败:', error?.message || error);
  }
}

/** 公开申请校验与入队；不依赖 GitHub/CNB Token，申请队列只存服务器本地。 */
export async function submitFriendApplication(request, env, { readFriends, clientAddress } = {}) {
  let raw;
  try {
    raw = await request.text();
  } catch {
    fail('请求格式错误', 400);
  }
  if (Buffer.byteLength(raw, 'utf8') > MAX_BODY_BYTES) {
    fail('提交内容过大或格式无效', 413);
  }
  let body;
  try {
    body = JSON.parse(raw);
  } catch {
    fail('请求格式错误', 400);
  }
  if (!body || typeof body !== 'object' || Array.isArray(body)) {
    fail('提交内容过大或格式无效', 400);
  }
  // 蜜罐字段：机器人填充时返回假成功，不入队
  if (typeof body.website === 'string' && body.website.trim() !== '') {
    return { ok: true };
  }

  const title = cleanText(body.title, 80);
  const desc = cleanText(body.desc, 200);
  const siteurl = String(body.siteurl || body.siteUrl || '').trim().slice(0, 500);
  const imgurl = String(body.imgurl || body.imgUrl || '').trim().slice(0, 500);
  const email = cleanText(body.email, 120);
  const message = clipMultiline(body.message, 500);

  if (!title || !desc || !siteurl) fail('请填写站点名称、站点描述和站点链接', 400);
  let parsedUrl;
  try {
    parsedUrl = friendWebUrl(siteurl);
  } catch {
    fail('站点链接无效（需为可公开访问的 HTTP/HTTPS 地址）', 400);
  }
  if (imgurl && !isFriendImageUrl(imgurl)) fail('头像链接必须是有效的图片 URL', 400);
  if (email && !EMAIL_PATTERN.test(email)) fail('联系邮箱格式不正确', 400);

  const rate = checkRate(clientIpKey(request, env, clientAddress));
  return withQueueLock(env, async () => {
    const existingFriends = readFriends ? await readFriends().catch(() => []) : [];
    const key = friendUrlKey(parsedUrl.href);
    if (existingFriends.some(item => friendUrlKey(String(item?.siteurl || '')) === key)) {
      fail('该站点已在友链列表中，无需重复申请', 409);
    }
    const items = await readQueue(env);
    if (items.some(item => item?.status === 'pending' && friendUrlKey(String(item.siteurl)) === key)) {
      fail('该站点已有待审核申请，请耐心等待站长处理', 409);
    }

    const now = new Date().toISOString();
    const app = {
      id: randomUUID(),
      title,
      desc,
      siteurl: parsedUrl.href,
      imgurl: imgurl || '',
      status: 'pending',
      createdAt: now,
      updatedAt: now,
      ...(email ? { email } : {}),
      ...(message ? { message } : {}),
    };
    items.push(app);
    await writeQueue(env, items);
    rateBuckets.set(rate.key, { start: rate.start, count: rate.count + 1 });
    // 通知失败不影响申请成功，且不阻塞响应
    void notifyWebhook(env, app).catch(() => {});
    return { ok: true, id: app.id };
  });
}

export async function listFriendApplications(env) {
  const items = await readQueue(env);
  const applications = items
    .slice()
    .sort((a, b) => String(b.createdAt || '').localeCompare(String(a.createdAt || '')));
  return {
    applications,
    pendingCount: applications.filter(item => item.status === 'pending').length,
  };
}

export async function reviewFriendApplication(env, body, { store, writeFriends }) {
  const action = String(body?.action || '').trim();
  const id = String(body?.id || '').trim();
  if (!id) fail('缺少申请 id', 400);
  if (!['approve', 'reject'].includes(action)) fail('操作类型无效', 400);

  return withQueueLock(env, async () => {
    const items = await readQueue(env);
    const index = items.findIndex(item => item?.id === id);
    if (index === -1) fail('未找到该申请', 404);
    const app = items[index];
    const now = new Date().toISOString();

    if (action === 'reject') {
      const rejectReason = cleanText(body.rejectReason, 200);
      items[index] = {
        ...app,
        status: 'rejected',
        updatedAt: now,
        reviewedAt: now,
        ...(rejectReason ? { rejectReason } : {}),
      };
      await writeQueue(env, items);
      return { ok: true, application: items[index] };
    }

    const hostname = new URL(app.siteurl).hostname;
    const friend = normalizeFriendDraft({
      title: app.title,
      desc: app.desc,
      siteurl: app.siteurl,
      imgurl: app.imgurl || `https://favicon.im/${hostname}`,
      enabled: true,
      weight: 5,
      tags: [],
    });
    const appended = await writeFriends(friend);
    items[index] = { ...app, status: 'approved', updatedAt: now, reviewedAt: now };
    delete items[index].rejectReason;
    await writeQueue(env, items);
    return { ok: true, application: items[index], appended };
  });
}

export async function deleteFriendApplication(env, id) {
  if (!id) fail('缺少申请 id', 400);
  return withQueueLock(env, async () => {
    const items = await readQueue(env);
    const next = items.filter(item => item?.id !== id);
    if (next.length === items.length) fail('未找到该申请', 404);
    await writeQueue(env, next);
    return { ok: true };
  });
}
