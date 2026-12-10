/**
 * 邮箱账号注册/登录与设备解绑 HTTP REST 客户端模块。
 *
 * 职责：
 * - 封装 `/api/auth/register`、`/api/auth/login`、`/api/auth/me`、`/api/auth/logout` 及
 *   `DELETE /api/devices/:host_id` 请求；
 * - 将服务端标准 `ErrorCode` 统一映射为可读异常，供前端页面一致提示。
 */

import { COPY } from '../copy/zhCN';
import type { AuthSession, ErrorCode, UserProfile } from '../protocol/messages';

/** 携带协议错误码的认证请求异常，供表单显示可读消息。 */
export class AuthApiError extends Error {
  public readonly code: ErrorCode | 'network';

  constructor(code: ErrorCode | 'network', message: string) {
    super(message);
    this.code = code;
  }
}

/** 优先翻译已知错误码，响应缺少协议错误时以 HTTP 状态构建异常。 */
async function parseError(res: Response): Promise<AuthApiError> {
  try {
    const body = (await res.json()) as { code?: ErrorCode; message?: string };
    if (body?.code) {
      return new AuthApiError(body.code, COPY.errors[body.code] ?? body.message ?? res.statusText);
    }
  } catch {
    // 忽略非 JSON 错误响应
  }
  return new AuthApiError('internal_error', COPY.network.requestFailedWithStatus(res.status));
}

/** 使用邮箱和密码注册新账号并返回登录会话，网络或 HTTP 失败时抛出异常。 */
export async function registerAccount(
  baseUrl: string,
  payload: { email: string; password: string; displayName?: string },
): Promise<AuthSession> {
  let res: Response;
  try {
    res = await fetch(`${baseUrl}/api/auth/register`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        email: payload.email.trim(),
        password: payload.password,
        display_name: payload.displayName?.trim() || undefined,
      }),
    });
  } catch {
    throw new AuthApiError('network', COPY.auth.networkError);
  }
  if (!res.ok) {
    throw await parseError(res);
  }
  const data = (await res.json()) as { access_token: string; user: UserProfile };
  return { accessToken: data.access_token, user: data.user };
}

/** 使用邮箱和密码登录已有账号并返回会话令牌，网络或 HTTP 失败时抛出异常。 */
export async function loginAccount(
  baseUrl: string,
  payload: { email: string; password: string; clientLabel?: string },
): Promise<AuthSession> {
  let res: Response;
  try {
    res = await fetch(`${baseUrl}/api/auth/login`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        email: payload.email.trim(),
        password: payload.password,
        client_label: payload.clientLabel,
      }),
    });
  } catch {
    throw new AuthApiError('network', COPY.auth.networkError);
  }
  if (!res.ok) {
    throw await parseError(res);
  }
  const data = (await res.json()) as { access_token: string; user: UserProfile };
  return { accessToken: data.access_token, user: data.user };
}

/** 校验令牌并返回最新用户资料，请求失败时抛出异常。 */
export async function fetchCurrentUser(baseUrl: string, token: string): Promise<UserProfile> {
  const res = await fetch(`${baseUrl}/api/auth/me`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  if (!res.ok) {
    throw await parseError(res);
  }
  const data = (await res.json()) as { user: UserProfile };
  return data.user;
}

/** 尝试吊销当前令牌，网络中断时由调用方继续本地注销。 */
export async function logoutAccount(baseUrl: string, token: string): Promise<void> {
  try {
    await fetch(`${baseUrl}/api/auth/logout`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${token}` },
    });
  } catch {
    // 网络断开时仍允许本地清理登录态
  }
}

/** 按设备 ID 解绑当前账号的设备，请求失败时抛出异常。 */
export async function unbindDevice(
  baseUrl: string,
  token: string,
  hostId: string,
): Promise<void> {
  const res = await fetch(`${baseUrl}/api/devices/${encodeURIComponent(hostId)}`, {
    method: 'DELETE',
    headers: { Authorization: `Bearer ${token}` },
  });
  if (!res.ok) {
    throw await parseError(res);
  }
}
