/**
 * 远控连接历史与本机受控历史持久化与格式化纯函数模块（对标 UU RemoteAssistHistoryPanel）。
 *
 * 职责：
 * - 本地持久化最近 30 条主动远控会话记录与本机被远程控制记录；
 * - 清洗损坏或缺失的本地存储条目，保证降级安全；
 * - 提供统一的中文持续时长、实时接入计时与紧凑时间戳格式化函数。
 */

import type { IcePathKind } from '../../rtc/remoteSession';

export type OutboundSessionOutcome = 'normal' | 'failed' | 'rejected';

export interface OutboundSessionRecord {
  id: string;
  hostId: string;
  hostName: string;
  startedAtMs: number;
  endedAtMs: number;
  durationSec: number;
  outcome: OutboundSessionOutcome;
  icePath?: IcePathKind;
}

export interface InboundControlRecord {
  id: string;
  clientName: string;
  startedAtMs: number;
  endedAtMs: number;
  durationSec: number;
}

export const MAX_SESSION_HISTORY_ITEMS = 30;

const OUTBOUND_HISTORY_KEY = 'telekin.sessionHistory.outbound.v1';
const INBOUND_HISTORY_KEY = 'telekin.sessionHistory.inbound.v1';

type StorageLike = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

function resolveStorage(storage?: Partial<StorageLike>): Partial<StorageLike> | undefined {
  if (storage) return storage;
  try {
    return typeof window !== 'undefined' ? window.localStorage : undefined;
  } catch {
    return undefined;
  }
}

function makeRecordId(prefix: string, timestampMs: number): string {
  const rand = Math.random().toString(36).slice(2, 7);
  return `${prefix}-${timestampMs}-${rand}`;
}

function clampNonNegativeInt(value: unknown, fallback = 0): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return fallback;
  return Math.max(0, Math.round(value));
}

function sanitizeOutboundRecord(raw: unknown): OutboundSessionRecord | null {
  if (!raw || typeof raw !== 'object') return null;
  const item = raw as Partial<OutboundSessionRecord>;
  if (typeof item.hostId !== 'string' || !item.hostId.trim()) return null;
  const hostId = item.hostId.trim();
  const hostName = typeof item.hostName === 'string' && item.hostName.trim() ? item.hostName.trim() : hostId;
  const startedAtMs = clampNonNegativeInt(item.startedAtMs);
  const endedAtMs = Math.max(startedAtMs, clampNonNegativeInt(item.endedAtMs, startedAtMs));
  const durationSec = clampNonNegativeInt(item.durationSec, Math.round((endedAtMs - startedAtMs) / 1000));
  const outcome: OutboundSessionOutcome =
    item.outcome === 'failed' || item.outcome === 'rejected' ? item.outcome : 'normal';
  const icePath: IcePathKind | undefined =
    item.icePath === 'host' ||
    item.icePath === 'srflx' ||
    item.icePath === 'prflx' ||
    item.icePath === 'relay' ||
    item.icePath === 'unknown'
      ? item.icePath
      : undefined;
  const id = typeof item.id === 'string' && item.id.trim() ? item.id.trim() : makeRecordId('out', endedAtMs);
  return {
    id,
    hostId,
    hostName,
    startedAtMs,
    endedAtMs,
    durationSec,
    outcome,
    ...(icePath ? { icePath } : {}),
  };
}

function sanitizeInboundRecord(raw: unknown): InboundControlRecord | null {
  if (!raw || typeof raw !== 'object') return null;
  const item = raw as Partial<InboundControlRecord>;
  if (typeof item.clientName !== 'string' || !item.clientName.trim()) return null;
  const startedAtMs = clampNonNegativeInt(item.startedAtMs);
  const endedAtMs = Math.max(startedAtMs, clampNonNegativeInt(item.endedAtMs, startedAtMs));
  const durationSec = clampNonNegativeInt(item.durationSec, Math.round((endedAtMs - startedAtMs) / 1000));
  const id = typeof item.id === 'string' && item.id.trim() ? item.id.trim() : makeRecordId('in', endedAtMs);
  return {
    id,
    clientName: item.clientName.trim(),
    startedAtMs,
    endedAtMs,
    durationSec,
  };
}

