/**
 * 跨操作系统快捷键按键映射纯函数模块（对标 UU远程 OS 按键映射）。
 *
 * 职责：
 * - 在 macOS 控制端连接 Windows 被控端时，按用户偏好将 Command (`MetaLeft`/`MetaRight`)
 *   与 Control (`ControlLeft`/`ControlRight`) 互换，使 Cmd+C/V/A/Z 自然触发远端 Ctrl 组合；
 * - 保持本地快捷键优先拦截不受影响，默认 `'off'` 保证 100% 向后兼容。
 */

import type { OsKeyMapMode } from '../../protocol/messages';

const MAC_TO_WIN_SWAP: Readonly<Record<string, string>> = {
  MetaLeft: 'ControlLeft',
  MetaRight: 'ControlRight',
  ControlLeft: 'MetaLeft',
  ControlRight: 'MetaRight',
};

/** 探测当前客户端是否为 macOS 桌面环境（排除 iPhone / iPad）。 */
export function detectIsMacClient(platformOrUa?: string): boolean {
  const source =
    platformOrUa ??
    (typeof navigator !== 'undefined'
      ? `${navigator.platform ?? ''} ${navigator.userAgent ?? ''}`
      : '');
  if (!source) return false;
  if (/iphone|ipad|ipod|android/i.test(source)) return false;
  return /mac|darwin/i.test(source);
}

/** 根据当前 OS 按键映射策略转换发送给 Windows 被控端的物理键码。 */
export function remapKeyCodeForOs(code: string, mode: OsKeyMapMode = 'off'): string {
  if (mode !== 'mac_to_win') return code;
  return MAC_TO_WIN_SWAP[code] ?? code;
}

/** 批量转换组合快捷键键码序列。 */
export function remapShortcutCodesForOs(codes: readonly string[], mode: OsKeyMapMode = 'off'): string[] {
  if (mode !== 'mac_to_win') return [...codes];
  return codes.map((code) => remapKeyCodeForOs(code, mode));
}
