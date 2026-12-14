/**
 * 命名远程快捷键与多步宏（Macro）数据域、表达式解析、安全持久化与可中断顺序执行引擎。
 *
 * 职责：
 * - 统一管理桌面端与 Android 移动端共享的命名快捷键及多步操作宏（持久化于 `telekin.namedShortcuts.v1`）；
 * - 提供内置高频快捷组合与示例宏、安全清洗、增删改与恢复默认逻辑；
 * - 提供可读按键表达式（如 `Ctrl+Shift+S`、`Alt+F4`、`Win+D`）与 Web `KeyboardEvent.code` 数组之间的双向转换；
 * - 提供支持 `AbortSignal` 随时中断且中断时自动释放远端按键的多步宏顺序执行器。
 */

export const NAMED_SHORTCUTS_STORAGE_KEY = 'telekin.namedShortcuts.v1';
export const MAX_NAMED_SHORTCUTS = 40;
export const MAX_MACRO_STEPS = 20;
export const MAX_MACRO_STEP_DELAY_MS = 2000;

const MAX_SHORTCUT_NAME_LENGTH = 32;
const MAX_SHORTCUT_CODES = 6;

export type MacroStep =
  | { kind: 'shortcut'; codes: string[]; delayMs: number }
  | { kind: 'key'; code: string; delayMs: number }
  | { kind: 'text'; text: string; delayMs: number };

export interface NamedRemoteShortcut {
  id: string;
  name: string;
  kind: 'shortcut' | 'macro';
  codes?: string[];
  steps?: MacroStep[];
  builtin?: boolean;
}

export interface MacroExecutorCallbacks {
  sendKeyEvent: (code: string, pressed: boolean) => void;
  sendShortcut: (codes: string[]) => void;
  sendTextInput: (text: string) => void;
  releaseAllKeys?: () => void;
  wait?: (ms: number, signal?: AbortSignal) => Promise<void>;
}

/** 预置常用远程快捷键与示例宏（不可变源数据，使用时请通过 `createDefaultNamedShortcuts` 获取深拷贝）。 */
export const DEFAULT_NAMED_SHORTCUTS: readonly NamedRemoteShortcut[] = [
  {
    id: 'builtin-copy',
    name: '复制',
    kind: 'shortcut',
    codes: ['ControlLeft', 'KeyC'],
    builtin: true,
  },
  {
    id: 'builtin-paste',
    name: '粘贴',
    kind: 'shortcut',
    codes: ['ControlLeft', 'KeyV'],
    builtin: true,
  },
  {
    id: 'builtin-undo',
    name: '撤销',
    kind: 'shortcut',
    codes: ['ControlLeft', 'KeyZ'],
    builtin: true,
  },
  {
    id: 'builtin-select-all',
    name: '全选',
    kind: 'shortcut',
    codes: ['ControlLeft', 'KeyA'],
    builtin: true,
  },
  {
    id: 'builtin-alt-tab',
    name: '切换窗口',
    kind: 'shortcut',
    codes: ['AltLeft', 'Tab'],
    builtin: true,
  },
  {
    id: 'builtin-close',
    name: '关闭窗口',
    kind: 'shortcut',
    codes: ['AltLeft', 'F4'],
    builtin: true,
  },
  {
    id: 'builtin-task-mgr',
    name: '任务管理器',
    kind: 'shortcut',
    codes: ['ControlLeft', 'ShiftLeft', 'Escape'],
    builtin: true,
  },
  {
    id: 'builtin-screenshot',
    name: '系统截图',
    kind: 'shortcut',
    codes: ['MetaLeft', 'ShiftLeft', 'KeyS'],
    builtin: true,
  },
  {
    id: 'builtin-macro-copy-all',
    name: '全选并复制（宏）',
    kind: 'macro',
    steps: [
      { kind: 'shortcut', codes: ['ControlLeft', 'KeyA'], delayMs: 80 },
      { kind: 'shortcut', codes: ['ControlLeft', 'KeyC'], delayMs: 0 },
    ],
    builtin: true,
  },
] as const;

