/** 覆盖网页端主题、协议配置与远程视口的核心逻辑。 */

import { createElement, useState, type ComponentProps } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';

import qualityPresetsContract from '../../../../crates/telekin-protocol/quality-presets.json';
import {
  ADAPTIVE_QUALITY_COOLDOWN_MS,
  ADAPTIVE_QUALITY_MAX_DOWNSHIFTS,
  QUALITY_PRESETS,
  QUALITY_TIERS,
  applyFpsSelection,
  applyManualBitrateOverride,
  applyQualityTierSelection,
  clampPanOffset,
  computeAdaptiveTarget,
  computeMatchedDisplayMode,
  computeScaledVideoRect,
  computeTrackpadCursorStep,
  computeTransformedPointToNormalized,
  createAdaptiveQualityState,
  cursorShapeToCss,
  evaluateAdaptiveQuality,
  normalizeWheelDelta,
  resolveClampedStreamDisplay,
} from '../components/remote/RemoteInputMath';
import * as agentComponents from '../components/remote/RemoteAgentDrawer';
import { RemoteAgentDrawer, RemoteAgentTakeoverBanner } from '../components/remote/RemoteAgentDrawer';
import {
  RemoteViewport,
  computeContainedVideoRect,
  computeCursorTransformStyle,
  computeMobileVirtualCursorMetrics,
} from '../components/remote/RemoteViewport';
import { COPY } from '../copy/zhCN';
import {
  getWebCodecsCodecString,
  isProfileSupportedByClient,
  probeClientMediaCapabilities,
  type ClientMediaCapabilities,
} from '../media/MediaCodecProbe';
import {
  PENDING_FRAME_TIMEOUT_MS,
  MAX_PENDING_MEDIA_BYTES,
  MEDIA_FRAME_HEADER_LEN,
  MEDIA_FLAG_KEYFRAME,
  MEDIA_FLAG_YUV444,
  MEDIA_FLAG_HDR10,
  MediaFrameAssembler,
  parseMediaChunkHeader,
} from '../media/MediaFrameAssembler';
import { WebCodecsRenderer } from '../media/WebCodecsRenderer';
import { AuthView } from '../components/auth/AuthView';
import { StatePanel } from '../components/common/StatePanel';
import { DevicesView, type DevicesViewProps } from '../components/devices/DevicesView';
import { LocalHostPanel } from '../components/devices/LocalHostPanel';
import { FileTransferDrawer } from '../components/remote/FileTransferDrawer';
import { MobileRemotePanels } from '../components/remote/MobileRemoteControls';
import { RemoteDrawers, type RemoteDrawersProps } from '../components/remote/RemoteDrawers';
import { RemoteFloatingHud } from '../components/remote/RemoteFloatingHud';
import {
  DEFAULT_LOCAL_SHORTCUTS,
  formatComboForDisplay,
  formatKeyboardEventToCombo,
  matchLocalShortcut,
  normalizeShortcutCombo,
  sanitizeLocalShortcuts,
  updateShortcutBinding,
  validateShortcutBinding,
} from '../components/remote/RemoteShortcuts';
import { AppShell, type AppShellProps } from '../components/shell/AppShell';
import { SettingsView } from '../components/settings/SettingsView';
import {
  CONTROL_CHANNEL_LABEL,
  DEFAULT_SIGNALING_WS_URL,
  DESKTOP_DEFAULT_STREAM_CONFIG,
  ERROR_CODES,
  FILE_CHANNEL_LABEL,
  MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG,
  MOBILE_DEFAULT_STREAM_CONFIG,
  MOBILE_UNKNOWN_DEFAULT_STREAM_CONFIG,
  MOBILE_WIFI_DEFAULT_STREAM_CONFIG,
  QUALITY_BITRATE_SPEC,
  QUALITY_FPS_SPEC,
  QUALITY_TIER_SPECS,
  STREAM_CONFIG_SCHEMA_VERSION,
  clampNormalized,
  createDefaultClientSettings,
  createDefaultHostSecurityPrefs,
  createDefaultLocalHostSettings,
  createDefaultRemoteControlPrefs,
  createDefaultRemoteInputPreferences,
  detectMobileNetworkKind,
  effectiveBitrateFor,
  getOrCreateClientDeviceInfo,
  isAgentOwnershipMode,
  loadClientSettings,
  loadFavoriteHostIds,
  loadHostSecurityPrefs,
  loadLocalHostSettings,
  loadRecentHostIds,
  loadRemoteControlPrefs,
  loadRemoteInputPreferences,
  migrateClientSettingsV1ToV2,
  migrateLegacyPresetId,
  parseQualityTier,
  qualityFpsFactor,
  recordRecentHostId,
  resolveApiBaseUrl,
  resolveDefaultStreamConfig,
  resolveSignalingWsUrl,
  saveClientSettings,
  saveFavoriteHostIds,
  saveHostSecurityPrefs,
  saveLocalHostSettings,
  saveRemoteControlPrefs,
  saveRemoteInputPreferences,
  type AgentReportSnapshot,
  type AgentTaskReport,
  type BuiltinAgentTaskRequest,
  type ClientDeviceSummary,
  type ControlMessage,
  type ControlOwnershipMode,
  type ControlOwnershipState,
  type CursorShapeKind,
  type HostFeatureState,
  type HostSecurityPrefs,
  type HostSummary,
  type QualityTier,
  type RemoteControlPrefs,
  type RemoteInputPreferences,
  type SessionConsentState,
} from '../protocol/messages';
import {
  AuthApiError, confirmPasswordReset, loginAccount, registerAccount, requestPasswordReset, requestRegisterCode,
} from '../rtc/authApi';
import {
  RemoteSessionController,
  encodeFileChunkPacket,
  type FileTransferItem,
  type SendableFile,
} from '../rtc/remoteSession';
import {
  DEFAULT_THEMES,
  DERIVED_THEME_VARS,
  computeContrastColor,
  computeDerivedThemeVars,
  THEME_STORAGE_KEY,
  loadThemeState,
  sanitizeThemeTokens,
} from '../theme/themeStore';

// AuthView starts on login. Render its register state with the server renderer used by this suite.
vi.mock('react', async (importOriginal) => {
  const react = await importOriginal<typeof import('react')>();
  return { ...react, useState: vi.fn(react.useState) };
});

const accountUser = {
  user_id: 'user-1', email: 'user@example.test', display_name: 'Telekin User', created_at_ms: 1,
};

describe('themeStore', () => {
  it.each([
    ['#38bdf8', '#09101d'],
    ['#facc15', '#09101d'],
    ['#1d4ed8', '#ffffff'],
    ['#1e1b4b', '#ffffff'],
    ['invalid', '#09101d'],
  ])('chooses a contrast color for %s', (accent, expected) => {
    expect(computeContrastColor(accent)).toBe(expected);
  });

  // WCAG 2.1 reference contrasts for the midtone are 6.116:1 with dark ink and 3.112:1 with white.
  it.each([
    ['#929292', '#09101d'],
    ['#1e3a8a', '#ffffff'],
    ['#38bdf8', '#09101d'],
  ])('chooses the foreground with higher WCAG contrast on %s', (accent, expected) => {
    expect(computeContrastColor(accent)).toBe(expected);
  });

  it.each(['light', 'dark'] as const)('derives all four CSS variables for %s mode', (mode) => {
    const vars = computeDerivedThemeVars(mode, DEFAULT_THEMES[mode]);
    expect(Object.keys(vars).sort()).toEqual(Object.values(DERIVED_THEME_VARS).sort());
    for (const value of Object.values(vars)) {
      expect(value.trim()).not.toBe('');
    }
  });

  it('falls back safely on invalid storage or corrupted hex values', () => {
    const brokenStorage = {
      getItem: () => '{not valid json',
    };
    const state = loadThemeState(brokenStorage);
    expect(state.mode).toBe('dark');
    expect(state.themes.dark).toEqual(DEFAULT_THEMES.dark);
    expect(state.themes.light).toEqual(DEFAULT_THEMES.light);

    const sanitized = sanitizeThemeTokens('light', {
      accentPrimary: '#ff00aa',
      bgCanvas: 'javascript:alert(1)',
    });
    expect(sanitized.accentPrimary).toBe('#ff00aa');
    expect(sanitized.bgCanvas).toBe(DEFAULT_THEMES.light.bgCanvas);
  });

  it('preserves independent light and dark overrides on load', () => {
    const store = new Map<string, string>();
    store.set(
      THEME_STORAGE_KEY,
      JSON.stringify({
        mode: 'light',
        themes: {
          light: { ...DEFAULT_THEMES.light, accentPrimary: '#112233' },
          dark: { ...DEFAULT_THEMES.dark, accentPrimary: '#445566' },
        },
      }),
    );
    const loaded = loadThemeState({ getItem: (k) => store.get(k) ?? null });
    expect(loaded.mode).toBe('light');
    expect(loaded.themes.light.accentPrimary).toBe('#112233');
    expect(loaded.themes.dark.accentPrimary).toBe('#445566');
  });
});

describe('protocol configuration', () => {
  it.each(ERROR_CODES)('provides non-empty localized copy for %s', (code) => {
    expect(COPY.errors[code]?.trim()).toMatch(/\S/);
  });

  it('trims and respects explicitly configured signaling URLs', () => {
    expect(resolveSignalingWsUrl('  wss://remote.example.com/custom/ws  ')).toBe(
      'wss://remote.example.com/custom/ws',
    );
  });

  it('uses the built-in default VPS signaling endpoint when the configured URL is blank', () => {
    expect(resolveSignalingWsUrl('')).toBe(DEFAULT_SIGNALING_WS_URL);
    expect(resolveSignalingWsUrl('  \t')).toBe(DEFAULT_SIGNALING_WS_URL);
    expect(resolveApiBaseUrl('')).toBe('https://remote.wsnbb.shop');
  });

  it('derives REST API base URL cleanly from signaling WebSocket URL', () => {
    expect(resolveApiBaseUrl('wss://remote.example.com/ws')).toBe('https://remote.example.com');
    expect(resolveApiBaseUrl('ws://127.0.0.1:9000/ws')).toBe('http://127.0.0.1:9000');
  });
});

