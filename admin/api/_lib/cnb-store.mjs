import { createHash } from 'node:crypto';
import { git, http } from './vendor/isomorphic-git.bundle.js';
import { createMemoryFsClient } from './vendor/memory-fs-client.mjs';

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

async function applyChangesAndCommit({
  fs,
  dir,
  branchRef,
  headOid,
  headTree,
  commitMessage,
  relPath,
  bytes,
  expected,
  author,
}) {
  const dirOid = new Map();
  const listingCache = new Map();
  dirOid.set('', headTree);

  const directChildrenOf = async (treeOid) => {
    if (!listingCache.has(treeOid)) {
      const res = await git.readTree({ fs, dir, oid: treeOid });
      listingCache.set(treeOid, res.tree ?? []);
    }
    return listingCache.get(treeOid);
  };

  const oidOfDir = async (d) => {
    if (dirOid.has(d)) return dirOid.get(d);
    const parent = d.includes('/') ? d.slice(0, d.lastIndexOf('/')) : '';
    const name = d.slice(d.lastIndexOf('/') + 1);
    const parentOid = await oidOfDir(parent);
    if (!parentOid) return null;
    const entries = await directChildrenOf(parentOid);
    const hit = entries.find((e) => e.path === name && e.type === 'tree');
    const oid = hit ? hit.oid : null;
    dirOid.set(d, oid);
    return oid;
  };

  // Read current file content at HEAD for optimistic concurrency check
  const parts = relPath.split('/');
  let currentBytes = null;
  let treeOid = headTree;
  for (let i = 0; i < parts.length; i++) {
    const entries = await directChildrenOf(treeOid);
    const hit = entries.find((e) => e.path === parts[i]);
    if (!hit) break;
    if (i === parts.length - 1) {
      if (hit.type === 'blob') {
        const res = await git.readBlob({ fs, dir, oid: hit.oid });
        currentBytes = res && typeof res === 'object' && 'blob' in res ? res.blob : res;
      }
      break;
    }
    if (hit.type !== 'tree') break;
    treeOid = hit.oid;
  }

  const currentVersion = currentBytes ? sha256(currentBytes) : null;
  if (expected !== null && expected !== undefined) {
    if (currentVersion !== expected) {
      fail('版本冲突，请重新读取后合并', 409);
    }
  } else if (currentVersion !== null && bytes !== null) {
    // Creating a new file when one already exists
    fail('版本冲突，请重新读取后合并', 409);
  }

  const parentDir = relPath.includes('/') ? relPath.slice(0, relPath.lastIndexOf('/')) : '';
  const fileName = relPath.slice(relPath.lastIndexOf('/') + 1);

  let childEntry = null;
  if (bytes !== null) {
    const buf = typeof bytes === 'string' ? Buffer.from(bytes, 'utf8') : Buffer.from(bytes);
    const blobOid = await git.writeBlob({ fs, dir, blob: buf });
    childEntry = { mode: '100644', path: fileName, oid: blobOid, type: 'blob' };
  }

  // Rebuild trees bottom-up from parentDir to root ''
  let currentDir = parentDir;
  let pendingEntry = childEntry;
  let pendingName = fileName;

  while (true) {
    const existingOid = await oidOfDir(currentDir);
    const existingEntries = existingOid ? await directChildrenOf(existingOid) : [];
    const nextEntries = existingEntries.filter((e) => e.path !== pendingName);
    if (pendingEntry) {
      nextEntries.push(pendingEntry);
    }
    nextEntries.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));

    const newTreeOid = await git.writeTree({ fs, dir, tree: nextEntries });
    if (currentDir === '') {
      const commitOid = await git.writeCommit({
        fs,
        dir,
        commit: {
          message: commitMessage,
          tree: newTreeOid,
          parent: [headOid],
          author: { ...author, timestamp: Math.floor(Date.now() / 1000), timezoneOffset: 0 },
          committer: { ...author, timestamp: Math.floor(Date.now() / 1000), timezoneOffset: 0 },
        },
      });
      await git.writeRef({ fs, dir, ref: branchRef, value: commitOid, force: true });
      return commitOid;
    }

    const slash = currentDir.lastIndexOf('/');
    pendingName = slash >= 0 ? currentDir.slice(slash + 1) : currentDir;
    pendingEntry = { mode: '040000', path: pendingName, oid: newTreeOid, type: 'tree' };
    currentDir = slash >= 0 ? currentDir.slice(0, slash) : '';
  }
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

      const commitOid = await applyChangesAndCommit({
        fs,
        dir,
        branchRef,
        headOid,
        headTree: headCommit.commit.tree,
        commitMessage: message,
        relPath: file,
        bytes,
        expected,
        author: { name: authorName, email: authorEmail },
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
  };
}
