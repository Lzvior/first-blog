import { createHash } from 'node:crypto';

let gitRuntimePromise = null;
async function loadGitRuntime() {
  if (!gitRuntimePromise) {
    gitRuntimePromise = Promise.all([
      import('./vendor/isomorphic-git.bundle.js'),
      import('./vendor/memory-fs-client.mjs'),
    ]).then(([gitMod, fsMod]) => ({
      git: gitMod.git,
      http: gitMod.http,
      createMemoryFsClient: fsMod.createMemoryFsClient,
    }));
  }
  return gitRuntimePromise;
}

const CNB_HOST = 'https://cnb.cool';
const CNB_API_BASE = 'https://api.cnb.cool';
const CNB_TIMEOUT_MS = 20_000;

const fail = (message, status = 400) => {
  throw Object.assign(new Error(message), { status });
};

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');

function encodePath(path) {
  return String(path || '')
    .replace(/^\/+|\/+$/g, '')
    .split('/')
    .filter(Boolean)
    .map((seg) => encodeURIComponent(seg))
    .join('/');
}

function defaultCnbFetch(url, init = {}) {
  const signal =
    typeof AbortSignal !== 'undefined' && typeof AbortSignal.timeout === 'function'
      ? AbortSignal.timeout(CNB_TIMEOUT_MS)
      : undefined;
  return fetch(url, signal ? { ...init, signal } : init);
}

async function applyChangesToTree({ git, fs, dir, headTree, changes, overwrite }) {
  const dirEntries = new Map();
  async function loadDir(d) {
    if (dirEntries.has(d)) return dirEntries.get(d);
    let entries = [];
    if (d === '') {
      entries = (await git.readTree({ fs, dir, oid: headTree })).tree ?? [];
    } else {
      const parent = d.includes('/') ? d.slice(0, d.lastIndexOf('/')) : '';
      const name = d.slice(d.lastIndexOf('/') + 1);
      const hit = (await loadDir(parent)).find((e) => e.path === name && e.type === 'tree');
      if (hit) entries = (await git.readTree({ fs, dir, oid: hit.oid })).tree ?? [];
    }
    dirEntries.set(d, entries);
    return entries;
  }

  let rootTree = headTree;
  for (const { relPath, bytes, expected } of changes) {
    const parentDir = relPath.includes('/') ? relPath.slice(0, relPath.lastIndexOf('/')) : '';
    const fileName = relPath.slice(relPath.lastIndexOf('/') + 1);
    const hit = (await loadDir(parentDir)).find((e) => e.path === fileName && e.type === 'blob');
    let currentBytes = null;
    if (hit) {
      const res = await git.readBlob({ fs, dir, oid: hit.oid });
      currentBytes = res && typeof res === 'object' && 'blob' in res ? res.blob : res;
    }
    const currentVersion = currentBytes ? sha256(currentBytes) : null;
    if (!overwrite) {
      if (expected !== null && expected !== undefined && currentVersion !== expected) {
        fail('版本冲突，请重新读取后合并', 409);
      } else if ((expected === null || expected === undefined) && currentVersion !== null && bytes !== null) {
        fail('版本冲突，请重新读取后合并', 409);
      }
    }

    let childEntry = null;
    if (bytes !== null) {
      const buf = typeof bytes === 'string' ? Buffer.from(bytes, 'utf8') : Buffer.from(bytes);
      const blobOid = await git.writeBlob({ fs, dir, blob: buf });
      childEntry = { mode: '100644', path: fileName, oid: blobOid, type: 'blob' };
    }

    let currentDir = parentDir;
    let pendingName = fileName;
    let pendingEntry = childEntry;
    while (true) {
      const baseEntries = await loadDir(currentDir);
      const nextEntries = baseEntries.filter((e) => e.path !== pendingName);
      if (pendingEntry) nextEntries.push(pendingEntry);
      nextEntries.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
      dirEntries.set(currentDir, nextEntries);
      const newTreeOid = await git.writeTree({ fs, dir, tree: nextEntries });
      if (currentDir === '') {
        rootTree = newTreeOid;
        break;
      }
      const slash = currentDir.lastIndexOf('/');
      pendingName = slash >= 0 ? currentDir.slice(slash + 1) : currentDir;
      pendingEntry = { mode: '040000', path: pendingName, oid: newTreeOid, type: 'tree' };
      currentDir = slash >= 0 ? currentDir.slice(0, slash) : '';
    }
  }
  return rootTree;
}

async function writeCommit({ git, fs, dir, branchRef, headOid, tree, commitMessage, author }) {
  const now = Math.floor(Date.now() / 1000);
  const commitOid = await git.writeCommit({
    fs,
    dir,
    commit: {
      message: commitMessage,
      tree,
      parent: [headOid],
      author: { ...author, timestamp: now, timezoneOffset: 0 },
      committer: { ...author, timestamp: now, timezoneOffset: 0 },
    },
  });
  await git.writeRef({ fs, dir, ref: branchRef, value: commitOid, force: true });
  return commitOid;
}