describe('native signaling configuration & login/settings boundary', () => {
  it('defaults to the built-in VPS server on Tauri and still allows custom overrides', () => {
    vi.stubGlobal('window', { __TAURI_INTERNALS__: {}, location: new URL('http://tauri.localhost') });
    try {
      expect(resolveSignalingWsUrl('  ')).toBe(DEFAULT_SIGNALING_WS_URL);
      expect(resolveApiBaseUrl('  ')).toBe('https://remote.wsnbb.shop');
      expect(resolveSignalingWsUrl('  wss://example.com:8443/custom/ws  ')).toBe('wss://example.com:8443/custom/ws');
      expect(resolveApiBaseUrl('  wss://example.com:8443/custom/ws  ')).toBe('https://example.com:8443');
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('hides signaling server input on login view and exposes it in settings view', () => {
    const authMarkup = renderToStaticMarkup(
      createElement(AuthView, {
        signalingUrl: DEFAULT_SIGNALING_WS_URL,
        clientName: 'Test Client',
        themeMode: 'dark',
        onToggleThemeMode: () => {},
        onAuthenticated: () => {},
      }),
    );
    expect(authMarkup).not.toContain('auth-server-url');
    expect(authMarkup).toContain('auth-forgot-password-btn');

    const settingsMarkup = renderToStaticMarkup(
      createElement(SettingsView, {
        settings: createDefaultClientSettings(),
        onSaveSettings: () => {},
        themeState: { mode: 'dark', themes: DEFAULT_THEMES },
        onSwitchActiveTheme: () => {},
        onUpdateThemeToken: () => {},
        onResetTheme: () => {},
      }),
    );
    expect(settingsMarkup).toContain('set-signaling-url');
    expect(settingsMarkup).toContain(DEFAULT_SIGNALING_WS_URL);
  });

  it('renders the registration verification controls without a signaling server field', () => {
    vi.mocked(useState).mockReturnValueOnce(['register', vi.fn()]);
    const markup = renderToStaticMarkup(createElement(AuthView, {
      signalingUrl: DEFAULT_SIGNALING_WS_URL,
      clientName: 'Test Client',
      themeMode: 'dark',
      onToggleThemeMode: vi.fn(),
      onAuthenticated: vi.fn(),
    }));
    expect(markup).toMatch(/aria-selected="true"[^>]*data-testid="auth-tab-register"/);
    expect(markup).toContain('data-testid="auth-register-code-input"');
    expect(markup).toContain('data-testid="auth-send-register-code-btn"');
    expect(markup).not.toContain('auth-server-url');
  });

  it('sends the registration email and includes the verification code and device when registering', async () => {
    const apiBase = 'https://example.test';
    const device = {
      device_id: 'dev-android', display_name: 'iQOO Neo10 Pro+', os: 'android', device_kind: 'mobile', linked_host_id: null,
    } as const;
    const fetchMock = vi.fn()
      .mockResolvedValueOnce(Response.json({ cooldown_secs: 60, expires_in_secs: 600 }))
      .mockResolvedValueOnce(Response.json({ access_token: 'test-access-token', user: accountUser }));
    vi.stubGlobal('fetch', fetchMock);
    try {
      await expect(requestRegisterCode(apiBase, ` ${accountUser.email} `)).resolves.toEqual({ cooldownSecs: 60, expiresInSecs: 600 });
      await expect(registerAccount(apiBase, {
        email: ` ${accountUser.email} `, password: 'Password123', displayName: ' Test User ', code: ' 012345 ', device,
      })).resolves.toEqual({ accessToken: 'test-access-token', user: accountUser });
      expect(fetchMock.mock.calls.map(([url, request]) => [url, request.method, JSON.parse(request.body)])).toEqual([
        [`${apiBase}/api/auth/register/code`, 'POST', { email: accountUser.email }],
        [`${apiBase}/api/auth/register`, 'POST', {
          email: accountUser.email, password: 'Password123', display_name: 'Test User', code: '012345', device,
        }],
      ]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('aborts hung auth requests on timeout and surfaces the target host', async () => {
    const fetchMock = vi.fn(
      (_input: unknown, init?: RequestInit) =>
        new Promise<Response>((_resolve, reject) => {
          init?.signal?.addEventListener('abort', () => {
            reject(new DOMException('Aborted', 'AbortError'));
          });
        }),
    );
    vi.stubGlobal('fetch', fetchMock);
    try {
      await expect(
        loginAccount(
          'https://remote.wsnbb.shop',
          { email: 'a@example.com', password: 'Password123' },
          30,
        ),
      ).rejects.toMatchObject({
        name: 'Error',
        code: 'network',
        message: expect.stringContaining('https://remote.wsnbb.shop'),
      } satisfies Partial<AuthApiError>);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('calls password reset request and confirm endpoints with trimmed payloads', async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ ok: true, cooldown_secs: 60, expires_in_secs: 600 }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        }),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ ok: true }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        }),
      );
    vi.stubGlobal('fetch', fetchMock);
    try {
      const req = await requestPasswordReset('https://remote.wsnbb.shop', '  user@example.com  ');
      expect(req).toEqual({ cooldownSecs: 60, expiresInSecs: 600 });
      await confirmPasswordReset('https://remote.wsnbb.shop', {
        email: '  user@example.com ',
        code: ' 123456 ',
        newPassword: 'NewPassword123',
      });
      expect(fetchMock).toHaveBeenNthCalledWith(
        1,
        'https://remote.wsnbb.shop/api/auth/password-reset/request',
        expect.objectContaining({ method: 'POST' }),
      );
      expect(fetchMock).toHaveBeenNthCalledWith(
        2,
        'https://remote.wsnbb.shop/api/auth/password-reset/confirm',
        expect.objectContaining({ method: 'POST' }),
      );
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe('local host settings', () => {
  it.each([true, false])('round-trips host preferences with autoHostOnLogin=%s', (autoHostOnLogin) => {
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => { values.set(key, value); },
    };
    const settings = {
      hostId: 'studio-pc',
      displayName: 'Studio PC',
      fps: 60,
      bitrateKbps: 8000,
      maxWidth: 0,
      monitorIndex: 1,
      encoder: 'qsv',
      audioEnabled: false,
      clipboardEnabled: false,
      ffmpegPath: 'ffmpeg.exe',
      minimizeToTray: false,
      autoHostOnLogin,
    } as const;
    saveLocalHostSettings(settings, storage);
    expect(values.has('telekin.localHost.v1')).toBe(true);
    expect(loadLocalHostSettings(storage)).toEqual(settings);
  });

  it('falls back for corrupt or unavailable storage and invalid individual fields', () => {
    const defaults = createDefaultLocalHostSettings();
    expect(defaults.autoHostOnLogin).toBe(true);
    expect(loadLocalHostSettings({ getItem: () => '{invalid' })).toEqual(defaults);
    expect(loadLocalHostSettings({ getItem: () => { throw new Error('storage disabled'); } })).toEqual(defaults);
    expect(loadLocalHostSettings({
      getItem: () => JSON.stringify({ hostId: 'studio-pc', encoder: 'unsupported', fps: -1, minimizeToTray: 'false' }),
    })).toEqual({ ...defaults, hostId: 'studio-pc' });
  });

  it('provides localized copy for the host panel controls, states, and alerts', () => {
    const keys: Array<keyof typeof COPY.localHost> = [
      'sectionTitle', 'sectionDesc', 'statusStopped', 'statusConnecting', 'statusOnline',
      'statusControlling', 'statusError', 'startAction', 'startingAction', 'stopAction', 'stoppingAction',
      'reprobeAction', 'advancedToggle', 'advancedClose', 'displayNameLabel', 'hostIdLabel',
      'encoderLabel', 'encoderAuto', 'encoderAmf', 'encoderNvenc', 'encoderQsv', 'encoderMf',
      'encoderX264', 'fpsLabel', 'bitrateLabel', 'maxWidthLabel', 'ffmpegPathLabel',
      'ffmpegPathPlaceholder', 'autoHostToggle', 'audioToggle', 'clipboardToggle', 'trayToggle', 'ffmpegReadyPrefix',
      'ffmpegMissingTitle', 'ffmpegMissingHint', 'controlledByPrefix', 'monitorsCountSuffix',
      'startFailedFallback', 'stopFailedFallback', 'serverUrlMissing',
    ];
    for (const key of keys) expect(COPY.localHost[key]).toMatch(/\S/);
  });
});

describe('client device identity', () => {
  it('persists a generated device ID and classifies Android mobile and Windows desktop', async () => {
    // Independent module instances model a page reload and avoid reusing the in-memory ID.
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => { values.set(key, value); },
    };
    vi.stubGlobal('window', { localStorage: storage });
    vi.stubGlobal('screen', { width: 412, height: 915 });
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Linux; Android 15; iQOO Neo10 Pro+ Build/TEST) Mobile' });
    try {
      const android = getOrCreateClientDeviceInfo({ platformOs: 'web', isTauri: false });
      expect(android).toMatchObject({ os: 'android', device_kind: 'mobile', display_name: 'iQOO Neo10 Pro+' });
      expect(android.device_id).toMatch(/^dev-[a-f0-9]{12}$/);
      expect(values.get('telekin.deviceId.v1')).toBe(android.device_id);

      vi.resetModules();
      const reloaded = await import('../protocol/messages');
      vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)' });
      const windows = reloaded.getOrCreateClientDeviceInfo({
        platformOs: 'windows', isTauri: true, customName: 'BJY', linkedHostId: 'bjy-pc',
      });
      expect(windows).toEqual({
        device_id: android.device_id, display_name: 'BJY', os: 'windows', device_kind: 'desktop', linked_host_id: 'bjy-pc',
      });
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

const bjyHost: HostSummary = {
  host_id: 'bjy-pc', display_name: 'BJY', online: true, monitors: [],
  capabilities: { video_codecs: ['h264'], audio: true, clipboard: true, max_fps: 60 },
  bound_at_ms: 1, last_seen_ms: 2, active_session: false,
};
const bjyClient: ClientDeviceSummary = {
  device_id: 'dev-bjy', display_name: 'BJY Windows Client', device_kind: 'desktop', os: 'windows',
  online: true, bound_at_ms: 1, last_seen_ms: 2, linked_host_id: bjyHost.host_id,
};
const androidPhone: ClientDeviceSummary = {
  device_id: 'dev-iqoo', display_name: 'iQOO Neo10 Pro+', device_kind: 'mobile', os: 'android',
  online: true, bound_at_ms: 1, last_seen_ms: 2,
};

function renderDevices(props: Partial<DevicesViewProps> = {}) {
  return renderToStaticMarkup(createElement(DevicesView, {
    user: accountUser, signalingWsUrl: DEFAULT_SIGNALING_WS_URL, hosts: [bjyHost], clientDevices: [bjyClient, androidPhone],
    currentDeviceId: bjyClient.device_id, localHostId: bjyHost.host_id, selfControllingHostId: null,
    accountActiveHostId: null, pendingSwitchHostId: null, signalingConnected: true, isConnecting: false, errorMessage: null,
    onRefresh: vi.fn(), onConnect: vi.fn(), onCancelSwitch: vi.fn(), onEnterSession: vi.fn(),
    onDisconnectActive: vi.fn(), onUnbind: vi.fn(), canHostDesktop: true,
    ...props,
  }));
}

describe('grouped device directory', () => {
  it('renders one local computer and the Android device in their own expanded groups', () => {
    const markup = renderDevices();
    const [computers, mobiles] = markup.split(COPY.devices.groupMobileTablet);
    expect(markup).toContain(`<h1>${COPY.devices.allDevicesTitle}</h1>`);
    expect(markup.match(/class="device-group-toggle" aria-expanded="true"/g)).toHaveLength(2);
    expect(computers).toContain(`${COPY.devices.groupComputers} <span class="device-group-count">1</span>`);
    expect(computers).toContain('data-testid="host-card-bjy-pc"');
    expect(computers).toContain('class="local-machine-tag">本机');
    expect(computers).toContain('data-testid="device-info-bjy-pc"');
    expect(computers).not.toContain('data-testid="connect-host-bjy-pc"');
    expect(markup).not.toContain('BJY Windows Client');
    expect(mobiles).toContain('<span class="device-group-count">1</span>');
    expect(mobiles).toContain('data-testid="client-device-card-dev-iqoo"');
    expect(mobiles).toContain('iQOO Neo10 Pro+');
    expect(mobiles).toContain('data-testid="device-info-dev-iqoo"');
    expect(markup).not.toContain('local-host-toggle-btn');
    expect(markup).not.toContain('class="surface-card bind-guide-panel"');
  });

  it('shows a synthetic local computer before its first connection and merges its linked client', () => {
    const markup = renderDevices({
      hosts: [], localHostId: null,
      localHostSettings: { ...createDefaultLocalHostSettings(), hostId: bjyHost.host_id, displayName: 'BJY' },
    });
    expect(markup).toContain('data-testid="host-card-bjy-pc"');
    expect(markup).toContain('data-testid="host-status-bjy-pc"');
    expect(markup).toContain(COPY.devices.pausedShort);
    expect(markup).toContain('class="local-machine-tag">本机');
    expect(markup).not.toContain('data-testid="client-device-card-dev-bjy"');
  });

  it('offers a connection from an Android device and marks the Android device as current', () => {
    const markup = renderDevices({ canHostDesktop: false, currentDeviceId: androidPhone.device_id, localHostId: null });
    const [computers, mobiles] = markup.split(COPY.devices.groupMobileTablet);
    expect(computers).toContain('data-testid="connect-host-bjy-pc"');
    expect(computers).not.toContain('class="local-machine-tag"');
    expect(mobiles).toContain('class="local-machine-tag">本机');
    expect(markup).not.toContain('data-testid="client-device-card-dev-bjy"');
  });

  it('keeps occupied and controlled hosts out of the connection actions', () => {
    const occupied = renderDevices({ canHostDesktop: false, hosts: [{ ...bjyHost, active_session: true }] });
    expect(occupied).toContain('data-testid="occupied-host-bjy-pc"');
    expect(occupied).not.toContain('data-testid="connect-host-bjy-pc"');
    const controlled = renderDevices({ canHostDesktop: false, selfControllingHostId: bjyHost.host_id });
    expect(controlled).toContain('data-testid="enter-host-bjy-pc"');
    expect(controlled).toContain('data-testid="disconnect-host-bjy-pc"');
    expect(controlled).not.toContain('data-testid="connect-host-bjy-pc"');
  });

  it('opens the local host parameters by default when embedded', () => {
    const markup = renderToStaticMarkup(createElement(LocalHostPanel, {
      embedded: true, settings: createDefaultLocalHostSettings(), onChangeSettings: vi.fn(),
    }));
    expect(markup).toContain('class="local-host-panel local-host-panel-embedded"');
    expect(markup).toContain('data-testid="local-host-config-toggle"');
    expect(markup).toContain(COPY.localHost.autoHostToggle);
  });
});

function renderShell(props: Partial<AppShellProps> = {}) {
  return renderToStaticMarkup(createElement(AppShell, {
    user: accountUser, activeTab: 'devices', onSelectTab: vi.fn(), signalingStatus: 'connected',
    onlineHostCount: 1, hasActiveSession: false, themeMode: 'dark', onToggleThemeMode: vi.fn(),
    onLogout: vi.fn(), children: 'Content', ...props,
  }));
}

describe('application navigation', () => {
  it('renders the slim rail and compact tabs with theme and account controls', () => {
    const markup = renderShell();
    expect(markup).toContain('class="app-rail mobile-topbar"');
    expect(markup).toContain('class="mobile-tab-bar"');
    expect(markup).toContain('data-immersive-session="false"');
    expect(markup).toContain('data-testid="sidebar-theme-toggle"');
    expect(markup).toContain('data-testid="sidebar-account-btn"');
    expect(markup).toContain('class="rail-count">1');
    expect(markup).not.toContain('data-testid="sidebar-logout-btn"');
  });

  it('sets the compact chrome visibility hook for immersive remote sessions', () => {
    const markup = renderShell({ activeTab: 'session', hasActiveSession: true, immersiveSession: true });
    expect(markup).toContain('data-immersive-session="true"');
    expect(markup).toContain('class="main-canvas-frame page-scroll remote-full-bleed"');
    expect(markup).toContain('class="nav-live-dot status-dot"');
    expect(markup).toContain('>Content</main>');
  });
});

describe('viewport coordinate mapping', () => {
  it('computes letterbox rect accurately for wider and taller containers', () => {
    // 16:9 视频放在更宽容器内 -> 左右黑边
    const pillar = computeContainedVideoRect(1000, 450, 1920, 1080);
    expect(Math.round(pillar.width)).toBe(800);
    expect(Math.round(pillar.height)).toBe(450);
    expect(Math.round(pillar.left)).toBe(100);
    expect(pillar.top).toBe(0);

    // 16:9 视频放在竖屏手机容器内 -> 上下黑边
    const letter = computeContainedVideoRect(400, 800, 1920, 1080);
    expect(Math.round(letter.width)).toBe(400);
    expect(Math.round(letter.height)).toBe(225);
    expect(letter.left).toBe(0);
    expect(Math.round(letter.top)).toBe(288);
  });

  it('clamps out-of-bounds and NaN normalized values safely', () => {
    expect(clampNormalized(-0.2)).toBe(0);
    expect(clampNormalized(1.8)).toBe(1);
    expect(clampNormalized(Number.NaN)).toBe(0);
    expect(clampNormalized(0.35)).toBe(0.35);
  });
});

describe('remote input math', () => {
  it.each([
    ['desktop', [1440, 900, 1], { width: 1440, height: 900, refreshHz: 60 }],
    ['HiDPI desktop at 120 Hz', [1440, 900, 2, 120], { width: 2880, height: 1800, refreshHz: 120 }],
    ['mobile landscape', [844, 390, 2], { width: 1688, height: 780, refreshHz: 60 }],
    ['mobile landscape below the minimum height', [844, 390, 1], { width: 844, height: 480, refreshHz: 60 }],
    ['odd pixel dimensions', [1365, 767, 1], { width: 1364, height: 766, refreshHz: 60 }],
  ] as const)('matches the client display mode for %s', (_label, args, expected) => {
    const [width, height, dpr, preferredHz] = args;
    expect(computeMatchedDisplayMode(width, height, dpr, preferredHz)).toStrictEqual(expected);
  });
  it.each([
    ['fit', { left: 0, top: 100, width: 400, height: 200 }],
    ['fill', { left: -200, top: 0, width: 800, height: 400 }],
    ['native', { left: -400, top: -100, width: 1200, height: 600 }],
  ] as const)('centers the video rectangle in %s mode', (mode, expected) => {
    expect(computeScaledVideoRect(400, 400, 1200, 600, mode)).toEqual(expected);
  });

  it('centers smaller native video at its original dimensions', () => {
    expect(computeScaledVideoRect(400, 400, 200, 100, 'native')).toEqual({
      left: 100, top: 150, width: 200, height: 100,
    });
  });

  it('clears pan at unit zoom', () => {
    expect(clampPanOffset(125, -90, 400, 300, 1)).toEqual({ x: 0, y: 0 });
  });

  it('preserves valid pan and bounds both axes at double zoom', () => {
    expect(clampPanOffset(100, -75, 400, 300, 2)).toEqual({ x: 100, y: -75 });
    expect(clampPanOffset(-300, 180, 400, 300, 2)).toEqual({ x: -200, y: 150 });
    expect(clampPanOffset(300, -180, 400, 300, 2)).toEqual({ x: 200, y: -150 });
  });

  it('falls back safely for NaN pan and zoom', () => {
    expect(clampPanOffset(NaN, -75, 400, 300, 2)).toEqual({ x: 0, y: -75 });
    expect(clampPanOffset(100, NaN, 400, 300, 2)).toEqual({ x: 100, y: 0 });
    expect(clampPanOffset(100, -75, 400, 300, NaN)).toEqual({ x: 0, y: 0 });
  });

  it.each([
    ['center', 340, 375, { x: 0.5, y: 0.5 }],
    ['top-left edge', -60, 175, { x: 0, y: 0 }],
    ['bottom-right edge', 740, 575, { x: 1, y: 1 }],
    ['interior point', 140, 475, { x: 0.25, y: 0.75 }],
  ] as const)('maps the %s after zoom and pan in a letterboxed viewport', (_, x, y, expected) => {
    const stage = { left: 100, top: 200, width: 400, height: 400 };
    expect(computeTransformedPointToNormalized(x, y, stage, 800, 400, 'fit', 2, 40, -25))
      .toEqual(expected);
  });

  it.each([
    ['pixel', 0, { deltaX: 3, deltaY: -6 }],
    ['line', 1, { deltaX: 100, deltaY: -200 }],
    ['page', 2, { deltaX: 900, deltaY: -1800 }],
  ] as const)('normalizes %s wheel deltas on both axes', (_, mode, expected) => {
    expect(normalizeWheelDelta(2.5, -5, mode)).toEqual(expected);
  });

  it('handles NaN wheel input without losing the other axis', () => {
    expect(normalizeWheelDelta(NaN, -5, 1)).toEqual({ deltaX: 0, deltaY: -200 });
    expect(normalizeWheelDelta(2.5, NaN, 2)).toEqual({ deltaX: 900, deltaY: 0 });
    expect(normalizeWheelDelta(2.5, -5, NaN)).toEqual({ deltaX: 3, deltaY: -6 });
  });

  it('lists quality tiers in increasing quality order within protocol limits (without nativeHighFps)', () => {
    expect(QUALITY_TIERS.map(({ id }) => id)).toEqual(['smooth', 'hd', 'qhd', 'native']);
    expect(QUALITY_PRESETS.map(({ id }) => id)).toEqual(['smooth', 'hd', 'qhd', 'native']);
    expect(QUALITY_PRESETS.some(({ id }) => (id as string) === 'nativeHighFps')).toBe(false);
    for (const { fps, bitrateKbps } of QUALITY_PRESETS) {
      expect(Number.isInteger(fps)).toBe(true);
      expect(fps).toBeGreaterThanOrEqual(5);
      expect(fps).toBeLessThanOrEqual(120);
      expect(Number.isInteger(bitrateKbps)).toBe(true);
      expect(bitrateKbps).toBeGreaterThanOrEqual(300);
      expect(bitrateKbps).toBeLessThanOrEqual(50_000);
    }
  });
});

describe('remote cursor shape mapping', () => {
  // The exhaustive table also requires a mapping for any new protocol cursor kind.
  const expectedCursors = {
    default: 'default',
    text: 'text',
    pointer: 'pointer',
    move: 'move',
    wait: 'wait',
    progress: 'progress',
    crosshair: 'crosshair',
    ew_resize: 'ew-resize',
    ns_resize: 'ns-resize',
    nwse_resize: 'nwse-resize',
    nesw_resize: 'nesw-resize',
    not_allowed: 'not-allowed',
    hidden: 'none',
  } satisfies Record<CursorShapeKind, string>;

  it.each(Object.keys(expectedCursors) as CursorShapeKind[])('maps %s to its CSS cursor', (shape) => {
    expect(cursorShapeToCss(shape)).toBe(expectedCursors[shape]);
  });
});

describe('weak-network adaptive quality', () => {
  const userTarget = { fps: 60, bitrateKbps: 15_000, maxWidth: 2560 };
  const lossyTick = { packetsLostDelta: 20, rttMs: 40, videoFps: 60 };
  const slowTick = { packetsLostDelta: 0, rttMs: 220, videoFps: 18 };
  const cleanTick = { packetsLostDelta: 0, rttMs: 40, videoFps: 60 };

  it('requires three consecutive bad ticks before reducing the stream target', () => {
    let state = createAdaptiveQualityState();
    const samples = [lossyTick, lossyTick, cleanTick, lossyTick, lossyTick];
    for (const [index, sample] of samples.entries()) {
      const decision = evaluateAdaptiveQuality(state, sample, userTarget, index * 1000);
      expect(decision).toMatchObject({ changed: false, nextState: { level: 0 }, isDegraded: false });
      expect(decision.target).toEqual(userTarget);
      state = decision.nextState;
    }
    const decision = evaluateAdaptiveQuality(state, lossyTick, userTarget, 5000);
    expect(decision).toMatchObject({
      changed: true, direction: 'down', isDegraded: true,
      nextState: { level: 1, lastChangeAtMs: 5000, downshiftCount: 1 },
    });
    expect(decision.target.fps).toBeLessThan(userTarget.fps);
    expect(decision.target.bitrateKbps).toBeLessThan(userTarget.bitrateKbps);
    expect(decision.target.maxWidth).toBeLessThanOrEqual(1920);
  });

  it('blocks a second downshift until the cooldown expires and caps degradation at level two', () => {
    expect(ADAPTIVE_QUALITY_COOLDOWN_MS).toBe(10_000);
    let state = createAdaptiveQualityState();
    for (const nowMs of [0, 1000, 2000]) {
      state = evaluateAdaptiveQuality(state, slowTick, userTarget, nowMs).nextState;
    }
    for (const elapsed of [1000, 2000, 3000, 9999]) {
      const decision = evaluateAdaptiveQuality(state, slowTick, userTarget, 2000 + elapsed);
      expect(decision).toMatchObject({ changed: false, nextState: { level: 1 } });
      state = decision.nextState;
    }
    let decision = evaluateAdaptiveQuality(state, slowTick, userTarget, 12_000);
    expect(decision).toMatchObject({ changed: true, direction: 'down', nextState: { level: 2 }, isDegraded: true });
    expect(decision.target.maxWidth).toBeLessThanOrEqual(1280);
    expect(decision.target.fps).toBeLessThanOrEqual(24);
    const cappedTarget = decision.target;
    for (const nowMs of [22_000, 23_000, 24_000]) {
      decision = evaluateAdaptiveQuality(decision.nextState, lossyTick, userTarget, nowMs);
      expect(decision).toMatchObject({ changed: false, nextState: { level: 2 }, isDegraded: true });
      expect(decision.target).toEqual(cappedTarget);
    }
  });

  it('recovers one level per ten consecutive clean ticks after cooldown', () => {
    let state = { ...createAdaptiveQualityState(), level: 2, lastChangeAtMs: 0 };
    for (const level of [2, 1]) {
      const start = state.lastChangeAtMs + ADAPTIVE_QUALITY_COOLDOWN_MS;
      for (let tick = 0; tick < 9; tick += 1) {
        const decision = evaluateAdaptiveQuality(state, cleanTick, userTarget, start + tick * 1000);
        expect(decision).toMatchObject({ changed: false, nextState: { level }, isDegraded: true });
        state = decision.nextState;
      }
      const recoveredLevel = level - 1;
      const decision = evaluateAdaptiveQuality(state, cleanTick, userTarget, start + 9000);
      expect(decision).toMatchObject({
        changed: true,
        direction: 'up',
        nextState: { level: recoveredLevel },
        isDegraded: recoveredLevel > 0,
      });
      expect(decision.target).toEqual(computeAdaptiveTarget(userTarget, recoveredLevel));
      if (recoveredLevel === 0) expect(decision.target).toEqual(userTarget);
      state = decision.nextState;
    }
  });

  it('suppresses a fourth downshift even after recovering between each reduction', () => {
    expect(ADAPTIVE_QUALITY_MAX_DOWNSHIFTS).toBe(3);
    let state = createAdaptiveQualityState();
    let nowMs = 0;
    function advance(sample: typeof cleanTick, ticks: number) {
      nowMs += ADAPTIVE_QUALITY_COOLDOWN_MS;
      for (let i = 0; i < ticks; i += 1) {
        state = evaluateAdaptiveQuality(state, sample, userTarget, nowMs).nextState;
        nowMs += 1000;
      }
    }
    for (let count = 1; count <= 3; count += 1) {
      advance(lossyTick, 3);
      expect(state).toMatchObject({ level: 1, downshiftCount: count });
      advance(cleanTick, 10);
      expect(state).toMatchObject({ level: 0, downshiftCount: count });
    }
    advance(lossyTick, 4);
    expect(state).toMatchObject({ level: 0, downshiftCount: 3 });
  });

  it('stays degraded for fifteen ticks while video is stalled on a healthy connection', () => {
    const stalledTick = { videoFps: 0, packetsLostDelta: 0, rttMs: 30 };
    let state = { ...createAdaptiveQualityState(), level: 1 };

    for (let tick = 1; tick <= 15; tick += 1) {
      const decision = evaluateAdaptiveQuality(state, stalledTick, userTarget);
      expect(decision, `stalled tick ${tick}`).toMatchObject({
        changed: false,
        nextState: { level: 1 },
      });
      state = decision.nextState;
    }
  });

  it('applies width caps to an unrestricted target and respects a narrower user limit', () => {
    const nativeTarget = { ...userTarget, maxWidth: 0 };
    expect(computeAdaptiveTarget(nativeTarget, 0)).toEqual(nativeTarget);
    expect(computeAdaptiveTarget(nativeTarget, 1).maxWidth).toBe(1920);
    expect(computeAdaptiveTarget(nativeTarget, 2).maxWidth).toBe(1280);
    expect(computeAdaptiveTarget({ ...userTarget, maxWidth: 960 }, 2).maxWidth).toBe(960);
  });
});

describe('remote input preferences persistence', () => {
  it('round-trips valid preferences through the versioned storage key', () => {
    const values = new Map<string, string>();
    const storage: Pick<Storage, 'getItem' | 'setItem'> = {
      getItem: (key) => values.get(key) ?? null,
      setItem: (key, value) => { values.set(key, value); },
    };
    const preferences: RemoteInputPreferences = {
      pointerSensitivity: 1.75,
      wheelSpeed: 0.65,
      naturalScroll: true,
      hideLocalCursor: true,
      adaptiveQuality: false,
      fullscreenEdgeReveal: false,
    };

    saveRemoteInputPreferences(preferences, storage);
    expect(values.has('telekin.remoteInput.v1')).toBe(true);
    expect(loadRemoteInputPreferences(storage)).toEqual(preferences);
  });

  it.each([
    { pointerSensitivity: 0.1, wheelSpeed: -2, expected: 0.4 },
    { pointerSensitivity: 9, wheelSpeed: 5, expected: 3.0 },
  ])('clamps stored multipliers to $expected', ({ pointerSensitivity, wheelSpeed, expected }) => {
    const storage = { getItem: () => JSON.stringify({ pointerSensitivity, wheelSpeed }) };
    expect(loadRemoteInputPreferences(storage)).toEqual({
      ...createDefaultRemoteInputPreferences(),
      pointerSensitivity: expected,
      wheelSpeed: expected,
    });
  });

  it.each(['{invalid', 'null', 'false', '42', '"preferences"', '[]'])(
    'loads defaults for stored payload %s',
    (raw) => {
      expect(loadRemoteInputPreferences({ getItem: () => raw })).toEqual(createDefaultRemoteInputPreferences());
    },
  );
});

/** 按 Rust media_frame.rs 的 24 字节小端格式生成测试分片。 */
function buildMediaChunk(
  payload: Uint8Array,
  {
    codecId = 0,
    flags = 0,
    frameId = 0x0102_0304,
    chunkIndex = 0,
    chunkCount = 1,
    timestampUs = 0x1_1234_5678,
    width = 1920,
    height = 1080,
  } = {},
): ArrayBuffer {
  const packet = new ArrayBuffer(MEDIA_FRAME_HEADER_LEN + payload.byteLength);
  const header = new DataView(packet);
  header.setUint8(0, 0x54); // T
  header.setUint8(1, 0x4b); // K
  header.setUint8(2, codecId);
  header.setUint8(3, flags);
  header.setUint32(4, frameId, true);
  header.setUint16(8, chunkIndex, true);
  header.setUint16(10, chunkCount, true);
  header.setBigUint64(12, BigInt(timestampUs), true);
  header.setUint16(20, width, true);
  header.setUint16(22, height, true);
  new Uint8Array(packet).set(payload, MEDIA_FRAME_HEADER_LEN);
  return packet;
}

describe('stage 3 binary media frame assembler', () => {
  it('parses and immediately assembles a single-chunk H.264 4:4:4 keyframe', () => {
    expect(MEDIA_FRAME_HEADER_LEN).toBe(24);
    expect([MEDIA_FLAG_KEYFRAME, MEDIA_FLAG_YUV444, MEDIA_FLAG_HDR10]).toEqual([0x01, 0x02, 0x04]);

    const payload = Uint8Array.of(0, 0, 1, 0x65, 0x9a);
    const packet = buildMediaChunk(payload, { flags: MEDIA_FLAG_KEYFRAME | MEDIA_FLAG_YUV444 });
    const padded = new Uint8Array(packet.byteLength + 4);
    padded.set(new Uint8Array(packet), 2);

    const metadata = {
      codec: 'h264',
      chroma: 'yuv444',
      colorDepth: 'bit8',
      keyframe: true,
      frameId: 0x0102_0304,
      timestampUs: 0x1_1234_5678,
      width: 1920,
      height: 1080,
    };
    expect(parseMediaChunkHeader(padded.subarray(2, 2 + packet.byteLength))).toEqual({
      header: { ...metadata, chunkIndex: 0, chunkCount: 1 },
      payload,
    });
    expect(new MediaFrameAssembler().pushChunk(packet)).toMatchObject({ ...metadata, data: payload });
  });

  it('reassembles a 3840×2160 H.265 HDR10 frame received in chunk order 2, 0, 1', () => {
    const assembler = new MediaFrameAssembler();
    const payload = Uint8Array.from({ length: 31_500 }, (_, index) => index % 251);
    const chunks = [0, 1, 2].map((chunkIndex) => buildMediaChunk(
      payload.subarray(chunkIndex * 14_000, (chunkIndex + 1) * 14_000),
      { codecId: 1, flags: MEDIA_FLAG_HDR10, chunkIndex, chunkCount: 3, width: 3840, height: 2160 },
    ));

    expect(assembler.pushChunk(chunks[2])).toBeNull();
    expect(assembler.pushChunk(chunks[0])).toBeNull();
    const frame = assembler.pushChunk(chunks[1]);
    expect(frame).toMatchObject({
      codec: 'h265',
      chroma: 'yuv420',
      colorDepth: 'bit10_hdr10',
      keyframe: false,
      frameId: 0x0102_0304,
      timestampUs: 0x1_1234_5678,
      width: 3840,
      height: 2160,
    });
    expect(frame?.data).toEqual(payload);
  });

  it.each([
    ['invalid magic', 0, 0x58],
    ['unknown codec ID', 2, 3],
    ['chunk index equal to chunk count', 8, 1],
    ['zero chunk count', 10, 0],
  ] as const)('rejects a packet with %s', (_reason, byteOffset, value) => {
    const packet = new Uint8Array(buildMediaChunk(Uint8Array.of(0xff)));
    packet[byteOffset] = value;

    expect(parseMediaChunkHeader(packet)).toBeNull();
    expect(new MediaFrameAssembler().pushChunk(packet)).toBeNull();
  });

  it('rejects a packet shorter than the 24-byte header', () => {
    const packet = buildMediaChunk(Uint8Array.of(0xff)).slice(0, 23);

    expect(parseMediaChunkHeader(packet)).toBeNull();
    expect(new MediaFrameAssembler().pushChunk(packet)).toBeNull();
  });

  it('rejects stale single-chunk frames and accepts frames at the reordering boundary', () => {
    const assembler = new MediaFrameAssembler();
    const payload = Uint8Array.of(0xff);

    expect(assembler.pushChunk(buildMediaChunk(payload, { frameId: 10 })))
      .toMatchObject({ frameId: 10, data: payload });
    expect(assembler.pushChunk(buildMediaChunk(payload, { frameId: 7 }))).toBeNull();
    expect(assembler.pushChunk(buildMediaChunk(payload, { frameId: 8 })))
      .toMatchObject({ frameId: 8, data: payload });
  });

  it('accepts the final chunk at 150ms but evicts incomplete frames after that boundary', () => {
    expect(PENDING_FRAME_TIMEOUT_MS).toBe(150);
    const head = buildMediaChunk(Uint8Array.of(1), { chunkCount: 2 });
    const tail = buildMediaChunk(Uint8Array.of(2), { chunkCount: 2, chunkIndex: 1 });
    const onTime = new MediaFrameAssembler();
    expect(onTime.pushChunk(head, 1000)).toBeNull();
    expect(onTime.pushChunk(tail, 1150)?.data).toEqual(Uint8Array.of(1, 2));
    const late = new MediaFrameAssembler();
    expect(late.pushChunk(head, 1000)).toBeNull();
    expect(late.pushChunk(tail, 1151)).toBeNull();
  });

  it('evicts the oldest incomplete frame when pending payloads exceed the byte cap', () => {
    const assembler = new MediaFrameAssembler();
    const oldest = { frameId: 20, chunkCount: 2 };
    const newest = { frameId: 21, chunkCount: 2 };
    // Two incomplete frames exceed the byte cap while staying under the frame-count cap.
    const largePayload = new Uint8Array(Math.floor(MAX_PENDING_MEDIA_BYTES / 2) + 1);
    const tail = Uint8Array.of(0xa1);

    expect(assembler.pushChunk(buildMediaChunk(largePayload, oldest))).toBeNull();
    expect(assembler.pushChunk(buildMediaChunk(largePayload, newest))).toBeNull();

    const retained = assembler.pushChunk(buildMediaChunk(tail, { ...newest, chunkIndex: 1 }));
    expect(retained?.frameId).toBe(newest.frameId);
    expect(retained?.data.byteLength).toBe(largePayload.byteLength + tail.byteLength);
    expect(retained?.data.at(-1)).toBe(tail[0]);
    // The older frame is still within the reordering window, so this probes byte-cap eviction.
    expect(assembler.pushChunk(buildMediaChunk(tail, { ...oldest, chunkIndex: 1 }))).toBeNull();

    // Completing and evicting frames must free enough budget for another large frame.
    const next = { frameId: 22, chunkCount: 2 };
    expect(assembler.pushChunk(buildMediaChunk(largePayload, next))).toBeNull();
    const recovered = assembler.pushChunk(buildMediaChunk(tail, { ...next, chunkIndex: 1 }));
    expect(recovered?.frameId).toBe(next.frameId);
    expect(recovered?.data.byteLength).toBe(largePayload.byteLength + tail.byteLength);
    expect(recovered?.data.at(-1)).toBe(tail[0]);
  });

  it('evicts stale incomplete frames and preserves nearby frames as newer frames complete', () => {
    const assembler = new MediaFrameAssembler();
    const stale = { frameId: 10, chunkCount: 2 };
    const nearby = { frameId: 11, chunkCount: 2 };

    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xc0), nearby))).toBeNull();
    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xa0), stale))).toBeNull();
    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xd0), { frameId: 13 })))
      .toMatchObject({ frameId: 13, data: Uint8Array.of(0xd0) });
    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xa1), { ...stale, chunkIndex: 1 })))
      .toBeNull();

    // Frame 11 still fits within the four pending slots after frame 10 is evicted.
    for (const frameId of [14, 15, 16]) {
      expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(frameId), { frameId, chunkCount: 2 })))
        .toBeNull();
    }
    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xc1), { ...nearby, chunkIndex: 1 })))
      .toMatchObject({ frameId: 11, data: Uint8Array.of(0xc0, 0xc1) });
  });
});

