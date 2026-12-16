/** Keeps quick session actions within reach on compact and collapsed fullscreen stages. */

import { useLayoutEffect, useRef, useState, type PointerEvent } from 'react';
import { Bot, Ellipsis } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { TouchMode } from '../../protocol/messages';

interface RemoteDraggableBallProps {
  touchMode: TouchMode;
  rightClickMode: boolean;
  dragLocked: boolean;
  privacyScreenActive?: boolean;
  onTouchModeToggle: () => void;
  onRightClickModeToggle: () => void;
  onDragLockToggle: () => void;
  onSyncLockKeys: () => void;
  onResetInput: () => void;
  onOpenQuality: () => void;
  onOpenShortcuts: () => void;
  onOpenAgent: () => void;
  onPrivacyToggle?: () => void;
  onSendSas?: () => void;
  onDisconnect: () => void;
}

type Point = { x: number; y: number };
type Drag = { id: number; start: Point; origin: Point; moved: boolean };
const MENU_GAP = 6;

const DRAG_THRESHOLD = 6;

/** Uses the rendered button dimensions so edge snapping follows the stage and CSS sizing. */
function measureBounds(button: HTMLButtonElement) {
  const stage = button.parentElement!;
  return {
    x: Math.max(0, stage.clientWidth - button.offsetWidth),
    y: Math.max(0, stage.clientHeight - button.offsetHeight),
  };
}

function clampPosition(point: Point, bounds: Point): Point {
  return { x: Math.max(0, Math.min(point.x, bounds.x)), y: Math.max(0, Math.min(point.y, bounds.y)) };
}

