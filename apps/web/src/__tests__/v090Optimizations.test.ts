/** 覆盖 v0.9.0 性能优化与体验升级（手柄转发、副屏模式、文件暂停续传、富文本/图片剪贴板、音频设备策略、按设备记忆显示器与硬件加速徽章）的单元测试。 */

import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { FileTransferDrawer } from '../components/remote/FileTransferDrawer';
import {
  WebGamepadPoller,
  XINPUT_BUTTONS,
  applyRadialDeadzone,
  axisToInt16,
  gamepadStateEqual,
  mapStandardGamepadToXInput,
  triggerToUint8,
  type GamepadLike,
} from '../components/remote/GamepadController';
import { RemoteDrawers, type RemoteDrawersProps } from '../components/remote/RemoteDrawers';
import {
  computeSecondScreenDisplayPlan,
  findNewlyCreatedVirtualMonitor,
} from '../components/remote/SecondScreenMode';
import { COPY } from '../copy/zhCN';
import {
  setAndroidAudioCommunicationMode,
  setRemoteScreenOrientation,
} from '../desktop/tauriBridge';
import {
  CONTROL_CHANNEL_LABEL,
  FILE_CHANNEL_LABEL,
  POINTER_CHANNEL_LABEL,
  createDefaultAudioClientPrefs,
  createDefaultGamepadPrefs,
  createDefaultRemoteInputPreferences,
  getRememberedMonitorIndex,
  loadAudioClientPrefs,
  loadGamepadPrefs,
  loadRememberedMonitors,
  saveAudioClientPrefs,
  saveGamepadPrefs,
  saveRememberedMonitorIndex,
  type ClipboardSyncPayload,
  type MonitorInfo,
} from '../protocol/messages';
import { RemoteSessionController, type FileTransferItem } from '../rtc/remoteSession';