describe('stage 3 client codec capability probing', () => {
  const baselineCapabilities: ClientMediaCapabilities = {
    webCodecsAvailable: false,
    h264_420: true,
    h264_444: false,
    h265_8bit: false,
    h265_hdr10: false,
    av1_8bit: false,
    av1_10bit: false,
    displayHdr: false,
    displayP3: false,
  };
  const advancedProfiles = [
    ['h264', 'yuv444', 'bit8', 'h264_444'],
    ['h265', 'yuv420', 'bit8', 'h265_8bit'],
    ['h265', 'yuv420', 'bit10_hdr10', 'h265_hdr10'],
    ['av1', 'yuv420', 'bit8', 'av1_8bit'],
    ['av1', 'yuv420', 'bit10_hdr10', 'av1_10bit'],
  ] as const satisfies ReadonlyArray<[
    ...Parameters<typeof getWebCodecsCodecString>,
    keyof ClientMediaCapabilities,
  ]>;

  it.each([
    ['h264', 'yuv444', 'bit8', 'avc1.f40033'],
    ['h264', 'yuv420', 'bit8', 'avc1.42e01f'],
    ['h265', 'yuv420', 'bit10_hdr10', 'hvc1.2.4.L150.B0'],
    ['h265', 'yuv420', 'bit8', 'hvc1.1.6.L120.B0'],
    ['av1', 'yuv420', 'bit10_hdr10', 'av01.0.12M.10'],
    ['av1', 'yuv420', 'bit8', 'av01.0.08M.08'],
  ] as const)('uses the expected WebCodecs string for %s %s %s', (codec, chroma, depth, expected) => {
    expect(getWebCodecsCodecString(codec, chroma, depth)).toBe(expected);
  });

  it.each([false, true])('keeps baseline H.264 available with WebCodecs availability set to %s', (webCodecsAvailable) => {
    expect(isProfileSupportedByClient({ ...baselineCapabilities, webCodecsAvailable }, 'h264', 'yuv420', 'bit8'))
      .toBe(true);
  });

  it.each(advancedProfiles)('blocks %s %s %s without WebCodecs', (codec, chroma, depth, flag) => {
    const caps = { ...baselineCapabilities, [flag]: true };
    expect(isProfileSupportedByClient(caps, codec, chroma, depth)).toBe(false);
  });

  it.each(advancedProfiles)('gates %s %s %s on %s', (codec, chroma, depth, flag) => {
    const caps = { ...baselineCapabilities, webCodecsAvailable: true };
    expect(isProfileSupportedByClient(caps, codec, chroma, depth)).toBe(false);
    expect(isProfileSupportedByClient({ ...caps, [flag]: true }, codec, chroma, depth)).toBe(true);
  });

  it.each(['yuv420', 'yuv444'] as const)('rejects H.264 HDR10 with %s even when H.264 is available', (chroma) => {
    const caps = { ...baselineCapabilities, webCodecsAvailable: true, h264_444: true };
    expect(isProfileSupportedByClient(caps, 'h264', chroma, 'bit10_hdr10')).toBe(false);
  });

  it('resolves to baseline capabilities in Node without WebCodecs', async () => {
    await expect(probeClientMediaCapabilities()).resolves.toEqual(baselineCapabilities);
  });
});

/** Runs one controller against synchronous WebRTC stubs and restores browser globals after the test. */
function withRemoteSession(
  run: (
    controller: RemoteSessionController,
    channels: Map<string, ReturnType<typeof createDataChannel>>,
    closePeer: ReturnType<typeof vi.fn>,
    peer: { ontrack: ((event: RTCTrackEvent) => void) | null },
  ) => void,
): void {
  function createDataChannel(options?: RTCDataChannelInit) {
    const channel = {
      options,
      readyState: 'open' as RTCDataChannelState,
      bufferedAmount: 0,
      bufferedAmountLowThreshold: 0,
      onopen: null as (() => void) | null,
      onmessage: null as ((event: Pick<MessageEvent<string | ArrayBuffer>, 'data'>) => void) | null,
      onbufferedamountlow: null as (() => void) | null,
      send: vi.fn<(data: string) => void>(),
      close: vi.fn(() => { channel.readyState = 'closed'; }),
    };
    return channel;
  }

  const channels = new Map<string, ReturnType<typeof createDataChannel>>();
  const closePeer = vi.fn();
  let peer!: PeerConnectionStub;
  class PeerConnectionStub {
    constructor() { peer = this; }
    ontrack: ((event: RTCTrackEvent) => void) | null = null;
    addTransceiver = vi.fn();
    close = closePeer;

    createDataChannel(label: string, options?: RTCDataChannelInit) {
      const channel = createDataChannel(options);
      channels.set(label, channel);
      return channel;
    }
  }

  try {
    vi.stubGlobal('MediaStream', class MediaStreamStub {
      getTracks() { return []; }
    });
    vi.stubGlobal('RTCPeerConnection', PeerConnectionStub);
    const controller = new RemoteSessionController('test-session', [], {
      onSendOffer: vi.fn(),
      onSendIceCandidate: vi.fn(),
      onMediaStream: vi.fn(),
      onStats: vi.fn(),
      onClipboardFromHost: vi.fn(),
      onDataChannelReady: vi.fn(),
      onConnectionClosed: vi.fn(),
    });
    try {
      run(controller, channels, closePeer, peer);
    } finally {
      controller.dispose();
    }
  } finally {
    vi.unstubAllGlobals();
  }
}

describe('low-latency WebRTC input and media channels', () => {
  it('shares one sequence across pointer moves and reliable control clicks', () => {
    withRemoteSession((controller, channels) => {
      const pointer = channels.get('pointer')!;
      const control = channels.get('control')!;
      expect(control.options).toEqual({ ordered: true });
      controller.sendMouseMove(0.2, 0.4);
      controller.sendMouseMoveRelative(-5, 8);
      controller.sendMouseButton('left', true);
      controller.sendMouseMove(0.5, 0.5);
      expect(pointer.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
        { type: 'mouse_move', seq: 1, x: 0.2, y: 0.4 },
        { type: 'mouse_move_relative', seq: 2, dx: -5, dy: 8 },
        { type: 'mouse_move', seq: 4, x: 0.5, y: 0.5 },
      ]);
      expect(control.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
        { type: 'mouse_button', seq: 3, button: 'left', pressed: true },
      ]);
    });
  });

  it('preserves latest mouse_move and accumulates mouse_move_relative under backpressure and flushes on drain', () => {
    vi.useFakeTimers();
    try {
      withRemoteSession((controller, channels) => {
        const pointer = channels.get('pointer')!;
        expect(pointer.bufferedAmountLowThreshold).toBe(4096);

        // Trigger backpressure (> 8192): intermediate moves are coalesced and latest coordinate is retained.
        pointer.bufferedAmount = 16_384;
        controller.sendMouseMove(0.1, 0.2);
        controller.sendMouseMove(0.85, 0.75);
        expect(pointer.send).not.toHaveBeenCalled();

        // Drain via onbufferedamountlow immediately flushes the latest move.
        pointer.bufferedAmount = 1024;
        pointer.onbufferedamountlow?.();
        expect(pointer.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
          { type: 'mouse_move', seq: 2, x: 0.85, y: 0.75 },
        ]);

        // Under backpressure, relative moves accumulate dx/dy and flush on 16ms fallback timer once drained.
        pointer.send.mockClear();
        pointer.bufferedAmount = 12_000;
        controller.sendMouseMoveRelative(5, -3);
        controller.sendMouseMoveRelative(7, 8);
        expect(pointer.send).not.toHaveBeenCalled();

        pointer.bufferedAmount = 0;
        vi.advanceTimersByTime(16);
        expect(pointer.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
          { type: 'mouse_move_relative', seq: 4, dx: 12, dy: 5 },
        ]);
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('preserves mouse_move + mouse_move_relative, wheel, touch_move, and gamepad_state across typed backpressure slots', () => {
    vi.useFakeTimers();
    try {
      withRemoteSession((controller, channels) => {
        const pointer = channels.get('pointer')!;
        const control = channels.get('control')!;

        // 1. mouse_move followed by mouse_move_relative under backpressure preserves BOTH and flushes abs first then accumulated rel.
        pointer.bufferedAmount = 16_384;
        controller.sendMouseMove(0.25, 0.5);
        controller.sendMouseMoveRelative(4, -2);
        controller.sendMouseMoveRelative(6, 5);
        // Wheel accumulates, touch_move retains latest frame, gamepad_state retains latest per slot.
        controller.sendMouseWheel(10, -20);
        controller.sendMouseWheel(-3, 50);
        controller.sendTouchMove([{ id: 1, x: 0.1, y: 0.2 }]);
        controller.sendTouchMove([{ id: 1, x: 0.4, y: 0.6 }, { id: 2, x: 0.8, y: 0.9 }]);
        controller.sendGamepadState({
          slot: 0, buttons: 0x0001, left_trigger: 0, right_trigger: 0, thumb_lx: 0.1, thumb_ly: 0, thumb_rx: 0, thumb_ry: 0,
        });
        controller.sendGamepadState({
          slot: 0, buttons: 0x0003, left_trigger: 0.5, right_trigger: 0, thumb_lx: 0.9, thumb_ly: 0, thumb_rx: 0, thumb_ry: 0,
        });
        controller.sendGamepadState({
          slot: 1, buttons: 0x0010, left_trigger: 0, right_trigger: 1, thumb_lx: 0, thumb_ly: -0.5, thumb_rx: 0, thumb_ry: 0,
        });
        expect(pointer.send).not.toHaveBeenCalled();

        // Drain flushes in strict order: abs -> rel -> wheel -> touch_move -> gamepads.
        pointer.bufferedAmount = 0;
        pointer.onbufferedamountlow?.();
        expect(pointer.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
          { type: 'mouse_move', seq: 1, x: 0.25, y: 0.5 },
          { type: 'mouse_move_relative', seq: 3, dx: 10, dy: 3 },
          { type: 'mouse_wheel', delta_x: 7, delta_y: 30 },
          { type: 'touch_move', seq: 5, points: [{ id: 1, x: 0.4, y: 0.6 }, { id: 2, x: 0.8, y: 0.9 }] },
          {
            type: 'gamepad_state',
            slot: 0,
            buttons: 0x0003,
            left_trigger: 0.5,
            right_trigger: 0,
            thumb_lx: 0.9,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            seq: 7,
          },
          {
            type: 'gamepad_state',
            slot: 1,
            buttons: 0x0010,
            left_trigger: 0,
            right_trigger: 1,
            thumb_lx: 0,
            thumb_ly: -0.5,
            thumb_rx: 0,
            thumb_ry: 0,
            seq: 8,
          },
        ]);

        // 2. mouse_move after mouse_move_relative under backpressure supersedes the stale relative delta.
        pointer.send.mockClear();
        pointer.bufferedAmount = 16_384;
        controller.sendMouseMoveRelative(12, -8);
        controller.sendMouseMove(0.75, 0.25);
        pointer.bufferedAmount = 0;
        pointer.onbufferedamountlow?.();
        expect(pointer.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
          { type: 'mouse_move', seq: 10, x: 0.75, y: 0.25 },
        ]);

        // 3. Mid-flush high-water stops cleanly, keeps remaining slots, and finishes on next drain.
        pointer.send.mockClear();
        pointer.bufferedAmount = 16_384;
        controller.sendMouseMove(0.3, 0.3);
        controller.sendMouseWheel(0, 120);
        pointer.bufferedAmount = 0;
        pointer.send.mockImplementationOnce(() => {
          pointer.bufferedAmount = 16_384;
        });
        pointer.onbufferedamountlow?.();
        expect(pointer.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
          { type: 'mouse_move', seq: 11, x: 0.3, y: 0.3 },
        ]);
        pointer.bufferedAmount = 0;
        vi.advanceTimersByTime(16);
        expect(pointer.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
          { type: 'mouse_move', seq: 11, x: 0.3, y: 0.3 },
          { type: 'mouse_wheel', delta_x: 0, delta_y: 120 },
        ]);

        // 4. Control clicks, keys, and non-move touch events flush pending pointer moves first when headroom returns.
        pointer.send.mockClear();
        control.send.mockClear();
        pointer.bufferedAmount = 16_384;
        controller.sendMouseMove(0.6, 0.7);
        pointer.bufferedAmount = 0;
        controller.sendMouseButton('left', true, 0.6, 0.7);
        expect(pointer.send).toHaveBeenCalledTimes(1);
        expect(control.send).toHaveBeenCalledTimes(1);
        expect(pointer.send.mock.invocationCallOrder[0]).toBeLessThan(control.send.mock.invocationCallOrder[0]);

        pointer.send.mockClear();
        control.send.mockClear();
        pointer.bufferedAmount = 16_384;
        controller.sendMouseMoveRelative(3, 4);
        pointer.bufferedAmount = 0;
        controller.sendKeyEvent('KeyA', true);
        expect(pointer.send).toHaveBeenCalledTimes(1);
        expect(control.send).toHaveBeenCalledTimes(1);
        expect(pointer.send.mock.invocationCallOrder[0]).toBeLessThan(control.send.mock.invocationCallOrder[0]);

        pointer.send.mockClear();
        control.send.mockClear();
        pointer.bufferedAmount = 16_384;
        controller.sendTouchMove([{ id: 3, x: 0.5, y: 0.5 }]);
        pointer.bufferedAmount = 0;
        controller.sendTouchEvent('up', [{ id: 3, x: 0.5, y: 0.5 }]);
        expect(pointer.send).toHaveBeenCalledTimes(1);
        expect(control.send).toHaveBeenCalledTimes(1);
        expect(pointer.send.mock.invocationCallOrder[0]).toBeLessThan(control.send.mock.invocationCallOrder[0]);
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('forwards pointer cursor_state to both position and shape listeners', () => {
    withRemoteSession((controller, channels) => {
      const onState = vi.fn();
      const onShape = vi.fn();
      controller.setCursorStateListener(onState);
      controller.setCursorShapeListener(onShape);
      const state = { x: 0.4, y: 0.7, shape: 'text', visible: true };
      channels.get('pointer')!.onmessage!({ data: JSON.stringify({ type: 'cursor_state', ...state }) });
      expect(onState).toHaveBeenLastCalledWith(state);
      expect(onShape).toHaveBeenLastCalledWith('text');
    });
  });

  it('requests zero jitter buffer and playout delay when a track arrives', () => {
    withRemoteSession((_controller, _channels, _close, peer) => {
      const receiver = { jitterBufferTarget: 100, playoutDelayHint: 0.1 };
      peer.ontrack!({ receiver, streams: [new MediaStream()] } as unknown as RTCTrackEvent);
      expect(receiver).toEqual({ jitterBufferTarget: 0, playoutDelayHint: 0 });
    });
  });

  it('limits raw retransmits and delivers complete keyframes on an ordered reliable channel', () => {
    withRemoteSession((controller, channels) => {
      expect(channels.get('media_raw')!.options).toEqual({ ordered: false, maxRetransmits: 2 });
      const key = channels.get('media_key')!;
      expect(key.options).toEqual({ ordered: true });
      const onFrame = vi.fn();
      controller.setRawMediaFrameListener(onFrame);
      const header = { flags: MEDIA_FLAG_KEYFRAME, chunkCount: 2 };
      key.onmessage!({ data: buildMediaChunk(Uint8Array.of(0, 0), header) });
      expect(onFrame).not.toHaveBeenCalled();
      key.onmessage!({ data: buildMediaChunk(Uint8Array.of(1, 0x65), { ...header, chunkIndex: 1 }) });
      expect(onFrame).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
        keyframe: true, data: Uint8Array.of(0, 0, 1, 0x65),
      }));
    });
  });
});

