/**
 * 参考 UU远程 架构与交互拆解完善的 v0.9.5 前端单测与组件渲染测试。
 */

import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';

import { DevicesView } from '../components/devices/DevicesView';
import {
  MAX_SESSION_HISTORY_ITEMS,
  clearInboundControlHistory,
  clearOutboundSessionHistory,
  formatElapsedClock,
  formatHistoryTimestamp,
  formatSessionDuration,
  loadInboundControlHistory,
  loadOutboundSessionHistory,
  recordInboundControl,
  recordOutboundSession,
} from '../components/devices/SessionHistory';
import { SessionHistoryPanel } from '../components/devices/SessionHistoryPanel';
import { MobileRemotePanels } from '../components/remote/MobileRemoteControls';
import { detectIsMacClient, remapKeyCodeForOs, remapShortcutCodesForOs } from '../components/remote/OsKeyMap';
import {
  evaluateAdvancedProfileStepDown,
  evaluateVirtualDisplayMismatch,
  mergeRecommendedQualityPatch,
  validateQualityProfileCompatibility,
} from '../components/remote/QualitySemantics';
import { RemoteDrawers } from '../components/remote/RemoteDrawers';
import { RemoteFloatingHud } from '../components/remote/RemoteFloatingHud';
import {
  TelemetryDiagnosticsPopover,
  buildDiagnosticsSummaryText,
} from '../components/remote/TelemetryDiagnosticsPopover';
import {
  createDefaultRemoteInputPreferences,
  loadRemoteInputPreferences,
  saveRemoteInputPreferences,
  type HostFeatureState,
  type HostSummary,
} from '../protocol/messages';

function createMemoryStorage(): Storage {
  const map = new Map<string, string>();
  return {
    get length() {
      return map.size;
    },
    clear: () => map.clear(),
    getItem: (key: string) => map.get(key) ?? null,
    key: (index: number) => Array.from(map.keys())[index] ?? null,
    removeItem: (key: string) => {
      map.delete(key);
    },
    setItem: (key: string, value: string) => {
      map.set(key, String(value));
    },
  };
}

const sampleHost: HostSummary = {
  host_id: 'office-win',
  display_name: '办公室主机',
  online: true,
  active_session: false,
  active_client_name: null,
  bound_at_ms: 1_700_000_000_000,
  last_seen_ms: 1_700_000_050_000,
  monitors: [
    { index: 0, name: 'DISPLAY1', width: 2560, height: 1440, left: 0, top: 0, primary: true },
  ],
  capabilities: { video_codecs: ['H264', 'H265'], audio: true, clipboard: true, max_fps: 120 },
};

