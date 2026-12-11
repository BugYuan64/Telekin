import type { ReactNode } from 'react';

import type { DeviceKind, DeviceOs } from '../../protocol/messages';

function Tile({ children, offline }: { children: ReactNode; offline?: boolean }) {
  return (
    <svg className="device-os-tile" data-offline={offline || undefined} width="40" height="40" viewBox="0 0 40 40" aria-hidden="true">
      <rect width="40" height="40" rx="10" fill="#2b7cff" />
      {children}
    </svg>
  );
}

type TileProps = { offline?: boolean };

export function WindowsTileIcon({ offline }: TileProps) {
  return (
    <Tile offline={offline}>
      <path fill="white" d="M10 10h9v9h-9zM21 10h9v9h-9zM10 21h9v9h-9zM21 21h9v9h-9z" />
    </Tile>
  );
}

export function AndroidTileIcon({ offline }: TileProps) {
  return (
    <Tile offline={offline}>
      <path fill="white" d="M13 17a7 7 0 0 1 14 0H13zm0 1.5h14V27a1.5 1.5 0 0 1-1.5 1.5H24V31a1.4 1.4 0 0 1-2.8 0v-2.5h-2.4V31a1.4 1.4 0 0 1-2.8 0v-2.5h-1.5A1.5 1.5 0 0 1 13 27z" />
      <path d="m15.8 12-1.4-2.4m9.8 2.4 1.4-2.4M10.5 19.8v6m19-6v6" stroke="white" strokeWidth="1.7" strokeLinecap="round" />
      <circle cx="17" cy="14.7" r=".8" fill="#2b7cff" />
      <circle cx="23" cy="14.7" r=".8" fill="#2b7cff" />
    </Tile>
  );
}

export function AppleTileIcon({ offline }: TileProps) {
  return (
    <Tile offline={offline}>
      <path fill="white" d="M20 14c0-3 2.3-5.3 5.2-5.8-.1 2.8-2 5.5-5.2 5.8Zm.4 1.9c1.5 0 2.8-1.2 4.8-1.2 1.7 0 3.3.8 4.4 2.2-4 2.2-3.7 6.9.3 8.7-1 2.6-3 5.9-5.3 5.9-1.4 0-2.5-1-4.2-1s-2.8 1-4.2 1c-2.5 0-5.6-4.8-5.6-9.2 0-4.8 2.7-7.6 6-7.6 1.7 0 2.7 1.2 3.8 1.2Z" />
    </Tile>
  );
}

export function LinuxTileIcon({ offline }: TileProps) {
  return (
    <Tile offline={offline}>
      <path fill="white" d="M20 8c-3.9 0-6 3.3-6 7.4 0 3.4-3.6 5.5-3.6 10.2 0 1 .2 1.8.7 2.6l-1.5 1.2c-.8.7-.2 2.1.9 2.1h6l1.4-1.2h4.2l1.4 1.2h6c1.1 0 1.7-1.4.9-2.1l-1.5-1.2c.5-.8.7-1.6.7-2.6 0-4.7-3.6-6.8-3.6-10.2C26 11.3 23.9 8 20 8Z" />
      <path fill="#2b7cff" d="M20 10.5a3.5 3.5 0 0 0-3.5 3.5v3l3.5 2 3.5-2v-3a3.5 3.5 0 0 0-3.5-3.5ZM13.4 23.6l1.8-3.2v5.3h-2.1zm13.2 0-1.8-3.2v5.3h2.1z" />
      <path d="M18.5 14h.1m2.8 0h.1" stroke="white" strokeWidth="1.6" strokeLinecap="round" />
    </Tile>
  );
}

export function WebTileIcon({ offline }: TileProps) {
  return (
    <Tile offline={offline}>
      <g stroke="white" strokeWidth="1.7" fill="none">
        <circle cx="20" cy="20" r="10" />
        <ellipse cx="20" cy="20" rx="4.3" ry="10" />
        <path d="M10 20h20" />
      </g>
    </Tile>
  );
}

const osIcons = {
  windows: WindowsTileIcon,
  android: AndroidTileIcon,
  macos: AppleTileIcon,
  ios: AppleTileIcon,
  linux: LinuxTileIcon,
  web: WebTileIcon,
};

export function DeviceOsIcon({ os, kind, offline }: { os?: DeviceOs; kind: DeviceKind; offline?: boolean }) {
  const Icon = (os && osIcons[os]) || (kind === 'desktop' ? WindowsTileIcon : WebTileIcon);
  return <Icon offline={offline} />;
}