const KEY_EXPRESSION_ALIASES: Readonly<Record<string, string>> = {
  // 修饰键
  ctrl: 'ControlLeft',
  control: 'ControlLeft',
  lctrl: 'ControlLeft',
  ctrlleft: 'ControlLeft',
  controlleft: 'ControlLeft',
  rctrl: 'ControlRight',
  ctrlright: 'ControlRight',
  controlright: 'ControlRight',
  shift: 'ShiftLeft',
  lshift: 'ShiftLeft',
  shiftleft: 'ShiftLeft',
  rshift: 'ShiftRight',
  shiftright: 'ShiftRight',
  alt: 'AltLeft',
  option: 'AltLeft',
  opt: 'AltLeft',
  lalt: 'AltLeft',
  altleft: 'AltLeft',
  ralt: 'AltRight',
  altgr: 'AltRight',
  altgraph: 'AltRight',
  altright: 'AltRight',
  win: 'MetaLeft',
  meta: 'MetaLeft',
  cmd: 'MetaLeft',
  command: 'MetaLeft',
  super: 'MetaLeft',
  lwin: 'MetaLeft',
  lmeta: 'MetaLeft',
  metaleft: 'MetaLeft',
  osleft: 'MetaLeft',
  rwin: 'MetaRight',
  rmeta: 'MetaRight',
  metaright: 'MetaRight',
  osright: 'MetaRight',
  menu: 'ContextMenu',
  apps: 'ContextMenu',
  contextmenu: 'ContextMenu',

  // 编辑、控制与导航键
  esc: 'Escape',
  escape: 'Escape',
  tab: 'Tab',
  enter: 'Enter',
  return: 'Enter',
  ret: 'Enter',
  space: 'Space',
  spacebar: 'Space',
  spc: 'Space',
  backspace: 'Backspace',
  bksp: 'Backspace',
  bs: 'Backspace',
  '⌫': 'Backspace',
  del: 'Delete',
  delete: 'Delete',
  ins: 'Insert',
  insert: 'Insert',
  home: 'Home',
  end: 'End',
  pgup: 'PageUp',
  pageup: 'PageUp',
  pgdn: 'PageDown',
  pgdown: 'PageDown',
  pagedown: 'PageDown',
  up: 'ArrowUp',
  arrowup: 'ArrowUp',
  '↑': 'ArrowUp',
  down: 'ArrowDown',
  arrowdown: 'ArrowDown',
  '↓': 'ArrowDown',
  left: 'ArrowLeft',
  arrowleft: 'ArrowLeft',
  '←': 'ArrowLeft',
  right: 'ArrowRight',
  arrowright: 'ArrowRight',
  '→': 'ArrowRight',
  caps: 'CapsLock',
  capslock: 'CapsLock',
  prtsc: 'PrintScreen',
  prtscr: 'PrintScreen',
  printscreen: 'PrintScreen',
  print: 'PrintScreen',
  sysrq: 'PrintScreen',
  scrolllock: 'ScrollLock',
  scrlk: 'ScrollLock',
  pause: 'Pause',
  break: 'Pause',
  numlock: 'NumLock',
  numlk: 'NumLock',

  // 标点符号键
  '`': 'Backquote',
  '~': 'Backquote',
  backquote: 'Backquote',
  grave: 'Backquote',
  tilde: 'Backquote',
  '-': 'Minus',
  minus: 'Minus',
  dash: 'Minus',
  '=': 'Equal',
  equal: 'Equal',
  plus: 'Equal',
  '[': 'BracketLeft',
  bracketleft: 'BracketLeft',
  ']': 'BracketRight',
  bracketright: 'BracketRight',
  '\\': 'Backslash',
  backslash: 'Backslash',
  ';': 'Semicolon',
  semicolon: 'Semicolon',
  "'": 'Quote',
  quote: 'Quote',
  ',': 'Comma',
  comma: 'Comma',
  '.': 'Period',
  period: 'Period',
  dot: 'Period',
  '/': 'Slash',
  slash: 'Slash',

  // 数字小键盘运算符与控制键
  numpadadd: 'NumpadAdd',
  numadd: 'NumpadAdd',
  numpadsubtract: 'NumpadSubtract',
  numsub: 'NumpadSubtract',
  'num-': 'NumpadSubtract',
  numpadmultiply: 'NumpadMultiply',
  nummul: 'NumpadMultiply',
  'num*': 'NumpadMultiply',
  numpaddivide: 'NumpadDivide',
  numdiv: 'NumpadDivide',
  'num/': 'NumpadDivide',
  numpaddecimal: 'NumpadDecimal',
  numdec: 'NumpadDecimal',
  'num.': 'NumpadDecimal',
  numpadenter: 'NumpadEnter',
  numenter: 'NumpadEnter',
};