describe('v0.9.5 SessionHistory & Device Hub UX', () => {
  it('records, caps, sanitizes, and clears outbound and inbound session history', () => {
    const storage = createMemoryStorage();
    expect(loadOutboundSessionHistory(storage)).toEqual([]);
    expect(loadInboundControlHistory(storage)).toEqual([]);

    for (let i = 0; i < MAX_SESSION_HISTORY_ITEMS + 5; i += 1) {
      recordOutboundSession(
        {
          hostId: `host-${i}`,
          hostName: `主机 ${i}`,
          startedAtMs: 1_700_000_000_000 + i * 1000,
          endedAtMs: 1_700_000_065_000 + i * 1000,
          outcome: i % 3 === 0 ? 'failed' : 'normal',
          icePath: i % 2 === 0 ? 'srflx' : 'relay',
        },
        storage,
      );
    }
    const outbound = loadOutboundSessionHistory(storage);
    expect(outbound).toHaveLength(MAX_SESSION_HISTORY_ITEMS);
    expect(outbound[0].hostId).toBe(`host-${MAX_SESSION_HISTORY_ITEMS + 4}`);
    expect(outbound[0].durationSec).toBe(65);

    const inbound = recordInboundControl(
      {
        clientName: 'MacBook Pro',
        startedAtMs: 1_700_000_000_000,
        endedAtMs: 1_700_000_120_000,
      },
      storage,
    );
    expect(inbound).toHaveLength(1);
    expect(inbound[0].durationSec).toBe(120);

    clearOutboundSessionHistory(storage);
    clearInboundControlHistory(storage);
    expect(loadOutboundSessionHistory(storage)).toEqual([]);
    expect(loadInboundControlHistory(storage)).toEqual([]);
  });

  it('formats durations, elapsed clocks, and timestamps safely', () => {
    expect(formatSessionDuration(0)).toBe('0秒');
    expect(formatSessionDuration(42)).toBe('42秒');
    expect(formatSessionDuration(120)).toBe('2分');
    expect(formatSessionDuration(125)).toBe('2分5秒');
    expect(formatSessionDuration(3660)).toBe('1小时1分');
    expect(formatElapsedClock(-5)).toBe('00:00');
    expect(formatElapsedClock(65)).toBe('01:05');
    expect(formatElapsedClock(3661)).toBe('1:01:01');
    expect(formatHistoryTimestamp(0)).toBe('--');
    expect(formatHistoryTimestamp(Date.UTC(2026, 0, 15, 8, 5))).toMatch(/^\d{2}-\d{2} \d{2}:\d{2}$/);
  });

  it('renders SessionHistoryPanel and upgraded DevicesView filter/search/controlled banner', () => {
    const hostsById = new Map([[sampleHost.host_id, sampleHost]]);
    const panelHtml = renderToStaticMarkup(
      React.createElement(SessionHistoryPanel, {
        outbound: [
          {
            id: 'out-1',
            hostId: sampleHost.host_id,
            hostName: sampleHost.display_name,
            startedAtMs: 1_700_000_000_000,
            endedAtMs: 1_700_000_090_000,
            durationSec: 90,
            outcome: 'normal',
            icePath: 'srflx',
          },
        ],
        inbound: [
          {
            id: 'in-1',
            clientName: 'Pixel Tablet',
            startedAtMs: 1_700_000_000_000,
            endedAtMs: 1_700_000_030_000,
            durationSec: 30,
          },
        ],
        hostsById,
        showInboundTab: true,
        signalingConnected: true,
        isConnecting: false,
        selfControllingHostId: null,
        onReconnect: () => undefined,
        onClearOutbound: () => undefined,
        onClearInbound: () => undefined,
      }),
    );
    expect(panelHtml).toContain('data-testid="session-history-panel"');
    expect(panelHtml).toContain('data-testid="history-tab-inbound"');
    expect(panelHtml).toContain('data-testid="history-reconnect-office-win"');

    const devicesHtml = renderToStaticMarkup(
      React.createElement(DevicesView, {
        user: { user_id: 'u1', email: 'test@example.com', display_name: '测试用户', created_at_ms: 1_700_000_000_000 },
        signalingWsUrl: 'wss://example.com/ws',
        hosts: [sampleHost],
        clientDevices: [],
        currentDeviceId: 'dev-1',
        localHostId: 'my-pc',
        selfControllingHostId: null,
        accountActiveHostId: null,
        pendingSwitchHostId: null,
        signalingConnected: true,
        isConnecting: false,
        errorMessage: null,
        canHostDesktop: true,
        localHostStatus: {
          lifecycle: 'controlling',
          host_id: 'my-pc',
          display_name: '我的台式机',
          encoder_label: 'AMD AMF (HW)',
          monitor_count: 1,
          active_client_name: 'MacBook Pro',
          last_error: null,
          minimize_to_tray: true,
        },
        onRefresh: () => undefined,
        onConnect: () => undefined,
        onCancelSwitch: () => undefined,
        onEnterSession: () => undefined,
        onDisconnectActive: () => undefined,
        onUnbind: () => undefined,
        onStopLocalHost: () => undefined,
      }),
    );
    expect(devicesHtml).toContain('data-testid="devices-toolbar"');
    expect(devicesHtml).toContain('data-testid="devices-filter-favorites"');
    expect(devicesHtml).toContain('data-testid="devices-search-input"');
    expect(devicesHtml).toContain('data-testid="toggle-history-btn"');
    expect(devicesHtml).toContain('data-testid="host-controlled-elapsed"');
    expect(devicesHtml).toContain('data-testid="host-controlled-manage-btn"');
  });
});

