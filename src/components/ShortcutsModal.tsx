import React from 'react';
import { X, Keyboard, Shield, Hand } from 'lucide-react';

interface ShortcutsModalProps {
  isOpen: boolean;
  onClose: () => void;
}

export const ShortcutsModal: React.FC<ShortcutsModalProps> = ({ isOpen, onClose }) => {
  if (!isOpen) return null;

  const touchGestures = [
    { gesture: 'Toque central', desc: 'Exibir ou ocultar barras de controle do Reader' },
    { gesture: 'Toque Esq. / Dir.', desc: 'Página anterior / próxima página (modos paginados)' },
    { gesture: 'Deslizar ← / →', desc: 'Avançar ou voltar página com um dedo' },
    { gesture: 'Pinça (2 dedos)', desc: 'Ampliar ou reduzir zoom (1x até 3x) e arrastar' },
    { gesture: 'Toque duplo', desc: 'Alternar rapidamente entre zoom 1x e 2x' },
    { gesture: 'Pressão longa', desc: 'Abrir menu rápido nos cards da biblioteca' },
  ];

  const shortcuts = [
    { key: 'Space', desc: 'Avançar página ou spread duplo' },
    { key: 'ArrowRight', desc: 'Próxima página (sentido oriental RTL)' },
    { key: 'ArrowLeft', desc: 'Página anterior (sentido oriental RTL)' },
    { key: 'D', desc: 'Alternar modo: Single → Double → Book' },
    { key: 'N', desc: 'Alternar filtro noturno (Desativado → Noturno → Sépia)' },
    { key: 'S', desc: 'Ativar ou desativar scroll snap (Webtoon)' },
    { key: 'Enter', desc: 'Abrir o próximo capítulo' },
    { key: 'Backspace', desc: 'Abrir o capítulo anterior' },
    { key: '?', desc: 'Exibir este guia de gestos e atalhos' },
    { key: 'Esc', desc: 'Fechar Reader ou modal' }
  ];

  return (
    <div
      className="fixed inset-0 z-50 flex items-end sm:items-center justify-center p-0 sm:p-4 bg-black/80 backdrop-blur-sm animate-fade-in px-safe"
      onClick={onClose}
    >
      <div
        className="relative w-full max-w-lg bg-neutral-900 border-t sm:border border-neutral-800 rounded-t-3xl sm:rounded-2xl shadow-2xl overflow-hidden max-h-[90dvh] flex flex-col pb-safe"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Mobile grab handle */}
        <div className="sm:hidden pt-2.5 pb-1 flex justify-center shrink-0">
          <div className="w-10 h-1 rounded-full bg-neutral-700" />
        </div>

        {/* Header */}
        <div className="flex items-center justify-between px-5 py-3.5 sm:p-6 sm:pb-4 border-b border-neutral-800 shrink-0">
          <div className="flex items-center gap-2.5">
            <div className="w-8 h-8 rounded-lg bg-amber-500/10 border border-amber-500/20 flex items-center justify-center text-amber-400">
              <Hand className="w-4 h-4 sm:hidden" />
              <Keyboard className="w-4 h-4 hidden sm:block" />
            </div>
            <div>
              <h2 className="text-base font-bold text-white">Gestos &amp; Atalhos do Reader</h2>
              <p className="text-xs text-neutral-400">Navegue confortavelmente por toque ou teclado</p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Fechar"
            className="min-w-[40px] min-h-[40px] sm:min-w-0 sm:min-h-0 sm:p-1.5 flex items-center justify-center rounded-lg text-neutral-400 hover:text-white hover:bg-neutral-800 transition-colors"
          >
            <X className="w-5 h-5" />
          </button>
        </div>

        {/* Scrollable Body */}
        <div className="overflow-y-auto touch-scroll-y px-5 py-4 sm:px-6 space-y-5 flex-1">
          {/* Touch Gestures */}
          <div className="space-y-2">
            <h3 className="text-xs font-semibold uppercase tracking-wider text-amber-400 flex items-center gap-1.5">
              <Hand className="w-3.5 h-3.5" />
              <span>Gestos de Toque (Mobile)</span>
            </h3>
            <div className="space-y-1.5">
              {touchGestures.map((g) => (
                <div key={g.gesture} className="flex items-center justify-between gap-3 py-1.5 px-2 rounded-lg bg-neutral-950/60 text-xs sm:text-sm">
                  <span className="text-neutral-300">{g.desc}</span>
                  <span className="px-2 py-0.5 text-[11px] font-mono font-semibold text-amber-400 bg-neutral-900 border border-neutral-800 rounded-md whitespace-nowrap shrink-0">
                    {g.gesture}
                  </span>
                </div>
              ))}
            </div>
          </div>

          {/* Keyboard Shortcuts */}
          <div className="space-y-2">
            <h3 className="text-xs font-semibold uppercase tracking-wider text-neutral-400 flex items-center gap-1.5">
              <Keyboard className="w-3.5 h-3.5" />
              <span>Atalhos de Teclado (Desktop)</span>
            </h3>
            <div className="space-y-1.5">
              {shortcuts.map((s) => (
                <div key={s.key} className="flex items-center justify-between gap-3 py-1.5 px-2 rounded-lg hover:bg-neutral-800/40 transition-colors text-xs sm:text-sm">
                  <span className="text-neutral-300">{s.desc}</span>
                  <kbd className="px-2.5 py-0.5 text-[11px] font-mono font-semibold text-amber-400 bg-neutral-950 border border-neutral-700 rounded-md shadow-sm shrink-0">
                    {s.key}
                  </kbd>
                </div>
              ))}
            </div>
          </div>

          {/* Anti-ad reminder notice */}
          <div className="p-3 rounded-xl bg-neutral-950 border border-neutral-800/80 flex items-start gap-2.5 text-xs text-neutral-400">
            <Shield className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
            <div>
              <span className="font-semibold text-neutral-200">Proteção Ativa contra Anúncios:</span> O Reader sanitiza URLs externas, bloqueia popups indesejados e previne redirecionamentos agressivos automaticamente.
            </div>
          </div>
        </div>

        <div className="px-5 py-3.5 sm:px-6 sm:pb-6 border-t border-neutral-800 flex justify-end shrink-0">
          <button
            type="button"
            onClick={onClose}
            className="w-full sm:w-auto px-5 min-h-[44px] sm:min-h-0 sm:py-2 text-xs font-semibold text-neutral-900 bg-amber-400 hover:bg-amber-300 rounded-lg transition-colors"
          >
            Entendido
          </button>
        </div>
      </div>
    </div>
  );
};

