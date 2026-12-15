import {
  createFriendStatusService,
  FRIEND_STATUS_CACHE_CONTROL,
} from '../../../api/_lib/friend-status.mjs';
import { handleWritingRequest } from '../../../api/_lib/writing-handler.mjs';

export default {
  async fetch(request, env = {}) {
    const { pathname } = new URL(request.url);

    // 兼容旧客户端，避免加载已停用的 Service Worker 脚本。
    if (pathname === '/registerSW.js' || pathname === '/sw.js') {
      return new Response('', {
        status: 200,
        headers: {
          'content-type': 'text/javascript; charset=utf-8',
          'cache-control': 'no-store',
        },
      });
    }

    if (pathname === '/api/writing' || pathname.startsWith('/api/writing/')) {
      return handleWritingRequest(request, env);
    }

    if (pathname === '/api/friend-status' || pathname === '/api/friend-status/') {
      if (request.method !== 'GET') {
        return Response.json(
          { error: '此接口仅支持 GET' },
          { status: 405, headers: { Allow: 'GET', 'Cache-Control': 'no-store' } },
        );
      }
      try {
        const service = createFriendStatusService({ env });
        return Response.json(await service.read(), {
          headers: { 'Cache-Control': FRIEND_STATUS_CACHE_CONTROL },
        });
      } catch {
        return Response.json(
          { error: '友链检测结果暂不可用，请稍后重试' },
          { status: 503, headers: { 'Cache-Control': 'no-store' } },
        );
      }
    }

    return env.ASSETS.fetch(request);
  },
};