describe('v0.9.5 QualitySemantics & OsKeyMap', () => {
  it('validates true-color and HDR compatibility and builds recommended fix patches', () => {
    const comboIssues = validateQualityProfileCompatibility({
      codec: 'h264',
      chroma: 'yuv444',
      colorDepth: 'bit10_hdr10',
      bitrateKbps: 4000,
      maxWidth: 1280,
      fps: 60,
    });
    expect(comboIssues.map((i) => i.id)).toEqual([
      'hdr_needs_hevc_or_av1',
      'true_color_hdr_combo',
      'true_color_low_bitrate',
      'true_color_low_resolution',
    ]);

    const fixed = mergeRecommendedQualityPatch(
      {
        codec: 'h264',
        chroma: 'yuv444',
        colorDepth: 'bit10_hdr10',
        bitrateKbps: 4000,
        maxWidth: 1280,
        fps: 60,
      },
      comboIssues,
    );
    expect(fixed.colorDepth).toBe('bit8');
    expect(fixed.bitrateKbps).toBe(12000);
    expect(fixed.maxWidth).toBe(1920);
    expect(validateQualityProfileCompatibility(fixed)).toEqual([]);

    const hdrOnlyIssues = validateQualityProfileCompatibility({
      codec: 'h264',
      chroma: 'yuv420',
      colorDepth: 'bit10_hdr10',
      bitrateKbps: 15000,
      maxWidth: 2560,
      fps: 60,
    });
    expect(hdrOnlyIssues.map((i) => i.id)).toEqual(['hdr_needs_hevc_or_av1']);
    expect(
      mergeRecommendedQualityPatch(
        { codec: 'h264', chroma: 'yuv420', colorDepth: 'bit10_hdr10', bitrateKbps: 15000, maxWidth: 2560, fps: 60 },
        hdrOnlyIssues,
      ).codec,
    ).toBe('h265');
  });

  it('steps down advanced true-color/HDR10 before lowering resolution on sustained strain', () => {
    expect(
      evaluateAdvancedProfileStepDown('yuv420', 'bit8', { rttMs: 250, packetsLostDelta: 20, videoFps: 10 }, 60)
        .shouldStepDown,
    ).toBe(false);

    expect(
      evaluateAdvancedProfileStepDown('yuv444', 'bit8', { rttMs: 30, packetsLostDelta: 0, videoFps: 60 }, 60)
        .shouldStepDown,
    ).toBe(false);

    const step444 = evaluateAdvancedProfileStepDown(
      'yuv444',
      'bit8',
      { rttMs: 40, packetsLostDelta: 15, videoFps: 55 },
      60,
    );
    expect(step444.shouldStepDown).toBe(true);
    expect(step444.reason).toBe('true_color');
    expect(step444.nextChroma).toBe('yuv420');
    expect(step444.notice).toContain('4:4:4');

    const stepBoth = evaluateAdvancedProfileStepDown(
      'yuv444',
      'bit10_hdr10',
      { rttMs: 220, packetsLostDelta: 0, videoFps: 20 },
      60,
    );
    expect(stepBoth.shouldStepDown).toBe(true);
    expect(stepBoth.reason).toBe('both');
    expect(stepBoth.nextColorDepth).toBe('bit8');
  });

  it('suggests virtual display matching only when driver is present and aspect/size differs materially', () => {
    const noDriver = evaluateVirtualDisplayMismatch({
      hostWidth: 3440,
      hostHeight: 1440,
      viewportWidth: 1920,
      viewportHeight: 1080,
      dpr: 1,
      hasVirtualDisplayDriver: false,
    });
    expect(noDriver.suggest).toBe(false);

    const matched = evaluateVirtualDisplayMismatch({
      hostWidth: 1920,
      hostHeight: 1080,
      viewportWidth: 1920,
      viewportHeight: 1080,
      dpr: 1,
      hasVirtualDisplayDriver: true,
    });
    expect(matched.suggest).toBe(false);

    const ultrawideMismatch = evaluateVirtualDisplayMismatch({
      hostWidth: 3440,
      hostHeight: 1440,
      viewportWidth: 1440,
      viewportHeight: 900,
      dpr: 1,
      hasVirtualDisplayDriver: true,
    });
    expect(ultrawideMismatch.suggest).toBe(true);
    expect(ultrawideMismatch.recommendedMode.width).toBe(1440);
    expect(ultrawideMismatch.recommendedMode.height).toBe(900);
  });

  it('remaps Command and Control keys cleanly in mac_to_win mode and persists osKeyMapMode', () => {
    expect(detectIsMacClient('MacIntel Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0)')).toBe(true);
    expect(detectIsMacClient('iPhone OS 18_0 like Mac OS X')).toBe(false);
    expect(detectIsMacClient('Win32 Windows NT 10.0')).toBe(false);

    expect(remapKeyCodeForOs('MetaLeft', 'off')).toBe('MetaLeft');
    expect(remapKeyCodeForOs('MetaLeft', 'mac_to_win')).toBe('ControlLeft');
    expect(remapKeyCodeForOs('ControlLeft', 'mac_to_win')).toBe('MetaLeft');
    expect(remapKeyCodeForOs('MetaRight', 'mac_to_win')).toBe('ControlRight');
    expect(remapKeyCodeForOs('ControlRight', 'mac_to_win')).toBe('MetaRight');
    expect(remapKeyCodeForOs('KeyC', 'mac_to_win')).toBe('KeyC');
    expect(remapShortcutCodesForOs(['MetaLeft', 'KeyC'], 'mac_to_win')).toEqual(['ControlLeft', 'KeyC']);

    const storage = createMemoryStorage();
    const prefs = { ...createDefaultRemoteInputPreferences(), osKeyMapMode: 'mac_to_win' as const };
    saveRemoteInputPreferences(prefs, storage);
    expect(loadRemoteInputPreferences(storage).osKeyMapMode).toBe('mac_to_win');
  });
});