describe('low-latency WebCodecs rendering', () => {
  afterEach(() => vi.unstubAllGlobals());

  function setupRenderer() {
    const drawImage = vi.fn();
    const getContext = vi.fn(() => ({ drawImage }));
    const raf = vi.fn((_callback: FrameRequestCallback) => 42);
    const cancel = vi.fn();
    const onError = vi.fn();
    const onNeedKeyframe = vi.fn();
    let decoder!: DecoderStub;
    class DecoderStub {
      constructor(readonly init: VideoDecoderInit) { decoder = this; }
      state = 'configured';
      decodeQueueSize = 0;
      configure = vi.fn<(config: VideoDecoderConfig) => void>();
      decode = vi.fn();
      reset = vi.fn(() => { this.decodeQueueSize = 0; });
      close = vi.fn();
    }
    vi.stubGlobal('VideoDecoder', DecoderStub);
    vi.stubGlobal('EncodedVideoChunk', class {});
    vi.stubGlobal('requestAnimationFrame', raf);
    vi.stubGlobal('cancelAnimationFrame', cancel);
    const renderer = new WebCodecsRenderer({ onError, onNeedKeyframe });
    renderer.attachCanvas({ getContext } as unknown as HTMLCanvasElement);
    const frame = new MediaFrameAssembler().pushChunk(buildMediaChunk(
      Uint8Array.of(0, 0, 1, 0x65), { flags: MEDIA_FLAG_KEYFRAME, frameId: 1 },
    ))!;
    renderer.pushFrame(frame);
    function emitFrame() {
      const output = { displayWidth: 1920, displayHeight: 1080, close: vi.fn() };
      decoder.init.output(output as unknown as VideoFrame);
      return output;
    }
    return { renderer, decoder, frame, emitFrame, drawImage, getContext, raf, cancel, onError, onNeedKeyframe };
  }

  it('closes superseded outputs immediately and paints only the latest on a desynchronized canvas', () => {
    const { renderer, emitFrame, drawImage, getContext, raf, cancel, onError } = setupRenderer();
    const first = emitFrame();
    const latest = emitFrame();
    expect(first.close).toHaveBeenCalledOnce();
    expect(latest.close).not.toHaveBeenCalled();
    expect(raf).toHaveBeenCalledOnce();
    expect(drawImage).not.toHaveBeenCalled();
    raf.mock.calls[0][0](16);
    expect(getContext).toHaveBeenCalledWith('2d', { desynchronized: true, alpha: false });
    expect(drawImage).toHaveBeenCalledExactlyOnceWith(latest, 0, 0);
    expect(latest.close).toHaveBeenCalledOnce();
    expect(onError).not.toHaveBeenCalled();
    const pending = emitFrame();
    renderer.dispose();
    expect(cancel).toHaveBeenCalledWith(42);
    expect(pending.close).toHaveBeenCalledOnce();
  });

  it('reconfigures the same decoder above three queued frames and resumes at a keyframe', () => {
    const { renderer, decoder, frame, onError, onNeedKeyframe } = setupRenderer();
    decoder.decodeQueueSize = 3;
    renderer.pushFrame({ ...frame, frameId: 2, keyframe: false });
    expect(decoder.reset).not.toHaveBeenCalled();
    decoder.decodeQueueSize = 4;
    renderer.pushFrame({ ...frame, frameId: 3, keyframe: false });
    expect(decoder.reset).toHaveBeenCalledOnce();
    expect(decoder.configure).toHaveBeenCalledTimes(2);
    expect(decoder.configure).toHaveBeenLastCalledWith(decoder.configure.mock.calls[0][0]);
    expect(decoder.reset.mock.invocationCallOrder[0]).toBeLessThan(decoder.configure.mock.invocationCallOrder[1]);
    expect(onNeedKeyframe).toHaveBeenCalledOnce();
    expect(decoder.decode).toHaveBeenCalledTimes(2);
    renderer.pushFrame({ ...frame, frameId: 4 });
    expect(decoder.decode).toHaveBeenCalledTimes(3);
    expect(decoder.close).not.toHaveBeenCalled();
    expect(onError).not.toHaveBeenCalled();
    renderer.dispose();
  });
});

describe('remote session controller lifecycle', () => {
  it('sends the key release on the open control channel before closing the connection', () => {
    withRemoteSession((controller, channels, closePeer) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      control.send.mockImplementation(() => { expect(control.readyState).toBe('open'); });

      controller.dispose();

      expect(control.send.mock.calls).toStrictEqual([['{"type":"release_all_keys"}']]);
      const [releaseOrder] = control.send.mock.invocationCallOrder;
      for (const channel of channels.values()) {
        expect(channel.close).toHaveBeenCalledOnce();
        expect(releaseOrder).toBeLessThan(channel.close.mock.invocationCallOrder[0]);
      }
      expect(closePeer).toHaveBeenCalledOnce();
      expect(releaseOrder).toBeLessThan(closePeer.mock.invocationCallOrder[0]);
    });
  });

  it('immediately replays cached feature and ownership state to late listeners', () => {
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const featureState: HostFeatureState = {
        privilege_level: 'elevated_admin',
        can_send_sas: true,
        privacy_screen: 'off',
        virtual_display_driver: 'test-driver',
        virtual_monitor_count: 1,
        active_codec: 'h264',
        active_chroma: 'yuv420',
        active_color_depth: 'bit8',
        active_transport: 'webrtc_rtp',
        supported_codecs: ['h264', 'h265'],
        supports_yuv444: false,
        supports_hdr10: true,
      };
      const ownership: ControlOwnershipState = {
        mode: 'builtin_agent',
        epoch: 7,
        agent_paused: false,
        external_agent_allowed: true,
        active_actor: 'test-agent',
      };
      control.onmessage!({ data: JSON.stringify({ type: 'host_feature_state', ...featureState }) });
      control.onmessage!({ data: JSON.stringify({ type: 'control_ownership_changed', ...ownership }) });

      const featureListener = vi.fn();
      controller.setFeatureStateListener(featureListener);
      expect(featureListener.mock.calls).toStrictEqual([[featureState]]);

      const ownershipListener = vi.fn();
      controller.setOwnershipListener(ownershipListener);
      expect(ownershipListener.mock.calls).toStrictEqual([[ownership]]);
    });
  });
});

describe('remote workspace copy', () => {
  it('provides a localized message when copying a device command fails', () => {
    expect(COPY.devices.copyCommandFailed).toMatch(/\S/);
  });

  const remoteControlKeys = [
    'matchClientResolution', 'privilegeAdminBadge', 'imeCaptureToggle', 'imeCaptureActiveHint',
    'fullscreenFallbackNotice', 'humanTakeoverAction', 'humanTakeoverDone',
  ] satisfies Array<keyof typeof COPY.remote>;

  it.each(remoteControlKeys)('provides localized remote text for %s', (key) => {
    expect(COPY.remote[key]).toMatch(/\S/);
  });
  it('provides localized labels and hints for the upgraded controls', () => {
    const keys: Array<keyof typeof COPY.remote> = [
      'pointerLockEnter', 'pointerLockActive', 'pointerLockHint', 'pointerLockUnsupported',
      'viewScaleGroupAria', 'viewScaleFit', 'viewScaleFill', 'viewScaleNative',
      'zoomReset', 'zoomIn', 'zoomOut', 'hudCollapse', 'hudExpand', 'monitorQuickPrefix',
      'presetGroupAria', 'presetSmooth', 'presetBalanced', 'presetUltra', 'presetNativeHighFps',
      'stickyModifiersAria', 'stickyActiveSuffix', 'shortcutTaskManager', 'shortcutLockScreen',
      'shortcutTaskView', 'shortcutCloseWindow', 'shortcutUndo', 'shortcutSelectAll',
      'shortcutRefresh', 'fpsOption90', 'fpsOption120', 'resolution4k',
    ];
    for (const key of keys) expect(COPY.remote[key], key).toMatch(/\S/);
  });

  const wave2Keys = [
    'syncLockKeys', 'syncLockKeysDone', 'resetInput', 'inputSettingsTitle',
    'pointerSensitivityLabel', 'wheelSpeedLabel', 'naturalScrollToggle', 'hideLocalCursorToggle',
    'adaptiveQualityToggle', 'fullscreenEdgeRevealToggle', 'adaptiveQualityActive',
    'adaptiveQualityRecovered', 'floatingBallAria', 'floatingBallTitle',
  ] satisfies Array<keyof typeof COPY.remote>;

  it.each(wave2Keys)('provides localized text for %s', (key) => {
    expect(COPY.remote[key]).toMatch(/\S/);
  });

  const stage3RemoteKeys = [
    'sendSas', 'sendSasNeedService', 'privacyScreenOn', 'privacyScreenOff', 'privacyScreenBadge',
    'codecSectionTitle', 'codecLabel', 'codecH264', 'codecH265', 'codecAv1',
    'chromaLabel', 'chroma420', 'chroma444', 'colorDepthLabel', 'colorDepth8', 'colorDepth10Hdr',
    'transportWebRtc', 'transportWebCodecs', 'webCodecsFallbackNotice', 'virtualDisplayTitle',
    'virtualDisplayDetectedPrefix', 'virtualDisplayNoneHint', 'displayModePresetLabel',
    'applyDisplayMode', 'restoreDisplayMode', 'refreshDisplayTopology', 'privilegeSystemBadge',
    'privilegeStandardBadge',
  ] satisfies Array<keyof typeof COPY.remote>;

  it.each(stage3RemoteKeys)('provides Stage 3 remote text for %s', (key) => {
    expect(COPY.remote[key]).toMatch(/\S/);
  });

  const stage3LocalHostKeys = [
    'privilegeLabel', 'privilegeStandard', 'privilegeAdmin', 'privilegeSystem',
    'serviceInstallAction', 'serviceUninstallAction', 'serviceStatusPrefix', 'vddDriverPrefix',
    'vddNotDetected', 'codecsPrefix',
  ] satisfies Array<keyof typeof COPY.localHost>;

  it.each(stage3LocalHostKeys)('provides Stage 3 local host text for %s', (key) => {
    expect(COPY.localHost[key]).toMatch(/\S/);
  });
});

describe('agent ownership modes', () => {
  it.each([
    ['unowned', false], ['human', false], ['builtin_agent', true], ['external_agent', true],
    [null, false], [undefined, false],
  ] as const)('classifies %s', (mode, expected) => {
    expect(isAgentOwnershipMode(mode)).toBe(expected);
  });
});

function agentOwnership(mode: ControlOwnershipMode): ControlOwnershipState {
  return { mode, epoch: 7, agent_paused: false, external_agent_allowed: true, active_actor: 'test-owner' };
}

function agentReport(overrides: Partial<AgentTaskReport> = {}): AgentTaskReport {
  return {
    task_id: 'task-1', source: 'builtin_agent', actor: 'test-agent', goal: 'Inspect the settings window',
    status: 'running', started_at_ms: 100, updated_at_ms: 105, current_step: 3, max_steps: 8,
    progress_percent: 38, current_phase: 'Inspecting the window', ui_tree_actions: 2, vision_actions: 1,
    steps: [], ...overrides,
  };
}

function agentSnapshot(overrides: Partial<AgentReportSnapshot> = {}): AgentReportSnapshot {
  return { ownership: agentOwnership('builtin_agent'), active_task: agentReport(), recent_tasks: [], ...overrides };
}

describe('remote session agent messages', () => {
  it('requests a keyframe and agent snapshot on open and serializes every agent command', () => {
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const request: BuiltinAgentTaskRequest = {
        goal: 'Inspect settings', observe_mode: 'hybrid', max_steps: 7,
        monitor_index: 2, dry_run: true, api_base_url: 'https://api.example.com/v1', model: 'test-model',
      };
      control.readyState = 'connecting';
      expect(controller.startBuiltinAgent(request)).toBe(false);
      expect(control.send).not.toHaveBeenCalled();
      control.readyState = 'open';
      control.onopen!();
      expect(controller.startBuiltinAgent(request)).toBe(true);
      expect(controller.cancelBuiltinAgent('task-1')).toBe(true);
      expect(controller.cancelBuiltinAgent()).toBe(true);
      expect(controller.setExternalAgentAllowed(false)).toBe(true);
      expect(controller.setExternalAgentAllowed(true)).toBe(true);
      expect(controller.requestAgentSnapshot()).toBe(true);
      expect(control.send.mock.calls.map(([data]) => JSON.parse(data))).toStrictEqual([
        { type: 'request_keyframe' },
        { type: 'request_agent_snapshot' },
        { type: 'builtin_agent_start', request },
        { type: 'builtin_agent_cancel', task_id: 'task-1' },
        { type: 'builtin_agent_cancel' },
        { type: 'set_external_agent_allowed', allowed: false },
        { type: 'set_external_agent_allowed', allowed: true },
        { type: 'request_agent_snapshot' },
      ]);
    });
  });

  it('replays ownership and task progress, then merges the final report into history', () => {
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const receive = (message: ControlMessage) => control.onmessage!({ data: JSON.stringify(message) });
      const oldReport = agentReport({ task_id: 'task-0', status: 'completed', updated_at_ms: 99 });
      const initial = agentSnapshot({ recent_tasks: [oldReport] });
      const ownershipListener = vi.fn();
      controller.setOwnershipListener(ownershipListener);
      receive({ type: 'agent_report_snapshot', ...initial });
      expect(ownershipListener).toHaveBeenLastCalledWith(initial.ownership);

      const taskListener = vi.fn();
      const snapshotListener = vi.fn();
      controller.setAgentTaskListener(taskListener);
      controller.setAgentSnapshotListener(snapshotListener);
      expect(taskListener).toHaveBeenLastCalledWith(initial.active_task);
      expect(snapshotListener).toHaveBeenLastCalledWith(initial);

      const progress = agentReport({ current_step: 4, progress_percent: 50, updated_at_ms: 110 });
      receive({ type: 'agent_task_update', ...progress });
      expect(taskListener).toHaveBeenLastCalledWith(progress);
      expect(snapshotListener).toHaveBeenLastCalledWith({ ...initial, active_task: progress });

      const human = { ...agentOwnership('human'), epoch: 8, agent_paused: true };
      receive({ type: 'control_ownership_changed', ...human });
      const final = { ...progress, status: 'interrupted_by_human', updated_at_ms: 111, summary: 'Human took control.' } as const;
      receive({ type: 'agent_task_update', ...final });
      receive({ type: 'agent_task_update', ...final });
      expect(taskListener).toHaveBeenLastCalledWith(final);
      const replayTask = vi.fn();
      const replaySnapshot = vi.fn();
      controller.setAgentTaskListener(replayTask);
      controller.setAgentSnapshotListener(replaySnapshot);
      expect(replayTask).toHaveBeenCalledExactlyOnceWith(final);
      expect(replaySnapshot).toHaveBeenCalledExactlyOnceWith({
        ownership: human, active_task: null, recent_tasks: [final, oldReport],
      });
      controller.dispose();
      expect(control.onmessage).toBeNull();
      replayTask.mockClear();
      replaySnapshot.mockClear();
      controller.setAgentTaskListener(replayTask);
      controller.setAgentSnapshotListener(replaySnapshot);
      expect(replayTask).not.toHaveBeenCalled();
      expect(replaySnapshot).not.toHaveBeenCalled();
    });
  });

  it('replays an update before ownership arrives and preserves a different active task', () => {
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const receive = (message: ControlMessage) => control.onmessage!({ data: JSON.stringify(message) });
      const active = agentReport({ source: 'external_agent' });
      receive({ type: 'agent_task_update', ...active });
      const taskListener = vi.fn();
      controller.setAgentTaskListener(taskListener);
      expect(taskListener).toHaveBeenCalledExactlyOnceWith(active);

      const ownership = agentOwnership('external_agent');
      receive({ type: 'control_ownership_changed', ...ownership });
      const finished = agentReport({ task_id: 'task-0', status: 'cancelled', updated_at_ms: 106 });
      receive({ type: 'agent_task_update', ...finished });
      const snapshotListener = vi.fn();
      controller.setAgentSnapshotListener(snapshotListener);
      expect(snapshotListener).toHaveBeenCalledExactlyOnceWith({
        ownership, active_task: active, recent_tasks: [finished],
      });
    });
  });
});

