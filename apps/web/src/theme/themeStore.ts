/**
 * 亮/暗双主题语义令牌管理与平滑过渡模块。
 *
 * 职责：
 * - 定义统一的语义配色令牌（背景、文本、边框、强调色、状态色）；
 * - 独立持久化亮色与暗色两套配色，编辑非当前主题不隐式切换，重置仅影响所选主题；
 * - 对非法存储或不可用 `localStorage` 安全回退至默认值；
 * - 通过单一入口驱动整页主题平滑切换（优先 View Transition，回退 CSS 插值，
 *   并在系统要求减少动态效果时缩短而非取消过渡，连续切换始终收敛至最后一次选择）。
 */

export type ThemeMode = 'light' | 'dark';

export interface ThemeTokens {
  bgCanvas: string;
  bgSurface: string;
  bgElevated: string;
  textPrimary: string;
  textSecondary: string;
  borderSubtle: string;
  accentPrimary: string;
  statusOk: string;
  statusWarn: string;
  statusDanger: string;
}

export type ThemeTokenKey = keyof ThemeTokens;

export interface PersistedThemeState {
  mode: ThemeMode;
  themes: Record<ThemeMode, ThemeTokens>;
}

export const THEME_STORAGE_KEY = 'telekin.theme.v1';

export const THEME_TOKEN_VARS: Record<ThemeTokenKey, string> = {
  bgCanvas: '--bg-canvas',
  bgSurface: '--bg-surface',
  bgElevated: '--bg-elevated',
  textPrimary: '--text-primary',
  textSecondary: '--text-secondary',
  borderSubtle: '--border-subtle',
  accentPrimary: '--accent-primary',
  statusOk: '--status-ok',
  statusWarn: '--status-warn',
  statusDanger: '--status-danger',
};

export const THEME_TOKEN_KEYS: ThemeTokenKey[] = Object.keys(
  THEME_TOKEN_VARS,
) as ThemeTokenKey[];

export const DEFAULT_THEMES: Record<ThemeMode, ThemeTokens> = {
  light: {
    bgCanvas: '#f3f5f8',
    bgSurface: '#ffffff',
    bgElevated: '#e9eef5',
    textPrimary: '#0f172a',
    textSecondary: '#475569',
    borderSubtle: '#d5dde8',
    accentPrimary: '#1d4ed8',
    statusOk: '#0f9d58',
    statusWarn: '#d97706',
    statusDanger: '#dc2626',
  },
  dark: {
    bgCanvas: '#0c1118',
    bgSurface: '#131b26',
    bgElevated: '#1b2636',
    textPrimary: '#e6edf7',
    textSecondary: '#94a3b8',
    borderSubtle: '#263449',
    accentPrimary: '#38bdf8',
    statusOk: '#22c55e',
    statusWarn: '#f59e0b',
    statusDanger: '#f87171',
  },
};

const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/;

/** 派生 CSS 变量键名集合，供全局样式消费，避免组件样式硬编码对比色或阴影色。 */
export const DERIVED_THEME_VARS = {
  accentForeground: '--accent-foreground',
  mediaStageBg: '--media-stage-bg',
  shadowTint: '--shadow-tint',
  scrimBackdrop: '--scrim-backdrop',
} as const;

/** Computes WCAG 2.1 relative luminance from a valid six-digit sRGB color. */
function relativeLuminance(hex: string): number {
  const toLinear = (channel: number): number => {
    const srgb = channel / 255;
    return srgb <= 0.03928 ? srgb / 12.92 : ((srgb + 0.055) / 1.055) ** 2.4;
  };
  const r = parseInt(hex.slice(1, 3), 16);
  const g = parseInt(hex.slice(3, 5), 16);
  const b = parseInt(hex.slice(5, 7), 16);
  return 0.2126 * toLinear(r) + 0.7152 * toLinear(g) + 0.0722 * toLinear(b);
}

/** Computes the WCAG 2.1 contrast ratio between two relative luminances. */
function contrastRatio(l1: number, l2: number): number {
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

/** Selects the foreground with higher contrast, with dark as the invalid-input fallback. */
export function computeContrastColor(hex: string): string {
  const dark = '#09101d';
  const light = '#ffffff';
  if (!HEX_COLOR_RE.test(hex)) return dark;

  const luminance = relativeLuminance(hex);
  return contrastRatio(luminance, relativeLuminance(dark)) > contrastRatio(luminance, relativeLuminance(light))
    ? dark
    : light;
}

/**
 * 根据当前主题模式与语义令牌计算派生视觉变量（主按钮前景对比色、视频舞台底色与阴影遮罩）。
 */
export function computeDerivedThemeVars(
  mode: ThemeMode,
  tokens: ThemeTokens,
): Record<string, string> {
  return {
    [DERIVED_THEME_VARS.accentForeground]: computeContrastColor(tokens.accentPrimary),
    [DERIVED_THEME_VARS.mediaStageBg]: mode === 'dark' ? '#05070b' : '#0b1019',
    [DERIVED_THEME_VARS.shadowTint]:
      mode === 'dark' ? 'rgba(0, 0, 0, 0.34)' : 'rgba(15, 23, 42, 0.14)',
    [DERIVED_THEME_VARS.scrimBackdrop]:
      mode === 'dark' ? 'rgba(0, 0, 0, 0.56)' : 'rgba(15, 23, 42, 0.38)',
  };
}

/** 克隆默认配色状态，避免调用方误改常量对象。 */
export function createDefaultThemeState(): PersistedThemeState {
  return {
    mode: 'dark',
    themes: {
      light: { ...DEFAULT_THEMES.light },
      dark: { ...DEFAULT_THEMES.dark },
    },
  };
}

/** 校验并清洗单套主题令牌，缺失或非法值逐项回退到默认色值。 */
export function sanitizeThemeTokens(mode: ThemeMode, input: unknown): ThemeTokens {
  const base = { ...DEFAULT_THEMES[mode] };
  if (!input || typeof input !== 'object') {
    return base;
  }
  const record = input as Record<string, unknown>;
  for (const key of THEME_TOKEN_KEYS) {
    const candidate = record[key];
    if (typeof candidate === 'string' && HEX_COLOR_RE.test(candidate)) {
      base[key] = candidate.toLowerCase();
    }
  }
  return base;
}

/** 从 `localStorage` 安全读取主题状态；遇到损坏数据或存储异常时回退到默认值。 */
export function loadThemeState(storage?: Pick<Storage, 'getItem'>): PersistedThemeState {
  const fallback = createDefaultThemeState();
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    if (!store) {
      return fallback;
    }
    const raw = store.getItem(THEME_STORAGE_KEY);
    if (!raw) {
      return fallback;
    }
    const parsed = JSON.parse(raw) as Partial<PersistedThemeState> | null;
    if (!parsed || typeof parsed !== 'object') {
      return fallback;
    }
    const mode: ThemeMode = parsed.mode === 'light' || parsed.mode === 'dark' ? parsed.mode : 'dark';
    return {
      mode,
      themes: {
        light: sanitizeThemeTokens('light', parsed.themes?.light),
        dark: sanitizeThemeTokens('dark', parsed.themes?.dark),
      },
    };
  } catch {
    return fallback;
  }
}