export function RemoteDraggableBall({
  touchMode, rightClickMode, dragLocked, onTouchModeToggle, onRightClickModeToggle, onDragLockToggle,
  onSyncLockKeys, onResetInput, onOpenQuality, onOpenShortcuts, onOpenAgent, onDisconnect,
  privacyScreenActive = false, onPrivacyToggle, onSendSas,
}: RemoteDraggableBallProps) {
  const buttonRef = useRef<HTMLButtonElement>(null);
  const dragRef = useRef<Drag | null>(null);
  const edgeRef = useRef<'left' | 'right'>('right');
  const [position, setPosition] = useState<Point | null>(null);
  const [bounds, setBounds] = useState<Point>({ x: 0, y: 0 });
  const [open, setOpen] = useState(false);

  useLayoutEffect(() => {
    const button = buttonRef.current;
    if (!button?.parentElement) return;
    const resize = () => {
      const nextBounds = measureBounds(button);
      setBounds(nextBounds);
      setPosition((current) => clampPosition({
        x: dragRef.current && current ? current.x : edgeRef.current === 'right' ? nextBounds.x : 0,
        y: current?.y ?? nextBounds.y * 0.65,
      }, nextBounds));
    };
    resize();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(resize);
    observer.observe(button.parentElement);
    observer.observe(button);
    return () => observer.disconnect();
  }, []);

  /** Capture the pointer so a drag can finish even after it leaves the stage. */
  const startDrag = (e: PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0 || dragRef.current || !position) return;
    e.currentTarget.setPointerCapture?.(e.pointerId);
    dragRef.current = { id: e.pointerId, start: { x: e.clientX, y: e.clientY }, origin: position, moved: false };
  };

  const updateDrag = (e: PointerEvent<HTMLButtonElement>, release: boolean) => {
    const drag = dragRef.current;
    if (!drag || drag.id !== e.pointerId) return;
    const dx = e.clientX - drag.start.x;
    const dy = e.clientY - drag.start.y;
    if (Math.hypot(dx, dy) > DRAG_THRESHOLD) drag.moved = true;
    if (release) dragRef.current = null;
    if (!drag.moved) {
      if (release) setOpen((current) => !current);
      return;
    }
    setOpen(false);
    const currentBounds = measureBounds(e.currentTarget);
    const next = clampPosition({ x: drag.origin.x + dx, y: drag.origin.y + dy }, currentBounds);
    if (release) {
      edgeRef.current = next.x <= currentBounds.x / 2 ? 'left' : 'right';
      next.x = edgeRef.current === 'left' ? 0 : currentBounds.x;
    }
    setPosition(next);
  };

  const cancelDrag = (e: PointerEvent<HTMLButtonElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.id !== e.pointerId) return;
    dragRef.current = null;
    const currentBounds = measureBounds(e.currentTarget);
    setPosition(clampPosition({ x: edgeRef.current === 'left' ? 0 : currentBounds.x, y: drag.origin.y }, currentBounds));
  };

  const actions = [
    { label: touchMode === 'immersive' ? COPY.remote.touchModeTrackpad : COPY.remote.mobileDock.touchModeImmersive, run: onTouchModeToggle },
    { label: rightClickMode ? COPY.remote.rightClickModeActive : COPY.remote.rightClickMode, run: onRightClickModeToggle, pressed: rightClickMode },
    { label: COPY.remote.dragLock, run: onDragLockToggle, pressed: dragLocked },
    { label: COPY.remote.syncLockKeys, run: onSyncLockKeys },
    { label: COPY.remote.resetInput, run: onResetInput },
    { label: COPY.remote.qualityTitle, run: onOpenQuality },
    { label: COPY.remote.shortcutsTitle, run: onOpenShortcuts },
    { label: COPY.remote.agent.title, run: onOpenAgent, Icon: Bot },
    ...(onPrivacyToggle ? [{
      label: privacyScreenActive ? COPY.remote.privacyScreenOn : COPY.remote.privacyScreenOff,
      run: onPrivacyToggle,
      pressed: privacyScreenActive,
    }] : []),
    ...(onSendSas ? [{ label: COPY.remote.sendSas, run: onSendSas }] : []),
    { label: COPY.remote.disconnect, run: onDisconnect, danger: true },
  ];
  const y = position?.y ?? 0;
  const menuAbove = y > bounds.y / 2;
  const menuSpace = menuAbove ? y : bounds.y - y;
  const menuOffset = (buttonRef.current?.offsetHeight ?? 0) + MENU_GAP
    + (menuAbove ? bounds.y - y : y);

  return (
    <>
      <button
        ref={buttonRef}
        type="button"
        className="remote-draggable-ball"
        style={{ position: 'absolute', inset: `${position?.y ?? 0}px auto auto ${position?.x ?? 0}px`, touchAction: 'none' }}
        data-testid="remote-draggable-ball"
        aria-label={COPY.remote.floatingBallAria}
        title={COPY.remote.floatingBallTitle}
        aria-expanded={open}
        onPointerDown={startDrag}
        onPointerMove={(e) => updateDrag(e, false)}
        onPointerUp={(e) => updateDrag(e, true)}
        onPointerCancel={cancelDrag}
        onLostPointerCapture={cancelDrag}
        onClick={(e) => { if (e.detail === 0) setOpen((current) => !current); }}
      >
        <Ellipsis size={22} aria-hidden="true" />
      </button>
      {open && position && (
        <div
          className="remote-ball-menu"
          data-testid="remote-ball-menu"
          style={{
            position: 'absolute',
            top: menuAbove ? 'auto' : menuOffset,
            bottom: menuAbove ? menuOffset : 'auto',
            left: edgeRef.current === 'left' ? 0 : 'auto',
            right: edgeRef.current === 'right' ? 0 : 'auto',
            minWidth: 'min(184px, 100%)',
            maxHeight: Math.max(0, menuSpace - MENU_GAP),
            overflowY: 'auto',
          }}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              e.stopPropagation();
              setOpen(false);
              buttonRef.current?.focus();
            }
          }}
        >
          {actions.map(({ label, run, pressed, danger, Icon }) => (
            <button
              key={label}
              type="button"
              className={`btn btn-sm${danger ? ' btn-danger' : pressed ? ' btn-primary' : ''}`}
              aria-pressed={pressed}
              onClick={() => { setOpen(false); run(); }}
            >
              {Icon && <Icon size={15} aria-hidden="true" />}
              {label}
            </button>
          ))}
        </div>
      )}
    </>
  );
}