const agentDrawerProps: ComponentProps<typeof RemoteAgentDrawer> = {
  connected: true,
  ownershipState: agentOwnership('human'),
  agentTask: null,
  recentTasks: [],
  monitorIndex: 0,
  onHumanTakeover: vi.fn(),
  onStart: vi.fn(),
  onCancel: vi.fn(),
  onSetExternalAllowed: vi.fn(),
};

function renderAgentDrawer(props: Partial<ComponentProps<typeof RemoteAgentDrawer>> = {}) {
  return renderToStaticMarkup(createElement(RemoteAgentDrawer, { ...agentDrawerProps, ...props }));
}

function openingTag(markup: string, testId: string) {
  return markup.match(new RegExp(`<[^>]+data-testid="${testId}"[^>]*>`))?.[0];
}

describe('remote AI assistant', () => {
  it.each([
    ['unowned', true, false], ['human', true, false], ['builtin_agent', true, true],
    ['external_agent', true, true], ['human', false, true],
  ] as const)('renders the start lock with %s ownership and connected=%s', (mode, connected, disabled) => {
    const html = renderAgentDrawer({ ownershipState: agentOwnership(mode), connected });
    expect(html).toContain(COPY.remote.agent.ownership[mode]);
    expect(openingTag(html, 'builtin-agent-start-btn')).toBeDefined();
    expect(openingTag(html, 'builtin-agent-start-btn')?.includes(' disabled')).toBe(disabled);
    expect(Boolean(openingTag(html, 'builtin-agent-cancel-btn'))).toBe(mode === 'builtin_agent');
    expect(Boolean(openingTag(html, 'drawer-human-takeover-btn'))).toBe(isAgentOwnershipMode(mode));
    if (isAgentOwnershipMode(mode)) expect(html).toContain(COPY.remote.agent.busy);
  });

  it('shows paused external permission and the action to resume it', () => {
    const html = renderAgentDrawer({ ownershipState: { ...agentOwnership('human'), agent_paused: true } });
    expect(html).toContain(COPY.remote.agent.externalPaused);
    expect(html).toContain(COPY.remote.agent.externalResume);
    expect(openingTag(html, 'external-agent-toggle-btn')).not.toContain(' disabled');
    expect(html).toContain('type="password"');
  });

  it.each(['builtin_agent', 'external_agent'] as const)('shows %s progress, channel counts and final summary', (source) => {
    const active = agentReport({ source, steps: [
      { step_index: 2, timestamp_ms: 103, channel: 'vision', action_kind: 'click', action_summary: 'Click the tab', status: 'injected', detail: '' },
      { step_index: 1, timestamp_ms: 102, channel: 'ui_tree', action_kind: 'observe_hybrid', action_summary: 'Inspect controls', status: 'observed', detail: '' },
    ] });
    const running = renderAgentDrawer({ agentTask: active });
    expect(running).toContain('data-testid="agent-progress-card"');
    expect(running).toContain('role="progressbar"');
    expect(running).toContain('aria-valuenow="38"');
    expect(running).toContain('3 / 8');
    expect(running).toContain(active.current_phase);
    expect(running).toContain(COPY.remote.agent.channels(2, 1));
    expect(running).toContain(COPY.remote.agent.source[source]);
    expect(running).toContain('data-testid="agent-step-list"');
    expect(running.indexOf('Inspect controls')).toBeLessThan(running.indexOf('Click the tab'));

    const summary = agentReport({ source, status: 'interrupted_by_human', summary: 'Opened the settings window.' });
    const history = agentReport({ task_id: 'task-0', status: 'completed', summary: 'Reviewed display settings.' });
    const finished = renderAgentDrawer({ recentTasks: [summary, history] });
    expect(finished).toContain('data-testid="agent-summary-card"');
    expect(finished).toContain(COPY.remote.agent.status.interrupted_by_human);
    expect(finished).toContain(summary.summary);
    expect(finished).toContain(history.summary);
  });
});

it.each(['builtin_agent', 'external_agent'] as const)('renders the %s takeover banner and routes takeover through the viewport', (mode) => {
  withRemoteSession((controller, channels) => {
    const banner = vi.spyOn(agentComponents, 'RemoteAgentTakeoverBanner');
    vi.stubGlobal('window', { innerWidth: 1440, innerHeight: 900, clearTimeout: vi.fn() });
    try {
      const viewport = renderToStaticMarkup(createElement(RemoteViewport, {
        host: null, sessionState: 'connected', sessionController: controller, mediaStream: null, stats: null,
        remoteClipboardText: '', remoteClipboardNotice: null, defaultStreamConfig: { fps: 30, bitrate_kbps: 4000 },
        errorMessage: null, onGoDevices: vi.fn(), onDisconnect: vi.fn(),
      }));
      expect(viewport).toContain(COPY.remote.agent.title);
      const viewportProps = banner.mock.calls[0][0];
      expect(viewport).not.toContain('data-testid="agent-takeover-banner"');
      const props = {
        ...viewportProps,
        ownershipState: { ...agentOwnership(mode), active_task_id: 'task-1' },
        agentTask: agentReport({ source: mode }),
      };
      const element = RemoteAgentTakeoverBanner(props)!;
      const html = renderToStaticMarkup(element);
      expect(html).toContain('data-testid="agent-takeover-banner"');
      expect(html).toContain(COPY.remote.agent.ownership[mode]);
      expect(html).toContain('38%');
      expect(html).toContain(props.agentTask.current_phase);
      const takeoverButton = element.props.children[1];
      expect(takeoverButton.props['data-testid']).toBe('human-takeover-btn');
      takeoverButton.props.onClick();
      expect(channels.get(CONTROL_CHANNEL_LABEL)!.send.mock.calls.map(([data]) => JSON.parse(data))).toStrictEqual([
        { type: 'request_human_takeover' }, { type: 'release_all_keys' },
      ]);
    } finally {
      banner.mockRestore();
    }
  });
});

describe('mobile landscape remote layout & 1:1 relative cursor', () => {
  it('moves the trackpad cursor 1:1 with touch pixel displacement across normal and zoomed views', () => {
    const videoBox = { width: 800, height: 450 };
    const start = { x: 0.5, y: 0.5 };

    // 1x zoom, sensitivity 1.0: moving finger (+80px, -45px) moves normalized cursor (+0.1, -0.1) => exact (+80px, -45px) on screen.
    const step1 = computeTrackpadCursorStep(start, 80, -45, videoBox, 1, 1);
    expect(step1.x).toBeCloseTo(0.6, 6);
    expect(step1.y).toBeCloseTo(0.4, 6);

    // 2x zoom, sensitivity 1.0: displayed span doubles, so (+80px, +45px) moves normalized cursor (+0.05, +0.05) => still exact 1:1 on screen.
    const stepZoomed = computeTrackpadCursorStep(start, 80, 45, videoBox, 2, 1);
    expect(stepZoomed.x).toBeCloseTo(0.55, 6);
    expect(stepZoomed.y).toBeCloseTo(0.55, 6);

    // Clamps cleanly within [0, 1].
    const clamped = computeTrackpadCursorStep({ x: 0.98, y: 0.02 }, 500, -500, videoBox, 1, 1);
    expect(clamped).toEqual({ x: 1, y: 0 });
  });

  it('renders mobile landscape dock, floating mouse buttons, scroll track and always-visible cursor only on mobile controllers', () => {
    const sampleHost = {
      host_id: 'bjy',
      display_name: 'BJY',
      online: true,
      monitors: [{ index: 0, name: 'Primary', width: 2560, height: 1600, left: 0, top: 0, primary: true }],
      capabilities: { video_codecs: ['H264'], audio: true, clipboard: true, max_fps: 60 },
      bound_at_ms: 1,
      last_seen_ms: 2,
      active_session: true,
    };
    const baseProps: ComponentProps<typeof RemoteViewport> = {
      host: sampleHost,
      sessionState: 'connected',
      sessionController: null,
      mediaStream: null,
      stats: null,
      remoteClipboardText: '',
      remoteClipboardNotice: null,
      defaultStreamConfig: { fps: 30, bitrate_kbps: 4000, max_width: 1920 },
      errorMessage: null,
      onGoDevices: () => {},
      onDisconnect: () => {},
    };

    const mobileHtml = renderToStaticMarkup(
      createElement(RemoteViewport, { ...baseProps, autoLandscape: true, mobileController: true }),
    );
    expect(mobileHtml).toContain('data-testid="mobile-remote-shell"');
    expect(mobileHtml).toContain('data-testid="mobile-right-dock"');
    expect(mobileHtml).toContain('data-testid="mobile-dock-ops"');
    expect(mobileHtml).toContain('data-testid="mobile-dock-keyboard"');
    expect(mobileHtml).toContain('data-testid="mobile-dock-desktop"');
    expect(mobileHtml).toContain('data-testid="mobile-dock-taskview"');
    expect(mobileHtml).toContain('操作');
    expect(mobileHtml).toContain('键盘');
    expect(mobileHtml).toContain('显示桌面');
    expect(mobileHtml).toContain('展示所有窗口');
    expect(mobileHtml).toContain('data-testid="mobile-mouse-left"');
    expect(mobileHtml).toContain('data-testid="mobile-mouse-right"');
    expect(mobileHtml).toContain('data-testid="mobile-mouse-middle"');
    expect(mobileHtml).toContain('data-testid="mobile-scroll-track"');
    const cursorTag = mobileHtml.match(/<[^>]*data-testid="mobile-virtual-cursor"[^>]*>/)?.[0];
    expect(cursorTag).toContain('data-cursor-shape="default"');
    expect(cursorTag).toContain('width:12px');
    expect(cursorTag).toContain('height:14px');
    expect(mobileHtml).not.toContain('data-testid="right-click-mode-btn"');

    expect(computeMobileVirtualCursorMetrics(360)).toEqual({ width: 11, height: 13 });
    expect(computeMobileVirtualCursorMetrics(412)).toEqual({ width: 13, height: 15 });
    expect(computeMobileVirtualCursorMetrics(768)).toEqual({ width: 15, height: 18 });
    expect(computeMobileVirtualCursorMetrics(0)).toEqual({ width: 12, height: 14 });

    // GPU-composited cursor transform keeps hotspot aligned across shapes, zoom, and pan.
    const stage = { width: 800, height: 400 };
    const box = { left: 44, top: 0, width: 712, height: 400 };
    expect(
      computeCursorTransformStyle({ x: 0.5, y: 0.5 }, stage, box, { x: 0, y: 0 }, 1, 'default', true),
    ).toBe('translate3d(400px, 200px, 0) translate(-11.4%, -9.6%)');
    expect(
      computeCursorTransformStyle({ x: 0.5, y: 0.5 }, stage, box, { x: 0, y: 0 }, 1, 'pointer', true),
    ).toBe('translate3d(400px, 200px, 0) translate(-31.8%, -9.6%)');
    expect(
      computeCursorTransformStyle({ x: 0.5, y: 0.5 }, stage, box, { x: 0, y: 0 }, 1, 'text', true),
    ).toBe('translate3d(400px, 200px, 0) translate(-50%, -50%)');
    expect(
      computeCursorTransformStyle({ x: 0.25, y: 0.75 }, stage, box, { x: 20, y: -10 }, 2, 'default', false),
    ).toBe('translate3d(64px, 390px, 0) translate(-50%, -50%)');

    const desktopHtml = renderToStaticMarkup(
      createElement(RemoteViewport, { ...baseProps, autoLandscape: false, mobileController: false }),
    );
    expect(desktopHtml).toContain('data-testid="preset-smooth"');
    expect(desktopHtml).toContain('data-testid="right-click-mode-btn"');
    expect(desktopHtml).toContain(COPY.remote.mobileDock.touchModeImmersive);
    expect(desktopHtml).toContain(COPY.remote.touchModeTrackpad);
    expect(desktopHtml).not.toContain('直触模式');
    expect(desktopHtml).not.toContain('data-testid="mobile-right-dock"');
    expect(desktopHtml).not.toContain('data-testid="mobile-mouse-overlay"');
    expect(desktopHtml).not.toContain('virtual-cursor');
  });

  it('does not render virtual-cursor on desktop RemoteViewport by default while rendering mobile-virtual-cursor on mobile', () => {
    const sampleHost: HostSummary = {
      host_id: 'desktop-host',
      display_name: 'Desktop Host',
      online: true,
      monitors: [{ index: 0, name: 'Primary', width: 1920, height: 1080, left: 0, top: 0, primary: true }],
      capabilities: { video_codecs: ['H264'], audio: true, clipboard: true, max_fps: 60 },
      bound_at_ms: 1,
      last_seen_ms: 2,
      active_session: true,
    };
    const commonProps: ComponentProps<typeof RemoteViewport> = {
      host: sampleHost,
      sessionState: 'connected',
      sessionController: null,
      mediaStream: null,
      stats: null,
      remoteClipboardText: '',
      remoteClipboardNotice: null,
      defaultStreamConfig: { fps: 60, bitrate_kbps: 6000, max_width: 1920 },
      errorMessage: null,
      onGoDevices: () => {},
      onDisconnect: () => {},
    };

    const desktopHtml = renderToStaticMarkup(
      createElement(RemoteViewport, { ...commonProps, mobileController: false }),
    );
    expect(desktopHtml).not.toContain('virtual-cursor');

    const mobileHtml = renderToStaticMarkup(
      createElement(RemoteViewport, { ...commonProps, mobileController: true }),
    );
    expect(mobileHtml).toContain('mobile-virtual-cursor');
  });

  it('resolves desktop and mobile network-aware default stream configs while respecting user customizations', () => {
    expect(DESKTOP_DEFAULT_STREAM_CONFIG).toEqual({ quality_tier: 'hd', fps: 60, bitrate_kbps: 7300, max_width: 1920 });
    expect(MOBILE_WIFI_DEFAULT_STREAM_CONFIG).toEqual({ quality_tier: 'hd', fps: 60, bitrate_kbps: 7300, max_width: 1920 });
    expect(MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG).toEqual({ quality_tier: 'hd', fps: 30, bitrate_kbps: 4500, max_width: 1920 });
    expect(MOBILE_UNKNOWN_DEFAULT_STREAM_CONFIG).toEqual({ quality_tier: 'hd', fps: 30, bitrate_kbps: 4500, max_width: 1920 });
    expect(MOBILE_DEFAULT_STREAM_CONFIG).toEqual(MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG);

    const defaults = createDefaultClientSettings();
    expect(resolveDefaultStreamConfig(defaults, false)).toEqual(DESKTOP_DEFAULT_STREAM_CONFIG);
    expect(resolveDefaultStreamConfig(defaults, true, 'wifi')).toEqual(MOBILE_WIFI_DEFAULT_STREAM_CONFIG);
    expect(resolveDefaultStreamConfig(defaults, true, 'cellular')).toEqual(MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG);
    expect(resolveDefaultStreamConfig(defaults, true, 'unknown')).toEqual(MOBILE_DEFAULT_STREAM_CONFIG);

    // Explicit user override (e.g. bitrate or resolution) is preserved on mobile too.
    const customized = { ...defaults, streamConfigCustomized: true, defaultBitrateKbps: 6000, customBitrateKbps: 6000 };
    expect(resolveDefaultStreamConfig(customized, true, 'wifi')).toEqual({
      quality_tier: defaults.defaultQualityTier,
      fps: defaults.defaultFps,
      bitrate_kbps: 6000,
      max_width: defaults.defaultMaxWidth,
    });
  });
});

/** 支持异步流式发送（如端到端文件传输）的 WebRTC 会话测试辅助容器。 */
async function withAsyncRemoteSession(
  run: (
    controller: RemoteSessionController,
    channels: Map<string, {
      options?: RTCDataChannelInit;
      readyState: RTCDataChannelState;
      bufferedAmount: number;
      bufferedAmountLowThreshold: number;
      onopen: (() => void) | null;
      onmessage: ((event: Pick<MessageEvent<string | ArrayBuffer>, 'data'>) => void) | null;
      onbufferedamountlow: (() => void) | null;
      send: ReturnType<typeof vi.fn<(data: string | Uint8Array) => void>>;
      close: ReturnType<typeof vi.fn<() => void>>;
    }>,
  ) => Promise<void>,
): Promise<void> {
  const channels = new Map<string, {
    options?: RTCDataChannelInit;
    readyState: RTCDataChannelState;
    bufferedAmount: number;
    bufferedAmountLowThreshold: number;
    onopen: (() => void) | null;
    onmessage: ((event: Pick<MessageEvent<string | ArrayBuffer>, 'data'>) => void) | null;
    onbufferedamountlow: (() => void) | null;
    send: ReturnType<typeof vi.fn<(data: string | Uint8Array) => void>>;
    close: ReturnType<typeof vi.fn<() => void>>;
  }>();

  class AsyncPeerConnectionStub {
    ontrack: ((event: RTCTrackEvent) => void) | null = null;
    addTransceiver = vi.fn();
    close = vi.fn();
    createDataChannel(label: string, options?: RTCDataChannelInit) {
      const channel = {
        options,
        readyState: 'open' as RTCDataChannelState,
        bufferedAmount: 0,
        bufferedAmountLowThreshold: 0,
        onopen: null as (() => void) | null,
        onmessage: null as ((event: Pick<MessageEvent<string | ArrayBuffer>, 'data'>) => void) | null,
        onbufferedamountlow: null as (() => void) | null,
        send: vi.fn<(data: string | Uint8Array) => void>(),
        close: vi.fn(() => { channel.readyState = 'closed'; }),
      };
      channels.set(label, channel);
      return channel;
    }
  }

  try {
    vi.stubGlobal('MediaStream', class MediaStreamStub {
      getTracks() { return []; }
    });
    vi.stubGlobal('RTCPeerConnection', AsyncPeerConnectionStub);
    const controller = new RemoteSessionController('async-session', [], {
      onSendOffer: vi.fn(),
      onSendIceCandidate: vi.fn(),
      onMediaStream: vi.fn(),
      onStats: vi.fn(),
      onClipboardFromHost: vi.fn(),
      onDataChannelReady: vi.fn(),
      onConnectionClosed: vi.fn(),
    });
    try {
      await run(controller, channels);
    } finally {
      controller.dispose();
    }
  } finally {
    vi.unstubAllGlobals();
  }
}