describe('v0.9.5 HUD Diagnostics, Sectioned QualityDrawer & Mobile Second Screen', () => {
  it('renders HUD pin control, diagnostics popover, quality section nav, compat warning, and mobile second screen', () => {
    const featureState: HostFeatureState = {
      privilege_level: 'system_service',
      can_send_sas: true,
      privacy_screen: 'off',
      virtual_display_driver: 'Telekin Virtual Display',
      virtual_monitor_count: 1,
      max_virtual_monitors: 4,
      auto_restore_display_on_disconnect: true,
      active_codec: 'h265',
      active_chroma: 'yuv420',
      active_color_depth: 'bit8',
      active_transport: 'webcodecs_dc',
      supported_codecs: ['h264', 'h265', 'av1'],
      supports_yuv444: true,
      supports_hdr10: true,
      capture_pixel_format: 'nv12_gpu',
      input_backend: 'virtual_hid',
      gpu_adapter: 'AMD Radeon(TM) 780M',
    };

    const summary = buildDiagnosticsSummaryText({
      stats: {
        connectionState: 'connected',
        iceState: 'connected',
        icePath: 'srflx',
        rttMs: 11,
        videoFps: 60,
        bitrateKbps: 12000,
        packetsLost: 0,
        packetsLostDelta: 0,
        videoWidth: 1920,
        videoHeight: 1080,
        hostTelemetry: null,
      },
      hostFeatureState: featureState,
      transportMode: 'webcodecs_dc',
      webCodecsFps: 60,
    });
    expect(summary).toContain('AMD Radeon(TM) 780M');
    expect(summary).toContain('D3D11 GPU NV12');
    expect(summary).toContain('虚拟 HID');

    const popoverHtml = renderToStaticMarkup(
      React.createElement(TelemetryDiagnosticsPopover, {
        open: true,
        stats: null,
        hostFeatureState: featureState,
        onClose: () => undefined,
      }),
    );
    expect(popoverHtml).toContain('data-testid="telemetry-diagnostics-popover"');
    expect(popoverHtml).toContain('data-testid="diagnostics-copy-btn"');

    const hudHtml = renderToStaticMarkup(
      React.createElement(RemoteFloatingHud, {
        host: sampleHost,
        hostFeatureState: featureState,
        sessionState: 'connected',
        stats: null,
        monitorIndex: 0,
        activePreset: 'balanced',
        viewScaleMode: 'fit',
        zoom: 1,
        isFullscreen: true,
        collapsed: false,
        isPointerLocked: false,
        audioMuted: false,
        drawerTab: 'none',
        onMonitorSelect: () => undefined,
        onPresetSelect: () => undefined,
        onScaleModeChange: () => undefined,
        onZoomChange: () => undefined,
        onAudioToggle: () => undefined,
        onDrawerToggle: () => undefined,
        onRequestKeyframe: () => undefined,
        onFullscreenToggle: () => undefined,
        onDisconnect: () => undefined,
      }),
    );
    expect(hudHtml).toContain('data-testid="hud-pin-btn"');
    expect(hudHtml).toContain('data-testid="telemetry-pill"');

    const drawerHtml = renderToStaticMarkup(
      React.createElement(RemoteDrawers, {
        activeDrawer: 'quality',
        clipboard: {
          remoteClipboardNotice: null,
          clipboardStatus: null,
          clipboardDraft: '',
          setClipboardDraft: () => undefined,
          handlePushClipboard: () => undefined,
          handleCopyLocal: () => undefined,
          handleReadLocalAndPush: () => undefined,
        },
        quality: {
          host: sampleHost,
          fps: 60,
          setFps: () => undefined,
          bitrateKbps: 4000,
          setBitrateKbps: () => undefined,
          maxWidth: 1280,
          setMaxWidth: () => undefined,
          monitorIndex: 0,
          setMonitorDraft: () => undefined,
          audioVolume: 1,
          setAudioVolume: () => undefined,
          useWebCodecsCanvas: true,
          codec: 'h264',
          setCodec: () => undefined,
          chroma: 'yuv444',
          setChroma: () => undefined,
          colorDepth: 'bit10_hdr10',
          setColorDepth: () => undefined,
          displayMode: '1920x1080@60',
          setDisplayMode: () => undefined,
          sendDisplayCommand: () => undefined,
          onMatchClientResolution: () => undefined,
          inputPrefs: createDefaultRemoteInputPreferences(),
          onInputPrefChange: () => undefined,
          handleApplyQuality: (e) => e.preventDefault(),
        },
        shortcuts: {
          sendShortcut: () => undefined,
          releaseInputs: () => undefined,
          handleSyncLockKeys: () => undefined,
          handleResetInput: () => undefined,
          handleSendSas: () => undefined,
          privacyActive: false,
          togglePrivacy: () => undefined,
          featureNotice: null,
          mobileTextDraft: '',
          setMobileTextDraft: () => undefined,
          handleDirectText: (e) => e.preventDefault(),
          handleMobilePasteText: () => undefined,
        },
        files: {
          connected: true,
          items: [],
          conflictPolicy: 'rename',
          onConflictPolicyChange: () => undefined,
          onSendFiles: () => undefined,
          onCancelTransfer: () => true,
          onClearFinished: () => undefined,
        },
        agent: {
          connected: true,
          ownershipState: null,
          agentTask: null,
          recentTasks: [],
          monitorIndex: 0,
          onHumanTakeover: () => undefined,
          onSetExternalAllowed: () => true,
          onStart: () => true,
          onCancel: () => true,
        },
      }),
    );
    expect(drawerHtml).toContain('data-testid="quality-section-nav"');
    expect(drawerHtml).toContain('data-testid="quality-compat-notice"');
    expect(drawerHtml).toContain('data-testid="quality-compat-fix-btn"');
    expect(drawerHtml).toContain('data-testid="pref-os-key-map"');

    const mobileHtml = renderToStaticMarkup(
      React.createElement(MobileRemotePanels, {
        activePanel: 'ops',
        onClose: () => undefined,
        host: sampleHost,
        sessionState: 'connected',
        stats: null,
        monitorIndex: 0,
        activePreset: 'balanced',
        touchMode: 'immersive',
        onTouchModeChange: () => undefined,
        showFloatingMouse: true,
        onToggleFloatingMouse: () => undefined,
        audioMuted: false,
        onAudioToggle: () => undefined,
        privacyActive: false,
        inputPrefs: createDefaultRemoteInputPreferences(),
        onInputPrefChange: () => undefined,
        onMonitorSelect: () => undefined,
        onPresetSelect: () => undefined,
        onRequestKeyframe: () => undefined,
        onOpenDrawer: () => undefined,
        onGoDevices: () => undefined,
        onDisconnect: () => undefined,
        stickyModifiers: new Set<string>(),
        onToggleStickyModifier: () => undefined,
        onSendShortcut: () => undefined,
        onSendSas: () => undefined,
        onReleaseInputs: () => undefined,
        mobileTextDraft: '',
        onMobileTextDraftChange: () => undefined,
        onDirectTextSubmit: (e) => e.preventDefault(),
        onMobilePasteText: () => undefined,
        secondScreenActive: true,
        secondScreenOrientation: 'portrait',
        onSecondScreenOrientationChange: () => undefined,
        onToggleSecondScreen: () => undefined,
      }),
    );
    expect(mobileHtml).toContain('data-testid="mobile-second-screen-card"');
    expect(mobileHtml).toContain('data-testid="mobile-second-screen-toggle"');
    expect(mobileHtml).toContain('data-testid="mobile-touch-mode-immersive"');
    expect(mobileHtml).toContain('data-testid="mobile-touch-mode-trackpad"');
    expect(mobileHtml).not.toContain('data-testid="mobile-touch-mode-direct"');
    expect(mobileHtml).not.toContain('data-testid="mobile-touch-mode-tablet_touch"');
  });
});
