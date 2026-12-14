/** Presents touch and mouse controls and delegates remote input to the viewport. */

import { Hand, MousePointer2 } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { MouseButtonKind, TouchMode } from '../../protocol/messages';

export type { TouchMode };

const STICKY_MODIFIERS = [
  { label: 'Ctrl', code: 'ControlLeft' },
  { label: 'Alt', code: 'AltLeft' },
  { label: 'Shift', code: 'ShiftLeft' },
  { label: 'Win', code: 'MetaLeft' },
];
const QUICK_KEYS = [
  { label: 'Esc', code: 'Escape' },
  { label: 'Tab', code: 'Tab' },
  { label: 'Del', code: 'Delete' },
  { label: '↑', code: 'ArrowUp' },
  { label: '↓', code: 'ArrowDown' },
  { label: '←', code: 'ArrowLeft' },
  { label: '→', code: 'ArrowRight' },
];

interface RemoteTouchBarProps {
  touchMode: TouchMode;
  setTouchMode: (mode: TouchMode) => void;
  rightClickMode: boolean;
  onRightClickModeToggle: () => void;
  dragLocked: boolean;
  toggleDragLock: () => void;
  stickyModifiers: ReadonlySet<string>;
  toggleStickyModifier: (code: string) => void;
  onClickMouseButton: (button: MouseButtonKind) => void;
  sendShortcut: (codes: string[]) => void;
  releaseInputs: () => void;
}

/** Shows touch modes, mouse actions, sticky modifiers, and quick keys. */
export function RemoteTouchBar({
  touchMode, setTouchMode, rightClickMode, onRightClickModeToggle, dragLocked, toggleDragLock,
  stickyModifiers, toggleStickyModifier, onClickMouseButton, sendShortcut, releaseInputs,
}: RemoteTouchBarProps) {
  return (
    <div className="touch-controls-bar">
      <div className="remote-toolbar-group">
        <div className="segmented" role="group" aria-label={COPY.remote.touchModeGroupAria}>
          <button
            type="button"
            className="segmented-btn"
            data-selected={touchMode === 'direct' ? 'true' : 'false'}
            onClick={() => setTouchMode('direct')}
          >
            <Hand size={13} style={{ marginRight: 4, verticalAlign: -2 }} />
            {COPY.remote.touchModeDirect}
          </button>
          <button
            type="button"
            className="segmented-btn"
            data-selected={touchMode === 'trackpad' ? 'true' : 'false'}
            onClick={() => setTouchMode('trackpad')}
          >
            <MousePointer2 size={13} style={{ marginRight: 4, verticalAlign: -2 }} />
            {COPY.remote.touchModeTrackpad}
          </button>
          <button
            type="button"
            className="segmented-btn"
            data-selected={touchMode === 'immersive' ? 'true' : 'false'}
            onClick={() => setTouchMode('immersive')}
          >
            {COPY.remote.mobileDock.touchModeImmersive}
          </button>
        </div>
        <span className="field-hint" style={{ marginTop: 0 }}>
          {touchMode === 'immersive'
            ? COPY.remote.mobileDock.touchModeImmersiveDesc
            : touchMode === 'tablet_touch'
              ? COPY.remote.mobileDock.touchModeTabletDesc
              : touchMode === 'trackpad'
                ? COPY.remote.touchPadHint
                : COPY.remote.directTouchHint}
        </span>
      </div>

      <div className="remote-toolbar-group">
        <button type="button" className="btn btn-sm" onClick={() => onClickMouseButton('left')}>
          {COPY.remote.leftClick}
        </button>
        <button type="button" className="btn btn-sm" onClick={() => onClickMouseButton('right')}>
          {COPY.remote.rightClick}
        </button>
        <button type="button" className="btn btn-sm" onClick={() => onClickMouseButton('middle')}>
          {COPY.remote.middleClick}
        </button>
        <button
          type="button"
          className={rightClickMode ? 'btn btn-sm btn-primary' : 'btn btn-sm'}
          aria-pressed={rightClickMode}
          data-testid="right-click-mode-btn"
          onClick={onRightClickModeToggle}
        >
          {rightClickMode ? COPY.remote.rightClickModeActive : COPY.remote.rightClickMode}
        </button>
        <button
          type="button"
          className={dragLocked ? 'btn btn-sm btn-primary' : 'btn btn-sm'}
          aria-pressed={dragLocked}
          onClick={toggleDragLock}
        >
          {COPY.remote.dragLock}
        </button>
      </div>

      <div className="remote-toolbar-group" role="group" aria-label={COPY.remote.stickyModifiersAria}>
        {STICKY_MODIFIERS.map(({ label, code }) => {
          const pressed = stickyModifiers.has(code);
          return (
            <button
              key={code}
              type="button"
              className={pressed ? 'btn btn-sm btn-primary' : 'btn btn-sm'}
              aria-pressed={pressed}
              title={pressed ? `${label} ${COPY.remote.stickyActiveSuffix}` : label}
              onClick={() => toggleStickyModifier(code)}
            >
              {label}
            </button>
          );
        })}
        {QUICK_KEYS.map(({ label, code }) => (
          <button key={code} type="button" className="btn btn-sm" onClick={() => sendShortcut([code])}>
            {label}
          </button>
        ))}
        <button type="button" className="btn btn-sm" onClick={releaseInputs}>
          {COPY.remote.releaseKeys}
        </button>
      </div>
    </div>
  );
}