describe('v0.7.0 local shortcut policy & conflict validation', () => {
  it('exposes 10 unique default local shortcuts with localized labels', () => {
    expect(DEFAULT_LOCAL_SHORTCUTS).toHaveLength(10);
    const combos = new Set(DEFAULT_LOCAL_SHORTCUTS.map((item) => normalizeShortcutCombo(item.combo)));
    expect(combos.size).toBe(10);
    for (const binding of DEFAULT_LOCAL_SHORTCUTS) {
      expect(binding.enabled).toBe(true);
      expect(COPY.remote.localShortcutLabels[binding.action]).toMatch(/\S/);
    }
  });

  it('normalizes canonical combos and rejects bare keys, Shift-only keys, bare modifiers, and Escape', () => {
    expect(normalizeShortcutCombo('ctrl+alt+Enter')).toBe('Control+Alt+Enter');
    expect(normalizeShortcutCombo('Shift+Alt+ctrl+keyk')).toBe('Control+Alt+Shift+KeyK');
    expect(normalizeShortcutCombo('cmd+Digit0')).toBe('Meta+Digit0');

    expect(normalizeShortcutCombo('KeyA')).toBeNull();
    expect(normalizeShortcutCombo('Shift+KeyA')).toBeNull();
    expect(normalizeShortcutCombo('Control+ControlLeft')).toBeNull();
    expect(normalizeShortcutCombo('Escape')).toBeNull();
    expect(normalizeShortcutCombo('Control+Escape')).toBeNull();
    expect(normalizeShortcutCombo('Control+Alt+Escape')).toBeNull();

    expect(formatKeyboardEventToCombo({
      ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, code: 'KeyA',
    })).toBeNull();
    expect(formatKeyboardEventToCombo({
      ctrlKey: true, altKey: true, shiftKey: false, metaKey: false, code: 'Escape',
    })).toBeNull();
    expect(formatKeyboardEventToCombo({
      ctrlKey: true, altKey: true, shiftKey: false, metaKey: false, code: 'ArrowLeft',
    })).toBe('Control+Alt+ArrowLeft');
  });

  it('intercepts duplicate and invalid shortcut edits without mutating existing bindings (AC #4)', () => {
    const initial = DEFAULT_LOCAL_SHORTCUTS.map((item) => ({ ...item }));
    const conflictValidation = validateShortcutBinding(initial, 'toggle_hud', 'Control+Alt+Enter');
    expect(conflictValidation).toEqual({
      ok: false,
      error: 'conflict',
      conflictAction: 'toggle_fullscreen',
    });

    const conflictUpdate = updateShortcutBinding(initial, 'toggle_hud', 'Control+Alt+Enter');
    expect(conflictUpdate.result).toEqual({
      ok: false,
      error: 'conflict',
      conflictAction: 'toggle_fullscreen',
    });
    expect(conflictUpdate.bindings).toBe(initial);
    expect(initial.find((b) => b.action === 'toggle_hud')?.combo).toBe('Control+Alt+KeyH');

    const invalidUpdate = updateShortcutBinding(initial, 'toggle_hud', 'Escape');
    expect(invalidUpdate.result).toEqual({ ok: false, error: 'invalid_key' });
    expect(invalidUpdate.bindings).toBe(initial);

    const validUpdate = updateShortcutBinding(initial, 'toggle_hud', 'Control+Alt+KeyU');
    expect(validUpdate.result).toEqual({ ok: true, combo: 'Control+Alt+KeyU' });
    expect(validUpdate.bindings).not.toBe(initial);
    expect(validUpdate.bindings.find((b) => b.action === 'toggle_hud')?.combo).toBe('Control+Alt+KeyU');
    expect(initial.find((b) => b.action === 'toggle_hud')?.combo).toBe('Control+Alt+KeyH');
  });

  it('matches enabled local shortcuts and formats human-readable combo labels', () => {
    const bindings = DEFAULT_LOCAL_SHORTCUTS.map((item) => ({ ...item }));
    expect(matchLocalShortcut(bindings, {
      ctrlKey: true, altKey: true, shiftKey: false, metaKey: false, code: 'Enter',
    })).toBe('toggle_fullscreen');
    expect(matchLocalShortcut(bindings, {
      ctrlKey: true, altKey: true, shiftKey: false, metaKey: false, code: 'ArrowLeft',
    })).toBe('prev_monitor');
    expect(matchLocalShortcut(bindings, {
      ctrlKey: true, altKey: false, shiftKey: false, metaKey: false, code: 'Digit0',
    })).toBe('zoom_reset');

    const disabledFullscreen = bindings.map((item) => (
      item.action === 'toggle_fullscreen' ? { ...item, enabled: false } : item
    ));
    expect(matchLocalShortcut(disabledFullscreen, {
      ctrlKey: true, altKey: true, shiftKey: false, metaKey: false, code: 'Enter',
    })).toBeNull();

    expect(formatComboForDisplay('Control+Alt+ArrowLeft')).toBe('Ctrl + Alt + ←');
    expect(formatComboForDisplay('Control+Digit0')).toBe('Ctrl + 0');
    expect(formatComboForDisplay('Control+Alt+KeyH')).toBe('Ctrl + Alt + H');
  });

  it('sanitizes persisted shortcut lists by reverting conflicting or corrupt entries', () => {
    const cleaned = sanitizeLocalShortcuts([
      { action: 'toggle_hud', combo: 'Control+Alt+Enter', enabled: true },
      { action: 'zoom_in', combo: 'Escape', enabled: false },
      { action: 'unknown_action', combo: 'Control+KeyX', enabled: true },
    ]);
    expect(cleaned).toHaveLength(10);
    expect(cleaned.find((b) => b.action === 'toggle_fullscreen')?.combo).toBe('Control+Alt+Enter');
    expect(cleaned.find((b) => b.action === 'toggle_hud')?.combo).toBe('Control+Alt+KeyH');
    expect(cleaned.find((b) => b.action === 'zoom_in')).toEqual({
      action: 'zoom_in',
      combo: 'Control+Equal',
      enabled: false,
    });
  });
});

describe('v0.7.0 RemoteSessionController file transfer & consent gate', () => {
  it('encodes binary file chunks using [u16 LE id_len][id_utf8][u64 LE offset][chunk]', () => {
    const payload = Uint8Array.of(0xde, 0xad, 0xbe, 0xef);
    const packet = encodeFileChunkPacket('ft-42', 65_536, payload);
    const view = new DataView(packet.buffer, packet.byteOffset, packet.byteLength);

    expect(view.getUint16(0, true)).toBe(5);
    expect(new TextDecoder().decode(packet.subarray(2, 7))).toBe('ft-42');
    expect(view.getBigUint64(7, true)).toBe(65_536n);
    expect(Array.from(packet.subarray(15))).toEqual([0xde, 0xad, 0xbe, 0xef]);

    expect(() => encodeFileChunkPacket('', 0, payload)).toThrow(RangeError);
  });

  it('runs end-to-end offer -> accept -> chunk stream -> complete and clears finished transfers', async () => {
    await withAsyncRemoteSession(async (controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const fileChannel = channels.get(FILE_CHANNEL_LABEL)!;
      expect(fileChannel.options).toEqual({ ordered: true });

      const snapshots: FileTransferItem[][] = [];
      controller.setFileTransferListener((items) => snapshots.push(items));

      const content = Uint8Array.from({ length: 40_000 }, (_, i) => i % 251);
      const mockFile: SendableFile = {
        name: 'report.pdf',
        size: content.byteLength,
        slice: (start: number, end: number) => ({
          arrayBuffer: async () => content.slice(start, end).buffer,
        }),
      };

      const sendPromise = controller.sendFile(mockFile, 'overwrite');

      const offerMsg = JSON.parse(control.send.mock.calls[0][0] as string) as {
        type: string;
        transfer_id: string;
        file_name: string;
        file_size: number;
        conflict_policy: string;
      };
      expect(offerMsg).toMatchObject({
        type: 'file_transfer_offer',
        file_name: 'report.pdf',
        file_size: 40_000,
        conflict_policy: 'overwrite',
      });

      control.onmessage!({
        data: JSON.stringify({
          type: 'file_transfer_accept',
          transfer_id: offerMsg.transfer_id,
          offset: 0,
          resolved_name: 'report.pdf',
          receive_dir: 'C:\\Users\\Demo\\Downloads\\Telekin',
        }),
      });

      const transferId = await sendPromise;
      expect(transferId).toBe(offerMsg.transfer_id);
      // 40,000 bytes / 32 KiB (32,768) => 2 binary chunk frames.
      expect(fileChannel.send).toHaveBeenCalledTimes(2);
      const firstPacket = fileChannel.send.mock.calls[0][0] as Uint8Array;
      const secondPacket = fileChannel.send.mock.calls[1][0] as Uint8Array;
      expect(firstPacket.byteLength).toBe(2 + transferId.length + 8 + 32_768);
      expect(secondPacket.byteLength).toBe(2 + transferId.length + 8 + (40_000 - 32_768));

      control.onmessage!({
        data: JSON.stringify({
          type: 'file_transfer_complete',
          transfer_id: transferId,
          saved_path: 'C:\\Users\\Demo\\Downloads\\Telekin\\report.pdf',
          bytes_written: 40_000,
        }),
      });

      const latest = snapshots.at(-1)!;
      expect(latest).toHaveLength(1);
      expect(latest[0]).toMatchObject({
        transferId,
        fileName: 'report.pdf',
        status: 'completed',
        bytesSent: 40_000,
        savedPath: 'C:\\Users\\Demo\\Downloads\\Telekin\\report.pdf',
      });

      controller.clearFinishedFileTransfers();
      expect(snapshots.at(-1)).toEqual([]);
    });
  });

  it('cancels an offering file transfer and notifies the host cleanly', async () => {
    await withAsyncRemoteSession(async (controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const snapshots: FileTransferItem[][] = [];
      controller.setFileTransferListener((items) => snapshots.push(items));

      const mockFile: SendableFile = {
        name: 'big.zip',
        size: 1024,
        slice: () => ({ arrayBuffer: async () => new ArrayBuffer(1024) }),
      };

      const sendPromise = controller.sendFile(mockFile, 'rename');
      const offerMsg = JSON.parse(control.send.mock.calls[0][0] as string) as { transfer_id: string };
      controller.cancelFileTransfer(offerMsg.transfer_id);
      await sendPromise;

      expect(control.send.mock.calls.map(([raw]) => JSON.parse(raw as string))).toEqual([
        expect.objectContaining({ type: 'file_transfer_offer', transfer_id: offerMsg.transfer_id }),
        { type: 'file_transfer_cancel', transfer_id: offerMsg.transfer_id },
      ]);
      expect(snapshots.at(-1)?.[0]).toMatchObject({
        transferId: offerMsg.transfer_id,
        status: 'cancelled',
      });
    });
  });

  it('delivers and replays session_consent_state snapshots to listeners', () => {
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const pending: SessionConsentState = {
        status: 'pending',
        host_name: 'Studio-PC',
        client_name: 'MacBook',
      };
      control.onmessage!({ data: JSON.stringify({ type: 'session_consent_state', ...pending }) });

      const lateListener = vi.fn();
      controller.setConsentStateListener(lateListener);
      expect(lateListener).toHaveBeenCalledExactlyOnceWith(pending);

      const approved: SessionConsentState = {
        status: 'approved',
        host_name: 'Studio-PC',
        client_name: 'MacBook',
      };
      control.onmessage!({ data: JSON.stringify({ type: 'session_consent_state', ...approved }) });
      expect(lateListener).toHaveBeenLastCalledWith(approved);
    });
  });
});