const CODE_DISPLAY_LABELS: Readonly<Record<string, string>> = {
  ControlLeft: 'Ctrl',
  ControlRight: 'RCtrl',
  ShiftLeft: 'Shift',
  ShiftRight: 'RShift',
  AltLeft: 'Alt',
  AltRight: 'AltGr',
  MetaLeft: 'Win',
  MetaRight: 'RWin',
  ContextMenu: 'Menu',
  Escape: 'Esc',
  Backspace: 'Backspace',
  Delete: 'Del',
  Insert: 'Ins',
  PageUp: 'PgUp',
  PageDown: 'PgDn',
  PrintScreen: 'PrtSc',
  CapsLock: 'Caps',
  ArrowUp: '↑',
  ArrowDown: '↓',
  ArrowLeft: '←',
  ArrowRight: '→',
  Backquote: '`',
  Minus: '-',
  Equal: '=',
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Comma: ',',
  Period: '.',
  Slash: '/',
  NumpadAdd: 'Num+',
  NumpadSubtract: 'Num-',
  NumpadMultiply: 'Num*',
  NumpadDivide: 'Num/',
  NumpadDecimal: 'Num.',
  NumpadEnter: 'NumEnter',
};

function clampDelayMs(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return 0;
  return Math.min(MAX_MACRO_STEP_DELAY_MS, Math.max(0, Math.round(value)));
}

function sanitizeCodeList(raw: unknown, maxLen = MAX_SHORTCUT_CODES): string[] {
  if (!Array.isArray(raw)) return [];
  const seen = new Set<string>();
  const codes: string[] = [];
  for (const entry of raw) {
    if (typeof entry !== 'string') continue;
    const trimmed = entry.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    codes.push(trimmed);
    if (codes.length >= maxLen) break;
  }
  return codes;
}

function sanitizeMacroStep(raw: unknown): MacroStep | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const record = raw as Record<string, unknown>;
  const delayMs = clampDelayMs(record.delayMs);

  if (record.kind === 'shortcut') {
    const codes = sanitizeCodeList(record.codes, MAX_SHORTCUT_CODES);
    if (codes.length === 0) return null;
    return { kind: 'shortcut', codes, delayMs };
  }

  if (record.kind === 'key') {
    if (typeof record.code !== 'string') return null;
    const code = record.code.trim();
    if (!code) return null;
    return { kind: 'key', code, delayMs };
  }

  if (record.kind === 'text') {
    if (typeof record.text !== 'string' || record.text.length === 0) return null;
    return { kind: 'text', text: record.text, delayMs };
  }

  return null;
}

function cloneNamedShortcut(item: NamedRemoteShortcut): NamedRemoteShortcut {
  if (item.kind === 'macro') {
    return {
      id: item.id,
      name: item.name,
      kind: 'macro',
      steps: (item.steps ?? []).map((step) =>
        step.kind === 'shortcut' ? { ...step, codes: [...step.codes] } : { ...step },
      ),
      ...(typeof item.builtin === 'boolean' ? { builtin: item.builtin } : {}),
    };
  }
  return {
    id: item.id,
    name: item.name,
    kind: 'shortcut',
    codes: [...(item.codes ?? [])],
    ...(typeof item.builtin === 'boolean' ? { builtin: item.builtin } : {}),
  };
}

