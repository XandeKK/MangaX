import React from 'react';
import { Bell, Plus, HelpCircle } from 'lucide-react';
import { NotificationItem } from '../types';
import { AppTab } from './MobileNavBar';

interface HeaderProps {
  activeTab: AppTab;
  setActiveTab: (tab: AppTab) => void;
  onOpenAddModal: () => void;
  onOpenShortcuts: () => void;
  notifications: NotificationItem[];
  onToggleNotifications: () => void;
  isNotificationsOpen: boolean;
}

export const Header: React.FC<HeaderProps> = ({
  activeTab,
  setActiveTab,
  onOpenAddModal,
  onOpenShortcuts,
  notifications,
  onToggleNotifications,
  isNotificationsOpen
}) => {
  const unreadCount = notifications.filter(n => !n.is_read).length;

  return (
    <header className="relative shrink-0 z-40 w-full bg-neutral-950/95 backdrop-blur-md border-b border-neutral-800 pt-safe px-safe touch-manipulation select-none">
      <div className="max-w-7xl mx-auto px-4 sm:px-6 lg:px-8">
        {/* Strict Top Bar Contract: Zone 1 (Wordmark) — Zone 2 (5 Nav Links on Desktop) — Zone 3 (Primary Action) */}
        <div className="flex items-center justify-between gap-2 sm:gap-4 md:gap-6 h-14 md:h-16 min-w-0">

          {/* Zone 1: Single text element wordmark */}
          <button
            type="button"
            onClick={() => setActiveTab('library')}
            className="flex items-center gap-2.5 text-left text-base sm:text-lg font-bold tracking-tight text-white hover:text-amber-400 transition-colors whitespace-nowrap shrink-0 min-h-[44px]"
          >
            <div className="w-8 h-8 rounded-lg bg-amber-500/10 border border-amber-500/30 flex items-center justify-center text-amber-400 font-mono text-sm font-black">
              X
            </div>
            <span>MangaX</span>
          </button>

          {/* Zone 2: 5 concise single-line text navigation links (Desktop) */}
          <nav className="hidden md:flex items-center gap-6 text-sm font-medium text-neutral-400">
            <button
              type="button"
              onClick={() => setActiveTab('library')}
              className={`transition-colors whitespace-nowrap shrink-0 hover:text-white ${
                activeTab === 'library' ? 'text-amber-400 border-b-2 border-amber-400 py-4 -mb-[2px]' : ''
              }`}
            >
              Biblioteca
            </button>
            <button
              type="button"
              onClick={() => setActiveTab('monitoring')}
              className={`transition-colors whitespace-nowrap shrink-0 hover:text-white ${
                activeTab === 'monitoring' ? 'text-amber-400 border-b-2 border-amber-400 py-4 -mb-[2px]' : ''
              }`}
            >
              Monitoramento
            </button>
            <button
              type="button"
              onClick={() => setActiveTab('sources')}
              className={`transition-colors whitespace-nowrap shrink-0 hover:text-white ${activeTab === 'sources' ? 'text-amber-400 border-b-2 border-amber-400 py-4 -mb-[2px]' : ''}`}
            >
              Fontes
            </button>
            <button
              type="button"
              onClick={() => setActiveTab('sync')}
              className={`transition-colors whitespace-nowrap shrink-0 hover:text-white ${
                activeTab === 'sync' ? 'text-amber-400 border-b-2 border-amber-400 py-4 -mb-[2px]' : ''
              }`}
            >
              Sincronização
            </button>
            <button
              type="button"
              onClick={() => setActiveTab('diagnostic')}
              className={`transition-colors whitespace-nowrap shrink-0 hover:text-white ${
                activeTab === 'diagnostic' ? 'text-amber-400 border-b-2 border-amber-400 py-4 -mb-[2px]' : ''
              }`}
            >
              Diagnóstico
            </button>
          </nav>

          {/* Zone 3: Primary Action + Utilities */}
          <div className="flex items-center gap-1.5 sm:gap-2.5 shrink-0">
            <button
              type="button"
              onClick={onOpenShortcuts}
              title="Gestos e Atalhos (?)"
              aria-label="Gestos e Atalhos"
              className="min-w-[44px] min-h-[44px] md:min-w-0 md:min-h-0 md:p-2 flex items-center justify-center rounded-lg text-neutral-400 hover:text-white hover:bg-neutral-900 transition-colors"
            >
              <HelpCircle className="w-5 h-5" />
            </button>

            <button
              type="button"
              onClick={onToggleNotifications}
              title="Central de Notificações"
              aria-label="Central de Notificações"
              className={`relative min-w-[44px] min-h-[44px] md:min-w-0 md:min-h-0 md:p-2 flex items-center justify-center rounded-lg text-neutral-400 hover:text-white hover:bg-neutral-900 transition-colors ${
                isNotificationsOpen ? 'bg-neutral-900 text-white' : ''
              }`}
            >
              <Bell className="w-5 h-5" />
              {unreadCount > 0 && (
                <span className="absolute top-1.5 right-1.5 md:top-1 md:right-1 min-w-[18px] h-[18px] flex items-center justify-center px-1 text-[10px] font-bold font-mono text-neutral-950 bg-amber-400 rounded-full">
                  {unreadCount > 9 ? '9+' : unreadCount}
                </span>
              )}
            </button>

            <button
              type="button"
              onClick={onOpenAddModal}
              className="flex items-center justify-center gap-1.5 sm:gap-2 px-3 sm:px-3.5 min-h-[40px] md:min-h-0 md:py-2 text-xs font-semibold text-neutral-950 bg-amber-400 hover:bg-amber-300 active:bg-amber-500 rounded-lg shadow-sm transition-colors whitespace-nowrap shrink-0"
            >
              <Plus className="w-4 h-4 stroke-[2.5]" />
              <span className="sm:hidden">Adicionar</span>
              <span className="hidden sm:inline">Adicionar Obra</span>
            </button>
          </div>

        </div>
      </div>
    </header>
  );
};

