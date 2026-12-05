import React from 'react';
import { BookOpen, Activity, Layers, ShieldCheck, RefreshCw } from 'lucide-react';

export type AppTab = 'library' | 'monitoring' | 'diagnostic' | 'sources' | 'sync';

interface MobileNavBarProps {
  activeTab: AppTab;
  setActiveTab: (tab: AppTab) => void;
}

const NAV_ITEMS: Array<{
  id: AppTab;
  label: string;
  icon: React.ComponentType<{ className?: string }>;
}> = [
  { id: 'library', label: 'Biblioteca', icon: BookOpen },
  { id: 'monitoring', label: 'Monitor', icon: Activity },
  { id: 'sources', label: 'Fontes', icon: Layers },
  { id: 'sync', label: 'Sync', icon: RefreshCw },
  { id: 'diagnostic', label: 'Diag.', icon: ShieldCheck },
];

export const MobileNavBar: React.FC<MobileNavBarProps> = ({ activeTab, setActiveTab }) => {
  return (
    <nav
      aria-label="Navegação principal"
      className="md:hidden relative shrink-0 z-40 w-full bg-neutral-950/95 backdrop-blur-md border-t border-neutral-800/90 pb-safe px-safe touch-manipulation select-none"
    >
      <div className="grid grid-cols-5 h-16 max-w-lg mx-auto px-1">
        {NAV_ITEMS.map(({ id, label, icon: Icon }) => {
          const isActive = activeTab === id;
          return (
            <button
              key={id}
              type="button"
              onClick={() => setActiveTab(id)}
              aria-current={isActive ? 'page' : undefined}
              className={`relative flex flex-col items-center justify-center gap-1 min-h-[44px] transition-colors active:bg-neutral-900/70 ${
                isActive ? 'text-amber-400' : 'text-neutral-400 hover:text-neutral-200'
              }`}
            >
              {isActive && (
                <span
                  aria-hidden="true"
                  className="absolute top-0 inset-x-5 h-0.5 rounded-b-full bg-amber-400"
                />
              )}
              <Icon className="w-5 h-5" />
              <span className="text-[11px] font-medium leading-none tracking-tight">{label}</span>
            </button>
          );
        })}
      </div>
    </nav>
  );
};