describe('v0.7.0 UI acceptance criteria rendering', () => {
  const dualMonitorHost: HostSummary = {
    host_id: 'studio-pc',
    display_name: 'Studio-PC',
    online: true,
    monitors: [
      { index: 0, name: 'DISPLAY1', width: 2560, height: 1440, left: 0, top: 0, primary: true },
      { index: 1, name: 'VDD1', width: 1920, height: 1080, left: 2560, top: 0, primary: false },
    ],
    capabilities: { video_codecs: ['h264', 'h265'], audio: true, clipboard: true, max_fps: 120 },
    bound_at_ms: 1,
    last_seen_ms: 2,
    active_session: false,
  };

  function makeDrawersProps(overrides?: {
    quality?: Partial<RemoteDrawersProps['quality']>;
    shortcuts?: Partial<RemoteDrawersProps['shortcuts']>;
    files?: Partial<RemoteDrawersProps['files']>;
  }): Omit<RemoteDrawersProps, 'activeDrawer'> {
    return {
      clipboard: {
        remoteClipboardNotice: null,
        clipboardStatus: null,
        clipboardDraft: '',
        setClipboardDraft: vi.fn(),
        handlePushClipboard: vi.fn(),
        handleCopyLocal: vi.fn(),
        handleReadLocalAndPush: vi.fn(),
      },
      quality: {
        host: { ...dualMonitorHost, monitors: [dualMonitorHost.monitors[0]] },
        fps: 60,
        setFps: vi.fn(),
        bitrateKbps: 6000,
        setBitrateKbps: vi.fn(),
        maxWidth: 1920,
        setMaxWidth: vi.fn(),
        monitorIndex: 0,
        setMonitorDraft: vi.fn(),
        audioVolume: 0.8,
        setAudioVolume: vi.fn(),
        useWebCodecsCanvas: false,
        codec: 'h264',
        setCodec: vi.fn(),
        chroma: 'yuv420',
        setChroma: vi.fn(),
        colorDepth: 'bit8',
        setColorDepth: vi.fn(),
        virtualDisplayDriver: 'IddSampleDriver',
        virtualMonitorCount: 1,
        maxVirtualMonitors: 4,
        privacyActive: false,
        mouseMode: 'smart',
        onMouseModeChange: vi.fn(),
        gameMouseSpeed: 1.0,
        onGameMouseSpeedChange: vi.fn(),
        displayMode: '1920x1080@60',
        setDisplayMode: vi.fn(),
        sendDisplayCommand: vi.fn(),
        onMatchClientResolution: vi.fn(),
        inputPrefs: createDefaultRemoteInputPreferences(),
        onInputPrefChange: vi.fn(),
        handleApplyQuality: vi.fn(),
        ...overrides?.quality,
      },
      shortcuts: {
        sendShortcut: vi.fn(),
        releaseInputs: vi.fn(),
        handleSyncLockKeys: vi.fn(),
        handleResetInput: vi.fn(),
        privilegeLevel: 'system_service',
        handleSendSas: vi.fn(),
        privacyActive: false,
        togglePrivacy: vi.fn(),
        featureNotice: null,
        mobileTextDraft: '',
        setMobileTextDraft: vi.fn(),
        handleDirectText: vi.fn(),
        handleMobilePasteText: vi.fn(),
        localShortcuts: DEFAULT_LOCAL_SHORTCUTS,
        onLocalShortcutsChange: vi.fn(),
        onResetLocalShortcuts: vi.fn(),
        ...overrides?.shortcuts,
      },
      files: {
        connected: true,
        items: [],
        conflictPolicy: 'rename',
        onConflictPolicyChange: vi.fn(),
        onSendFiles: vi.fn(),
        onCancelTransfer: vi.fn(),
        onClearFinished: vi.fn(),
        ...overrides?.files,
      },
      agent: agentDrawerProps,
    };
  }

  it('renders 3-state mouse mode, files drawer, mini-window, multi-monitor controls, and 32px collapsed HUD capsule (AC #1 & #2)', () => {
    const hudBaseProps: ComponentProps<typeof RemoteFloatingHud> = {
      host: dualMonitorHost,
      sessionState: 'connected',
      stats: {
        connectionState: 'connected',
        iceState: 'connected',
        icePath: 'host',
        rttMs: 18,
        videoFps: 60,
        videoWidth: 2560,
        videoHeight: 1440,
        bitrateKbps: 6200,
        packetsLost: 0,
        packetsLostDelta: 0,
        hostTelemetry: null,
      },
      monitorIndex: 0,
      activePreset: 'balanced',
      viewScaleMode: 'fit',
      zoom: 1,
      isFullscreen: true,
      isPointerLocked: false,
      mouseMode: 'smart',
      onMouseModeChange: vi.fn(),
      audioMuted: false,
      drawerTab: 'none',
      fullscreenEdgeReveal: true,
      miniWindowActive: false,
      onMiniWindowToggle: vi.fn(),
      onMonitorSelect: vi.fn(),
      onPresetSelect: vi.fn(),
      onScaleModeChange: vi.fn(),
      onZoomChange: vi.fn(),
      onAudioToggle: vi.fn(),
      onDrawerToggle: vi.fn(),
      onRequestKeyframe: vi.fn(),
      onFullscreenToggle: vi.fn(),
      onDisconnect: vi.fn(),
    };

    const expanded = renderToStaticMarkup(createElement(RemoteFloatingHud, { ...hudBaseProps, collapsed: false }));
    expect(expanded).toContain('data-testid="mouse-mode-smart"');
    expect(expanded).toContain('data-testid="mouse-mode-game"');
    expect(expanded).toContain('data-testid="mouse-mode-emulated"');
    expect(expanded).toContain('data-testid="hud-drawer-files"');
    expect(expanded).toContain('data-testid="mini-window-btn"');
    expect(expanded).toContain('data-testid="hud-prev-monitor-btn"');
    expect(expanded).toContain('data-testid="hud-next-monitor-btn"');

    const collapsed = renderToStaticMarkup(createElement(RemoteFloatingHud, { ...hudBaseProps, collapsed: true }));
    expect(collapsed).toContain('data-testid="hud-collapsed-capsule"');
    expect(collapsed).toContain('18ms · 60 FPS');
    expect(collapsed).toContain('data-testid="fullscreen-edge-reveal"');
    expect(collapsed).not.toContain('data-testid="preset-hd"');
  });

  it('renders StatePanel for pending_consent with host name, connection steps, and cancel button (AC #6)', () => {
    const consentHtml = renderToStaticMarkup(createElement(RemoteViewport, {
      host: dualMonitorHost,
      sessionState: 'pending_consent',
      sessionController: null,
      mediaStream: null,
      stats: null,
      remoteClipboardText: '',
      remoteClipboardNotice: null,
      defaultStreamConfig: { fps: 30, bitrate_kbps: 4000 },
      errorMessage: null,
      consentState: { status: 'pending', host_name: 'Studio-PC', client_name: 'Laptop' },
      onGoDevices: vi.fn(),
      onDisconnect: vi.fn(),
      onCancelConnect: vi.fn(),
    }));
    expect(consentHtml).toContain('data-testid="pending-consent-panel"');
    expect(consentHtml).toContain(COPY.remote.waitingConsentDesc('Studio-PC'));
    expect(consentHtml).toContain(COPY.remote.stepRequesting);
    expect(consentHtml).toContain(COPY.remote.stepWaitingConsent);
    expect(consentHtml).toContain(COPY.remote.stepNegotiating);
    expect(consentHtml).toContain(COPY.remote.stepConnected);
    expect(consentHtml).toContain('data-testid="cancel-connect-btn"');

    const errorHtml = renderToStaticMarkup(createElement(RemoteViewport, {
      host: dualMonitorHost,
      sessionState: 'failed',
      sessionController: null,
      mediaStream: null,
      stats: null,
      remoteClipboardText: '',
      remoteClipboardNotice: null,
      defaultStreamConfig: { fps: 30, bitrate_kbps: 4000 },
      errorMessage: '连接超时',
      onGoDevices: vi.fn(),
      onDisconnect: vi.fn(),
      onRetryConnect: vi.fn(),
    }));
    expect(errorHtml).toContain('data-testid="remote-error-state"');
    expect(errorHtml).toContain('data-testid="retry-connect-btn"');
    expect(errorHtml).toContain('data-testid="error-go-devices-btn"');

    const emptyHtml = renderToStaticMarkup(createElement(StatePanel, {
      kind: 'empty',
      title: COPY.remote.emptyTitle,
      description: COPY.remote.emptyDesc,
      testId: 'custom-empty-panel',
    }));
    expect(emptyHtml).toContain('data-testid="custom-empty-panel"');
    expect(emptyHtml).toContain('data-kind="empty"');
  });

  it('renders high-RTT suggestion when adaptive quality is off and RTT >= 180ms (AC #3)', () => {
    const store = new Map<string, string>();
    saveRemoteInputPreferences({ ...createDefaultRemoteInputPreferences(), adaptiveQuality: false }, {
      setItem: (k, v) => { store.set(k, v); },
    });
    vi.stubGlobal('window', {
      innerWidth: 1440,
      innerHeight: 900,
      localStorage: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => { store.set(k, v); },
      },
    });
    try {
      const html = renderToStaticMarkup(createElement(RemoteViewport, {
        host: dualMonitorHost,
        sessionState: 'connected',
        sessionController: null,
        mediaStream: null,
        stats: {
          connectionState: 'connected',
          iceState: 'connected',
          icePath: 'relay',
          rttMs: 215,
          videoFps: 30,
          videoWidth: 1920,
          videoHeight: 1080,
          bitrateKbps: 3000,
          packetsLost: 0,
          packetsLostDelta: 0,
          hostTelemetry: null,
        },
        remoteClipboardText: '',
        remoteClipboardNotice: null,
        defaultStreamConfig: { fps: 30, bitrate_kbps: 4000 },
        errorMessage: null,
        onGoDevices: vi.fn(),
        onDisconnect: vi.fn(),
      }));
      expect(html).toContain('data-testid="high-rtt-suggestion"');
      expect(html).toContain('data-testid="enable-adaptive-quality-btn"');
      expect(html).toContain(COPY.remote.highRttSuggestion);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('renders virtual display quota, auto-restore hint, sole-screen guard, mouse modes, and micro-copy (AC #5 & #7)', () => {
    const soleHtml = renderToStaticMarkup(createElement(RemoteDrawers, {
      activeDrawer: 'quality',
      ...makeDrawersProps({
        quality: {
          mouseMode: 'emulated',
          privacyActive: true,
          virtualDisplayDriver: 'IddSampleDriver',
          virtualMonitorCount: 1,
          maxVirtualMonitors: 4,
        },
      }),
    }));
    expect(soleHtml).toContain('data-testid="virtual-display-quota"');
    expect(soleHtml).toContain(COPY.remote.virtualDisplayQuota(1, 4));
    expect(soleHtml).toContain(COPY.remote.virtualDisplayAutoRestoreHint);
    expect(soleHtml).toContain('data-testid="virtual-display-sole-guard"');
    expect(soleHtml).toContain(COPY.remote.virtualDisplaySoleGuard);
    expect(openingTag(soleHtml, 'create-virtual-display-btn')).not.toContain(' disabled');
    expect(openingTag(soleHtml, 'remove-virtual-display-btn')).toContain(' disabled');
    expect(soleHtml).toContain('data-testid="drawer-mouse-mode-smart"');
    expect(soleHtml).toContain('data-testid="drawer-mouse-mode-game"');
    expect(soleHtml).toContain('data-testid="drawer-mouse-mode-emulated"');
    expect(soleHtml).toContain('data-testid="pref-game-mouse-speed"');
    expect(soleHtml).toContain('data-testid="drawer-emulated-privacy-caveat"');
    expect(soleHtml).toContain(COPY.remote.naturalScrollDesc);
    expect(soleHtml).toContain(COPY.remote.adaptiveQualityDesc);

    const maxedMultiHtml = renderToStaticMarkup(createElement(RemoteDrawers, {
      activeDrawer: 'quality',
      ...makeDrawersProps({
        quality: {
          host: dualMonitorHost,
          virtualDisplayDriver: 'IddSampleDriver',
          virtualMonitorCount: 4,
          maxVirtualMonitors: 4,
        },
      }),
    }));
    expect(openingTag(maxedMultiHtml, 'create-virtual-display-btn')).toContain(' disabled');
    expect(openingTag(maxedMultiHtml, 'remove-virtual-display-btn')).not.toContain(' disabled');
    expect(maxedMultiHtml).toContain('data-testid="virtual-display-limit-hint"');
    expect(maxedMultiHtml).toContain('data-testid="drawer-prev-monitor-btn"');
    expect(maxedMultiHtml).toContain('data-testid="drawer-next-monitor-btn"');
  });

  it('renders local shortcuts policy notice, all 10 bindings, and reset defaults inside ShortcutsDrawer (AC #4)', () => {
    const html = renderToStaticMarkup(createElement(RemoteDrawers, {
      activeDrawer: 'shortcuts',
      ...makeDrawersProps({ shortcuts: { defaultTab: 'local' } }),
    }));
    expect(html).toContain('data-testid="shortcuts-tab-remote"');
    expect(html).toContain('data-testid="shortcuts-tab-local"');
    expect(html).toContain('data-testid="local-shortcuts-policy-notice"');
    expect(html).toContain(COPY.remote.localShortcutsPolicyNotice);
    for (const binding of DEFAULT_LOCAL_SHORTCUTS) {
      expect(html).toContain(`data-testid="shortcut-edit-${binding.action}"`);
      expect(html).toContain(formatComboForDisplay(binding.combo));
    }
    expect(html).toContain('data-testid="shortcut-reset-defaults"');
  });

  it('renders FileTransferDrawer conflict selector, progress items, cancel & clear buttons, and mobile ops entries', () => {
    const items: FileTransferItem[] = [
      {
        transferId: 'ft-1',
        fileName: 'build.zip',
        fileSize: 1000,
        bytesSent: 500,
        status: 'transferring',
        speedBps: 250,
      },
      {
        transferId: 'ft-2',
        fileName: 'notes.txt',
        resolvedName: 'notes (1).txt',
        fileSize: 200,
        bytesSent: 200,
        status: 'completed',
        speedBps: 0,
        savedPath: 'C:\\Users\\Demo\\Downloads\\Telekin\\notes (1).txt',
      },
    ];
    const drawerHtml = renderToStaticMarkup(createElement(FileTransferDrawer, {
      connected: true,
      items,
      conflictPolicy: 'rename',
      onConflictPolicyChange: vi.fn(),
      onSendFiles: vi.fn(),
      onCancelTransfer: vi.fn(),
      onClearFinished: vi.fn(),
    }));
    expect(drawerHtml).toContain('data-testid="file-conflict-policy-select"');
    expect(drawerHtml).toContain('data-testid="file-transfer-item-ft-1"');
    expect(drawerHtml).toContain('data-testid="file-transfer-cancel-ft-1"');
    expect(drawerHtml).toContain('50%');
    expect(drawerHtml).toContain('data-testid="file-transfer-item-ft-2"');
    expect(drawerHtml).toContain('notes.txt → notes (1).txt');
    expect(drawerHtml).toContain('data-testid="file-transfer-clear-btn"');

    const mobileOpsHtml = renderToStaticMarkup(createElement(MobileRemotePanels, {
      activePanel: 'ops',
      onClose: vi.fn(),
      host: dualMonitorHost,
      sessionState: 'connected',
      stats: null,
      monitorIndex: 0,
      activePreset: 'balanced',
      touchMode: 'trackpad',
      onTouchModeChange: vi.fn(),
      showFloatingMouse: true,
      onToggleFloatingMouse: vi.fn(),
      emulatedCursor: false,
      onToggleEmulatedCursor: vi.fn(),
      audioMuted: false,
      onAudioToggle: vi.fn(),
      privacyActive: false,
      inputPrefs: createDefaultRemoteInputPreferences(),
      onInputPrefChange: vi.fn(),
      onMonitorSelect: vi.fn(),
      onPresetSelect: vi.fn(),
      onRequestKeyframe: vi.fn(),
      onOpenDrawer: vi.fn(),
      onGoDevices: vi.fn(),
      onDisconnect: vi.fn(),
      stickyModifiers: new Set<string>(),
      onToggleStickyModifier: vi.fn(),
      onSendShortcut: vi.fn(),
      onSendSas: vi.fn(),
      onReleaseInputs: vi.fn(),
      mobileTextDraft: '',
      onMobileTextDraftChange: vi.fn(),
      onDirectTextSubmit: vi.fn(),
      onMobilePasteText: vi.fn(),
    }));
    expect(mobileOpsHtml).toContain('data-testid="mobile-emulated-cursor-toggle"');
    expect(mobileOpsHtml).toContain('data-testid="mobile-open-files-btn"');
    expect(mobileOpsHtml).toContain(COPY.remote.fileTransferTitle);
  });

  it('renders DevicesView "本机被控中" banner, favorites, recent quick-connect, and LocalHostPanel security settings', () => {
    const store = new Map<string, string>();
    const storage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => { store.set(k, v); },
    };
    saveFavoriteHostIds(['studio-pc'], storage);
    recordRecentHostId('studio-pc', storage);
    vi.stubGlobal('window', { localStorage: storage });
    try {
      const html = renderDevices({
        hosts: [bjyHost, dualMonitorHost],
        localHostStatus: {
          lifecycle: 'controlling',
          host_id: bjyHost.host_id,
          display_name: bjyHost.display_name,
          encoder_label: 'nvenc',
          monitor_count: 1,
          active_client_name: 'iQOO Neo10 Pro+',
          last_error: null,
          minimize_to_tray: true,
        },
        onStopLocalHost: vi.fn(),
      });
      expect(html).toContain('data-testid="host-being-controlled-banner"');
      expect(html).toContain(COPY.localHost.beingControlledBanner('iQOO Neo10 Pro+'));
      expect(html).toContain('data-testid="host-controlled-disconnect-btn"');
      expect(html).toContain('data-testid="favorite-host-studio-pc"');
      expect(html).toContain('data-testid="recent-hosts-strip"');
      expect(html).toContain('data-testid="recent-host-studio-pc"');
    } finally {
      vi.unstubAllGlobals();
    }

    const panelHtml = renderToStaticMarkup(createElement(LocalHostPanel, {
      embedded: true,
      settings: createDefaultLocalHostSettings(),
      securityPrefs: {
        requireConsent: false,
        trustedClients: ['MacBook Pro'],
        fileReceiveDir: 'D:\\TelekinDownloads',
      },
      onChangeSettings: vi.fn(),
      onChangeSecurityPrefs: vi.fn(),
    }));
    expect(panelHtml).toContain('data-testid="local-host-require-consent-toggle"');
    expect(openingTag(panelHtml, 'local-host-require-consent-toggle')).not.toContain(' checked');
    expect(panelHtml).toContain('data-testid="local-host-file-receive-dir"');
    expect(panelHtml).toContain('D:\\TelekinDownloads');
    expect(panelHtml).toContain('data-testid="local-host-trusted-clients"');
    expect(panelHtml).toContain('MacBook Pro');
    expect(panelHtml).toContain('data-testid="clear-trusted-clients-btn"');
  });
});

describe('v0.7.0 preferences, favorites & recent hosts persistence', () => {
  function createMemoryStorage() {
    const values = new Map<string, string>();
    return {
      values,
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => { values.set(key, value); },
    };
  }

  it('round-trips HostSecurityPrefs with safe defaults and corrupt-storage fallback', () => {
    const defaults = createDefaultHostSecurityPrefs();
    expect(defaults).toEqual({ requireConsent: false, trustedClients: [], fileReceiveDir: '' });

    const storage = createMemoryStorage();
    const prefs: HostSecurityPrefs = {
      requireConsent: true,
      trustedClients: [' Laptop ', 'Phone', 'Laptop', ''],
      fileReceiveDir: '  D:\\Drops  ',
    };
    saveHostSecurityPrefs(prefs, storage);
    expect(loadHostSecurityPrefs(storage)).toEqual({
      requireConsent: true,
      trustedClients: ['Laptop', 'Phone'],
      fileReceiveDir: 'D:\\Drops',
    });
    expect(loadHostSecurityPrefs({ getItem: () => '{broken' })).toEqual(defaults);
  });

  it('round-trips RemoteControlPrefs, clamps gameMouseSpeed, and falls back safely', () => {
    const defaults = createDefaultRemoteControlPrefs();
    expect(defaults.mouseMode).toBe('smart');
    expect(defaults.gameMouseSpeed).toBe(1.0);
    expect(defaults.fileConflictPolicy).toBe('rename');
    expect(defaults.localShortcuts).toHaveLength(10);

    const storage = createMemoryStorage();
    const custom: RemoteControlPrefs = {
      mouseMode: 'emulated',
      gameMouseSpeed: 2.25,
      fileConflictPolicy: 'skip',
      localShortcuts: updateShortcutBinding(defaults.localShortcuts, 'toggle_hud', 'Control+Alt+KeyU').bindings,
    };
    saveRemoteControlPrefs(custom, storage);
    expect(loadRemoteControlPrefs(storage)).toEqual(custom);

    const clamped = loadRemoteControlPrefs({
      getItem: () => JSON.stringify({
        mouseMode: 'unknown',
        gameMouseSpeed: 9.9,
        fileConflictPolicy: 'invalid',
        localShortcuts: [{ action: 'toggle_hud', combo: 'Escape', enabled: false }],
      }),
    });
    expect(clamped.mouseMode).toBe('smart');
    expect(clamped.gameMouseSpeed).toBe(3.0);
    expect(clamped.fileConflictPolicy).toBe('rename');
    expect(clamped.localShortcuts.find((b) => b.action === 'toggle_hud')).toEqual({
      action: 'toggle_hud',
      combo: 'Control+Alt+KeyH',
      enabled: false,
    });
    expect(loadRemoteControlPrefs({ getItem: () => '{bad' })).toEqual(defaults);
  });

  it('persists FavoriteHostIds and RecentHostIds with deduplication, ordering, and cap', () => {
    const storage = createMemoryStorage();
    expect(loadFavoriteHostIds(storage)).toEqual([]);
    saveFavoriteHostIds([' pc-1 ', 'pc-2', 'pc-1', ''], storage);
    expect(loadFavoriteHostIds(storage)).toEqual(['pc-1', 'pc-2']);
    expect(loadFavoriteHostIds({ getItem: () => 'not-json' })).toEqual([]);

    expect(loadRecentHostIds(storage)).toEqual([]);
    for (let i = 1; i <= 12; i += 1) {
      recordRecentHostId(`host-${i}`, storage);
    }
    const afterRevisit = recordRecentHostId('host-5', storage);
    expect(afterRevisit).toHaveLength(10);
    expect(afterRevisit[0]).toBe('host-5');
    expect(afterRevisit[1]).toBe('host-12');
    expect(loadRecentHostIds(storage)).toEqual(afterRevisit);
    expect(loadRecentHostIds({ getItem: () => '{broken' })).toEqual([]);
  });
});

describe('Quality Tier & FPS Decoupling (single-source contract, bitrate matrix, migration, clamp echo, UI)', () => {
  it('matches crates/telekin-protocol/quality-presets.json single-source contract exactly', () => {
    expect(STREAM_CONFIG_SCHEMA_VERSION).toBe(qualityPresetsContract.schema_version);
    expect(QUALITY_FPS_SPEC).toEqual(qualityPresetsContract.fps);
    expect(QUALITY_BITRATE_SPEC).toEqual(qualityPresetsContract.bitrate);
    expect(QUALITY_TIER_SPECS).toEqual(
      qualityPresetsContract.tiers.map((tier) => ({
        id: tier.id,
        label: tier.label,
        maxWidth: tier.max_width,
        baseBitrateKbps: tier.base_bitrate_kbps,
        description: tier.description,
      })),
    );
    expect(QUALITY_TIERS).toEqual(QUALITY_TIER_SPECS);

    expect(DESKTOP_DEFAULT_STREAM_CONFIG.quality_tier).toBe(qualityPresetsContract.defaults.desktop.tier);
    expect(DESKTOP_DEFAULT_STREAM_CONFIG.fps).toBe(qualityPresetsContract.defaults.desktop.fps);
    expect(MOBILE_WIFI_DEFAULT_STREAM_CONFIG.quality_tier).toBe(qualityPresetsContract.defaults.mobile_wifi.tier);
    expect(MOBILE_WIFI_DEFAULT_STREAM_CONFIG.fps).toBe(qualityPresetsContract.defaults.mobile_wifi.fps);
    expect(MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG.quality_tier).toBe(qualityPresetsContract.defaults.mobile_cellular.tier);
    expect(MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG.fps).toBe(qualityPresetsContract.defaults.mobile_cellular.fps);
    expect(MOBILE_UNKNOWN_DEFAULT_STREAM_CONFIG.quality_tier).toBe(qualityPresetsContract.defaults.mobile_unknown.tier);
    expect(MOBILE_UNKNOWN_DEFAULT_STREAM_CONFIG.fps).toBe(qualityPresetsContract.defaults.mobile_unknown.fps);

    // Canonical tier parsing + legacy fhd -> qhd alias
    expect(parseQualityTier('smooth')).toBe('smooth');
    expect(parseQualityTier('hd')).toBe('hd');
    expect(parseQualityTier('qhd')).toBe('qhd');
    expect(parseQualityTier('fhd')).toBe('qhd');
    expect(parseQualityTier('FHD')).toBe('qhd');
    expect(parseQualityTier('native')).toBe('native');
    expect(parseQualityTier('ultra')).toBeNull();
    expect(parseQualityTier(null)).toBeNull();
  });

  it('computes the exact 4 tiers × {15, 24, 30, 45, 60, 120} effective bitrate matrix and override bounds', () => {
    const matrix: Record<QualityTier, Record<number, number>> = {
      smooth: { 15: 1200, 24: 1700, 30: 2000, 45: 2700, 60: 3200, 120: 4000 },
      hd: { 15: 2800, 24: 3800, 30: 4500, 45: 6000, 60: 7300, 120: 9000 },
      qhd: { 15: 5500, 24: 7700, 30: 9000, 45: 12000, 60: 14600, 120: 18000 },
      native: { 15: 9800, 24: 13700, 30: 16000, 45: 21300, 60: 26000, 120: 32000 },
    };

    for (const tier of Object.keys(matrix) as QualityTier[]) {
      for (const [fpsStr, expectedKbps] of Object.entries(matrix[tier])) {
        const fps = Number(fpsStr);
        expect(effectiveBitrateFor(tier, fps), `${tier}@${fps}`).toBe(expectedKbps);
      }
    }

    // Factor clamps at [0.6, 2.0] and protocol fps clamps at [5, 120]
    expect(qualityFpsFactor(5)).toBeCloseTo(0.6, 6);
    expect(qualityFpsFactor(120)).toBeCloseTo(2.0, 6);
    expect(qualityFpsFactor(240)).toBeCloseTo(2.0, 6);

    // Manual override bounds [300, 50000]
    expect(effectiveBitrateFor('hd', 60, 100)).toBe(300);
    expect(effectiveBitrateFor('hd', 60, 99999)).toBe(50000);
    expect(effectiveBitrateFor('hd', 60, 12345.4)).toBe(12345);
    expect(effectiveBitrateFor('hd', 60, Number.NaN)).toBe(7300);
    expect(effectiveBitrateFor('hd', 60, null)).toBe(7300);
  });

  it('detects mobile network kind conservatively (wifi/ethernet -> wifi, cellular -> cellular, other/missing -> unknown)', () => {
    expect(detectMobileNetworkKind({ type: 'wifi' })).toBe('wifi');
    expect(detectMobileNetworkKind({ type: 'ethernet' })).toBe('wifi');
    expect(detectMobileNetworkKind({ type: 'cellular' })).toBe('cellular');
    expect(detectMobileNetworkKind({ type: 'unknown' })).toBe('unknown');
    expect(detectMobileNetworkKind({ effectiveType: '4g' })).toBe('unknown');
    expect(detectMobileNetworkKind(null)).toBe('unknown');
  });

  it('migrates all v1 -> v2 rows accurately and preserves customized user settings without altering values', () => {
    // Legacy preset ID mapping
    expect(migrateLegacyPresetId('smooth')).toEqual({ tier: 'smooth', fps: 30 });
    expect(migrateLegacyPresetId('balanced')).toEqual({ tier: 'hd', fps: 60 });
    expect(migrateLegacyPresetId('ultra')).toEqual({ tier: 'qhd', fps: 60 });
    expect(migrateLegacyPresetId('nativeHighFps')).toEqual({ tier: 'native', fps: 120, allowHighFps: true });
    expect(migrateLegacyPresetId('nonexistent')).toBeNull();

    // 1. Uncustomized v1 desktop default (30/4000/1920) -> hd + 60fps + 7300kbps + notice
    const migratedDesktop = migrateClientSettingsV1ToV2(
      { defaultFps: 30, defaultBitrateKbps: 4000, defaultMaxWidth: 1920 },
      { isMobileClient: false },
    );
    expect(migratedDesktop).toMatchObject({
      streamConfigVersion: 2,
      streamConfigCustomized: false,
      defaultQualityTier: 'hd',
      defaultFps: 60,
      defaultBitrateKbps: 7300,
      defaultMaxWidth: 1920,
      customBitrateKbps: null,
      allowHighFps: false,
    });
    expect(migratedDesktop.streamConfigMigrationNotice).toMatch(/1080p 高清 \+ 60fps/);

    // 2. Uncustomized v1 mobile default (60/3000/1280) on Wi-Fi -> hd + 60fps + 7300kbps
    const migratedMobileWifi = migrateClientSettingsV1ToV2(
      { defaultFps: 60, defaultBitrateKbps: 3000, defaultMaxWidth: 1280 },
      { isMobileClient: true, mobileNetworkKind: 'wifi' },
    );
    expect(migratedMobileWifi).toMatchObject({
      streamConfigVersion: 2,
      streamConfigCustomized: false,
      defaultQualityTier: 'hd',
      defaultFps: 60,
      defaultBitrateKbps: 7300,
      defaultMaxWidth: 1920,
      customBitrateKbps: null,
      allowHighFps: false,
    });
    expect(migratedMobileWifi.streamConfigMigrationNotice).toBeTruthy();

    // 3. Uncustomized v1 mobile default (60/3000/1280) on cellular/unknown -> hd + 30fps + 4500kbps
    const migratedMobileCell = migrateClientSettingsV1ToV2(
      { defaultFps: 60, defaultBitrateKbps: 3000, defaultMaxWidth: 1280 },
      { isMobileClient: true, mobileNetworkKind: 'cellular' },
    );
    expect(migratedMobileCell).toMatchObject({
      streamConfigVersion: 2,
      streamConfigCustomized: false,
      defaultQualityTier: 'hd',
      defaultFps: 30,
      defaultBitrateKbps: 4500,
      defaultMaxWidth: 1920,
      customBitrateKbps: null,
    });
    expect(migratedMobileCell.streamConfigMigrationNotice).toMatch(/30fps/);

    const migratedMobileUnknown = migrateClientSettingsV1ToV2(
      { defaultFps: 60, defaultBitrateKbps: 3000, defaultMaxWidth: 1280 },
      { isMobileClient: true, mobileNetworkKind: 'unknown' },
    );
    expect(migratedMobileUnknown.defaultFps).toBe(30);
    expect(migratedMobileUnknown.defaultBitrateKbps).toBe(4500);

    // 4. Legacy preset records (smooth / balanced / ultra / nativeHighFps)
    expect(migrateClientSettingsV1ToV2({ defaultPresetId: 'smooth' }, { isMobileClient: false })).toMatchObject({
      defaultQualityTier: 'smooth', defaultFps: 30, defaultMaxWidth: 1280, defaultBitrateKbps: 2000, allowHighFps: false,
    });
    expect(migrateClientSettingsV1ToV2({ defaultPresetId: 'balanced' }, { isMobileClient: false })).toMatchObject({
      defaultQualityTier: 'hd', defaultFps: 60, defaultMaxWidth: 1920, defaultBitrateKbps: 7300, allowHighFps: false,
    });
    expect(migrateClientSettingsV1ToV2({ defaultPresetId: 'ultra' }, { isMobileClient: false })).toMatchObject({
      defaultQualityTier: 'qhd', defaultFps: 60, defaultMaxWidth: 2560, defaultBitrateKbps: 14600, allowHighFps: false,
    });
    expect(migrateClientSettingsV1ToV2({ defaultPresetId: 'nativeHighFps' }, { isMobileClient: false })).toMatchObject({
      defaultQualityTier: 'native', defaultFps: 120, defaultMaxWidth: 0, defaultBitrateKbps: 32000, allowHighFps: true,
    });

    // 5. Customized v1 settings (non-default numbers) -> preserve exact numbers, clamp fps 15..120, infer tier, keep custom bitrate
    const migratedCustomHighFps = migrateClientSettingsV1ToV2(
      { defaultFps: 90, defaultBitrateKbps: 17500, defaultMaxWidth: 2560 },
      { isMobileClient: false },
    );
    expect(migratedCustomHighFps).toMatchObject({
      streamConfigVersion: 2,
      streamConfigCustomized: true,
      defaultQualityTier: 'qhd',
      defaultFps: 90,
      defaultBitrateKbps: 17500,
      defaultMaxWidth: 2560,
      customBitrateKbps: 17500,
      allowHighFps: true,
      streamConfigMigrationNotice: null,
    });

    // 6. Explicitly customized even when triple matches old desktop default -> must NOT overwrite!
    const explicitlyCustomized = migrateClientSettingsV1ToV2(
      { defaultFps: 30, defaultBitrateKbps: 4000, defaultMaxWidth: 1920, streamConfigCustomized: true },
      { isMobileClient: false },
    );
    expect(explicitlyCustomized).toMatchObject({
      streamConfigVersion: 2,
      streamConfigCustomized: true,
      defaultQualityTier: 'hd',
      defaultFps: 30,
      defaultBitrateKbps: 4000,
      defaultMaxWidth: 1920,
      customBitrateKbps: 4000,
      streamConfigMigrationNotice: null,
    });

    // 7. loadClientSettings runs v1 -> v2 migration and persists v2 back to storage
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => { values.set(key, value); },
    };
    storage.setItem(
      'telekin.settings.v1',
      JSON.stringify({ signalingUrl: '', clientName: 'Desktop', defaultFps: 30, defaultBitrateKbps: 4000, defaultMaxWidth: 1920, customIceServers: [] }),
    );
    const loaded = loadClientSettings(storage, { isMobileClient: false });
    expect(loaded.streamConfigVersion).toBe(2);
    expect(loaded.defaultQualityTier).toBe('hd');
    expect(loaded.defaultFps).toBe(60);
    expect(loaded.defaultBitrateKbps).toBe(7300);
    expect(JSON.parse(values.get('telekin.settings.v1')!).streamConfigVersion).toBe(2);

    // Dismissing notice and re-saving keeps v2 without re-triggering notice
    saveClientSettings({ ...loaded, streamConfigMigrationNotice: null }, storage);
    const reloaded = loadClientSettings(storage, { isMobileClient: false });
    expect(reloaded.streamConfigMigrationNotice).toBeNull();
    expect(reloaded.defaultFps).toBe(60);
  });

  it('decouples tier & fps transitions, respects manual bitrate override, restores auto, and echoes 4K30 clamp', () => {
    const start = {
      qualityTier: 'hd' as QualityTier,
      fps: 60,
      maxWidth: 1920,
      bitrateKbps: 7300,
      customBitrateKbps: null as number | null,
      allowHighFps: false,
    };

    // Switching tier NEVER changes fps, updates maxWidth + auto bitrate
    const toQhd = applyQualityTierSelection(start, 'qhd');
    expect(toQhd.qualityTier).toBe('qhd');
    expect(toQhd.maxWidth).toBe(2560);
    expect(toQhd.fps).toBe(60);
    expect(toQhd.bitrateKbps).toBe(14600);

    // Changing fps NEVER changes tier or maxWidth, updates auto bitrate
    const to30 = applyFpsSelection(toQhd, 30);
    expect(to30.qualityTier).toBe('qhd');
    expect(to30.maxWidth).toBe(2560);
    expect(to30.fps).toBe(30);
    expect(to30.bitrateKbps).toBe(9000);

    // Manual bitrate override locks bitrate across tier and fps switches
    const withManual = applyManualBitrateOverride(to30, 10000);
    expect(withManual.customBitrateKbps).toBe(10000);
    expect(withManual.bitrateKbps).toBe(10000);

    const manualTierSwitch = applyQualityTierSelection(withManual, 'native');
    expect(manualTierSwitch.qualityTier).toBe('native');
    expect(manualTierSwitch.maxWidth).toBe(0);
    expect(manualTierSwitch.fps).toBe(30);
    expect(manualTierSwitch.bitrateKbps).toBe(10000);

    const manualFpsSwitch = applyFpsSelection(manualTierSwitch, 60);
    expect(manualFpsSwitch.qualityTier).toBe('native');
    expect(manualFpsSwitch.fps).toBe(60);
    expect(manualFpsSwitch.bitrateKbps).toBe(10000);

    // Restoring auto resumes fps-scaled formula immediately
    const restoredAuto = applyManualBitrateOverride(manualFpsSwitch, null);
    expect(restoredAuto.customBitrateKbps).toBeNull();
    expect(restoredAuto.bitrateKbps).toBe(26000); // native @ 60fps

    // 4K30 device clamp echo: native + 60fps -> effectiveFps = 30 + non-silent clamp notice
    const clamp4k30 = resolveClampedStreamDisplay(
      { qualityTier: 'native', fps: 60, maxWidth: 0 },
      {
        deviceMaxWidth: 3840,
        perWidthMaxFps: [
          { maxWidth: 1920, maxFps: 60 },
          { maxWidth: 2560, maxFps: 60 },
          { maxWidth: 3840, maxFps: 30 },
        ],
      },
    );
    expect(clamp4k30).toEqual({
      effectiveFps: 30,
      effectiveMaxWidth: 0,
      fpsClamped: true,
      widthClamped: false,
      clampNotice: '本机 4K 仅支持 30fps，已限制',
    });

    // Same 4K30 device on 1080p60 is NOT clamped
    const noClamp1080 = resolveClampedStreamDisplay(
      { qualityTier: 'hd', fps: 60, maxWidth: 1920 },
      {
        deviceMaxWidth: 3840,
        perWidthMaxFps: [
          { maxWidth: 1920, maxFps: 60 },
          { maxWidth: 3840, maxFps: 30 },
        ],
      },
    );
    expect(noClamp1080).toEqual({
      effectiveFps: 60,
      effectiveMaxWidth: 1920,
      fpsClamped: false,
      widthClamped: false,
      clampNotice: null,
    });
  });

  it('serializes quality_tier in stream_config and renders decoupled QualityDrawer, HUD, and SettingsView', () => {
    // 1. Protocol serialization includes quality_tier
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      control.readyState = 'open';
      expect(
        controller.updateStreamConfig({
          quality_tier: 'qhd',
          fps: 60,
          bitrate_kbps: 14600,
          max_width: 2560,
        }),
      ).toBe(true);
      const sent = JSON.parse(control.send.mock.calls.at(-1)![0]);
      expect(sent).toMatchObject({
        type: 'stream_config',
        quality_tier: 'qhd',
        fps: 60,
        bitrate_kbps: 14600,
        max_width: 2560,
      });
    });

    // 2. QualityDrawer: 4 tier chips, 15..60 slider, auto bitrate, collapsed advanced & experimental codecs gated by probe, clamp notice, migration notice
    const sampleHost: HostSummary = {
      host_id: 'pc-1',
      display_name: 'Studio',
      online: true,
      monitors: [{ index: 0, name: 'DISPLAY1', width: 3840, height: 2160, left: 0, top: 0, primary: true }],
      capabilities: { video_codecs: ['H264'], audio: true, clipboard: true, max_fps: 60 },
      bound_at_ms: 1,
      last_seen_ms: 2,
      active_session: true,
    };
    const h264OnlyCaps: ClientMediaCapabilities = {
      webCodecsAvailable: true,
      h264_420: true,
      h264_444: false,
      h265_8bit: false,
      h265_hdr10: false,
      av1_8bit: false,
      av1_10bit: false,
      displayHdr: false,
      displayP3: false,
    };
    const baseDrawer = {
      clipboard: {
        remoteClipboardNotice: null,
        clipboardStatus: null,
        clipboardDraft: '',
        setClipboardDraft: vi.fn(),
        handlePushClipboard: vi.fn(),
        handleCopyLocal: vi.fn(),
        handleReadLocalAndPush: vi.fn(),
      },
      shortcuts: {
        sendShortcut: vi.fn(),
        releaseInputs: vi.fn(),
        handleSyncLockKeys: vi.fn(),
        handleResetInput: vi.fn(),
        handleSendSas: vi.fn(),
        privacyActive: false,
        togglePrivacy: vi.fn(),
        featureNotice: null,
        mobileTextDraft: '',
        setMobileTextDraft: vi.fn(),
        handleDirectText: vi.fn(),
        handleMobilePasteText: vi.fn(),
      },
      files: {
        connected: true,
        items: [],
        conflictPolicy: 'rename' as const,
        onConflictPolicyChange: vi.fn(),
        onSendFiles: vi.fn(),
        onCancelTransfer: vi.fn(),
        onClearFinished: vi.fn(),
      },
      agent: agentDrawerProps,
    };
    const drawerHtml = renderToStaticMarkup(createElement(RemoteDrawers, {
      activeDrawer: 'quality',
      ...baseDrawer,
      quality: {
        host: sampleHost,
        qualityTier: 'native',
        fps: 60,
        setFps: vi.fn(),
        bitrateKbps: 26000,
        setBitrateKbps: vi.fn(),
        manualBitrateEnabled: false,
        allowHighFps: false,
        clampDisplay: {
          effectiveFps: 30,
          effectiveMaxWidth: 0,
          fpsClamped: true,
          widthClamped: false,
          clampNotice: '本机 4K 仅支持 30fps，已限制',
        },
        migrationNotice: COPY.remote.streamConfigUpgradeNotice60,
        onDismissMigrationNotice: vi.fn(),
        maxWidth: 0,
        setMaxWidth: vi.fn(),
        monitorIndex: 0,
        setMonitorDraft: vi.fn(),
        audioVolume: 0.85,
        setAudioVolume: vi.fn(),
        useWebCodecsCanvas: false,
        codec: 'h264',
        setCodec: vi.fn(),
        chroma: 'yuv420',
        setChroma: vi.fn(),
        colorDepth: 'bit8',
        setColorDepth: vi.fn(),
        clientMediaCaps: h264OnlyCaps,
        displayMode: '1920x1080@60',
        setDisplayMode: vi.fn(),
        sendDisplayCommand: vi.fn(),
        onMatchClientResolution: vi.fn(),
        inputPrefs: createDefaultRemoteInputPreferences(),
        onInputPrefChange: vi.fn(),
        handleApplyQuality: vi.fn(),
      },
    }));
    expect(drawerHtml).toContain('data-testid="preset-smooth"');
    expect(drawerHtml).toContain('data-testid="preset-hd"');
    expect(drawerHtml).toContain('data-testid="preset-qhd"');
    expect(drawerHtml).toContain('data-testid="preset-native"');
    expect(drawerHtml).not.toContain('data-testid="preset-nativeHighFps"');
    expect(openingTag(drawerHtml, 'quality-fps-slider')).toContain('min="15"');
    expect(openingTag(drawerHtml, 'quality-fps-slider')).toContain('max="60"');
    expect(openingTag(drawerHtml, 'quality-fps-slider')).toContain('step="15"');
    expect(drawerHtml).toContain('自动 · 26.0 Mbps（随帧率缩放）');
    expect(drawerHtml).toContain('data-testid="quality-clamp-notice"');
    expect(drawerHtml).toContain('本机 4K 仅支持 30fps，已限制');
    expect(drawerHtml).toContain('data-testid="stream-config-migration-notice"');
    expect(drawerHtml).toContain('data-testid="dismiss-migration-notice-btn"');
    // Both <details> are collapsed by default (no open attribute)
    expect(openingTag(drawerHtml, 'quality-advanced-disclosure')).not.toContain(' open');
    expect(openingTag(drawerHtml, 'quality-experimental-codec-disclosure')).not.toContain(' open');
    // Experimental options hidden when probe is negative and H.264 default is active
    expect(drawerHtml).toContain('data-testid="experimental-codec-unavailable-hint"');
    expect(drawerHtml).not.toContain('value="h265"');
    expect(drawerHtml).not.toContain('value="av1"');
    expect(drawerHtml).not.toContain('value="yuv444"');
    expect(drawerHtml).not.toContain('value="bit10_hdr10"');

    // Manual bitrate mode shows 固定码率 + 恢复自动 button, and allowHighFps expands slider to 120
    const manualDrawerHtml = renderToStaticMarkup(createElement(RemoteDrawers, {
      activeDrawer: 'quality',
      ...baseDrawer,
      quality: {
        host: sampleHost,
        qualityTier: 'hd',
        fps: 120,
        setFps: vi.fn(),
        bitrateKbps: 10000,
        setBitrateKbps: vi.fn(),
        manualBitrateEnabled: true,
        allowHighFps: true,
        maxWidth: 1920,
        setMaxWidth: vi.fn(),
        monitorIndex: 0,
        setMonitorDraft: vi.fn(),
        audioVolume: 0.85,
        setAudioVolume: vi.fn(),
        useWebCodecsCanvas: false,
        codec: 'h264',
        setCodec: vi.fn(),
        chroma: 'yuv420',
        setChroma: vi.fn(),
        colorDepth: 'bit8',
        setColorDepth: vi.fn(),
        clientMediaCaps: { ...h264OnlyCaps, h265_8bit: true, av1_8bit: true },
        displayMode: '1920x1080@60',
        setDisplayMode: vi.fn(),
        sendDisplayCommand: vi.fn(),
        onMatchClientResolution: vi.fn(),
        inputPrefs: createDefaultRemoteInputPreferences(),
        onInputPrefChange: vi.fn(),
        handleApplyQuality: vi.fn(),
      },
    }));
    expect(openingTag(manualDrawerHtml, 'quality-fps-slider')).toContain('max="120"');
    expect(manualDrawerHtml).toContain('固定码率 · 10.0 Mbps');
    expect(manualDrawerHtml).toContain('data-testid="restore-auto-bitrate-btn"');
    expect(manualDrawerHtml).toContain('value="h265"');
    expect(manualDrawerHtml).toContain('value="av1"');

    // 3. RemoteFloatingHud shows concise 档位 · fps · 码率 summary and 4 tier chips
    const hudHtml = renderToStaticMarkup(createElement(RemoteFloatingHud, {
      host: sampleHost,
      sessionState: 'connected',
      stats: null,
      monitorIndex: 0,
      activePreset: 'qhd',
      activeTier: 'qhd',
      targetFps: 60,
      targetBitrateKbps: 14600,
      clampNotice: '本机 4K 仅支持 30fps，已限制',
      viewScaleMode: 'fit',
      zoom: 1,
      isFullscreen: false,
      collapsed: false,
      isPointerLocked: false,
      audioMuted: false,
      drawerTab: 'none',
      onMonitorSelect: vi.fn(),
      onPresetSelect: vi.fn(),
      onScaleModeChange: vi.fn(),
      onZoomChange: vi.fn(),
      onAudioToggle: vi.fn(),
      onDrawerToggle: vi.fn(),
      onRequestKeyframe: vi.fn(),
      onFullscreenToggle: vi.fn(),
      onDisconnect: vi.fn(),
    }));
    expect(hudHtml).toContain('data-testid="hud-quality-summary"');
    expect(hudHtml).toContain('超清 · 60fps · 14.6 Mbps');
    expect(hudHtml).toContain('data-testid="hud-clamp-pill"');
    expect(hudHtml).toContain('data-testid="preset-qhd"');
    expect(hudHtml).toContain('data-testid="preset-native"');

    // 4. SettingsView renders decoupled default controls and dismissible migration notice
    const settingsHtml = renderToStaticMarkup(createElement(SettingsView, {
      settings: {
        ...createDefaultClientSettings(),
        streamConfigMigrationNotice: COPY.remote.streamConfigUpgradeNotice60,
      },
      onSaveSettings: vi.fn(),
      themeState: { mode: 'dark', themes: DEFAULT_THEMES },
      onSwitchActiveTheme: vi.fn(),
      onUpdateThemeToken: vi.fn(),
      onResetTheme: vi.fn(),
    }));
    expect(settingsHtml).toContain('data-testid="settings-tier-smooth"');
    expect(settingsHtml).toContain('data-testid="settings-tier-hd"');
    expect(settingsHtml).toContain('data-testid="settings-tier-qhd"');
    expect(settingsHtml).toContain('data-testid="settings-tier-native"');
    expect(settingsHtml).toContain('data-testid="settings-fps-slider"');
    expect(settingsHtml).toContain('自动 · 7.3 Mbps（随帧率缩放）');
    expect(settingsHtml).toContain('data-testid="settings-migration-notice"');
  });
});
