/**
 * 远程桌面本地快捷键策略、组合键规范化、冲突校验与持久化清洗纯函数模块。
 *
 * 职责：
 * - 定义默认的 10 项本地快捷键绑定（仅在本地触发，不转发至被控端）；
 * - 强制要求至少包含 Control / Alt / Meta 修饰键，并禁止绑定裸修饰键或 Esc（保留给指针解锁）；
 * - 提供实时冲突检测与不可变更新逻辑，防止用户保存重复或非法绑定。
 */

import type { LocalShortcutAction, LocalShortcutBinding } from '../../protocol/messages';

export type ShortcutKeyboardLike = {
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
  code: string;
};

export type ShortcutValidationResult =
  | { ok: true; combo: string }
  | { ok: false; error: 'invalid_key' | 'conflict'; conflictAction?: LocalShortcutAction };

/** 默认本地快捷键绑定列表（按展示顺序排列）。 */
export const DEFAULT_LOCAL_SHORTCUTS: readonly LocalShortcutBinding[] = [
  { action: 'toggle_fullscreen', combo: 'Control+Alt+Enter', enabled: true },
  { action: 'toggle_hud', combo: 'Control+Alt+KeyH', enabled: true },
  { action: 'toggle_game_mouse', combo: 'Control+Alt+KeyL', enabled: true },
  { action: 'prev_monitor', combo: 'Control+Alt+ArrowLeft', enabled: true },
  { action: 'next_monitor', combo: 'Control+Alt+ArrowRight', enabled: true },
  { action: 'zoom_reset', combo: 'Control+Digit0', enabled: true },
  { action: 'zoom_in', combo: 'Control+Equal', enabled: true },
  { action: 'zoom_out', combo: 'Control+Minus', enabled: true },
  { action: 'toggle_mini_window', combo: 'Control+Alt+KeyM', enabled: true },
  { action: 'send_sas', combo: 'Control+Alt+End', enabled: true },
] as const;

const VALID_ACTIONS = new Set<LocalShortcutAction>(DEFAULT_LOCAL_SHORTCUTS.map((item) => item.action));

const BARE_MODIFIER_CODES = new Set([
  'controlleft',
  'controlright',
  'altleft',
  'altright',
  'shiftleft',
  'shiftright',
  'metaleft',
  'metaright',
  'osleft',
  'osright',
  'fn',
  'fnlock',
  'altgraph',
]);

const MODIFIER_ALIASES: Readonly<Record<string, 'Control' | 'Alt' | 'Shift' | 'Meta'>> = {
  control: 'Control',
  ctrl: 'Control',
  alt: 'Alt',
  option: 'Alt',
  opt: 'Alt',
  shift: 'Shift',
  meta: 'Meta',
  cmd: 'Meta',
  command: 'Meta',
  win: 'Meta',
  super: 'Meta',
};

const NAMED_KEY_CODES: Readonly<Record<string, string>> = {
  enter: 'Enter',
  tab: 'Tab',
  space: 'Space',
  backspace: 'Backspace',
  delete: 'Delete',
  insert: 'Insert',
  home: 'Home',
  end: 'End',
  pageup: 'PageUp',
  pagedown: 'PageDown',
  arrowup: 'ArrowUp',
  arrowdown: 'ArrowDown',
  arrowleft: 'ArrowLeft',
  arrowright: 'ArrowRight',
  equal: 'Equal',
  minus: 'Minus',
  bracketleft: 'BracketLeft',
  bracketright: 'BracketRight',
  backslash: 'Backslash',
  semicolon: 'Semicolon',
  quote: 'Quote',
  backquote: 'Backquote',
  comma: 'Comma',
  period: 'Period',
  slash: 'Slash',
  pause: 'Pause',
  printscreen: 'PrintScreen',
  numpadadd: 'NumpadAdd',
  numpadsubtract: 'NumpadSubtract',
  numpadmultiply: 'NumpadMultiply',
  numpaddivide: 'NumpadDivide',
  numpaddecimal: 'NumpadDecimal',
  numpadenter: 'NumpadEnter',
};

const DISPLAY_KEY_LABELS: Readonly<Record<string, string>> = {
  Control: 'Ctrl',
  Alt: 'Alt',
  Shift: 'Shift',
  Meta: 'Meta',
  ArrowLeft: '←',
  ArrowRight: '→',
  ArrowUp: '↑',
  ArrowDown: '↓',
  Equal: '=',
  Minus: '-',
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Backquote: '`',
  Comma: ',',
  Period: '.',
  Slash: '/',
  NumpadAdd: 'Num +',
  NumpadSubtract: 'Num -',
  NumpadMultiply: 'Num *',
  NumpadDivide: 'Num /',
  NumpadDecimal: 'Num .',
  NumpadEnter: 'Num Enter',
};