/** 返回一份可安全修改的内置默认命名快捷键与宏列表深拷贝。 */
export function createDefaultNamedShortcuts(): NamedRemoteShortcut[] {
  return DEFAULT_NAMED_SHORTCUTS.map(cloneNamedShortcut);
}

/** 校验并清洗单条命名快捷键或宏记录；结构缺失或内容为空时返回 `null`。 */
export function sanitizeNamedShortcut(raw: unknown): NamedRemoteShortcut | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const record = raw as Record<string, unknown>;

  if (typeof record.id !== 'string') return null;
  const id = record.id.trim();
  if (!id) return null;

  if (typeof record.name !== 'string') return null;
  const name = record.name.trim().slice(0, MAX_SHORTCUT_NAME_LENGTH);
  if (!name) return null;

  const builtinField = typeof record.builtin === 'boolean' ? { builtin: record.builtin } : {};

  if (record.kind === 'shortcut') {
    const codes = sanitizeCodeList(record.codes, MAX_SHORTCUT_CODES);
    if (codes.length === 0) return null;
    return {
      id,
      name,
      kind: 'shortcut',
      codes,
      ...builtinField,
    };
  }

  if (record.kind === 'macro') {
    if (!Array.isArray(record.steps)) return null;
    const steps: MacroStep[] = [];
    for (const rawStep of record.steps) {
      const sanitizedStep = sanitizeMacroStep(rawStep);
      if (sanitizedStep) {
        steps.push(sanitizedStep);
        if (steps.length >= MAX_MACRO_STEPS) break;
      }
    }
    if (steps.length === 0) return null;
    return {
      id,
      name,
      kind: 'macro',
      steps,
      ...builtinField,
    };
  }

  return null;
}

function sanitizeNamedShortcutList(rawList: readonly unknown[]): NamedRemoteShortcut[] {
  const seenIds = new Set<string>();
  const cleaned: NamedRemoteShortcut[] = [];
  for (const entry of rawList) {
    const item = sanitizeNamedShortcut(entry);
    if (!item || seenIds.has(item.id)) continue;
    seenIds.add(item.id);
    cleaned.push(item);
    if (cleaned.length >= MAX_NAMED_SHORTCUTS) break;
  }
  return cleaned;
}

/** 从本地存储加载命名快捷键与宏；存储缺失或内容损坏时回退至默认列表。 */
export function loadNamedShortcuts(storage?: Pick<Storage, 'getItem'>): NamedRemoteShortcut[] {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(NAMED_SHORTCUTS_STORAGE_KEY);
    if (!raw) return createDefaultNamedShortcuts();
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return createDefaultNamedShortcuts();
    if (parsed.length === 0) return [];
    const cleaned = sanitizeNamedShortcutList(parsed);
    return cleaned.length > 0 ? cleaned : createDefaultNamedShortcuts();
  } catch {
    return createDefaultNamedShortcuts();
  }
}

/** 将清洗后的命名快捷键与宏列表持久化到本地存储。 */
export function saveNamedShortcuts(
  items: readonly NamedRemoteShortcut[],
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const cleaned = sanitizeNamedShortcutList(items);
    store?.setItem(NAMED_SHORTCUTS_STORAGE_KEY, JSON.stringify(cleaned));
  } catch {
    // 忽略受限存储环境写入异常。
  }
}

/** 新增或按 `id` 更新单条命名快捷键/宏，校验名称、有效内容与数量上限，返回不可变新列表。 */
export function upsertNamedShortcut(
  items: readonly NamedRemoteShortcut[],
  draft: NamedRemoteShortcut,
): { ok: true; items: NamedRemoteShortcut[] } | { ok: false; error: string } {
  if (!draft || typeof draft !== 'object') {
    return { ok: false, error: '无效的快捷键配置' };
  }
  if (typeof draft.id !== 'string' || !draft.id.trim()) {
    return { ok: false, error: '快捷键标识不能为空' };
  }
  if (typeof draft.name !== 'string' || !draft.name.trim()) {
    return { ok: false, error: '快捷键名称不能为空' };
  }
  if (draft.kind !== 'shortcut' && draft.kind !== 'macro') {
    return { ok: false, error: '不支持的快捷键类型' };
  }

  const sanitized = sanitizeNamedShortcut(draft);
  if (!sanitized) {
    return {
      ok: false,
      error: draft.kind === 'macro' ? '宏至少需要包含一个有效步骤' : '请至少设置一个有效按键',
    };
  }

  const existingIndex = items.findIndex((item) => item.id === sanitized.id);
  if (existingIndex >= 0) {
    const next = items.map((item, idx) => (idx === existingIndex ? sanitized : item));
    return { ok: true, items: next };
  }

  if (items.length >= MAX_NAMED_SHORTCUTS) {
    return {
      ok: false,
      error: `最多支持保存 ${MAX_NAMED_SHORTCUTS} 个命名快捷键与宏`,
    };
  }

  return { ok: true, items: [...items, sanitized] };
}