/** 读取主动发起的远程控制历史（最新记录在前）。 */
export function loadOutboundSessionHistory(
  storage?: Pick<Storage, 'getItem'>,
): OutboundSessionRecord[] {
  try {
    const store = resolveStorage(storage);
    const raw = store?.getItem?.(OUTBOUND_HISTORY_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const result: OutboundSessionRecord[] = [];
    for (const entry of parsed) {
      const clean = sanitizeOutboundRecord(entry);
      if (clean) result.push(clean);
      if (result.length >= MAX_SESSION_HISTORY_ITEMS) break;
    }
    return result;
  } catch {
    return [];
  }
}

/** 记录一条已结束的远控会话并持久化，返回最新历史列表。 */
export function recordOutboundSession(
  entry: Omit<OutboundSessionRecord, 'id' | 'durationSec'>,
  storage?: Pick<Storage, 'getItem' | 'setItem'>,
): OutboundSessionRecord[] {
  const hostId = entry.hostId.trim();
  if (!hostId) return loadOutboundSessionHistory(storage);
  const startedAtMs = clampNonNegativeInt(entry.startedAtMs);
  const endedAtMs = Math.max(startedAtMs, clampNonNegativeInt(entry.endedAtMs, startedAtMs));
  const durationSec = Math.max(0, Math.round((endedAtMs - startedAtMs) / 1000));
  const record: OutboundSessionRecord = {
    id: makeRecordId('out', endedAtMs),
    hostId,
    hostName: entry.hostName.trim() || hostId,
    startedAtMs,
    endedAtMs,
    durationSec,
    outcome: entry.outcome,
    ...(entry.icePath ? { icePath: entry.icePath } : {}),
  };
  const next = [record, ...loadOutboundSessionHistory(storage)].slice(0, MAX_SESSION_HISTORY_ITEMS);
  try {
    resolveStorage(storage)?.setItem?.(OUTBOUND_HISTORY_KEY, JSON.stringify(next));
  } catch {
    // 存储受限时保留内存结果
  }
  return next;
}

/** 清空主动远控历史。 */
export function clearOutboundSessionHistory(storage?: Pick<Storage, 'removeItem'>): void {
  try {
    resolveStorage(storage)?.removeItem?.(OUTBOUND_HISTORY_KEY);
  } catch {
    // 忽略受限存储异常
  }
}

/** 读取本机被远程控制历史（最新记录在前）。 */
export function loadInboundControlHistory(
  storage?: Pick<Storage, 'getItem'>,
): InboundControlRecord[] {
  try {
    const store = resolveStorage(storage);
    const raw = store?.getItem?.(INBOUND_HISTORY_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const result: InboundControlRecord[] = [];
    for (const entry of parsed) {
      const clean = sanitizeInboundRecord(entry);
      if (clean) result.push(clean);
      if (result.length >= MAX_SESSION_HISTORY_ITEMS) break;
    }
    return result;
  } catch {
    return [];
  }
}

/** 记录一条本机受控会话并持久化，返回最新历史列表。 */
export function recordInboundControl(
  entry: Omit<InboundControlRecord, 'id' | 'durationSec'>,
  storage?: Pick<Storage, 'getItem' | 'setItem'>,
): InboundControlRecord[] {
  const clientName = entry.clientName.trim();
  if (!clientName) return loadInboundControlHistory(storage);
  const startedAtMs = clampNonNegativeInt(entry.startedAtMs);
  const endedAtMs = Math.max(startedAtMs, clampNonNegativeInt(entry.endedAtMs, startedAtMs));
  const durationSec = Math.max(0, Math.round((endedAtMs - startedAtMs) / 1000));
  const record: InboundControlRecord = {
    id: makeRecordId('in', endedAtMs),
    clientName,
    startedAtMs,
    endedAtMs,
    durationSec,
  };
  const next = [record, ...loadInboundControlHistory(storage)].slice(0, MAX_SESSION_HISTORY_ITEMS);
  try {
    resolveStorage(storage)?.setItem?.(INBOUND_HISTORY_KEY, JSON.stringify(next));
  } catch {
    // 存储受限时保留内存结果
  }
  return next;
}

/** 清空本机被控历史。 */
export function clearInboundControlHistory(storage?: Pick<Storage, 'removeItem'>): void {
  try {
    resolveStorage(storage)?.removeItem?.(INBOUND_HISTORY_KEY);
  } catch {
    // 忽略受限存储异常
  }
}

/** 将会话持续秒数格式化为简洁中文时长。 */
export function formatSessionDuration(durationSec: number): string {
  const total = clampNonNegativeInt(durationSec);
  if (total < 60) return `${total}秒`;
  if (total < 3600) {
    const minutes = Math.floor(total / 60);
    const seconds = total % 60;
    return seconds === 0 ? `${minutes}分` : `${minutes}分${seconds}秒`;
  }
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  return minutes === 0 ? `${hours}小时` : `${hours}小时${minutes}分`;
}

/** 将实时接入秒数格式化为等宽计时器（`MM:SS` 或 `H:MM:SS`）。 */
export function formatElapsedClock(elapsedSec: number): string {
  const total = clampNonNegativeInt(elapsedSec);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return hours > 0 ? `${hours}:${pad(minutes)}:${pad(seconds)}` : `${pad(minutes)}:${pad(seconds)}`;
}

/** 将毫秒时间戳格式化为紧凑本地时间 `MM-DD HH:MM`。 */
export function formatHistoryTimestamp(timestampMs: number): string {
  if (!Number.isFinite(timestampMs) || timestampMs <= 0) return '--';
  const date = new Date(timestampMs);
  if (Number.isNaN(date.getTime())) return '--';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}
