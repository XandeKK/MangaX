import React, { useEffect, useRef, useState } from 'react';
import { BookOpen, Check, Info, RefreshCw, X } from 'lucide-react';
import { Manga } from '../types';
import { proxiedImageUrl } from '../services/api';

interface MangaCardProps {
  manga: Manga;
  onSelect: (manga: Manga) => void;
  onQuickRead: (manga: Manga) => void;
  onRefresh?: (manga: Manga) => void;
}

export const MangaCard: React.FC<MangaCardProps> = ({ manga, onSelect, onQuickRead, onRefresh }) => {
  const [showTouchMenu, setShowTouchMenu] = useState(false);
  const longPressTimerRef = useRef<number | null>(null);
  const touchStartPosRef = useRef<{ x: number; y: number } | null>(null);
  const touchMovedRef = useRef(false);
  const longPressTriggeredRef = useRef(false);

  const typeLabels: Record<string, string> = {
    manga: 'Mangá',
    manhwa: 'Manhwa',
    manhua: 'Manhua',
    webtoon: 'Webtoon'
  };

  const statusLabels: Record<string, string> = {
    ongoing: 'Em lançamento',
    completed: 'Concluído',
    hiatus: 'Em hiato'
  };

  const cancelLongPress = () => {
    if (longPressTimerRef.current !== null) {
      window.clearTimeout(longPressTimerRef.current);
      longPressTimerRef.current = null;
    }
    touchStartPosRef.current = null;
  };

  useEffect(() => {
    const handleScroll = () => {
      if (longPressTimerRef.current !== null || touchStartPosRef.current !== null) {
        touchMovedRef.current = true;
        cancelLongPress();
      }
    };
    window.addEventListener('scroll', handleScroll, { capture: true, passive: true });
    return () => {
      window.removeEventListener('scroll', handleScroll, { capture: true });
      cancelLongPress();
    };
  }, []);

  useEffect(() => {
    if (!showTouchMenu) return;
    const handleDismiss = (e: Event) => {
      e.preventDefault();
      setShowTouchMenu(false);
    };
    window.addEventListener('mangax:dismiss-transient', handleDismiss);
    return () => window.removeEventListener('mangax:dismiss-transient', handleDismiss);
  }, [showTouchMenu]);

  const handleTouchStart = (e: React.TouchEvent) => {
    if (e.touches.length !== 1) return;
    longPressTriggeredRef.current = false;
    touchMovedRef.current = false;
    const touch = e.touches[0];
    touchStartPosRef.current = { x: touch.clientX, y: touch.clientY };
    longPressTimerRef.current = window.setTimeout(() => {
      longPressTriggeredRef.current = true;
      setShowTouchMenu(true);
    }, 500);
  };

  const handleTouchMove = (e: React.TouchEvent) => {
    if (!touchStartPosRef.current || e.touches.length !== 1) return;
    const touch = e.touches[0];
    const dx = Math.abs(touch.clientX - touchStartPosRef.current.x);
    const dy = Math.abs(touch.clientY - touchStartPosRef.current.y);
    if (dx > 8 || dy > 8) {
      touchMovedRef.current = true;
      cancelLongPress();
    }
  };

  const handleCardClick = () => {
    if (longPressTriggeredRef.current || touchMovedRef.current) {
      longPressTriggeredRef.current = false;
      touchMovedRef.current = false;
      return;
    }
    onSelect(manga);
  };

  return (
    <>
      <div
        onClick={handleCardClick}
        onTouchStart={handleTouchStart}
        onTouchMove={handleTouchMove}
        onTouchEnd={cancelLongPress}
        onTouchCancel={cancelLongPress}
        className="group relative flex flex-col bg-neutral-900/60 border border-neutral-800 hover:border-neutral-700 rounded-xl overflow-hidden cursor-pointer transition-all duration-200 md:hover:-translate-y-0.5 md:active:scale-[0.985] active:border-neutral-600 select-none touch-pan-y"
      >
        {/* Cover Image Container (3:4 ratio) */}
        <div className="relative aspect-[3/4] w-full bg-neutral-950 overflow-hidden">
          <img
            src={proxiedImageUrl(manga.cover_url)}
            alt={manga.title}
            referrerPolicy="no-referrer"
            loading="lazy"
            decoding="async"
            className="w-full h-full object-cover object-top transform-gpu transition-transform duration-300 md:group-hover:scale-105"
            onError={(e) => {
              (e.target as HTMLElement).style.display = 'none';
            }}
          />

          {/* Fallback pattern in case image fails */}
          <div className="absolute inset-0 -z-10 flex flex-col items-center justify-center p-4 bg-gradient-to-br from-neutral-900 to-neutral-950 text-neutral-600">
            <BookOpen className="w-10 h-10 mb-2 opacity-40" />
            <span className="text-xs text-center font-medium line-clamp-2 text-neutral-400">{manga.title}</span>
          </div>

          {/* Contrast Scrim at bottom */}
          <div className="absolute inset-x-0 bottom-0 h-28 bg-gradient-to-t from-neutral-950 via-neutral-950/60 to-transparent pointer-events-none" />

          {/* Unread indicator */}
          {manga.unread_count > 0 && (
            <div className="absolute top-2 right-2 px-2 py-0.5 text-[11px] font-mono font-semibold bg-amber-400 text-neutral-950 rounded shadow-md">
              {manga.unread_count} novos
            </div>
          )}

          {/* Mobile Quick Read compact action button (always reachable without hover) */}
          <div className="md:hidden absolute right-2 bottom-2">
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onQuickRead(manga);
              }}
              aria-label={`Ler ${manga.title}`}
              className="flex items-center gap-1 min-h-[36px] px-2.5 text-[11px] font-semibold text-neutral-950 bg-amber-400 active:bg-amber-500 rounded-lg shadow-lg"
            >
              <BookOpen className="w-3.5 h-3.5 stroke-[2.5]" />
              <span>Ler</span>
            </button>
          </div>

          {/* Desktop Quick Read Button on hover */}
          <div className="hidden md:block absolute inset-x-3 bottom-3 opacity-0 group-hover:opacity-100 transition-opacity duration-200">
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onQuickRead(manga);
              }}
              className="w-full flex items-center justify-center gap-1.5 py-2 px-3 text-xs font-semibold text-neutral-950 bg-amber-400 hover:bg-amber-300 rounded-lg shadow-lg transition-colors whitespace-nowrap"
            >
              <BookOpen className="w-3.5 h-3.5 stroke-[2.5]" />
              <span>{manga.last_read_chapter_number ? `Continuar Cap. ${manga.last_read_chapter_number}` : 'Começar Leitura'}</span>
            </button>
          </div>
        </div>

        {/* Content Area */}
        <div className="flex flex-col flex-1 p-3 sm:p-3.5 gap-1.5 sm:gap-2">
          {/* Zero-Pill Unboxed Metadata with typographic separators */}
          <div className="flex items-center flex-wrap gap-x-1.5 gap-y-0.5 text-[11px] sm:text-xs text-neutral-400">
            <span>{typeLabels[manga.type] || 'Mangá'}</span>
            <span aria-hidden="true" className="text-neutral-600">·</span>
            <span className="hidden sm:inline">{statusLabels[manga.status] || 'Em lançamento'}</span>
            {manga.last_known_chapter_number ? (
              <>
                <span aria-hidden="true" className="hidden sm:inline text-neutral-600">·</span>
                <span className="font-mono tabular-nums">Cap. {manga.last_known_chapter_number}</span>
              </>
            ) : null}
          </div>

          {/* Manga Title */}
          <h3 className="text-xs sm:text-sm font-semibold text-white group-hover:text-amber-400 transition-colors line-clamp-2 leading-snug">
            {manga.title}
          </h3>

          {/* Author / Artist */}
          {manga.author && (
            <p className="text-[11px] sm:text-xs text-neutral-400 truncate">
              {manga.author}
            </p>
          )}

          {/* Reading progress status */}
          <div className="mt-auto pt-2 border-t border-neutral-800/80 flex items-center justify-between text-[11px] text-neutral-400 gap-1">
            <span className="truncate">
              {manga.last_read_chapter_number ? (
                <span className="text-neutral-300">
                  Lido <span className="font-mono tabular-nums font-medium text-amber-400">Cap. {manga.last_read_chapter_number}</span>
                </span>
              ) : (
                <span>Não iniciado</span>
              )}
            </span>
            {manga.unread_count === 0 && manga.last_read_chapter_number ? (
              <span className="flex items-center gap-0.5 text-emerald-400 shrink-0">
                <Check className="w-3.5 h-3.5" />
                <span className="hidden sm:inline">Em dia</span>
              </span>
            ) : null}
          </div>
        </div>
      </div>

      {/* Mobile Long-Press Quick Action Sheet */}
      {showTouchMenu && (
        <div
          className="fixed inset-0 z-50 bg-black/70 backdrop-blur-xs flex items-end justify-center p-0 sm:p-4"
          onClick={() => setShowTouchMenu(false)}
        >
          <div
            className="w-full max-w-md bg-neutral-900 border-t sm:border border-neutral-800 rounded-t-3xl sm:rounded-2xl p-4 pb-safe-4 shadow-2xl space-y-2"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="w-10 h-1 rounded-full bg-neutral-700 mx-auto mb-2 sm:hidden" />
            <div className="flex items-center justify-between pb-2 border-b border-neutral-800">
              <div className="min-w-0 pr-3">
                <p className="text-sm font-bold text-white truncate">{manga.title}</p>
                <p className="text-xs text-neutral-400">
                  {typeLabels[manga.type] || 'Mangá'}
                  {manga.last_known_chapter_number ? ` · Cap. ${manga.last_known_chapter_number}` : ''}
                </p>
              </div>
              <button
                type="button"
                onClick={() => setShowTouchMenu(false)}
                className="min-w-[40px] min-h-[40px] flex items-center justify-center rounded-lg text-neutral-400 hover:text-white"
              >
                <X className="w-5 h-5" />
              </button>
            </div>

            <button
              type="button"
              onClick={() => {
                setShowTouchMenu(false);
                onQuickRead(manga);
              }}
              className="w-full min-h-[48px] px-4 flex items-center gap-3 rounded-xl bg-amber-400 text-neutral-950 font-semibold text-sm active:bg-amber-500"
            >
              <BookOpen className="w-4 h-4 stroke-[2.5]" />
              <span>{manga.last_read_chapter_number ? `Continuar Cap. ${manga.last_read_chapter_number}` : 'Começar Leitura'}</span>
            </button>

            <button
              type="button"
              onClick={() => {
                setShowTouchMenu(false);
                onSelect(manga);
              }}
              className="w-full min-h-[48px] px-4 flex items-center gap-3 rounded-xl bg-neutral-950 border border-neutral-800 text-white text-sm font-medium active:bg-neutral-800"
            >
              <Info className="w-4 h-4 text-neutral-400" />
              <span>Detalhes e Capítulos</span>
            </button>

            {onRefresh && (
              <button
                type="button"
                onClick={() => {
                  setShowTouchMenu(false);
                  onRefresh(manga);
                }}
                className="w-full min-h-[48px] px-4 flex items-center gap-3 rounded-xl bg-neutral-950 border border-neutral-800 text-white text-sm font-medium active:bg-neutral-800"
              >
                <RefreshCw className="w-4 h-4 text-amber-400" />
                <span>Verificar Novos Capítulos</span>
              </button>
            )}
          </div>
        </div>
      )}
    </>
  );
};

