import { spawn } from 'node:child_process';
import { dev } from 'astro';
const origin = 'http://127.0.0.1:4322';
const server = await dev({ server: { host: '127.0.0.1', port: 4322 }, devToolbar: { enabled: false }, logLevel: 'error' });
async function run(script) {
  await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [script], { stdio: 'inherit', env: { ...process.env, FEATURE_TEST_ORIGIN: origin, BROWSER_BASE_URL: origin } });
    child.on('error', reject); child.on('exit', code => code === 0 ? resolve() : reject(new Error(`${script}: exit ${code}`)));
  });
}
try {
  let ready = false;
  for (let attempt = 0; attempt < 60; attempt++) {
    try { const response = await fetch(`${origin}/`, { signal: AbortSignal.timeout(10000) }); if (response.ok) { ready = true; break; } } catch { /* Wait for startup. */ }
    await new Promise(resolve => setTimeout(resolve, 500));
  }
  if (!ready) throw new Error('Development server startup timed out');
  // 后台管理界面与写作 API 已抽离到 ../admin，此处只跑前台回归。
  for (const script of ['scripts/test-feature-browser.mjs','scripts/test-friend-public-browser.mjs','scripts/test-visitor-welcome-browser.mjs'].filter(script => script.includes(process.env.BROWSER_TEST_FILTER || ''))) await run(script);
} finally { await server.stop(); }