/** 按 `id` 删除指定命名快捷键或宏，返回不可变新列表。 */
export function deleteNamedShortcut(
  items: readonly NamedRemoteShortcut[],
  id: string,
): NamedRemoteShortcut[] {
  return items.filter((item) => item.id !== id);
}

/** 将命名快捷键与宏恢复为默认内置集合并写入存储。 */
export function restoreDefaultNamedShortcuts(
  storage?: Pick<Storage, 'setItem'>,
): NamedRemoteShortcut[] {
  const defaults = createDefaultNamedShortcuts();
  saveNamedShortcuts(defaults, storage);
  return defaults;
}

function parseSingleKeyToken(rawToken: string): string | null {
  const trimmed = rawToken.trim();
  if (!trimmed) return null;

  const lower = trimmed.toLowerCase();
  const alias = KEY_EXPRESSION_ALIASES[lower];
  if (alias) return alias;

  // 单字母 a-z 或标准 KeyA-KeyZ
  if (/^[a-z]$/i.test(trimmed)) {
    return `Key${trimmed.toUpperCase()}`;
  }
  const keyLetterMatch = /^key([a-z])$/i.exec(trimmed);
  if (keyLetterMatch) {
    return `Key${keyLetterMatch[1].toUpperCase()}`;
  }

  // 主键盘数字 0-9 或标准 Digit0-Digit9
  if (/^[0-9]$/.test(trimmed)) {
    return `Digit${trimmed}`;
  }
  const digitMatch = /^digit([0-9])$/i.exec(trimmed);
  if (digitMatch) {
    return `Digit${digitMatch[1]}`;
  }

  // 功能键 F1-F24
  const fnMatch = /^f([1-9]|1[0-9]|2[0-4])$/i.exec(trimmed);
  if (fnMatch) {
    return `F${fnMatch[1]}`;
  }

  // 数字小键盘 Numpad0-Numpad9 / Num0-Num9
  const numpadDigitMatch = /^(?:numpad|num)([0-9])$/i.exec(trimmed);
  if (numpadDigitMatch) {
    return `Numpad${numpadDigitMatch[1]}`;
  }

  return null;
}

/**
 * 将用户输入的友好组合键表达式（如 `Ctrl+Shift+S`、`Alt+F4`、`Win+D`、`Space`、`F5`）
 * 或原始 Web `KeyboardEvent.code` 串（如 `ControlLeft+KeyC`）解析为规范的 `KeyboardEvent.code[]`。
 * 若表达式为空或包含无法识别的键名，则返回空数组 `[]`。
 */
export function parseKeyCodesExpression(expr: string): string[] {
  if (typeof expr !== 'string') return [];
  const trimmed = expr.trim();
  if (!trimmed) return [];

  // 先将显式小键盘加号（Num+ / Numpad+）与独立加号键（如 Ctrl++）替换为规范记号，再按 '+' 拆分。
  const normalized = trimmed
    .replace(/(?:numpad|num)\s*\+/gi, 'NumpadAdd')
    .replace(/(^|\+)\s*\+(?=\s*($|\+))/g, '$1Equal');

  const rawParts = normalized.split('+');
  const seen = new Set<string>();
  const result: string[] = [];

  for (const part of rawParts) {
    const code = parseSingleKeyToken(part);
    if (!code) return [];
    if (!seen.has(code)) {
      seen.add(code);
      result.push(code);
    }
  }

  return result;
}

