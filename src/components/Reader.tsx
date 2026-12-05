import React, { useState, useEffect, useCallback, useRef } from 'react';
import {
  X, ChevronLeft, ChevronRight, BookOpen, Moon, Shield,
  HelpCircle, Settings, Maximize2, Minimize2, Check, ArrowLeft, Loader2, ExternalLink, RefreshCw, RotateCcw
} from 'lucide-react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { api, isDesktopApp, isMobilePlatform, openExternalUrl, proxiedImageUrl } from '../services/api';
import { Chapter, Manga, ReadingMode, NightFilter } from '../types';
import { ShortcutsModal } from './ShortcutsModal';

interface ReaderProps {
  chapterId: string;
  onClose: () => void;
  onChapterChange: (nextChapterId: string) => void;
  onChapterFinished?: () => void;
}

export const Reader: React.FC<ReaderProps> = ({
  chapterId,
  onClose,
  onChapterChange,
  onChapterFinished
}) => {
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [chapter, setChapter] = useState<Chapter | null>(null);
  const [manga, setManga] = useState<Manga | null>(null);
  const [pages, setPages] = useState<{ index: number; url: string }[]>([]);
  const [nextChapter, setNextChapter] = useState<{ id: string; chapter_number: number | null; chapter_number_text: string } | null>(null);
  const [prevChapter, setPrevChapter] = useState<{ id: string; chapter_number: number | null; chapter_number_text: string } | null>(null);

  // Active Reader state
  const [currentPage, setCurrentPage] = useState<number>(1);
  const [readingMode, setReadingMode] = useState<ReadingMode>('single');
  const [nightFilter, setNightFilter] = useState<NightFilter>('none');
  const [scrollSnap, setScrollSnap] = useState(false);
  const [fitMode, setFitMode] = useState<'fit_width' | 'fit_height' | 'original'>('fit_height');
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [showToolbar, setShowToolbar] = useState(true);
  const [showSettings, setShowSettings] = useState(false);
  const [showShortcutsModal, setShowShortcutsModal] = useState(false);
  const [isMarkedAsRead, setIsMarkedAsRead] = useState(false);

  // Touch zoom & pan state
  const [zoom, setZoom] = useState<number>(1);
  const [pan, setPan] = useState<{ x: number; y: number }>({ x: 0, y: 0 });

  // Refs for scroll & touch gesture coordination
  const scrollContainerRef = useRef<HTMLDivElement>(null);
  const webtoonPageRefs = useRef<Map<number, HTMLDivElement>>(new Map());
  const progressDebounceRef = useRef<number | null>(null);

  const pinchStartDistRef = useRef<number | null>(null);
  const pinchStartZoomRef = useRef<number>(1);
  const didPinchRef = useRef<boolean>(false);

  const touchStartRef = useRef<{ x: number; y: number; time: number } | null>(null);
  const panStartRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
  const isPanningRef = useRef<boolean>(false);

  const lastTapRef = useRef<{ time: number; x: number; y: number } | null>(null);
  const singleTapTimerRef = useRef<number | null>(null);
  const lastTouchEndAtRef = useRef<number>(0);

  // Per-page resilient image loading & retry state
  const [failedPages, setFailedPages] = useState<Record<number, boolean>>({});
  const [pageRetryCount, setPageRetryCount] = useState<Record<number, number>>({});
  const loadRequestIdRef = useRef<number>(0);

  const isScrollManga = Boolean(manga && ['manhwa', 'manhua', 'webtoon'].includes(manga.type));

  const resetZoom = useCallback(() => {
    setZoom(1);
    setPan({ x: 0, y: 0 });
  }, []);

  const buildPageSrc = useCallback((rawUrl: string, pageIndex: number) => {
    const base = proxiedImageUrl(rawUrl);
    const attempt = pageRetryCount[pageIndex] || 0;
    if (attempt === 0) return base;
    const sep = base.includes('?') ? '&' : '?';
    return `${base}${sep}_retry=${attempt}`;
  }, [pageRetryCount]);

  const handlePageImageError = useCallback((pageIndex: number) => {
    setFailedPages((prev) => (prev[pageIndex] ? prev : { ...prev, [pageIndex]: true }));
  }, []);

  const handleRetryPageImage = useCallback((pageIndex: number) => {
    setFailedPages((prev) => {
      if (!prev[pageIndex]) return prev;
      const next = { ...prev };
      delete next[pageIndex];
      return next;
    });
    setPageRetryCount((prev) => ({ ...prev, [pageIndex]: (prev[pageIndex] || 0) + 1 }));
  }, []);

  // Load chapter data & pages with stale-request cancellation guard
  const loadChapter = useCallback(async (cId: string) => {
    const reqId = ++loadRequestIdRef.current;
    try {
      setLoading(true);
      setError(null);
      setFailedPages({});
      setPageRetryCount({});
      setPages([]);
      resetZoom();

      const res = await api.getChapterPages(cId);
      if (loadRequestIdRef.current !== reqId) return;

      setChapter(res.chapter);
      setManga(res.manga);
      setPages(res.pages);
      setNextChapter(res.nextChapter);
      setPrevChapter(res.prevChapter);

      // Default mode: manhwa, manhua and webtoon default to webtoon (scroll); manga defaults to single
      const isScroll = ['manhwa', 'manhua', 'webtoon'].includes(res.manga.type);
      setReadingMode(isScroll ? 'webtoon' : (res.preferences?.reading_mode || 'single'));
      setNightFilter((res.preferences?.night_filter as any) === 'invert' ? 'night' : (res.preferences?.night_filter || 'none'));
      setScrollSnap(Boolean(res.preferences?.scroll_snap));
      setFitMode(res.preferences?.fit_mode || (isMobilePlatform() ? 'fit_width' : 'fit_height'));

      // Restore last page position
      const initialPage = res.chapter.last_page_read && res.chapter.last_page_read <= res.pages.length
        ? res.chapter.last_page_read
        : 1;
      setCurrentPage(initialPage);
      setIsMarkedAsRead(Boolean(res.chapter.is_read));
    } catch (err: any) {
      if (loadRequestIdRef.current !== reqId) return;
      setChapter((prev) => (prev?.id === cId ? prev : null));
      setError(err?.message || 'Falha ao carregar páginas deste capítulo.');
    } finally {
      if (loadRequestIdRef.current === reqId) {
        setLoading(false);
      }
    }
  }, [resetZoom]);

  useEffect(() => {
    void loadChapter(chapterId);
  }, [chapterId, loadChapter]);

  useEffect(() => {
    return () => {
      loadRequestIdRef.current += 1;
      if (singleTapTimerRef.current !== null) window.clearTimeout(singleTapTimerRef.current);
      if (progressDebounceRef.current !== null) window.clearTimeout(progressDebounceRef.current);
    };
  }, []);

  // Preload next 2 pages in paged modes for smooth mobile swipes
  useEffect(() => {
    if (readingMode === 'webtoon' || pages.length === 0) return;
    const indicesToPreload = [currentPage, currentPage + 1];
    indicesToPreload.forEach((idx) => {
      const target = pages[idx];
      if (!target) return;
      const img = new Image();
      img.src = proxiedImageUrl(target.url);
    });
  }, [currentPage, pages, readingMode]);

  // Save progress & preferences on page changes
  const saveProgress = useCallback(async (page: number) => {
    if (!chapter || !manga) return;
    try {
      const isLast = page >= pages.length;
      if (isLast && !isMarkedAsRead) {
        setIsMarkedAsRead(true);
        await api.setChapterRead(chapter.id, true, page);
        if (onChapterFinished) onChapterFinished();
      } else {
        await api.setChapterRead(chapter.id, undefined, page);
      }

      await api.updatePreferences(manga.id, {
        reading_mode: readingMode,
        night_filter: nightFilter,
        scroll_snap: scrollSnap ? 1 : 0,
        fit_mode: fitMode,
        last_page: page
      });
    } catch (e) {
      console.error('Error saving reading progress:', e);
    }
  }, [chapter, manga, pages.length, isMarkedAsRead, readingMode, nightFilter, scrollSnap, fitMode, onChapterFinished]);

  const scheduleProgressSave = useCallback((page: number) => {
    if (progressDebounceRef.current !== null) {
      window.clearTimeout(progressDebounceRef.current);
    }
    progressDebounceRef.current = window.setTimeout(() => {
      void saveProgress(page);
    }, 900);
  }, [saveProgress]);

  // Track current visible page in webtoon mode without disrupting zero-gap layout
  useEffect(() => {
    if (readingMode !== 'webtoon' || pages.length === 0 || !scrollContainerRef.current) return;
    const root = scrollContainerRef.current;

    const observer = new IntersectionObserver(
      (entries) => {
        let bestPage = -1;
        let bestRatio = 0;
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          const idx = Number(entry.target.getAttribute('data-page-index'));
          if (idx > 0 && entry.intersectionRatio >= bestRatio) {
            bestRatio = entry.intersectionRatio;
            bestPage = idx;
          }
        }
        if (bestPage > 0) {
          setCurrentPage((prev) => {
            if (prev !== bestPage) {
              scheduleProgressSave(bestPage);
              return bestPage;
            }
            return prev;
          });
        }
      },
      { root, threshold: [0.2, 0.5, 0.8] }
    );

    webtoonPageRefs.current.forEach((node) => observer.observe(node));
    return () => observer.disconnect();
  }, [readingMode, pages, scheduleProgressSave]);

  // Page Navigation functions
  const advancePage = useCallback(() => {
    if (pages.length === 0) return;
    resetZoom();
    const step = (readingMode === 'double' || readingMode === 'book') ? 2 : 1;
    setCurrentPage(prev => {
      const next = Math.min(prev + step, pages.length);
      saveProgress(next);
      return next;
    });
  }, [pages.length, readingMode, saveProgress, resetZoom]);

  const previousPage = useCallback(() => {
    resetZoom();
    const step = (readingMode === 'double' || readingMode === 'book') ? 2 : 1;
    setCurrentPage(prev => {
      const next = Math.max(prev - step, 1);
      saveProgress(next);
      return next;
    });
  }, [readingMode, saveProgress, resetZoom]);

  const jumpToPage = useCallback((targetPage: number) => {
    const clamped = Math.max(1, Math.min(targetPage, pages.length || 1));
    setCurrentPage(clamped);
    saveProgress(clamped);
    if (readingMode === 'webtoon') {
      const el = webtoonPageRefs.current.get(clamped);
      if (el) {
        el.scrollIntoView({ behavior: 'smooth', block: 'start' });
      }
    } else {
      resetZoom();
    }
  }, [pages.length, readingMode, saveProgress, resetZoom]);

  const handleScroll = useCallback((event: React.UIEvent<HTMLDivElement>) => {
    const element = event.currentTarget;
    const reachedEnd = element.scrollTop + element.clientHeight >= element.scrollHeight - 32;
    if (reachedEnd && pages.length > 0 && !isMarkedAsRead) {
      saveProgress(pages.length);
    }
  }, [pages.length, isMarkedAsRead, saveProgress]);

  const persistPreferenceChange = useCallback((patch: Partial<{ reading_mode: ReadingMode; night_filter: NightFilter; scroll_snap: number; fit_mode: 'fit_width' | 'fit_height' | 'original' }>) => {
    if (!manga) return;
    void api.updatePreferences(manga.id, patch).catch(() => {});
  }, [manga]);

  const changeReadingMode = useCallback((mode: ReadingMode) => {
    resetZoom();
    setReadingMode(mode);
    persistPreferenceChange({ reading_mode: mode });
  }, [persistPreferenceChange, resetZoom]);

  const toggleReadingMode = useCallback(() => {
    if (isScrollManga) return;
    setReadingMode(prev => {
      let next: ReadingMode = 'single';
      if (prev === 'single') next = 'double';
      else if (prev === 'double') next = 'book';
      else if (prev === 'book') next = 'webtoon';
      else next = 'single';
      persistPreferenceChange({ reading_mode: next });
      return next;
    });
    resetZoom();
  }, [isScrollManga, persistPreferenceChange, resetZoom]);

  const toggleNightFilter = useCallback(() => {
    setNightFilter(prev => {
      const next: NightFilter = prev === 'none' ? 'night' : prev === 'night' ? 'sepia' : 'none';
      persistPreferenceChange({ night_filter: next });
      return next;
    });
  }, [persistPreferenceChange]);

  const changeNightFilter = useCallback((next: NightFilter) => {
    setNightFilter(next);
    persistPreferenceChange({ night_filter: next });
  }, [persistPreferenceChange]);

  const toggleScrollSnap = useCallback(() => {
    setScrollSnap(prev => {
      const next = !prev;
      persistPreferenceChange({ scroll_snap: next ? 1 : 0 });
      return next;
    });
  }, [persistPreferenceChange]);

  const changeFitMode = useCallback((next: 'fit_width' | 'fit_height' | 'original') => {
    resetZoom();
    setFitMode(next);
    persistPreferenceChange({ fit_mode: next });
  }, [persistPreferenceChange, resetZoom]);

  // Touch Gesture Handlers (Pinch-to-Zoom, Pan when Zoomed, Double-Tap Zoom, Swipe & Tap Zones)
  const getTouchDistance = (t1: React.Touch, t2: React.Touch) => {
    return Math.hypot(t1.clientX - t2.clientX, t1.clientY - t2.clientY);
  };

  const clampPan = (x: number, y: number, scale: number) => {
    if (scale <= 1.02) return { x: 0, y: 0 };
    const maxX = (window.innerWidth * (scale - 1)) / 2;
    const maxY = (window.innerHeight * (scale - 1)) / 2;
    return {
      x: Math.max(-maxX, Math.min(maxX, x)),
      y: Math.max(-maxY, Math.min(maxY, y)),
    };
  };

  const handleCanvasTouchStart = (e: React.TouchEvent) => {
    if (showSettings || showShortcutsModal) return;

    if (e.touches.length === 2) {
      didPinchRef.current = true;
      pinchStartDistRef.current = getTouchDistance(e.touches[0], e.touches[1]);
      pinchStartZoomRef.current = zoom;
      touchStartRef.current = null;
      isPanningRef.current = false;
      return;
    }

    if (e.touches.length === 1) {
      const t = e.touches[0];
      didPinchRef.current = false;
      touchStartRef.current = { x: t.clientX, y: t.clientY, time: Date.now() };
      panStartRef.current = { x: pan.x, y: pan.y };
      isPanningRef.current = readingMode !== 'webtoon' && zoom > 1.02;
    }
  };

  const handleCanvasTouchMove = (e: React.TouchEvent) => {
    if (e.touches.length === 2 && pinchStartDistRef.current !== null) {
      const dist = getTouchDistance(e.touches[0], e.touches[1]);
      const ratio = dist / pinchStartDistRef.current;
      const maxZoom = readingMode === 'webtoon' ? 2.5 : 3;
      const nextZoom = Math.max(1, Math.min(maxZoom, Number((pinchStartZoomRef.current * ratio).toFixed(2))));
      setZoom(nextZoom);
      if (nextZoom <= 1.02) {
        setPan({ x: 0, y: 0 });
      } else {
        setPan((prev) => clampPan(prev.x, prev.y, nextZoom));
      }
      return;
    }

    if (e.touches.length === 1 && isPanningRef.current && touchStartRef.current && readingMode !== 'webtoon' && zoom > 1.02) {
      const t = e.touches[0];
      const dx = t.clientX - touchStartRef.current.x;
      const dy = t.clientY - touchStartRef.current.y;
      setPan(clampPan(panStartRef.current.x + dx, panStartRef.current.y + dy, zoom));
    }
  };

  const handleCanvasTouchEnd = (e: React.TouchEvent) => {
    lastTouchEndAtRef.current = Date.now();

    if (pinchStartDistRef.current !== null && e.touches.length < 2) {
      pinchStartDistRef.current = null;
      if (zoom <= 1.04) resetZoom();
      return;
    }

    isPanningRef.current = false;

    if (didPinchRef.current || !touchStartRef.current || e.changedTouches.length === 0) {
      touchStartRef.current = null;
      return;
    }

    const endTouch = e.changedTouches[0];
    const dx = endTouch.clientX - touchStartRef.current.x;
    const dy = endTouch.clientY - touchStartRef.current.y;
    const elapsed = Date.now() - touchStartRef.current.time;
    const startX = touchStartRef.current.x;
    touchStartRef.current = null;

    // Horizontal swipe in paged modes when not zoomed
    if (readingMode !== 'webtoon' && zoom <= 1.02 && Math.abs(dx) > 48 && Math.abs(dx) > Math.abs(dy) * 1.35) {
      if (dx < 0) {
        advancePage();
      } else {
        previousPage();
      }
      return;
    }

    // Tap detection (short touch with minimal finger travel)
    if (Math.abs(dx) < 12 && Math.abs(dy) < 12 && elapsed < 320) {
      const now = Date.now();
      const prevTap = lastTapRef.current;

      if (
        prevTap &&
        now - prevTap.time < 250 &&
        Math.hypot(endTouch.clientX - prevTap.x, endTouch.clientY - prevTap.y) < 42
      ) {
        // Double-tap -> toggle 1x / 2x zoom
        if (singleTapTimerRef.current !== null) {
          window.clearTimeout(singleTapTimerRef.current);
          singleTapTimerRef.current = null;
        }
        lastTapRef.current = null;
        if (zoom > 1.05) {
          resetZoom();
        } else {
          setZoom(2);
          setPan({ x: 0, y: 0 });
        }
        return;
      }

      lastTapRef.current = { time: now, x: endTouch.clientX, y: endTouch.clientY };

      singleTapTimerRef.current = window.setTimeout(() => {
        singleTapTimerRef.current = null;
        if (readingMode === 'webtoon' || zoom > 1.05) {
          setShowToolbar((prev) => !prev);
          return;
        }
        const width = window.innerWidth || 1;
        const ratioX = startX / width;
        if (ratioX < 0.28) {
          previousPage();
        } else if (ratioX > 0.72) {
          advancePage();
        } else {
          setShowToolbar((prev) => !prev);
        }
      }, 220);
    }
  };

  // Keyboard navigation strictly preserving desktop shortcuts
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const activeTag = document.activeElement?.tagName.toLowerCase();
      if (activeTag === 'input' || activeTag === 'textarea' || activeTag === 'select') {
        return;
      }

      switch (e.key) {
        case ' ':
          e.preventDefault();
          advancePage();
          break;
        case 'ArrowRight':
          e.preventDefault();
          advancePage();
          break;
        case 'ArrowLeft':
          e.preventDefault();
          previousPage();
          break;
        case 'd':
        case 'D':
          e.preventDefault();
          toggleReadingMode();
          break;
        case 'n':
        case 'N':
          e.preventDefault();
          toggleNightFilter();
          break;
        case 's':
        case 'S':
          e.preventDefault();
          toggleScrollSnap();
          break;
        case 'Enter':
          e.preventDefault();
          if (nextChapter) onChapterChange(nextChapter.id);
          break;
        case 'Backspace':
          e.preventDefault();
          if (prevChapter) onChapterChange(prevChapter.id);
          break;
        case '?':
          e.preventDefault();
          setShowShortcutsModal(true);
          break;
        case 'Escape':
          e.preventDefault();
          if (showSettings) setShowSettings(false);
          else onClose();
          break;
      }
    };

    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [advancePage, previousPage, toggleReadingMode, toggleNightFilter, toggleScrollSnap, nextChapter, prevChapter, onChapterChange, onClose, showSettings]);

  // Fullscreen toggle (native desktop Tauri window, DOM fallback, or immersive HUD hide on mobile)
  const toggleFullscreen = async () => {
    if (isMobilePlatform()) {
      setShowToolbar(false);
      return;
    }
    const next = !isFullscreen;
    if (isDesktopApp()) {
      try {
        await getCurrentWindow().setFullscreen(next);
        setIsFullscreen(next);
        return;
      } catch {
        // Fallback to WebView DOM fullscreen
      }
    }
    if (!document.fullscreenElement) {
      document.documentElement.requestFullscreen().catch(() => {});
      setIsFullscreen(true);
    } else {
      document.exitFullscreen().catch(() => {});
      setIsFullscreen(false);
    }
  };

  // Filter CSS class
  const getFilterClass = () => {
    if (nightFilter === 'night') return 'reader-filter-night';
    if (nightFilter === 'sepia') return 'reader-filter-sepia';
    return '';
  };

  const singlePageClassName = () => {
    if (fitMode === 'fit_width') return 'w-full max-w-4xl h-auto object-contain shadow-2xl pointer-events-none';
    if (fitMode === 'original') return 'max-w-none h-auto shadow-2xl pointer-events-none';
    return 'max-h-[96dvh] max-w-[98vw] sm:max-h-[92vh] sm:max-w-[94vw] object-contain shadow-2xl pointer-events-none';
  };

  const isRecentTouch = () => Date.now() - lastTouchEndAtRef.current < 450;

  if (loading) {
    return (
      <div className="fixed inset-0 z-50 flex flex-col items-center justify-center bg-neutral-950 text-white p-6 text-center px-safe pt-safe pb-safe">
        <Loader2 className="w-8 h-8 animate-spin text-amber-400 mb-3" />
        <p className="text-sm font-medium">Abrindo páginas no MangaX Reader...</p>
        <p className="text-xs text-neutral-500 mt-1">Carregando com proteção contra anúncios e redirecionamentos</p>
        <button
          type="button"
          onClick={onClose}
          className="mt-6 px-4 min-h-[44px] text-xs font-semibold text-neutral-300 bg-neutral-900 border border-neutral-800 hover:bg-neutral-800 rounded-lg transition-colors"
        >
          Cancelar
        </button>
      </div>
    );
  }

  if (error || !chapter || !manga || pages.length === 0) {
    return (
      <div className="fixed inset-0 z-50 flex flex-col items-center justify-center bg-neutral-950 text-white p-4 sm:p-6 px-safe pt-safe pb-safe">
        <div className="p-5 sm:p-6 bg-neutral-900 border border-neutral-800 rounded-2xl max-w-lg w-full text-center shadow-2xl">
          <div className="w-10 h-10 rounded-full bg-rose-500/10 text-rose-400 flex items-center justify-center mx-auto mb-3">
            <BookOpen className="w-5 h-5" />
          </div>
          <p className="text-base font-bold text-white mb-1">
            {pages.length === 0 && !error ? 'Páginas Não Detectadas' : 'Dificuldade ao Carregar Leitura'}
          </p>
          <p className="text-xs text-neutral-400 mb-5 leading-relaxed break-words">
            {error || 'O site da fonte pode estar utilizando scripts dinâmicos ou proteção contra leitura embutida. Você pode tentar novamente ou abrir o capítulo na fonte original.'}
          </p>

          <div className="flex flex-col sm:flex-row items-center justify-center gap-2.5">
            {chapter?.url && (
              <button
                type="button"
                onClick={() => void openExternalUrl(chapter.url)}
                className="w-full sm:w-auto min-h-[44px] flex items-center justify-center gap-2 px-4 py-2.5 text-xs font-semibold text-neutral-950 bg-amber-400 hover:bg-amber-300 rounded-lg shadow-sm transition-colors"
              >
                <ExternalLink className="w-3.5 h-3.5" />
                <span>Abrir na Fonte Original</span>
              </button>
            )}

            <button
              type="button"
              onClick={() => void loadChapter(chapterId)}
              className="w-full sm:w-auto min-h-[44px] flex items-center justify-center gap-2 px-4 py-2.5 text-xs font-semibold text-white bg-neutral-800 hover:bg-neutral-700 rounded-lg border border-neutral-700 transition-colors"
            >
              <RefreshCw className="w-3.5 h-3.5" />
              <span>Tentar Novamente</span>
            </button>

            <button
              type="button"
              onClick={onClose}
              className="w-full sm:w-auto min-h-[44px] px-4 py-2.5 text-xs font-semibold text-neutral-400 hover:text-white rounded-lg transition-colors"
            >
              Voltar
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className={`fixed inset-0 z-50 flex flex-col bg-neutral-950 select-none overflow-hidden ${getFilterClass()}`}>

      {/* Top Floating Overlay Bar / Reader Controls */}
      <div
        className={`absolute top-0 inset-x-0 transition-all duration-300 z-30 bg-neutral-950/92 backdrop-blur-md border-b border-neutral-800/80 pt-safe px-safe ${
          showToolbar ? 'translate-y-0 opacity-100' : '-translate-y-full opacity-0 pointer-events-none'
        }`}
      >
        <div className="px-2.5 sm:px-4 py-2 sm:py-2.5 flex items-center justify-between gap-2 sm:gap-4">
          {/* Left: Back + Manga/Chapter Title */}
          <div className="flex items-center gap-2 sm:gap-3 min-w-0">
            <button
              type="button"
              onClick={onClose}
              className="min-w-[42px] min-h-[42px] sm:min-w-0 sm:min-h-0 sm:p-1.5 flex items-center justify-center rounded-lg text-neutral-300 hover:text-white hover:bg-neutral-800 transition-colors shrink-0"
              title="Voltar para a biblioteca (Esc)"
              aria-label="Voltar"
            >
              <ArrowLeft className="w-5 h-5" />
            </button>

            <div className="min-w-0">
              <h2 className="text-xs sm:text-sm font-bold text-white truncate">{manga.title}</h2>
              <div className="flex items-center gap-1.5 sm:gap-2 text-[11px] text-neutral-400">
                <span className="text-amber-400 font-medium truncate">{chapter.chapter_number_text}</span>
                <span aria-hidden="true">·</span>
                <span className="font-mono tabular-nums shrink-0">{currentPage}/{pages.length}</span>
              </div>
            </div>
          </div>

          {/* Center: Mode selectors (Desktop inline; mobile uses Settings sheet) */}
          <div className="hidden md:flex items-center gap-1.5 p-1 bg-neutral-900 border border-neutral-800 rounded-lg">
            {!isScrollManga && (
              <>
                <button
                  type="button"
                  onClick={() => changeReadingMode('single')}
                  className={`px-2.5 py-1 text-xs font-medium rounded-md transition-colors ${
                    readingMode === 'single' ? 'bg-amber-400 text-neutral-950 font-semibold' : 'text-neutral-400 hover:text-white'
                  }`}
                  title="Página Única (Tecla D)"
                >
                  Single
                </button>
                <button
                  type="button"
                  onClick={() => changeReadingMode('double')}
                  className={`px-2.5 py-1 text-xs font-medium rounded-md transition-colors ${
                    readingMode === 'double' ? 'bg-amber-400 text-neutral-950 font-semibold' : 'text-neutral-400 hover:text-white'
                  }`}
                  title="Duas Páginas (Tecla D)"
                >
                  Double
                </button>
                <button
                  type="button"
                  onClick={() => changeReadingMode('book')}
                  className={`px-2.5 py-1 text-xs font-medium rounded-md transition-colors ${
                    readingMode === 'book' ? 'bg-amber-400 text-neutral-950 font-semibold' : 'text-neutral-400 hover:text-white'
                  }`}
                  title="Livro / Spreads (Tecla D)"
                >
                  Book
                </button>
              </>
            )}
            <button
              type="button"
              onClick={() => changeReadingMode('webtoon')}
              className={`px-2.5 py-1 text-xs font-medium rounded-md transition-colors ${
                readingMode === 'webtoon' ? 'bg-amber-400 text-neutral-950 font-semibold' : 'text-neutral-400 hover:text-white'
              }`}
              title="Webtoon Vertical"
            >
              Webtoon
            </button>
          </div>

          {/* Right: Actions, Filters, Settings */}
          <div className="flex items-center gap-1 sm:gap-2 shrink-0">
            {/* Ad Shield Indicator */}
            <div
              className="hidden lg:flex items-center gap-1.5 px-2.5 py-1 bg-emerald-500/10 border border-emerald-500/20 rounded-md text-[11px] font-medium text-emerald-400"
              title="Proteção MangaX ativa: Pop-ups e redirecionamentos externos bloqueados"
            >
              <Shield className="w-3.5 h-3.5 text-emerald-400" />
              <span>Anti-Ad Ativo</span>
            </div>

            {/* Night filter toggle */}
            <button
              type="button"
              onClick={toggleNightFilter}
              className={`min-w-[40px] min-h-[40px] sm:min-w-0 sm:min-h-0 sm:p-1.5 flex items-center justify-center rounded-lg border transition-colors ${
                nightFilter !== 'none'
                  ? 'bg-amber-400/10 border-amber-400/30 text-amber-400'
                  : 'text-neutral-300 border-neutral-800 hover:text-white hover:bg-neutral-800'
              }`}
              title={`Filtro Noturno: ${nightFilter} (Tecla N)`}
              aria-label="Alternar filtro noturno"
            >
              <Moon className="w-4 h-4" />
            </button>

            {/* Reader Settings Bottom Sheet (modes, fit, zoom, filter, scroll snap) */}
            <button
              type="button"
              onClick={() => setShowSettings(true)}
              className={`min-w-[40px] min-h-[40px] sm:min-w-0 sm:min-h-0 sm:p-1.5 flex items-center justify-center rounded-lg border transition-colors ${
                showSettings
                  ? 'bg-amber-400/15 border-amber-400/40 text-amber-400'
                  : 'text-neutral-300 border-neutral-800 hover:text-white hover:bg-neutral-800'
              }`}
              title="Configurações de Leitura"
              aria-label="Configurações de Leitura"
            >
              <Settings className="w-4 h-4" />
            </button>

            {/* Help shortcuts */}
            <button
              type="button"
              onClick={() => setShowShortcutsModal(true)}
              className="hidden sm:flex p-1.5 text-neutral-400 border border-neutral-800 rounded-lg hover:text-white hover:bg-neutral-800 transition-colors"
              title="Gestos e Atalhos (Tecla ?)"
            >
              <HelpCircle className="w-4 h-4" />
            </button>

            {/* Open in external source */}
            {chapter?.url && (
              <button
                type="button"
                onClick={() => void openExternalUrl(chapter.url)}
                className="hidden sm:flex p-1.5 text-neutral-400 border border-neutral-800 rounded-lg hover:text-white hover:bg-neutral-800 transition-colors"
                title="Abrir capítulo na fonte original"
              >
                <ExternalLink className="w-4 h-4" />
              </button>
            )}

            {/* Fullscreen / Immersive toggle */}
            <button
              type="button"
              onClick={toggleFullscreen}
              className="hidden sm:flex p-1.5 text-neutral-400 border border-neutral-800 rounded-lg hover:text-white hover:bg-neutral-800 transition-colors"
              title="Tela Cheia"
            >
              {isFullscreen ? <Minimize2 className="w-4 h-4" /> : <Maximize2 className="w-4 h-4" />}
            </button>

            {/* Close (Desktop) */}
            <button
              type="button"
              onClick={onClose}
              className="hidden sm:flex p-1.5 text-neutral-400 border border-neutral-800 rounded-lg hover:text-white hover:bg-neutral-800 transition-colors"
              title="Fechar Reader"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>
      </div>

      {/* Floating Zoom Reset Pill when zoomed in */}
      {zoom > 1.05 && (
        <button
          type="button"
          onClick={resetZoom}
          className="fixed right-3 z-40 flex items-center gap-1.5 px-3 min-h-[38px] rounded-full bg-neutral-900/90 border border-neutral-700 text-xs font-mono text-amber-400 shadow-lg backdrop-blur-md"
          style={{ top: 'calc(env(safe-area-inset-top, 0px) + 64px)' }}
        >
          <RotateCcw className="w-3.5 h-3.5" />
          <span>{zoom.toFixed(1)}x</span>
        </button>
      )}

      {/* Main Reading Canvas */}
      <div
        className="flex-1 relative overflow-hidden bg-neutral-950 flex items-center justify-center"
        style={{ touchAction: readingMode === 'webtoon' ? (zoom > 1.02 ? 'pan-x pan-y' : 'pan-y') : 'none' }}
        onTouchStart={handleCanvasTouchStart}
        onTouchMove={handleCanvasTouchMove}
        onTouchEnd={handleCanvasTouchEnd}
        onClick={() => {
          if (isRecentTouch()) return;
          setShowToolbar(prev => !prev);
        }}
      >
        {/* Desktop Previous Page Click Target Zone (Left) */}
        {readingMode !== 'webtoon' && zoom <= 1.02 && (
          <div
            onClick={(e) => {
              if (isRecentTouch()) return;
              e.stopPropagation();
              previousPage();
            }}
            className="hidden md:block absolute left-0 inset-y-0 w-1/5 z-20 cursor-w-resize hover:bg-white/[0.02] transition-colors"
            title="Página Anterior"
          />
        )}

        {/* Desktop Next Page Click Target Zone (Right) */}
        {readingMode !== 'webtoon' && zoom <= 1.02 && (
          <div
            onClick={(e) => {
              if (isRecentTouch()) return;
              e.stopPropagation();
              advancePage();
            }}
            className="hidden md:block absolute right-0 inset-y-0 w-1/5 z-20 cursor-e-resize hover:bg-white/[0.02] transition-colors"
            title="Próxima Página"
          />
        )}

        {/* Rendering based on reading mode */}
        {readingMode === 'webtoon' ? (
          /* Webtoon: Continuous vertical strip with strictly zero spacing between pages */
          <div
            ref={scrollContainerRef}
            className={`w-full h-full overflow-y-auto touch-scroll-y flex flex-col items-center p-0 m-0 ${
              zoom > 1.02 ? 'overflow-x-auto' : 'overflow-x-hidden'
            } ${scrollSnap ? 'snap-y snap-mandatory' : ''}`}
            onScroll={handleScroll}
          >
            <div
              className="max-w-3xl w-full flex flex-col items-center gap-0 m-0 p-0"
              style={zoom > 1.02 ? { width: `${Math.round(zoom * 100)}%`, maxWidth: 'none' } : undefined}
            >
              <div className="w-full flex flex-col items-center gap-0 m-0 p-0 leading-none">
                {pages.map((p, idx) => (
                  <div
                    key={`${p.index}-${pageRetryCount[p.index] || 0}`}
                    data-page-index={idx + 1}
                    ref={(node) => {
                      if (node) webtoonPageRefs.current.set(idx + 1, node);
                      else webtoonPageRefs.current.delete(idx + 1);
                    }}
                    className={`w-full flex justify-center items-center m-0 p-0 border-0 leading-none shrink-0 bg-neutral-950 ${
                      scrollSnap ? 'snap-start snap-always' : ''
                    }`}
                  >
                    {failedPages[p.index] ? (
                      <div
                        onClick={(e) => e.stopPropagation()}
                        className="w-full py-10 px-4 bg-neutral-900/90 border-y border-neutral-800 flex flex-col items-center justify-center text-center gap-2.5 leading-normal"
                      >
                        <p className="text-xs text-neutral-300 font-medium">
                          Página {p.index} falhou ao carregar
                        </p>
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            handleRetryPageImage(p.index);
                          }}
                          className="min-h-[44px] px-4 py-2 rounded-lg bg-neutral-800 hover:bg-neutral-700 border border-neutral-700 text-xs font-semibold text-amber-400 flex items-center gap-1.5"
                        >
                          <RefreshCw className="w-3.5 h-3.5" />
                          <span>Recarregar página</span>
                        </button>
                      </div>
                    ) : (
                      <img
                        src={buildPageSrc(p.url, p.index)}
                        alt={`Página ${p.index}`}
                        loading="lazy"
                        decoding="async"
                        className="block w-full h-auto max-w-full m-0 p-0 border-0 align-top pointer-events-none"
                        onError={() => handlePageImageError(p.index)}
                      />
                    )}
                  </div>
                ))}
              </div>

              {/* End of chapter box */}
              <div
                onClick={(e) => e.stopPropagation()}
                className="w-[calc(100%-1.5rem)] max-w-xl py-10 px-5 flex flex-col items-center justify-center text-center bg-neutral-900 border border-neutral-800 rounded-2xl mt-8 mb-24"
              >
                <div className="w-10 h-10 rounded-full bg-emerald-500/10 text-emerald-400 flex items-center justify-center mb-3">
                  <Check className="w-5 h-5 stroke-[2.5]" />
                </div>
                <h3 className="text-base font-bold text-white">Você concluiu {chapter.chapter_number_text}!</h3>
                <p className="text-xs text-neutral-400 mt-1">Capítulo marcado automaticamente como lido.</p>

                {nextChapter ? (
                  <button
                    type="button"
                    onClick={() => onChapterChange(nextChapter.id)}
                    className="mt-5 px-5 min-h-[44px] py-2.5 text-xs font-semibold text-neutral-950 bg-amber-400 hover:bg-amber-300 rounded-lg shadow-sm transition-colors flex items-center gap-2"
                  >
                    <span>Ir para o {nextChapter.chapter_number_text}</span>
                    <ChevronRight className="w-4 h-4" />
                  </button>
                ) : (
                  <button
                    type="button"
                    onClick={onClose}
                    className="mt-5 px-4 min-h-[44px] py-2 text-xs font-semibold text-white bg-neutral-800 hover:bg-neutral-700 rounded-lg border border-neutral-700 transition-colors"
                  >
                    Voltar à Biblioteca
                  </button>
                )}
              </div>
            </div>
          </div>
        ) : readingMode === 'double' || readingMode === 'book' ? (
          /* Double & Book mode: 2 pages side-by-side with zoom/pan transform */
          <div className="w-full h-full flex items-center justify-center p-1 sm:p-6 overflow-hidden">
            <div
              className="flex items-center justify-center max-h-full max-w-full gap-1 shadow-2xl will-change-transform"
              style={{
                transform: `translate3d(${pan.x}px, ${pan.y}px, 0) scale(${zoom})`,
                transition: isPanningRef.current ? 'none' : 'transform 120ms ease-out',
              }}
            >
              {/* For RTL Manga: Page 2 is on Left, Page 1 is on Right */}
              {pages[currentPage] && (
                <div className="max-h-[90dvh] max-w-[49vw] flex items-center justify-center bg-neutral-950">
                  {failedPages[pages[currentPage].index] ? (
                    <div
                      onClick={(e) => e.stopPropagation()}
                      className="p-5 rounded-xl bg-neutral-900 border border-neutral-800 flex flex-col items-center gap-2.5 text-center"
                    >
                      <p className="text-xs text-neutral-300">Página {pages[currentPage].index} falhou</p>
                      <button
                        type="button"
                        onClick={() => handleRetryPageImage(pages[currentPage].index)}
                        className="min-h-[40px] px-3 py-1.5 rounded-lg bg-neutral-800 border border-neutral-700 text-xs font-semibold text-amber-400 flex items-center gap-1.5"
                      >
                        <RefreshCw className="w-3.5 h-3.5" />
                        <span>Recarregar</span>
                      </button>
                    </div>
                  ) : (
                    <img
                      key={`${pages[currentPage].index}-${pageRetryCount[pages[currentPage].index] || 0}`}
                      src={buildPageSrc(pages[currentPage].url, pages[currentPage].index)}
                      alt={`Página ${currentPage + 1}`}
                      className="max-h-[90dvh] max-w-[49vw] w-auto object-contain pointer-events-none"
                      onError={() => handlePageImageError(pages[currentPage].index)}
                    />
                  )}
                </div>
              )}
              {pages[currentPage - 1] && (
                <div className="max-h-[90dvh] max-w-[49vw] flex items-center justify-center bg-neutral-950">
                  {failedPages[pages[currentPage - 1].index] ? (
                    <div
                      onClick={(e) => e.stopPropagation()}
                      className="p-5 rounded-xl bg-neutral-900 border border-neutral-800 flex flex-col items-center gap-2.5 text-center"
                    >
                      <p className="text-xs text-neutral-300">Página {pages[currentPage - 1].index} falhou</p>
                      <button
                        type="button"
                        onClick={() => handleRetryPageImage(pages[currentPage - 1].index)}
                        className="min-h-[40px] px-3 py-1.5 rounded-lg bg-neutral-800 border border-neutral-700 text-xs font-semibold text-amber-400 flex items-center gap-1.5"
                      >
                        <RefreshCw className="w-3.5 h-3.5" />
                        <span>Recarregar</span>
                      </button>
                    </div>
                  ) : (
                    <img
                      key={`${pages[currentPage - 1].index}-${pageRetryCount[pages[currentPage - 1].index] || 0}`}
                      src={buildPageSrc(pages[currentPage - 1].url, pages[currentPage - 1].index)}
                      alt={`Página ${currentPage}`}
                      className="max-h-[90dvh] max-w-[49vw] w-auto object-contain pointer-events-none"
                      onError={() => handlePageImageError(pages[currentPage - 1].index)}
                    />
                  )}
                </div>
              )}
            </div>
          </div>
        ) : (
          /* Single page mode: centered single page with pinch-zoom & pan */
          <div className={`w-full h-full flex items-center justify-center p-1 sm:p-4 ${fitMode === 'original' || fitMode === 'fit_width' ? 'overflow-y-auto touch-scroll-y' : 'overflow-hidden'}`}>
            {pages[currentPage - 1] ? (
              failedPages[pages[currentPage - 1].index] ? (
                <div
                  onClick={(e) => e.stopPropagation()}
                  className="p-6 rounded-2xl bg-neutral-900 border border-neutral-800 max-w-sm w-full mx-4 flex flex-col items-center gap-3 text-center"
                >
                  <p className="text-sm font-semibold text-white">Página {pages[currentPage - 1].index} não pôde ser carregada</p>
                  <p className="text-xs text-neutral-400">
                    Você pode tentar recarregar esta imagem ou continuar navegando pelas demais páginas.
                  </p>
                  <button
                    type="button"
                    onClick={() => handleRetryPageImage(pages[currentPage - 1].index)}
                    className="min-h-[44px] px-4 py-2 rounded-lg bg-amber-400 text-neutral-950 text-xs font-semibold flex items-center gap-1.5"
                  >
                    <RefreshCw className="w-3.5 h-3.5" />
                    <span>Recarregar página</span>
                  </button>
                </div>
              ) : (
                <div
                  className="flex items-center justify-center will-change-transform"
                  style={{
                    transform: `translate3d(${pan.x}px, ${pan.y}px, 0) scale(${zoom})`,
                    transition: isPanningRef.current ? 'none' : 'transform 120ms ease-out',
                  }}
                >
                  <img
                    key={`${pages[currentPage - 1].index}-${pageRetryCount[pages[currentPage - 1].index] || 0}`}
                    src={buildPageSrc(pages[currentPage - 1].url, pages[currentPage - 1].index)}
                    alt={`Página ${currentPage}`}
                    className={singlePageClassName()}
                    onError={() => handlePageImageError(pages[currentPage - 1].index)}
                  />
                </div>
              )
            ) : null}
          </div>
        )}
      </div>

      {/* Bottom Floating Overlay Scrim Bar (Page Jumper & Chapter Navigation) */}
      <div
        className={`absolute bottom-0 inset-x-0 transition-all duration-300 z-30 bg-neutral-950/92 backdrop-blur-md border-t border-neutral-800/80 pb-safe px-safe ${
          showToolbar ? 'translate-y-0 opacity-100' : 'translate-y-full opacity-0 pointer-events-none'
        }`}
      >
        <div className="px-2.5 sm:px-4 py-2 sm:py-2.5 flex items-center justify-between gap-2.5 sm:gap-4">
          {/* Previous chapter button */}
          <button
            type="button"
            onClick={() => prevChapter && onChapterChange(prevChapter.id)}
            disabled={!prevChapter}
            className="min-w-[42px] min-h-[42px] sm:min-w-0 sm:min-h-0 flex items-center justify-center gap-1.5 sm:px-3 sm:py-1.5 text-xs font-semibold text-neutral-300 hover:text-white disabled:opacity-40 rounded-lg hover:bg-neutral-800 transition-colors shrink-0"
            title="Capítulo Anterior (Backspace)"
            aria-label="Capítulo Anterior"
          >
            <ChevronLeft className="w-5 h-5 sm:w-4 sm:h-4" />
            <span className="hidden sm:inline">{prevChapter?.chapter_number_text || 'Cap. Anterior'}</span>
          </button>

          {/* Page progress slider (works for paged and webtoon jump-to-page!) */}
          <div className="flex-1 max-w-md flex items-center gap-2.5 sm:gap-3">
            <span className="text-[11px] font-mono tabular-nums text-neutral-400 w-7 text-right">
              {currentPage}
            </span>
            <input
              type="range"
              min={1}
              max={pages.length || 1}
              value={currentPage}
              onChange={(e) => jumpToPage(parseInt(e.target.value, 10))}
              aria-label="Progresso da página"
              className="flex-1 accent-amber-400 h-2 bg-neutral-800 rounded-lg cursor-pointer"
            />
            <span className="text-[11px] font-mono tabular-nums text-neutral-400 w-7">
              {pages.length}
            </span>
          </div>

          {/* Next chapter button */}
          <button
            type="button"
            onClick={() => nextChapter && onChapterChange(nextChapter.id)}
            disabled={!nextChapter}
            className="min-w-[42px] min-h-[42px] sm:min-w-0 sm:min-h-0 flex items-center justify-center gap-1.5 sm:px-3.5 sm:py-1.5 text-xs font-semibold text-neutral-950 bg-amber-400 hover:bg-amber-300 disabled:bg-neutral-800 disabled:text-neutral-500 rounded-lg shadow-sm transition-colors shrink-0"
            title="Próximo Capítulo (Enter)"
            aria-label="Próximo Capítulo"
          >
            <span className="hidden sm:inline">{nextChapter?.chapter_number_text || 'Próximo Cap.'}</span>
            <ChevronRight className="w-5 h-5 sm:w-4 sm:h-4" />
          </button>
        </div>
      </div>

      {/* Touch-Friendly Reader Settings Bottom Sheet */}
      {showSettings && (
        <div
          className="fixed inset-0 z-50 bg-black/70 backdrop-blur-xs flex items-end sm:items-center justify-center p-0 sm:p-4 px-safe"
          onClick={() => setShowSettings(false)}
        >
          <div
            className="w-full max-w-md bg-neutral-900 border-t sm:border border-neutral-800 rounded-t-3xl sm:rounded-2xl p-5 pb-safe-5 shadow-2xl space-y-5 max-h-[85dvh] overflow-y-auto touch-scroll-y"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="w-10 h-1 rounded-full bg-neutral-700 mx-auto -mt-1 sm:hidden" />

            <div className="flex items-center justify-between border-b border-neutral-800 pb-3">
              <div>
                <h3 className="text-sm font-bold text-white">Configurações de Leitura</h3>
                <p className="text-[11px] text-neutral-400">{manga.title} · {chapter.chapter_number_text}</p>
              </div>
              <button
                type="button"
                onClick={() => setShowSettings(false)}
                aria-label="Fechar configurações"
                className="min-w-[40px] min-h-[40px] flex items-center justify-center rounded-lg text-neutral-400 hover:text-white"
              >
                <X className="w-5 h-5" />
              </button>
            </div>

            {/* Reading Mode */}
            <div className="space-y-2">
              <p className="text-xs font-semibold text-neutral-300">Modo de Leitura</p>
              <div className="grid grid-cols-2 gap-2">
                {!isScrollManga && (
                  <>
                    {(
                      [
                        { id: 'single', label: 'Página Única' },
                        { id: 'double', label: 'Página Dupla' },
                        { id: 'book', label: 'Formato Livro' },
                      ] as const
                    ).map((m) => (
                      <button
                        key={m.id}
                        type="button"
                        onClick={() => changeReadingMode(m.id)}
                        className={`min-h-[44px] px-3 rounded-xl text-xs font-semibold border transition-colors ${
                          readingMode === m.id
                            ? 'bg-amber-400 text-neutral-950 border-amber-400'
                            : 'bg-neutral-950 text-neutral-300 border-neutral-800 hover:border-neutral-700'
                        }`}
                      >
                        {m.label}
                      </button>
                    ))}
                  </>
                )}
                <button
                  type="button"
                  onClick={() => changeReadingMode('webtoon')}
                  className={`min-h-[44px] px-3 rounded-xl text-xs font-semibold border transition-colors ${
                    isScrollManga ? 'col-span-2' : ''
                  } ${
                    readingMode === 'webtoon'
                      ? 'bg-amber-400 text-neutral-950 border-amber-400'
                      : 'bg-neutral-950 text-neutral-300 border-neutral-800 hover:border-neutral-700'
                  }`}
                >
                  Rolagem Contínua (Webtoon)
                </button>
              </div>
            </div>

            {/* Night Filter */}
            <div className="space-y-2">
              <p className="text-xs font-semibold text-neutral-300">Filtro de Tela</p>
              <div className="grid grid-cols-3 gap-2">
                {(
                  [
                    { id: 'none', label: 'Natural' },
                    { id: 'night', label: 'Noturno' },
                    { id: 'sepia', label: 'Sépia' },
                  ] as const
                ).map((f) => (
                  <button
                    key={f.id}
                    type="button"
                    onClick={() => changeNightFilter(f.id)}
                    className={`min-h-[44px] px-2 rounded-xl text-xs font-semibold border transition-colors ${
                      nightFilter === f.id
                        ? 'bg-amber-400 text-neutral-950 border-amber-400'
                        : 'bg-neutral-950 text-neutral-300 border-neutral-800 hover:border-neutral-700'
                    }`}
                  >
                    {f.label}
                  </button>
                ))}
              </div>
            </div>

            {/* Fit Mode (for Single page mode) */}
            {readingMode === 'single' && (
              <div className="space-y-2">
                <p className="text-xs font-semibold text-neutral-300">Ajuste de Página</p>
                <div className="grid grid-cols-3 gap-2">
                  {(
                    [
                      { id: 'fit_width', label: 'Largura' },
                      { id: 'fit_height', label: 'Altura' },
                      { id: 'original', label: 'Original' },
                    ] as const
                  ).map((fit) => (
                    <button
                      key={fit.id}
                      type="button"
                      onClick={() => changeFitMode(fit.id)}
                      className={`min-h-[44px] px-2 rounded-xl text-xs font-semibold border transition-colors ${
                        fitMode === fit.id
                          ? 'bg-amber-400 text-neutral-950 border-amber-400'
                          : 'bg-neutral-950 text-neutral-300 border-neutral-800 hover:border-neutral-700'
                      }`}
                    >
                      {fit.label}
                    </button>
                  ))}
                </div>
              </div>
            )}

            {/* Scroll Snap & Quick Utilities */}
            <div className="space-y-2 pt-1 border-t border-neutral-800">
              {readingMode === 'webtoon' && (
                <button
                  type="button"
                  onClick={toggleScrollSnap}
                  className="w-full min-h-[44px] px-3.5 rounded-xl bg-neutral-950 border border-neutral-800 flex items-center justify-between text-xs text-neutral-200"
                >
                  <span>Alinhamento de Rolagem (Scroll Snap)</span>
                  <span className={`font-semibold ${scrollSnap ? 'text-amber-400' : 'text-neutral-500'}`}>
                    {scrollSnap ? 'Ativo' : 'Desativado'}
                  </span>
                </button>
              )}

              {zoom > 1.05 && (
                <button
                  type="button"
                  onClick={() => {
                    resetZoom();
                    setShowSettings(false);
                  }}
                  className="w-full min-h-[44px] px-3.5 rounded-xl bg-neutral-950 border border-neutral-800 flex items-center justify-between text-xs text-amber-400 font-semibold"
                >
                  <span>Redefinir Zoom ({zoom.toFixed(1)}x)</span>
                  <RotateCcw className="w-4 h-4" />
                </button>
              )}

              <div className="grid grid-cols-2 gap-2 pt-1">
                <button
                  type="button"
                  onClick={() => {
                    setShowSettings(false);
                    setShowShortcutsModal(true);
                  }}
                  className="min-h-[44px] px-3 rounded-xl bg-neutral-950 border border-neutral-800 text-xs font-medium text-neutral-300 flex items-center justify-center gap-1.5"
                >
                  <HelpCircle className="w-4 h-4 text-amber-400" />
                  <span>Gestos e Atalhos</span>
                </button>

                {chapter?.url && (
                  <button
                    type="button"
                    onClick={() => void openExternalUrl(chapter.url)}
                    className="min-h-[44px] px-3 rounded-xl bg-neutral-950 border border-neutral-800 text-xs font-medium text-neutral-300 flex items-center justify-center gap-1.5"
                  >
                    <ExternalLink className="w-4 h-4 text-neutral-400" />
                    <span>Fonte Original</span>
                  </button>
                )}
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Shortcuts & Touch Gestures modal dialog */}
      <ShortcutsModal
        isOpen={showShortcutsModal}
        onClose={() => setShowShortcutsModal(false)}
      />
    </div>
  );
};