/** 规范化单个非修饰键 `KeyboardEvent.code`，拒绝裸修饰键、Esc 及未知键码。 */
function normalizeKeyCode(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase();

  if (lower === 'escape' || lower === 'esc' || BARE_MODIFIER_CODES.has(lower)) {
    return null;
  }

  const named = NAMED_KEY_CODES[lower];
  if (named) return named;

  const letterMatch = /^key([a-z])$/i.exec(trimmed);
  if (letterMatch) return `Key${letterMatch[1].toUpperCase()}`;

  const digitMatch = /^digit([0-9])$/i.exec(trimmed);
  if (digitMatch) return `Digit${digitMatch[1]}`;

  const fnMatch = /^f([1-9]|1[0-9]|2[0-4])$/i.exec(trimmed);
  if (fnMatch) return `F${fnMatch[1]}`;

  const numpadDigitMatch = /^numpad([0-9])$/i.exec(trimmed);
  if (numpadDigitMatch) return `Numpad${numpadDigitMatch[1]}`;

  return null;
}

/**
 * 规范化快捷键组合字符串为 `Control+Alt+Shift+Meta+<KeyCode>` 顺序。
 *
 * 规则：
 * - 至少包含 `Control` / `Alt` / `Meta` 之一（禁止仅用 `Shift` 或裸按键劫持正常打字）；
 * - 拒绝裸修饰键码（如 `ControlLeft`、`AltRight`）及 `Escape`（保留给指针解锁）。
 */
export function normalizeShortcutCombo(combo: string): string | null {
  if (typeof combo !== 'string') return null;
  const rawParts = combo
    .split('+')
    .map((part) => part.trim())
    .filter((part) => part.length > 0);
  if (rawParts.length < 2) return null;

  let hasControl = false;
  let hasAlt = false;
  let hasShift = false;
  let hasMeta = false;
  let keyCode: string | null = null;

  for (const part of rawParts) {
    const lower = part.toLowerCase();
    if (BARE_MODIFIER_CODES.has(lower)) {
      return null;
    }
    const mod = MODIFIER_ALIASES[lower];
    if (mod) {
      if (mod === 'Control') hasControl = true;
      else if (mod === 'Alt') hasAlt = true;
      else if (mod === 'Shift') hasShift = true;
      else hasMeta = true;
      continue;
    }
    if (keyCode !== null) {
      // 单个快捷键只能包含一个主键
      return null;
    }
    const normalizedKey = normalizeKeyCode(part);
    if (!normalizedKey) return null;
    keyCode = normalizedKey;
  }

  if (!keyCode) return null;
  if (!hasControl && !hasAlt && !hasMeta) return null;

  const ordered: string[] = [];
  if (hasControl) ordered.push('Control');
  if (hasAlt) ordered.push('Alt');
  if (hasShift) ordered.push('Shift');
  if (hasMeta) ordered.push('Meta');
  ordered.push(keyCode);
  return ordered.join('+');
}

/** 将键盘事件转换为规范化本地快捷键字符串；不满足安全规则时返回 `null`。 */
export function formatKeyboardEventToCombo(e: ShortcutKeyboardLike): string | null {
  if (!e || typeof e.code !== 'string') return null;
  if (!e.ctrlKey && !e.altKey && !e.metaKey) return null;

  const keyCode = normalizeKeyCode(e.code);
  if (!keyCode) return null;

  const parts: string[] = [];
  if (e.ctrlKey) parts.push('Control');
  if (e.altKey) parts.push('Alt');
  if (e.shiftKey) parts.push('Shift');
  if (e.metaKey) parts.push('Meta');
  parts.push(keyCode);
  return normalizeShortcutCombo(parts.join('+'));
}

/** 校验目标动作的新快捷键是否合法且不与其他动作冲突。 */
export function validateShortcutBinding(
  bindings: readonly LocalShortcutBinding[],
  targetAction: LocalShortcutAction,
  candidateCombo: string,
): ShortcutValidationResult {
  const normalized = normalizeShortcutCombo(candidateCombo);
  if (!normalized) {
    return { ok: false, error: 'invalid_key' };
  }

  for (const binding of bindings) {
    if (binding.action === targetAction) continue;
    const existing = normalizeShortcutCombo(binding.combo);
    if (existing && existing === normalized) {
      return { ok: false, error: 'conflict', conflictAction: binding.action };
    }
  }

  return { ok: true, combo: normalized };
}

