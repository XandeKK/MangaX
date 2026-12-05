import React, { useState, useEffect, useCallback, useRef } from 'react';
import {
  Search, Plus, BookOpen, Grid, List
} from 'lucide-react';
import { Header } from './components/Header';
import { MobileNavBar, AppTab } from './components/MobileNavBar';
import { MangaCard } from './components/MangaCard';
import { MangaDetailModal } from './components/MangaDetailModal';
import { AddMangaModal } from './components/AddMangaModal';
import { Reader } from './components/Reader';
import { MonitoringView } from './components/MonitoringView';
import { DiagnosticView } from './components/DiagnosticView';
import { ShortcutsModal } from './components/ShortcutsModal';
import { NotificationsDrawer } from './components/NotificationsDrawer';
import { SourceManagementView } from './components/SourceManagementView';
import { SyncView } from './components/SyncView';
import { listen } from '@tauri-apps/api/event';
import { api, isNativeApp, proxiedImageUrl } from './services/api';
import { useAppResume, useAndroidBackNavigation } from './hooks/usePlatform';
import { Manga, NotificationItem } from './types';

export default function App() {
  const [activeTab, setActiveTab] = useState<AppTab>('library');
  const mainScrollRef = useRef<HTMLElement | null>(null);
  const tabHistoryRef = useRef<AppTab[]>([]);
  const [mangas, setMangas] = useState<Manga[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  // Search and Filters
  const [search, setSearch] = useState('');
  const [typeFilter, setTypeFilter] = useState('all');
  const [statusFilter, setStatusFilter] = useState('all');
  const [sortBy, setSortBy] = useState('updated');
  const [viewLayout, setViewLayout] = useState<'grid' | 'list'>('grid');

  // Modals and Active Reader
  const [selectedMangaId, setSelectedMangaId] = useState<string | null>(null);
  const [returnToMangaId, setReturnToMangaId] = useState<string | null>(null);
  const [activeReadingChapterId, setActiveReadingChapterId] = useState<string | null>(null);
  const [isAddModalOpen, setIsAddModalOpen] = useState(false);
  const [isShortcutsOpen, setIsShortcutsOpen] = useState(false);
  const [isNotificationsOpen, setIsNotificationsOpen] = useState(false);
  const [notifications, setNotifications] = useState<NotificationItem[]>([]);

  // Load mangas from backend
  const loadMangas = useCallback(async () => {
    try {
      setLoading(true);
      setError(null);
      const data = await api.getMangas({
        type: typeFilter,
        status: statusFilter,
        search,
        sort: sortBy
      });
      setMangas(data);
    } catch (err: any) {
      setError(err.message || 'Falha ao carregar biblioteca.');
    } finally {
      setLoading(false);
    }
  }, [typeFilter, statusFilter, search, sortBy]);

  // Load notifications
  const loadNotifications = useCallback(async () => {
    try {
      const items = await api.getNotifications();
      setNotifications(items);
    } catch (e) {
      console.error(e);
    }
  }, []);

  useEffect(() => {
    loadMangas();
  }, [loadMangas]);

  useEffect(() => {
    loadNotifications();
    const interval = setInterval(() => {
      if (document.visibilityState === 'visible') {
        void loadNotifications();
      }
    }, 15000);
    const unlisteners: Array<() => void> = [];
    if (isNativeApp()) {
      listen('notifications-updated', () => {
        void loadNotifications();
        void loadMangas();
      })
        .then((fn) => unlisteners.push(fn))
        .catch(() => {});

      listen('sync-completed', () => {
        void loadNotifications();
        void loadMangas();
      })
        .then((fn) => unlisteners.push(fn))
        .catch(() => {});
    }
    return () => {
      clearInterval(interval);
      unlisteners.forEach((fn) => fn());
    };
  }, [loadNotifications, loadMangas]);

  // Refresh data when returning to the app on Android / iOS
  useAppResume(
    useCallback(() => {
      void loadNotifications();
      if (!activeReadingChapterId) {
        void loadMangas();
      }
    }, [loadNotifications, loadMangas, activeReadingChapterId])
  );

  const handleCloseReader = useCallback(() => {
    setActiveReadingChapterId(null);
    if (returnToMangaId) {
      setSelectedMangaId(returnToMangaId);
      setReturnToMangaId(null);
    }
    void loadMangas();
  }, [returnToMangaId, loadMangas]);

  const handleSelectTab = useCallback((nextTab: AppTab) => {
    if (nextTab === 'library') {
      tabHistoryRef.current = [];
    } else {
      tabHistoryRef.current = [];
    }
    setActiveTab(nextTab);
  }, []);

  const handleOpenSourcesFromDiagnostic = useCallback(() => {
    tabHistoryRef.current = [...tabHistoryRef.current.filter((t) => t !== 'diagnostic'), 'diagnostic'];
    setActiveTab('sources');
  }, []);

  const isAtInitialScreen =
    activeTab === 'library' &&
    !activeReadingChapterId &&
    !isShortcutsOpen &&
    !isNotificationsOpen &&
    !isAddModalOpen &&
    !selectedMangaId;

  const handleNavigateBack = useCallback((): boolean => {
    if (activeReadingChapterId) {
      handleCloseReader();
      return true;
    }
    if (isShortcutsOpen) {
      setIsShortcutsOpen(false);
      return true;
    }
    if (isNotificationsOpen) {
      setIsNotificationsOpen(false);
      return true;
    }
    if (isAddModalOpen) {
      setIsAddModalOpen(false);
      return true;
    }
    if (selectedMangaId) {
      setSelectedMangaId(null);
      setReturnToMangaId(null);
      return true;
    }
    if (activeTab !== 'library') {
      const previousTab = tabHistoryRef.current.pop();
      setActiveTab(previousTab && previousTab !== activeTab ? previousTab : 'library');
      return true;
    }
    return false;
  }, [
    activeReadingChapterId,
    handleCloseReader,
    isShortcutsOpen,
    isNotificationsOpen,
    isAddModalOpen,
    selectedMangaId,
    activeTab,
  ]);

  // Centralized Android hardware/system Back handler with double-back-to-exit
  const { showExitToast } = useAndroidBackNavigation({
    isAtInitialScreen,
    onNavigateBack: handleNavigateBack,
    exitWindowMs: 2200,
  });

  // Reset bounded main scroll container cleanly when switching top-level sections
  useEffect(() => {
    mainScrollRef.current?.scrollTo({ top: 0, left: 0, behavior: 'auto' });
  }, [activeTab]);

  // Global key listener for shortcuts modal (?)
  useEffect(() => {
    const handleGlobalKey = (e: KeyboardEvent) => {
      if (activeReadingChapterId) return; // Reader handles its own keys
      const activeTag = document.activeElement?.tagName.toLowerCase();
      if (activeTag === 'input' || activeTag === 'textarea' || activeTag === 'select') return;

      if (e.key === '?') {
        e.preventDefault();
        setIsShortcutsOpen(prev => !prev);
      }
    };
    window.addEventListener('keydown', handleGlobalKey);
    return () => window.removeEventListener('keydown', handleGlobalKey);
  }, [activeReadingChapterId]);

  // Quick read: opens last read chapter or first unread chapter
  const handleQuickRead = async (manga: Manga) => {
    try {
      const details = await api.getManga(manga.id);
      if (details.chapters.length === 0) {
        setSelectedMangaId(manga.id);
        return;
      }

      let targetChapterId = manga.last_read_chapter_id;
      if (!targetChapterId) {
        // Find first chapter (oldest by chapter number)
        const sorted = details.chapters.slice().sort((a, b) => {
          if (a.chapter_number === null) return b.chapter_number === null ? a.url.localeCompare(b.url) : 1;
          if (b.chapter_number === null) return -1;
          return a.chapter_number - b.chapter_number || a.url.localeCompare(b.url);
        });
        targetChapterId = sorted[0]?.id;
      }

      if (targetChapterId) {
        setReturnToMangaId(null);
        setActiveReadingChapterId(targetChapterId);
      } else {
        setSelectedMangaId(manga.id);
      }
    } catch (err) {
      console.error(err);
      setSelectedMangaId(manga.id);
    }
  };

  const handleQuickRefresh = async (manga: Manga) => {
    try {
      await api.refreshManga(manga.id);
      await loadMangas();
      await loadNotifications();
    } catch (err) {
      console.error(err);
    }
  };

  const handleReadNotification = async (id: string) => {
    await api.markNotificationRead(id);
    setNotifications(prev => prev.map(n => n.id === id ? { ...n, is_read: 1 } : n));
  };

  const handleClearNotifications = async () => {
    await api.clearNotifications();
    setNotifications([]);
  };

  return (
    <div className="h-full w-full bg-neutral-950 text-neutral-100 flex flex-col font-sans overflow-hidden">

      {/* Top Bar Contract Navigation (bounds top edge of scrollable content) */}
      <Header
        activeTab={activeTab}
        setActiveTab={handleSelectTab}
        onOpenAddModal={() => setIsAddModalOpen(true)}
        onOpenShortcuts={() => setIsShortcutsOpen(true)}
        notifications={notifications}
        onToggleNotifications={() => setIsNotificationsOpen(prev => !prev)}
        isNotificationsOpen={isNotificationsOpen}
      />

      {/* Bounded Scrollable Main Content Area (strictly between Header and MobileNavBar) */}
      <main
        ref={mainScrollRef}
        tabIndex={-1}
        className="flex-1 min-h-0 w-full overflow-y-auto overflow-x-clip touch-scroll-y focus:outline-none"
      >
        <div className="max-w-7xl w-full min-w-0 mx-auto px-safe-page sm:px-6 lg:px-8 pt-4 pb-6 sm:py-6 md:pb-8">

        {/* View 1: Biblioteca de Obras */}
        {activeTab === 'library' && (
          <div className="space-y-4 sm:space-y-6">

            {/* Control Bar: Search & Interactive Filter Segmented Controls */}
            <div className="flex flex-col lg:flex-row lg:items-center justify-between gap-3 sm:gap-4 p-3 sm:p-4 rounded-2xl bg-neutral-900/60 border border-neutral-800">

              {/* Search input */}
              <div className="relative flex-1 lg:max-w-md">
                <Search className="absolute left-3 top-1/2 -translate-y-1/2 w-4 h-4 text-neutral-400 pointer-events-none" />
                <input
                  type="text"
                  placeholder="Pesquisar título, autor ou gênero..."
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  className="w-full bg-neutral-950 border border-neutral-800 rounded-xl pl-9 pr-4 py-2.5 sm:py-2 text-base sm:text-xs text-white placeholder-neutral-500 focus:outline-none focus:border-amber-400 transition-colors"
                />
              </div>

              {/* Segmented Controls for Types and Unread Filter */}
              <div className="flex items-center gap-1.5 overflow-x-auto overflow-y-hidden no-scrollbar touch-scroll-x -mx-1 px-1">
                {[
                  { id: 'all', label: 'Todos' },
                  { id: 'unread', label: 'Não Lidos' },
                  { id: 'manga', label: 'Mangás' },
                  { id: 'manhwa', label: 'Manhwas' },
                  { id: 'manhua', label: 'Manhuas' },
                  { id: 'webtoon', label: 'Webtoons' },
                ].map((t) => (
                  <button
                    key={t.id}
                    type="button"
                    onClick={() => setTypeFilter(t.id)}
                    className={`px-3 min-h-[38px] sm:min-h-0 sm:py-1.5 text-xs font-medium rounded-lg transition-colors whitespace-nowrap shrink-0 ${
                      typeFilter === t.id
                        ? 'bg-amber-400 text-neutral-950 font-semibold shadow-sm'
                        : 'text-neutral-400 hover:text-white bg-neutral-950/40 hover:bg-neutral-800'
                    }`}
                  >
                    {t.label}
                  </button>
                ))}
              </div>

              {/* Sort selector & Layout toggle */}
              <div className="flex items-center justify-between sm:justify-start gap-2.5 shrink-0">
                <select
                  value={sortBy}
                  onChange={(e) => setSortBy(e.target.value)}
                  className="flex-1 sm:flex-none bg-neutral-950 border border-neutral-800 rounded-lg px-3 min-h-[40px] sm:min-h-0 sm:py-1.5 text-base sm:text-xs text-white focus:outline-none focus:border-amber-400"
                >
                  <option value="updated">Mais Recentes</option>
                  <option value="unread">Mais Não Lidos</option>
                  <option value="title">Título (A-Z)</option>
                  <option value="latest_chapter">Maior Capítulo</option>
                </select>

                <div className="flex items-center p-0.5 bg-neutral-950 border border-neutral-800 rounded-lg shrink-0">
                  <button
                    type="button"
                    onClick={() => setViewLayout('grid')}
                    className={`min-w-[38px] min-h-[36px] sm:min-w-0 sm:min-h-0 sm:p-1.5 flex items-center justify-center rounded-md transition-colors ${
                      viewLayout === 'grid' ? 'bg-neutral-800 text-white' : 'text-neutral-500 hover:text-white'
                    }`}
                    title="Exibição em Grade"
                    aria-label="Exibição em Grade"
                  >
                    <Grid className="w-4 h-4 sm:w-3.5 sm:h-3.5" />
                  </button>
                  <button
                    type="button"
                    onClick={() => setViewLayout('list')}
                    className={`min-w-[38px] min-h-[36px] sm:min-w-0 sm:min-h-0 sm:p-1.5 flex items-center justify-center rounded-md transition-colors ${
                      viewLayout === 'list' ? 'bg-neutral-800 text-white' : 'text-neutral-500 hover:text-white'
                    }`}
                    title="Exibição em Lista"
                    aria-label="Exibição em Lista"
                  >
                    <List className="w-4 h-4 sm:w-3.5 sm:h-3.5" />
                  </button>
                </div>
              </div>

            </div>

            {/* Error banner */}
            {error && (
              <div className="p-4 rounded-xl bg-rose-500/10 border border-rose-500/20 text-xs text-rose-300 flex items-center justify-between gap-3">
                <span>{error}</span>
                <button type="button" onClick={loadMangas} className="text-amber-400 hover:underline shrink-0 min-h-[36px]">
                  Tentar novamente
                </button>
              </div>
            )}

            {/* Manga Library Cards Grid */}
            {viewLayout === 'grid' ? (
              <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 gap-3 sm:gap-4">
                {mangas.map((m) => (
                  <MangaCard
                    key={m.id}
                    manga={m}
                    onSelect={(selected) => setSelectedMangaId(selected.id)}
                    onQuickRead={handleQuickRead}
                    onRefresh={handleQuickRefresh}
                  />
                ))}
              </div>
            ) : (
              /* List view */
              <div className="space-y-2">
                {mangas.map((m) => (
                  <div
                    key={m.id}
                    onClick={() => setSelectedMangaId(m.id)}
                    className="flex items-center justify-between p-2.5 sm:p-3 min-h-[72px] rounded-xl bg-neutral-900/60 border border-neutral-800 hover:border-neutral-700 hover:bg-neutral-800/40 active:bg-neutral-800/60 cursor-pointer transition-all gap-3 sm:gap-4 select-none touch-pan-y"
                  >
                    <div className="flex items-center gap-3 min-w-0">
                      <div className="w-12 h-16 rounded-lg bg-neutral-950 overflow-hidden shrink-0 border border-neutral-800">
                        <img src={proxiedImageUrl(m.cover_url)} alt={m.title} loading="lazy" decoding="async" className="w-full h-full object-cover object-top" />
                      </div>
                      <div className="min-w-0">
                        <h3 className="text-sm font-semibold text-white truncate">{m.title}</h3>
                        <div className="flex items-center flex-wrap gap-x-1.5 text-xs text-neutral-400 mt-0.5">
                          <span className="capitalize">{m.type}</span>
                          <span aria-hidden="true">·</span>
                          <span className="font-mono tabular-nums">Cap. {m.last_known_chapter_number || 0}</span>
                          {m.author && (
                            <>
                              <span aria-hidden="true" className="hidden sm:inline">·</span>
                              <span className="hidden sm:inline truncate max-w-[200px]">{m.author}</span>
                            </>
                          )}
                        </div>
                        {m.unread_count > 0 && (
                          <span className="sm:hidden inline-block mt-1 px-1.5 py-0.5 text-[10px] font-mono font-semibold bg-amber-400 text-neutral-950 rounded">
                            {m.unread_count} novos
                          </span>
                        )}
                      </div>
                    </div>

                    <div className="flex items-center gap-2 sm:gap-3 shrink-0">
                      {m.unread_count > 0 && (
                        <span className="hidden sm:inline-block px-2 py-0.5 text-xs font-mono font-semibold bg-amber-400 text-neutral-950 rounded">
                          {m.unread_count} novos
                        </span>
                      )}
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          handleQuickRead(m);
                        }}
                        className="px-3 min-h-[40px] sm:min-h-0 sm:py-1.5 text-xs font-semibold text-neutral-950 bg-amber-400 hover:bg-amber-300 active:bg-amber-500 rounded-lg transition-colors flex items-center gap-1.5"
                      >
                        <BookOpen className="w-3.5 h-3.5" />
                        <span>Ler</span>
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}

            {/* Empty state */}
            {mangas.length === 0 && !loading && (
              <div className="py-16 sm:py-20 text-center flex flex-col items-center justify-center px-4">
                <BookOpen className="w-12 h-12 text-neutral-600 mb-3" />
                <h3 className="text-base font-bold text-white">Nenhuma obra encontrada</h3>
                <p className="text-xs text-neutral-400 mt-1 max-w-sm">
                  {search
                    ? 'Nenhum resultado corresponde à sua pesquisa. Tente outros termos.'
                    : 'Cadastre sua primeira obra inserindo uma URL ou buscando no catálogo MangaDex.'}
                </p>
                <button
                  type="button"
                  onClick={() => setIsAddModalOpen(true)}
                  className="mt-5 flex items-center gap-2 px-4 min-h-[44px] sm:min-h-0 sm:py-2 text-xs font-semibold text-neutral-950 bg-amber-400 hover:bg-amber-300 rounded-lg shadow-sm transition-colors"
                >
                  <Plus className="w-4 h-4 stroke-[2.5]" />
                  <span>Adicionar Primeira Obra</span>
                </button>
              </div>
            )}

          </div>
        )}

        {/* View 2: Monitoramento & Logs */}
        {activeTab === 'monitoring' && <MonitoringView />}

        {/* View 3: Fontes, Sincronização & Diagnóstico */}
        {activeTab === 'diagnostic' && <DiagnosticView onOpenSources={handleOpenSourcesFromDiagnostic} />}
        {activeTab === 'sources' && <SourceManagementView />}
        {activeTab === 'sync' && (
          <SyncView
            onSyncCompleted={() => {
              void loadMangas();
              void loadNotifications();
            }}
          />
        )}
        </div>
      </main>

      {/* Mobile Bottom Tab Bar Navigation (bounds bottom edge of scrollable content) */}
      <MobileNavBar activeTab={activeTab} setActiveTab={handleSelectTab} />

      {/* Native-style Android Double-Back Exit Confirmation Snackbar */}
      {showExitToast && (
        <div
          role="status"
          aria-live="polite"
          className="fixed inset-x-4 bottom-20 md:bottom-6 z-[60] flex justify-center pointer-events-none px-safe"
        >
          <div className="px-4 py-2.5 rounded-full bg-neutral-900/95 border border-neutral-700/80 text-neutral-100 text-xs sm:text-sm font-medium shadow-2xl backdrop-blur-md">
            Press back again to exit the application.
          </div>
        </div>
      )}

      {/* Manga Detail Modal */}
      {selectedMangaId && !activeReadingChapterId && (
        <MangaDetailModal
          mangaId={selectedMangaId}
          isOpen={true}
          onClose={() => {
            setSelectedMangaId(null);
            setReturnToMangaId(null);
          }}
          onStartReading={(chapterId) => {
            setReturnToMangaId(selectedMangaId);
            setSelectedMangaId(null);
            setActiveReadingChapterId(chapterId);
          }}
          onMangaUpdated={loadMangas}
          onMangaDeleted={() => {
            setReturnToMangaId(null);
            void loadMangas();
          }}
        />
      )}

      {/* Add Manga Modal */}
      <AddMangaModal
        isOpen={isAddModalOpen}
        onClose={() => setIsAddModalOpen(false)}
        onSuccess={(newId) => {
          loadMangas();
          setSelectedMangaId(newId);
        }}
      />

      {/* Fullscreen MangaX Reader */}
      {activeReadingChapterId && (
        <Reader
          chapterId={activeReadingChapterId}
          onClose={handleCloseReader}
          onChapterChange={(nextId) => setActiveReadingChapterId(nextId)}
          onChapterFinished={() => loadMangas()}
        />
      )}

      {/* Shortcuts & Touch Gestures Cheat Sheet Modal */}
      <ShortcutsModal
        isOpen={isShortcutsOpen}
        onClose={() => setIsShortcutsOpen(false)}
      />

      {/* Notifications Drawer / Mobile Bottom Sheet */}
      <NotificationsDrawer
        isOpen={isNotificationsOpen}
        onClose={() => setIsNotificationsOpen(false)}
        notifications={notifications}
        onReadNotification={handleReadNotification}
        onClearAll={handleClearNotifications}
        onOpenChapter={(chapterId) => {
          setReturnToMangaId(null);
          setActiveReadingChapterId(chapterId);
        }}
      />

    </div>
  );
}