/** 将主题状态安全写入 `localStorage`（忽略隐私模式等存储配额异常）。 */
export function saveThemeState(
  state: PersistedThemeState,
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    store?.setItem(THEME_STORAGE_KEY, JSON.stringify(state));
  } catch {
    // 浏览器禁用或写满存储时保持内存态运行，不阻断页面交互
  }
}

/** 立即将指定主题模式、语义令牌及派生变量写入根节点 CSS 变量。 */
export function applyThemeToDocument(mode: ThemeMode, tokens: ThemeTokens): void {
  if (typeof document === 'undefined') {
    return;
  }
  const root = document.documentElement;
  root.setAttribute('data-theme', mode);
  root.style.colorScheme = mode;
  for (const key of THEME_TOKEN_KEYS) {
    root.style.setProperty(THEME_TOKEN_VARS[key], tokens[key]);
  }
  const derived = computeDerivedThemeVars(mode, tokens);
  for (const [varName, value] of Object.entries(derived)) {
    root.style.setProperty(varName, value);
  }
}

let activeTransitionSeq = 0;
let fallbackTimerId: number | null = null;
let activeViewTransition: { skipTransition?: () => void } | null = null;

/**
 * 单一主题切换入口：执行全页平滑配色过渡。
 *
 * - 支持 View Transition 时优先使用根节点淡入淡出合成过渡，避免区域步调不一；
 * - 不支持时回退到 CSS 颜色属性插值过渡；
 * - 连续快速切换时主动取消上一轮过渡并始终收敛至最新目标状态，不遗留过渡标记。
 */
export function transitionThemeMode(
  mode: ThemeMode,
  tokens: ThemeTokens | (() => ThemeTokens),
  onCommit?: () => void,
): void {
  if (typeof document === 'undefined') {
    onCommit?.();
    return;
  }

  const seq = ++activeTransitionSeq;
  const root = document.documentElement;
  const reducedMotion =
    typeof window !== 'undefined' &&
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const durationMs = reducedMotion ? 160 : 300;
  root.style.setProperty('--theme-transition-ms', `${durationMs}ms`);

  if (fallbackTimerId !== null) {
    window.clearTimeout(fallbackTimerId);
    fallbackTimerId = null;
  }
  if (activeViewTransition?.skipTransition) {
    try {
      activeViewTransition.skipTransition();
    } catch {
      // 忽略已完成的过渡句柄
    }
    activeViewTransition = null;
  }

  const commit = () => {
    if (seq !== activeTransitionSeq) {
      return;
    }
    // A view transition can commit after settings have already changed its target tokens.
    applyThemeToDocument(mode, typeof tokens === 'function' ? tokens() : tokens);
    onCommit?.();
  };

  const docWithVT = document as Document & {
    startViewTransition?: (cb: () => void) => {
      ready: Promise<void>;
      updateCallbackDone: Promise<void>;
      finished: Promise<void>;
      skipTransition?: () => void;
    };
  };

  if (typeof docWithVT.startViewTransition === 'function') {
    root.removeAttribute('data-theme-transitioning');
    const vt = docWithVT.startViewTransition(() => {
      commit();
    });
    activeViewTransition = vt;
    // 捕获 skipTransition 导致的 AbortError，避免快速连切时产生未处理 Promise 拒绝
    vt.ready.catch(() => undefined);
    vt.updateCallbackDone.catch(() => undefined);
    vt.finished
      .catch(() => undefined)
      .finally(() => {
        if (seq === activeTransitionSeq) {
          activeViewTransition = null;
        }
      });
    return;
  }

  // CSS 颜色过渡回退路径
  root.setAttribute('data-theme-transitioning', 'true');
  commit();
  fallbackTimerId = window.setTimeout(() => {
    if (seq === activeTransitionSeq) {
      root.removeAttribute('data-theme-transitioning');
      fallbackTimerId = null;
    }
  }, durationMs + 40);
}