/** 将 Web `KeyboardEvent.code[]` 格式化为紧凑可读摘要（例如 `['ControlLeft', 'KeyC'] -> 'Ctrl+C'`）。 */
export function formatKeyCodesSummary(codes: readonly string[]): string {
  if (!Array.isArray(codes) || codes.length === 0) return '';
  return codes
    .map((code) => {
      if (CODE_DISPLAY_LABELS[code]) return CODE_DISPLAY_LABELS[code];
      if (/^Key[A-Z]$/.test(code)) return code.slice(3);
      if (/^Digit[0-9]$/.test(code)) return code.slice(5);
      if (/^Numpad[0-9]$/.test(code)) return `Num${code.slice(6)}`;
      return code;
    })
    .join('+');
}

function defaultAbortableWait(ms: number, signal?: AbortSignal): Promise<void> {
  const clamped = clampDelayMs(ms);
  if (clamped <= 0 || signal?.aborted) {
    return Promise.resolve();
  }
  return new Promise<void>((resolve) => {
    const onAbort = () => {
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort);
      resolve();
    }, clamped);
    signal?.addEventListener('abort', onAbort, { once: true });
  });
}

/**
 * 顺序执行命名快捷键或宏：
 * - `'shortcut'` 立即发送组合键并返回 `{ completed: true, stepsExecuted: 1 }`；
 * - `'macro'` 按步骤依次触发按键/组合键/文本并执行延时，在每步与等待前后均检测 `signal?.aborted`；
 * - 若中途被取消，立即调用 `callbacks.releaseAllKeys?.()` 并返回 `{ completed: false, stepsExecuted }`。
 */
export async function executeNamedShortcut(
  item: NamedRemoteShortcut,
  callbacks: MacroExecutorCallbacks,
  signal?: AbortSignal,
): Promise<{ completed: boolean; stepsExecuted: number }> {
  if (signal?.aborted) {
    callbacks.releaseAllKeys?.();
    return { completed: false, stepsExecuted: 0 };
  }

  if (item.kind === 'shortcut') {
    const codes = sanitizeCodeList(item.codes, MAX_SHORTCUT_CODES);
    if (codes.length === 0) {
      return { completed: false, stepsExecuted: 0 };
    }
    callbacks.sendShortcut([...codes]);
    return { completed: true, stepsExecuted: 1 };
  }

  const steps = item.steps ?? [];
  const waitFn = callbacks.wait ?? defaultAbortableWait;
  let stepsExecuted = 0;

  for (const step of steps) {
    if (signal?.aborted) {
      callbacks.releaseAllKeys?.();
      return { completed: false, stepsExecuted };
    }

    if (step.kind === 'key') {
      const code = step.code.trim();
      if (code) {
        callbacks.sendKeyEvent(code, true);
        callbacks.sendKeyEvent(code, false);
        stepsExecuted += 1;
      }
    } else if (step.kind === 'shortcut') {
      const codes = sanitizeCodeList(step.codes, MAX_SHORTCUT_CODES);
      if (codes.length > 0) {
        callbacks.sendShortcut([...codes]);
        stepsExecuted += 1;
      }
    } else if (step.kind === 'text') {
      if (step.text.length > 0) {
        callbacks.sendTextInput(step.text);
        stepsExecuted += 1;
      }
    }

    if (signal?.aborted) {
      callbacks.releaseAllKeys?.();
      return { completed: false, stepsExecuted };
    }

    const delayMs = clampDelayMs(step.delayMs);
    if (delayMs > 0) {
      try {
        await waitFn(delayMs, signal);
      } catch (err) {
        if (signal?.aborted) {
          callbacks.releaseAllKeys?.();
          return { completed: false, stepsExecuted };
        }
        throw err;
      }

      if (signal?.aborted) {
        callbacks.releaseAllKeys?.();
        return { completed: false, stepsExecuted };
      }
    }
  }

  return { completed: true, stepsExecuted };
}