/**
 * 尝试更新单个本地快捷键绑定；若校验失败则原样返回传入的 `bindings`，不产生任何副作用。
 */
export function updateShortcutBinding(
  bindings: readonly LocalShortcutBinding[],
  targetAction: LocalShortcutAction,
  candidateCombo: string,
): { result: ShortcutValidationResult; bindings: LocalShortcutBinding[] } {
  const result = validateShortcutBinding(bindings, targetAction, candidateCombo);
  if (!result.ok) {
    return { result, bindings: bindings as LocalShortcutBinding[] };
  }

  let updated = false;
  const next = bindings.map((binding) => {
    if (binding.action !== targetAction) return binding;
    updated = true;
    return { ...binding, combo: result.combo };
  });

  if (!updated) {
    next.push({ action: targetAction, combo: result.combo, enabled: true });
  }

  return { result, bindings: next };
}

/** 匹配已启用的本地快捷键，命中时返回动作名供本地拦截执行。 */
export function matchLocalShortcut(
  bindings: readonly LocalShortcutBinding[],
  e: ShortcutKeyboardLike,
): LocalShortcutAction | null {
  const combo = formatKeyboardEventToCombo(e);
  if (!combo) return null;

  for (const binding of bindings) {
    if (!binding.enabled) continue;
    const existing = normalizeShortcutCombo(binding.combo);
    if (existing && existing === combo) {
      return binding.action;
    }
  }
  return null;
}

/** 将规范组合键转换为界面可读标签（例如 `Control+Alt+ArrowLeft` → `Ctrl + Alt + ←`）。 */
export function formatComboForDisplay(combo: string): string {
  const normalized = normalizeShortcutCombo(combo);
  const parts = (normalized ?? combo)
    .split('+')
    .map((part) => part.trim())
    .filter((part) => part.length > 0);

  return parts
    .map((part) => {
      if (DISPLAY_KEY_LABELS[part]) return DISPLAY_KEY_LABELS[part];
      if (/^Key[A-Z]$/.test(part)) return part.slice(3);
      if (/^Digit[0-9]$/.test(part)) return part.slice(5);
      if (/^Numpad[0-9]$/.test(part)) return `Num ${part.slice(6)}`;
      return part;
    })
    .join(' + ');
}

/** 清洗持久化的本地快捷键配置，在默认值之上安全合并用户编辑并剔除损坏或冲突项。 */
export function sanitizeLocalShortcuts(raw: unknown): LocalShortcutBinding[] {
  const overrideMap = new Map<LocalShortcutAction, { combo: string | null; enabled: boolean }>();

  if (Array.isArray(raw)) {
    for (const entry of raw) {
      if (!entry || typeof entry !== 'object') continue;
      const record = entry as Partial<LocalShortcutBinding>;
      if (typeof record.action !== 'string' || !VALID_ACTIONS.has(record.action as LocalShortcutAction)) {
        continue;
      }
      const action = record.action as LocalShortcutAction;
      if (overrideMap.has(action)) continue;
      overrideMap.set(action, {
        combo: typeof record.combo === 'string' ? normalizeShortcutCombo(record.combo) : null,
        enabled: typeof record.enabled === 'boolean' ? record.enabled : true,
      });
    }
  }

  const working = DEFAULT_LOCAL_SHORTCUTS.map((def) => {
    const override = overrideMap.get(def.action);
    return {
      action: def.action,
      defaultCombo: def.combo,
      combo: override?.combo ?? def.combo,
      enabled: override ? override.enabled : def.enabled,
    };
  });

  // 若存在重复组合键，优先保留默认归属者或首个声明者，将其余冲突覆盖回退为各自默认值（最多收敛 N 轮）。
  for (let pass = 0; pass < working.length; pass += 1) {
    const ownersByCombo = new Map<string, number[]>();
    working.forEach((entry, index) => {
      const list = ownersByCombo.get(entry.combo);
      if (list) list.push(index);
      else ownersByCombo.set(entry.combo, [index]);
    });

    let changed = false;
    for (const indices of ownersByCombo.values()) {
      if (indices.length <= 1) continue;
      const defaultOwner = indices.find((idx) => working[idx].combo === working[idx].defaultCombo);
      const keeper = defaultOwner ?? indices[0];
      for (const idx of indices) {
        if (idx === keeper) continue;
        if (working[idx].combo !== working[idx].defaultCombo) {
          working[idx].combo = working[idx].defaultCombo;
          changed = true;
        }
      }
    }
    if (!changed) break;
  }

  return working.map(({ action, combo, enabled }) => ({ action, combo, enabled }));
}
