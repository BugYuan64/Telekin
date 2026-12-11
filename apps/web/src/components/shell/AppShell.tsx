import React, { useEffect, useId, useRef, useState } from 'react';
import { Cast, LogOut, Monitor, Moon, Settings, Sun } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { UserProfile } from '../../protocol/messages';
import type { SignalingStatus } from '../../rtc/signalingClient';
import type { ThemeMode } from '../../theme/themeStore';

export type NavTab = 'session' | 'devices' | 'settings';
export type DesktopSidebarMode = 'expanded' | 'collapsed' | 'hidden';

export interface AppShellProps {
  user: UserProfile;
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  signalingStatus: SignalingStatus;
  onlineHostCount: number;
  hasActiveSession: boolean;
  immersiveSession?: boolean;
  themeMode: ThemeMode;
  onToggleThemeMode: () => void;
  onLogout: () => void;
  children: React.ReactNode;
}

const navigation = [
  { tab: 'devices', label: COPY.devices.allDevicesTitle, shortLabel: '设备', Icon: Monitor },
  { tab: 'session', label: COPY.nav.session, shortLabel: '控屏', Icon: Cast },
  { tab: 'settings', label: COPY.nav.settings, shortLabel: '设置', Icon: Settings },
] as const;

const pageTitles: Record<NavTab, string> = {
  devices: COPY.devices.allDevicesTitle,
  session: COPY.nav.session,
  settings: '设置',
};

export const AppShell: React.FC<AppShellProps> = ({
  user, activeTab, onSelectTab, signalingStatus, onlineHostCount, hasActiveSession,
  immersiveSession = false, themeMode, onToggleThemeMode, onLogout, children,
}) => {
  const [accountOpen, setAccountOpen] = useState(false);
  const accountRef = useRef<HTMLDivElement>(null);
  const accountButtonRef = useRef<HTMLButtonElement>(null);
  const logoutButtonRef = useRef<HTMLButtonElement>(null);
  const accountPanelId = useId();
  const statusTone = signalingStatus === 'connected' ? 'ok' : signalingStatus === 'disconnected' ? 'danger' : 'warn';
  const statusLabel = COPY.signalingStatus[signalingStatus];
  const themeLabel = themeMode === 'dark' ? COPY.nav.quickThemeToLight : COPY.nav.quickThemeToDark;
  const accountName = user.display_name.trim() || user.email;
  const avatarInitial = Array.from(accountName)[0]?.toUpperCase() || 'T';

  useEffect(() => {
    if (!accountOpen) return;
    logoutButtonRef.current?.focus();
    const handlePointerDown = (event: PointerEvent) => {
      if (event.target instanceof Node && !accountRef.current?.contains(event.target)) setAccountOpen(false);
    };
    const handleEscape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      setAccountOpen(false);
      accountButtonRef.current?.focus();
    };
    document.addEventListener('pointerdown', handlePointerDown);
    document.addEventListener('keydown', handleEscape);
    return () => {
      document.removeEventListener('pointerdown', handlePointerDown);
      document.removeEventListener('keydown', handleEscape);
    };
  }, [accountOpen]);

  const selectTab = (tab: NavTab) => {
    setAccountOpen(false);
    onSelectTab(tab);
  };

  const renderNavigation = (compact: boolean) => navigation.map(({ tab, label, shortLabel, Icon }) => (
    <button
      key={tab}
      type="button"
      className={compact ? 'mobile-tab' : 'rail-nav-item'}
      aria-current={activeTab === tab ? 'page' : undefined}
      aria-label={compact ? shortLabel : label}
      title={compact ? undefined : label}
      onClick={() => selectTab(tab)}
    >
      <span className="nav-icon" aria-hidden="true">
        <Icon size={19} />
        {tab === 'devices' && onlineHostCount > 0 && (
          <span className="rail-count">{onlineHostCount > 99 ? '99+' : onlineHostCount}</span>
        )}
        {tab === 'session' && hasActiveSession && (
          <span className="nav-live-dot status-dot" data-tone="ok" data-pulse="true" />
        )}
      </span>
      {compact && <span>{shortLabel}</span>}
    </button>
  ));

  return (
    <div className="app-shell" data-immersive-session={immersiveSession}>
      <header className="app-rail mobile-topbar">
        <div className="sidebar-brand-mark rail-brand" role="img" aria-label={COPY.brand.name}>
          <Monitor size={18} aria-hidden="true" />
        </div>
        <span className="mobile-page-title">{pageTitles[activeTab]}</span>
        <nav className="rail-navigation" aria-label={COPY.nav.mainNavAria}>
          {renderNavigation(false)}
        </nav>

        <div className="rail-utilities">
          <button
            type="button"
            className="rail-icon-btn rail-theme-toggle"
            title={themeLabel}
            aria-label={themeLabel}
            onClick={onToggleThemeMode}
            data-testid="sidebar-theme-toggle"
          >
            {themeMode === 'dark' ? <Sun size={18} aria-hidden="true" /> : <Moon size={18} aria-hidden="true" />}
          </button>
          <span className="rail-signaling" role="status" aria-label={statusLabel} title={statusLabel}>
            <span className="status-dot" data-tone={statusTone} aria-hidden="true" />
          </span>
          <div className="rail-account" ref={accountRef}>
            <button
              type="button"
              ref={accountButtonRef}
              className="rail-icon-btn"
              title={accountName}
              aria-label={accountName}
              aria-expanded={accountOpen}
              aria-controls={accountOpen ? accountPanelId : undefined}
              onClick={() => setAccountOpen((open) => !open)}
              data-testid="sidebar-account-btn"
            >
              <span className="rail-avatar" aria-hidden="true">{avatarInitial}</span>
            </button>
            {accountOpen && (
              <div className="rail-account-popover" id={accountPanelId}>
                <strong>{accountName}</strong>
                <span className="rail-account-email">{user.email}</span>
                <span className="pill" data-tone={statusTone}>
                  <span className="status-dot" data-tone={statusTone} aria-hidden="true" />
                  {statusLabel}
                </span>
                <button
                  type="button"
                  ref={logoutButtonRef}
                  className="btn btn-sm btn-ghost rail-logout"
                  onClick={onLogout}
                  data-testid="sidebar-logout-btn"
                >
                  <LogOut size={15} aria-hidden="true" />
                  {COPY.auth.logout}
                </button>
              </div>
            )}
          </div>
        </div>
      </header>

      <main className={`main-canvas-frame page-scroll${activeTab === 'session' ? ' remote-full-bleed' : ''}`}>
        {children}
      </main>

      <nav className="mobile-tab-bar" aria-label={COPY.nav.mainNavAria}>
        {renderNavigation(true)}
      </nav>
    </div>
  );
};