function createMemoryStorage() {
  const store = new Map<string, string>();
  return {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => {
      store.set(key, value);
    },
    removeItem: (key: string) => {
      store.delete(key);
    },
    clear: () => {
      store.clear();
    },
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('v0.9.0 per-host monitor memory & audio/gamepad prefs persistence', () => {
  const monitors: MonitorInfo[] = [
    { index: 0, name: 'DISPLAY1', width: 2560, height: 1440, left: 0, top: 0, primary: true },
    { index: 1, name: 'DISPLAY2', width: 1920, height: 1080, left: 2560, top: 0, primary: false },
  ];

  it('remembers selected monitor per host and ignores stale monitor indices', () => {
    const storage = createMemoryStorage();
    expect(getRememberedMonitorIndex('workstation-a', monitors, storage)).toBeUndefined();

    saveRememberedMonitorIndex('workstation-a', 1, storage);
    saveRememberedMonitorIndex('workstation-b', 0, storage);
    expect(getRememberedMonitorIndex('workstation-a', monitors, storage)).toBe(1);
    expect(getRememberedMonitorIndex('workstation-b', monitors, storage)).toBe(0);

    // If monitor 1 is later unplugged, stale index returns undefined instead of invalid index.
    expect(getRememberedMonitorIndex('workstation-a', [monitors[0]], storage)).toBeUndefined();

    // Caps map cleanly at 64 hosts (keeping most recently saved).
    for (let i = 0; i < 70; i += 1) {
      saveRememberedMonitorIndex(`host-${i}`, i % 2, storage);
    }
    const all = loadRememberedMonitors(storage);
    expect(Object.keys(all).length).toBe(64);
    expect(all['host-69']).toBe(1);
  });

  it('persists and clamps GamepadPrefs and AudioClientPrefs safely', () => {
    const storage = createMemoryStorage();
    expect(loadGamepadPrefs(storage)).toEqual(createDefaultGamepadPrefs());
    expect(loadAudioClientPrefs(storage)).toEqual(createDefaultAudioClientPrefs());

    saveGamepadPrefs({ enabled: false, deadzone: 0.9, rumbleEnabled: false }, storage);
    expect(loadGamepadPrefs(storage)).toEqual({ enabled: false, deadzone: 0.45, rumbleEnabled: false });

    saveAudioClientPrefs(
      { processingMode: 'voice_aec', muteHostAudio: true, outputSinkId: 'sink-123' },
      storage,
    );
    expect(loadAudioClientPrefs(storage)).toEqual({
      processingMode: 'voice_aec',
      muteHostAudio: true,
      outputSinkId: 'sink-123',
    });
  });
});

describe('v0.9.0 GamepadController mapping & WebGamepadPoller lifecycle', () => {
  const makeGamepad = (overrides?: Partial<GamepadLike>): GamepadLike => ({
    index: 0,
    id: 'Xbox Wireless Controller',
    connected: true,
    buttons: Array.from({ length: 17 }, () => ({ pressed: false, value: 0 })),
    axes: [0, 0, 0, 0],
    ...overrides,
  });

  it('applies radial deadzone, axis/trigger scaling, and maps standard buttons to XInput bits', () => {
    expect(applyRadialDeadzone(0.05, 0.05, 0.12)).toEqual({ x: 0, y: 0 });
    const full = applyRadialDeadzone(1, 0, 0.12);
    expect(full.x).toBeCloseTo(1, 5);
    expect(full.y).toBeCloseTo(0, 5);

    expect(axisToInt16(1, false)).toBe(32767);
    expect(axisToInt16(1, true)).toBe(-32768);
    expect(axisToInt16(-1, true)).toBe(32767);
    expect(triggerToUint8(0.5)).toBe(128);
    expect(triggerToUint8(1)).toBe(255);

    const buttons = Array.from({ length: 17 }, () => ({ pressed: false, value: 0 }));
    buttons[0] = { pressed: true, value: 1 }; // A
    buttons[4] = { pressed: true, value: 1 }; // LB
    buttons[6] = { pressed: true, value: 0.75 }; // LT
    buttons[7] = { pressed: true, value: 1.0 }; // RT
    buttons[12] = { pressed: true, value: 1 }; // DPAD_UP
    const mapped = mapStandardGamepadToXInput(
      makeGamepad({ buttons, axes: [1, 0, 0, -1] }),
      0,
      0.1,
    );
    expect(mapped.buttons).toBe(XINPUT_BUTTONS.A | XINPUT_BUTTONS.LEFT_SHOULDER | XINPUT_BUTTONS.DPAD_UP);
    expect(mapped.left_trigger).toBe(191);
    expect(mapped.right_trigger).toBe(255);
    expect(mapped.thumb_lx).toBe(32767);
    expect(mapped.thumb_ly).toBe(0);
    expect(mapped.thumb_rx).toBe(0);
    expect(mapped.thumb_ry).toBe(32767); // Y inverted up-positive
    // Diagonal input is clamped to the unit circle by radial deadzone
    const diagonal = mapStandardGamepadToXInput(
      makeGamepad({ buttons, axes: [1, -1, 0, 0] }),
      0,
      0.1,
    );
    expect(diagonal.thumb_lx).toBeGreaterThan(23000);
    expect(diagonal.thumb_lx).toBeLessThan(23300);
    expect(diagonal.thumb_ly).toBe(diagonal.thumb_lx);
    expect(gamepadStateEqual(mapped, { ...mapped, seq: 99 })).toBe(true);
  });

  it('tracks connect/disconnect, suppresses duplicate frames, and triggers dual-rumble', () => {
    const playEffect = vi.fn(async () => 'complete');
    let currentPads: Array<GamepadLike | null> = [
      makeGamepad({ vibrationActuator: { playEffect } }),
    ];
    const connects: Array<[number, boolean]> = [];
    const states: number[] = [];

    const poller = new WebGamepadPoller(
      {
        onConnectChange: (slot, connected) => connects.push([slot, connected]),
        onState: (state) => states.push(state.buttons),
      },
      { deadzone: 0.1, rumbleEnabled: true, getGamepads: () => currentPads },
    );

    poller.pollOnce();
    poller.pollOnce(); // identical frame should be suppressed
    expect(connects).toEqual([[0, true]]);
    expect(states).toHaveLength(1);
    expect(poller.getConnectedSlots()).toHaveLength(1);

    expect(poller.applyRumble(0, 255, 128)).toBe(true);
    expect(playEffect).toHaveBeenCalledWith(
      'dual-rumble',
      expect.objectContaining({ strongMagnitude: 1 }),
    );

    // Unplug gamepad
    currentPads = [null];
    poller.pollOnce();
    expect(connects).toEqual([
      [0, true],
      [0, false],
    ]);
    expect(poller.getConnectedSlots()).toHaveLength(0);
  });
});

describe('v0.9.0 SecondScreenMode planning & new monitor detection', () => {
  const baseMonitors: MonitorInfo[] = [
    { index: 0, name: 'DISPLAY1', width: 2560, height: 1440, left: 0, top: 0, primary: true },
    { index: 1, name: 'DISPLAY2', width: 1920, height: 1080, left: 2560, top: 0, primary: false },
  ];

  it('computes even landscape & portrait virtual display plans and falls back to secondary monitor', () => {
    const landscapePlan = computeSecondScreenDisplayPlan({
      screenWidth: 1180,
      screenHeight: 820,
      dpr: 2,
      orientation: 'landscape',
      preferredRefreshHz: 120,
      virtualDisplayAvailable: true,
      monitors: baseMonitors,
      currentMonitorIndex: 0,
    });
    expect(landscapePlan.useVirtualDisplay).toBe(true);
    expect(landscapePlan.width % 2).toBe(0);
    expect(landscapePlan.height % 2).toBe(0);
    expect(landscapePlan.width).toBeGreaterThanOrEqual(landscapePlan.height);
    expect(landscapePlan.refreshHz).toBe(120);

    const portraitPlan = computeSecondScreenDisplayPlan({
      screenWidth: 1180,
      screenHeight: 820,
      dpr: 2,
      orientation: 'portrait',
      preferredRefreshHz: 60,
      virtualDisplayAvailable: false,
      monitors: baseMonitors,
      currentMonitorIndex: 0,
    });
    expect(portraitPlan.useVirtualDisplay).toBe(false);
    expect(portraitPlan.height).toBeGreaterThan(portraitPlan.width);
    expect(portraitPlan.targetMonitorIndex).toBe(1);
    expect(portraitPlan.refreshHz).toBe(60);
  });

  it('identifies newly created virtual display in topology diff', () => {
    const after: MonitorInfo[] = [
      ...baseMonitors,
      { index: 2, name: 'DISPLAY3', width: 1920, height: 1200, left: 4480, top: 0, primary: false },
    ];
    expect(findNewlyCreatedVirtualMonitor(baseMonitors, after)?.index).toBe(2);
    expect(findNewlyCreatedVirtualMonitor(baseMonitors, baseMonitors)).toBeNull();
  });
});

describe('v0.9.0 RemoteSessionController pause/resume, rich clipboard & gamepad routing', () => {
  function setupMockSession() {
    const channels = new Map<string, FakeDataChannel>();
    const sentStrings = new Map<string, string[]>();
    const sentBinaries: Uint8Array[] = [];

    class FakeDataChannel {
      public readonly label: string;
      public readyState: RTCDataChannelState = 'open';
      public bufferedAmount = 0;
      public bufferedAmountLowThreshold = 0;
      public binaryType = 'arraybuffer';
      public onopen: (() => void) | null = null;
      public onmessage: ((ev: MessageEvent) => void) | null = null;
      public onbufferedamountlow: (() => void) | null = null;
      constructor(label: string) {
        this.label = label;
        channels.set(label, this);
        sentStrings.set(label, []);
      }
      send(data: string | ArrayBuffer | ArrayBufferView) {
        if (typeof data === 'string') {
          sentStrings.get(this.label)?.push(data);
        } else if (ArrayBuffer.isView(data)) {
          sentBinaries.push(new Uint8Array(data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength)));
        }
      }
      close() {
        this.readyState = 'closed';
      }
    }
    class FakePeerConnection {
      public connectionState: RTCPeerConnectionState = 'connected';
      public iceConnectionState: RTCIceConnectionState = 'connected';
      public onicecandidate: ((ev: RTCPeerConnectionIceEvent) => void) | null = null;
      public ontrack: ((ev: RTCTrackEvent) => void) | null = null;
      public onconnectionstatechange: (() => void) | null = null;
      public oniceconnectionstatechange: (() => void) | null = null;
      addTransceiver() {
        return {};
      }
      createDataChannel(label: string) {
        return new FakeDataChannel(label);
      }
      close() {}
    }

    vi.stubGlobal('MediaStream', class {});
    vi.stubGlobal('RTCPeerConnection', FakePeerConnection);

    const richClipboards: ClipboardSyncPayload[] = [];
    const controller = new RemoteSessionController('sess-v090', [], {
      onSendOffer: () => {},
      onSendIceCandidate: () => {},
      onMediaStream: () => {},
      onStats: () => {},
      onClipboardFromHost: () => {},
      onClipboardPayloadFromHost: (payload) => richClipboards.push(payload),
      onDataChannelReady: () => {},
      onConnectionClosed: () => {},
    });

    const emitControl = (payload: Record<string, unknown>) => {
      channels.get(CONTROL_CHANNEL_LABEL)?.onmessage?.({ data: JSON.stringify(payload) } as MessageEvent);
    };

    return { controller, channels, sentStrings, sentBinaries, richClipboards, emitControl };
  }

  it('routes rich clipboard, gamepad connect/state/rumble, and audio refresh', () => {
    const { controller, sentStrings, richClipboards, emitControl } = setupMockSession();
    const rumbles: Array<{ slot: number; large_motor: number; small_motor: number }> = [];
    controller.setGamepadRumbleListener((r) => rumbles.push(r));

    expect(
      controller.sendClipboardPayload({
        text: 'Hello',
        html: '<b>Hello</b>',
        image_png_base64: 'iVBORw0KGgo=',
      }),
    ).toBe(true);
    expect(controller.sendGamepadConnect(0, true)).toBe(true);
    controller.sendGamepadState({
      slot: 0,
      buttons: XINPUT_BUTTONS.A,
      left_trigger: 10,
      right_trigger: 20,
      thumb_lx: 1000,
      thumb_ly: -1000,
      thumb_rx: 0,
      thumb_ry: 0,
    });
    expect(controller.refreshAudioDevices()).toBe(true);

    emitControl({
      type: 'clipboard_sync',
      text: 'Remote',
      html: '<i>Remote</i>',
      image_png_base64: 'AAAA',
      seq: 5,
      source: 'host',
    });
    emitControl({
      type: 'gamepad_rumble',
      slot: 0,
      large_motor: 180,
      small_motor: 90,
    });

    const ctrlMsgs = (sentStrings.get(CONTROL_CHANNEL_LABEL) ?? []).map((s) => JSON.parse(s));
    const ptrMsgs = (sentStrings.get(POINTER_CHANNEL_LABEL) ?? []).map((s) => JSON.parse(s));

    expect(ctrlMsgs[0]).toMatchObject({
      type: 'clipboard_sync',
      text: 'Hello',
      html: '<b>Hello</b>',
      image_png_base64: 'iVBORw0KGgo=',
    });
    expect(ctrlMsgs[1]).toEqual({ type: 'gamepad_connect', slot: 0, connected: true });
    expect(ctrlMsgs[2]).toEqual({ type: 'refresh_audio_devices' });
    expect(ptrMsgs[0]).toMatchObject({ type: 'gamepad_state', slot: 0, buttons: XINPUT_BUTTONS.A });
    expect(richClipboards).toEqual([{ text: 'Remote', html: '<i>Remote</i>', image_png_base64: 'AAAA' }]);
    expect(rumbles).toEqual([{ slot: 0, large_motor: 180, small_motor: 90 }]);
    controller.dispose();
  });

  it('pauses and resumes a file transfer from host-confirmed offset', async () => {
    const { controller, sentStrings, sentBinaries, emitControl } = setupMockSession();
    const snapshots: FileTransferItem[][] = [];
    controller.setFileTransferListener((items) => snapshots.push(items));

    const payload = new Uint8Array(64 * 1024);
    payload.fill(0x5a);
    let sliceCalls = 0;
    let releaseFirstSlice!: () => void;
    const firstSliceGate = new Promise<void>((resolve) => {
      releaseFirstSlice = resolve;
    });
    const fakeFile = {
      name: 'bundle.bin',
      size: payload.byteLength,
      slice: (start: number, end: number) => ({
        arrayBuffer: async () => {
          sliceCalls += 1;
          if (sliceCalls === 2) {
            await firstSliceGate;
          }
          return payload.slice(start, end).buffer;
        },
      }),
    };

    const sendPromise = controller.sendFile(fakeFile, 'rename');
    const offerMsg = JSON.parse((sentStrings.get(CONTROL_CHANNEL_LABEL) ?? [])[0]);
    const transferId: string = offerMsg.transfer_id;

    // Accept initial offer at offset 0 -> chunk 1 sends, chunk 2 waits on gate
    emitControl({
      type: 'file_transfer_accept',
      transfer_id: transferId,
      offset: 0,
      resolved_name: 'bundle.bin',
      receive_dir: 'C:\\Downloads\\Telekin',
    });

    await new Promise((r) => setTimeout(r, 15));
    expect(sentBinaries.length).toBe(1);

    // Pause while chunk 2 is pending
    expect(controller.pauseFileTransfer(transferId)).toBe(true);
    releaseFirstSlice();
    await sendPromise;

    emitControl({
      type: 'file_transfer_paused',
      transfer_id: transferId,
      offset: 32 * 1024,
    });
    const pausedItem = snapshots[snapshots.length - 1].find((it) => it.transferId === transferId);
    expect(pausedItem?.status).toBe('paused');
    expect(pausedItem?.bytesSent).toBe(32 * 1024);

    // Clear finished should keep paused transfer alive
    controller.clearFinishedFileTransfers();
    expect(snapshots[snapshots.length - 1].some((it) => it.transferId === transferId)).toBe(true);

    // Resume -> host replies file_transfer_accept with authoritative offset 32 KiB
    expect(controller.resumeFileTransfer(transferId)).toBe(true);
    emitControl({
      type: 'file_transfer_accept',
      transfer_id: transferId,
      offset: 32 * 1024,
      resolved_name: 'bundle.bin',
      receive_dir: 'C:\\Downloads\\Telekin',
    });

    await new Promise((r) => setTimeout(r, 20));
    expect(sentBinaries.length).toBe(2);
    expect(FILE_CHANNEL_LABEL).toBe('file_transfer');

    emitControl({
      type: 'file_transfer_complete',
      transfer_id: transferId,
      saved_path: 'C:\\Downloads\\Telekin\\bundle.bin',
      bytes_written: 64 * 1024,
    });
    const doneItem = snapshots[snapshots.length - 1].find((it) => it.transferId === transferId);
    expect(doneItem?.status).toBe('completed');
    controller.dispose();
  });
});

describe('v0.9.0 UI rendering (FileTransferDrawer pause/resume, Rich Clipboard, Audio/GPU/Gamepad/SecondScreen)', () => {
  it('renders pause button on transferring items and resume button on paused items', () => {
    const html = renderToStaticMarkup(
      createElement(FileTransferDrawer, {
        connected: true,
        items: [
          {
            transferId: 'ft-active',
            fileName: 'movie.mp4',
            fileSize: 1000,
            bytesSent: 500,
            status: 'transferring',
            speedBps: 100,
          },
          {
            transferId: 'ft-paused',
            fileName: 'archive.zip',
            fileSize: 2000,
            bytesSent: 800,
            status: 'paused',
            speedBps: 0,
          },
        ],
        conflictPolicy: 'rename',
        onConflictPolicyChange: () => {},
        onSendFiles: () => {},
        onPauseTransfer: () => {},
        onResumeTransfer: () => {},
        onCancelTransfer: () => {},
        onClearFinished: () => {},
      }),
    );
    expect(html).toContain('data-testid="file-transfer-pause-ft-active"');
    expect(html).toContain('data-testid="file-transfer-resume-ft-paused"');
    expect(html).toContain(COPY.remote.fileTransferStatus.paused);
    expect(html).toContain('data-testid="file-transfer-cancel-ft-paused"');
  });

  it('renders Rich Clipboard image/HTML preview and QualityDrawer v0.9.0 pipeline/audio/gamepad/second-screen cards', () => {
    const baseProps: Omit<RemoteDrawersProps, 'activeDrawer'> = {
      clipboard: {
        remoteClipboardNotice: null,
        clipboardStatus: null,
        clipboardDraft: 'Rich sample',
        setClipboardDraft: () => {},
        handlePushClipboard: () => {},
        handleCopyLocal: () => {},
        handleReadLocalAndPush: () => {},
        clipboardHtml: '<b>Rich sample</b>',
        clipboardImageDataUrl: 'data:image/png;base64,iVBORw0KGgo=',
        onPickClipboardImage: () => {},
        onCopyImageLocal: () => {},
        onPasteRichClipboard: () => {},
      },
      quality: {
        host: {
          host_id: 'amd-host',
          display_name: 'AMD PC',
          online: true,
          monitors: [{ index: 0, name: 'DISPLAY1', width: 1920, height: 1080, left: 0, top: 0, primary: true }],
          capabilities: { video_codecs: ['H264'], audio: true, clipboard: true, max_fps: 120 },
          bound_at_ms: 1,
          last_seen_ms: 2,
          active_session: true,
        },
        fps: 60,
        setFps: () => {},
        bitrateKbps: 8000,
        setBitrateKbps: () => {},
        maxWidth: 1920,
        setMaxWidth: () => {},
        monitorIndex: 0,
        setMonitorDraft: () => {},
        audioVolume: 0.85,
        setAudioVolume: () => {},
        useWebCodecsCanvas: false,
        codec: 'h264',
        setCodec: () => {},
        chroma: 'yuv420',
        setChroma: () => {},
        colorDepth: 'bit8',
        setColorDepth: () => {},
        displayMode: '1920x1080@60',
        setDisplayMode: () => {},
        sendDisplayCommand: () => {},
        onMatchClientResolution: () => {},
        inputPrefs: createDefaultRemoteInputPreferences(),
        onInputPrefChange: () => {},
        handleApplyQuality: () => {},
        capturePixelFormat: 'nv12_gpu',
        inputBackend: 'virtual_hid',
        gpuAdapter: 'AMD Radeon(TM) 780M',
        codecPolicyNotes: ['Maxwell H265 disabled example'],
        audioDevices: [
          { id: 'v-1', name: 'VB-Audio Virtual Cable', is_default: false, is_virtual: true },
          { id: 'p-1', name: 'Speakers (Realtek)', is_default: true, is_virtual: false },
        ],
        activeAudioDeviceId: 'v-1',
        onSelectAudioDevice: () => {},
        onRefreshAudioDevices: () => {},
        audioProcessingMode: 'voice_aec',
        onAudioProcessingModeChange: () => {},
        hostAudioMuted: true,
        onHostAudioMuteChange: () => {},
        outputAudioDevices: [{ deviceId: 'out-1', label: 'Headphones' }],
        outputSinkId: 'out-1',
        onOutputSinkChange: () => {},
        supportsGamepad: true,
        maxGamepads: 4,
        gamepadDriver: 'ViGEmBus',
        gamepadEnabled: true,
        onGamepadEnabledChange: () => {},
        gamepadDeadzone: 0.12,
        onGamepadDeadzoneChange: () => {},
        gamepadRumbleEnabled: true,
        onGamepadRumbleChange: () => {},
        connectedGamepadCount: 1,
        secondScreenActive: true,
        secondScreenOrientation: 'portrait',
        onSecondScreenOrientationChange: () => {},
        onToggleSecondScreen: () => {},
      },
      shortcuts: {
        sendShortcut: () => {},
        releaseInputs: () => {},
        handleSyncLockKeys: () => {},
        handleResetInput: () => {},
        handleSendSas: () => {},
        privacyActive: false,
        togglePrivacy: () => {},
        featureNotice: null,
        mobileTextDraft: '',
        setMobileTextDraft: () => {},
        handleDirectText: () => {},
        handleMobilePasteText: () => {},
      },
      files: {
        connected: true,
        items: [],
        conflictPolicy: 'rename',
        onConflictPolicyChange: () => {},
        onSendFiles: () => {},
        onCancelTransfer: () => {},
        onClearFinished: () => {},
      },
      agent: {
        connected: true,
        ownershipState: null,
        agentTask: null,
        recentTasks: [],
        monitorIndex: 0,
        onHumanTakeover: () => {},
        onStart: () => false,
        onCancel: () => false,
        onSetExternalAllowed: () => false,
      },
    };

    const clipHtml = renderToStaticMarkup(createElement(RemoteDrawers, { activeDrawer: 'clipboard', ...baseProps }));
    expect(clipHtml).toContain(COPY.remote.clipboardRichBadge);
    expect(clipHtml).toContain(COPY.remote.clipboardImageBadge);
    expect(clipHtml).toContain('data-testid="clipboard-image-preview"');
    expect(clipHtml).toContain('data-testid="clipboard-copy-image-btn"');
    expect(clipHtml).toContain('data-testid="clipboard-pick-image-btn"');

    const qualityHtml = renderToStaticMarkup(createElement(RemoteDrawers, { activeDrawer: 'quality', ...baseProps }));
    expect(qualityHtml).toContain(COPY.remote.captureFormatNv12Gpu);
    expect(qualityHtml).toContain(COPY.remote.inputBackendVhid);
    expect(qualityHtml).toContain('AMD Radeon(TM) 780M');
    expect(qualityHtml).toContain('data-testid="gpu-codec-policy-notes"');
    expect(qualityHtml).toContain('data-testid="audio-settings-section"');
    expect(qualityHtml).toContain(COPY.remote.audioDeviceVirtualTag);
    expect(qualityHtml).toContain('data-testid="gamepad-settings-section"');
    expect(qualityHtml).toContain('ViGEmBus');
    expect(qualityHtml).toContain('data-testid="second-screen-section"');
    expect(qualityHtml).toContain(COPY.remote.secondScreenActiveBadge);
  });

  it('forwards Android portrait orientation & voice_aec audio routing through TelekinAndroid bridge', async () => {
    const setScreenOrientation = vi.fn();
    const setAudioCommunicationMode = vi.fn();
    vi.stubGlobal('window', {
      TelekinAndroid: { setScreenOrientation, setAudioCommunicationMode },
      location: { hostname: 'tauri.localhost', protocol: 'http:' },
      __TAURI_INTERNALS__: {},
    });
    vi.stubGlobal('document', { fullscreenElement: null, documentElement: {} });

    await setRemoteScreenOrientation('portrait');
    expect(setScreenOrientation).toHaveBeenCalledWith('portrait');
    expect(setAndroidAudioCommunicationMode(true)).toBe(true);
    expect(setAudioCommunicationMode).toHaveBeenCalledWith(true);
  });
});
