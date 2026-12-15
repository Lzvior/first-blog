import {
  createFriendStatusService,
  FRIEND_STATUS_CACHE_CONTROL,
} from '../../../../api/_lib/friend-status.mjs';

export async function onRequest(context) {
  const { request } = context;
  if (request.method !== 'GET') {
    return Response.json(
      { error: '此接口仅支持 GET' },
      { status: 405, headers: { Allow: 'GET', 'Cache-Control': 'no-store' } },
    );
  }
  try {
    const service = createFriendStatusService({ env: context.env || process.env });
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