export function createCnbStore({
  repo,
  branch = 'main',
  token,
  username = 'cnb',
  authorName = 'Firefly Admin',
  authorEmail = 'admin@firefly.local',
  fetcher = defaultCnbFetch,
}) {
  const apiHeaders = (accept) => ({
    Authorization: `Bearer ${token}`,
    Accept: accept,
  });

  async function getContents(dirPath) {
    const encoded = encodePath(dirPath);
    const url = `${CNB_API_BASE}/${repo}/-/git/contents/${encoded}?ref=${encodeURIComponent(branch)}`;
    const res = await fetcher(url, { headers: apiHeaders('application/json') });
    if (res.status === 404) return null;
    if (!res.ok) fail(`CNB 请求失败（${res.status}）`, 502);
    return res.json();
  }

  return {
    async read(file) {
      const refWithPath = encodePath(`${branch}/${file}`);
      const url = `${CNB_API_BASE}/${repo}/-/git/raw/${refWithPath}`;
      const res = await fetcher(url, { headers: apiHeaders('text/plain') });
      if (res.status === 404) return null;
      if (res.status === 401 || res.status === 403) {
        fail('CNB Token 认证失败或无权限', 500);
      }
      if (!res.ok) fail(`CNB 请求失败（${res.status}）`, 502);
      const source = await res.text();
      return { source, version: sha256(Buffer.from(source, 'utf8')) };
    },

    // 二进制读取：文章图片预览需要按原始字节返回，不能经过 UTF-8 文本解码。
    async readBinary(file) {
      const refWithPath = encodePath(`${branch}/${file}`);
      const url = `${CNB_API_BASE}/${repo}/-/git/raw/${refWithPath}`;
      const res = await fetcher(url, { headers: apiHeaders('application/octet-stream') });
      if (res.status === 404) return null;
      if (res.status === 401 || res.status === 403) {
        fail('CNB Token 认证失败或无权限', 500);
      }
      if (!res.ok) fail(`CNB 请求失败（${res.status}）`, 502);
      return Buffer.from(await res.arrayBuffer());
    },

    async list(prefix) {
      const results = [];
      async function walk(dir) {
        const root = await getContents(dir);
        if (!root) return;
        const entries = root.entries ?? [];
        const subDirs = [];
        for (const entry of entries) {
          if (entry.type === 'tree') subDirs.push(walk(entry.path));
          else if (entry.type === 'blob' && /\.mdx?$/i.test(entry.name)) {
            results.push(entry.path);
          }
        }
        await Promise.all(subDirs);
      }
      await walk(prefix);
      return results.sort();
    },

    async write(file, bytes, expected, commitMessage) {
      const { git, http, createMemoryFsClient } = await loadGitRuntime();
      const fs = createMemoryFsClient();
      const dir = '/';
      const url = `${CNB_HOST}/${repo}.git`;
      const onAuth = () => ({ username: username || 'cnb', password: token });
      const headers = { 'User-Agent': 'git/isomorphic-git@1.38.6' };
      const branchRef = `refs/heads/${branch}`;

      await git.clone({
        fs,
        http,
        dir,
        url,
        ref: branch,
        singleBranch: true,
        depth: 1,
        noCheckout: true,
        headers,
        onAuth,
      });

      const headOid = await git.resolveRef({ fs, dir, ref: branchRef });
      const headCommit = await git.readCommit({ fs, dir, oid: headOid });
      const message = commitMessage || `${bytes === null ? '删除' : '保存'}内容：${file}`;

      const author = { name: authorName, email: authorEmail };
      const tree = await applyChangesToTree({
        git,
        fs,
        dir,
        headTree: headCommit.commit.tree,
        changes: [{ relPath: file, bytes, expected }],
        overwrite: false,
      });
      const commitOid = await writeCommit({
        git, fs, dir, branchRef, headOid, tree, commitMessage: message, author,
      });

      await git.push({
        fs,
        http,
        dir,
        remote: 'origin',
        url,
        ref: branch,
        headers,
        onAuth,
      });

      return {
        version: bytes === null ? null : sha256(Buffer.from(bytes)),
        commit: {
          sha: commitOid,
          url: `${CNB_HOST}/${repo}/-/commit/${commitOid}`,
        },
      };
    },
    async writeBatch(entries, commitMessage = '同步服务器内容') {
      if (!Array.isArray(entries) || !entries.length) return { version: null, commit: null };
      const { git, http, createMemoryFsClient } = await loadGitRuntime();
      const fs = createMemoryFsClient();
      const dir = '/';
      const url = `${CNB_HOST}/${repo}.git`;
      const onAuth = () => ({ username: username || 'cnb', password: token });
      const headers = { 'User-Agent': 'git/isomorphic-git@1.38.6' };
      const branchRef = `refs/heads/${branch}`;
      await git.clone({ fs, http, dir, url, ref: branch, singleBranch: true, depth: 1, noCheckout: true, headers, onAuth });
      const headOid = await git.resolveRef({ fs, dir, ref: branchRef });
      const headCommit = await git.readCommit({ fs, dir, oid: headOid });
      const author = { name: authorName, email: authorEmail };
      const tree = await applyChangesToTree({
        git,
        fs,
        dir,
        headTree: headCommit.commit.tree,
        changes: entries.map(entry => ({ relPath: entry.file, bytes: entry.bytes })),
        overwrite: true,
      });
      const commitOid = await writeCommit({
        git, fs, dir, branchRef, headOid, tree, commitMessage, author,
      });
      await git.push({ fs, http, dir, remote: 'origin', url, ref: branch, headers, onAuth });
      return {
        version: commitOid,
        commit: { sha: commitOid, url: `${CNB_HOST}/${repo}/-/commit/${commitOid}` },
      };
    },
  };
}
