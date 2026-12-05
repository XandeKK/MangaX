import React, { useState, useEffect } from 'react';
import {
  ShieldCheck,
  Server,
  AlertCircle,
  RefreshCw,
  Globe,
  Terminal,
  Check,
  Loader2,
  BookOpen,
  ExternalLink,
  Layers,
  Zap,
  Sparkles,
  HardDrive,
  Trash2
} from 'lucide-react';
import { api, openExternalUrl, proxiedImageUrl } from '../services/api';
import { Manga } from '../types';

export const DiagnosticView: React.FC<{ onOpenSources?: () => void }> = ({ onOpenSources }) => {
  const [data, setData] = useState<{
    health: { id: string; name: string; status: 'ok' | 'degraded' | 'offline' | 'registered'; latencyMs: number; error?: string }[];
    security: { totalBlocked: number; recentLogs: { timestamp: number; url: string; reason: string }[] };
  } | null>(null);

  const [cacheStats, setCacheStats] = useState<{ entryCount: number; totalBytes: number; maxBytes: number } | null>(null);
  const [clearingCache, setClearingCache] = useState(false);

  const [loading, setLoading] = useState(true);
  const [testUrl, setTestUrl] = useState('');
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<any | null>(null);
  const [testError, setTestError] = useState<string | null>(null);

  // Reader health verifier state
  const [mangas, setMangas] = useState<Manga[]>([]);
  const [probeUrl, setProbeUrl] = useState('');
  const [selectedMangaId, setSelectedMangaId] = useState('');
  const [probing, setProbing] = useState(false);
  const [probeResult, setProbeResult] = useState<{
    ok: boolean;
    chapterTitle: string;
    mangaTitle?: string;
    chapterUrl: string;
    sourceName: string;
    pagesCount: number;
    latencyMs: number;
    proxyWorking: boolean;
    firstPagePreviewUrl: string | null;
    canOpenInNewTab: boolean;
    message: string;
  } | null>(null);
  const [probeError, setProbeError] = useState<string | null>(null);

  const loadData = async () => {
    try {
      setLoading(true);
      const [res, mangaList, cache] = await Promise.all([
        api.getDiagnostics(),
        api.getMangas(),
        api.getCacheStats().catch(() => null),
      ]);
      setData(res);
      setMangas(mangaList);
      setCacheStats(cache);
    } catch (err) {
      console.error(err);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    loadData();
  }, []);

  const handleClearCache = async () => {
    setClearingCache(true);
    try {
      await api.clearPageCache();
      const updated = await api.getCacheStats().catch(() => ({ entryCount: 0, totalBytes: 0, maxBytes: 120 * 1024 * 1024 }));
      setCacheStats(updated);
    } catch (err) {
      console.error(err);
    } finally {
      setClearingCache(false);
    }
  };

  const formatMegabytes = (bytes: number) => `${(bytes / (1024 * 1024)).toFixed(1)} MB`;

  const handleTestUrl = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!testUrl.trim()) return;
    setTesting(true);
    setTestResult(null);
    setTestError(null);
    try {
      const res = await api.previewUrl(testUrl.trim());
      setTestResult(res);
    } catch (err: any) {
      setTestError(err.message || 'Erro durante a extração de teste');
    } finally {
      setTesting(false);
    }
  };

  const handleProbeReader = async (e?: React.FormEvent) => {
    if (e) e.preventDefault();
    if (!probeUrl.trim() && !selectedMangaId) {
      setProbeError('Por favor, informe uma URL de capítulo ou selecione uma obra da biblioteca.');
      return;
    }

    setProbing(true);
    setProbeResult(null);
    setProbeError(null);

    try {
      let payload: { chapterId?: string; url?: string } = {};

      if (selectedMangaId && !probeUrl.trim()) {
        const details = await api.getManga(selectedMangaId);
        if (details.chapters.length > 0) {
          payload.chapterId = details.chapters[0].id;
        } else {
          throw new Error('Esta obra selecionada não possui capítulos identificados.');
        }
      } else {
        payload.url = probeUrl.trim();
      }

      const res = await api.probeReader(payload);
      setProbeResult(res);
    } catch (err: any) {
      setProbeError(err.message || 'Falha ao testar leitor');
    } finally {
      setProbing(false);
    }
  };

  const handleOpenInNewTab = (url?: string) => {
    const targetUrl = url || probeResult?.chapterUrl;
    if (targetUrl) {
      void openExternalUrl(targetUrl);
    }
  };

  return (
    <div className="space-y-6 sm:space-y-8 min-w-0 animate-fade-in">

      {/* Header */}
      <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4 pb-5 sm:pb-6 border-b border-neutral-800">
        <div>
          <h1 className="text-lg sm:text-xl font-bold text-white tracking-tight">Diagnóstico de Fontes &amp; Leitor</h1>
          <p className="text-xs text-neutral-400 mt-1">
            Saúde dos adaptadores, verificação de páginas, cache local e proteção do proxy
          </p>
        </div>

        <div className="flex flex-wrap gap-2">
          {onOpenSources && (
            <button
              type="button"
              onClick={onOpenSources}
              className="px-3 min-h-[42px] sm:min-h-0 sm:py-1.5 text-xs font-semibold text-neutral-100 bg-amber-400/10 hover:bg-amber-400/20 rounded-lg border border-amber-400/20"
            >
              Supported sources
            </button>
          )}
          <button
            type="button"
            onClick={loadData}
            disabled={loading}
            className="flex items-center gap-1.5 px-3 min-h-[42px] sm:min-h-0 sm:py-1.5 text-xs font-semibold text-white bg-neutral-800 hover:bg-neutral-700 rounded-lg border border-neutral-700 transition-colors shrink-0"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            <span>Atualizar Diagnóstico</span>
          </button>
        </div>
      </div>

      {/* Reader Image Cache Management (Mobile Storage Optimization) */}
      {cacheStats && (
        <div className="p-4 sm:p-5 rounded-2xl bg-neutral-900/70 border border-neutral-800 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
          <div className="flex items-start gap-3">
            <div className="w-9 h-9 rounded-xl bg-amber-400/10 border border-amber-400/20 flex items-center justify-center text-amber-400 shrink-0">
              <HardDrive className="w-4 h-4" />
            </div>
            <div>
              <h2 className="text-sm font-bold text-white">Cache Local de Páginas do Reader</h2>
              <p className="text-xs text-neutral-400 mt-0.5">
                <span className="font-mono tabular-nums text-neutral-200">{cacheStats.entryCount}</span> páginas em cache ·{' '}
                <span className="font-mono tabular-nums text-amber-400">{formatMegabytes(cacheStats.totalBytes)}</span> de{' '}
                <span className="font-mono tabular-nums">{formatMegabytes(cacheStats.maxBytes)}</span>
              </p>
            </div>
          </div>

          <button
            type="button"
            onClick={handleClearCache}
            disabled={clearingCache || cacheStats.entryCount === 0}
            className="w-full sm:w-auto min-h-[44px] sm:min-h-0 px-3.5 sm:py-2 text-xs font-semibold text-neutral-200 bg-neutral-800 hover:bg-neutral-700 disabled:opacity-40 rounded-lg border border-neutral-700 flex items-center justify-center gap-1.5 shrink-0"
          >
            {clearingCache ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Trash2 className="w-3.5 h-3.5 text-rose-400" />}
            <span>Limpar Cache de Imagens</span>
          </button>
        </div>
      )}

      {/* Reader Health Verifier */}
      <div className="p-4 sm:p-6 rounded-2xl bg-neutral-900/80 border border-neutral-800 space-y-5">
        <div className="flex items-start gap-2.5">
          <div className="w-8 h-8 rounded-lg bg-amber-400/10 border border-amber-400/20 flex items-center justify-center text-amber-400 shrink-0">
            <BookOpen className="w-4 h-4" />
          </div>
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-sm font-bold text-white">Reader Integrity Check</h2>
              <span className="text-[10px] uppercase font-bold tracking-wider px-2 py-0.5 rounded bg-amber-400/10 text-amber-400 border border-amber-400/20">
                MangaX Engine
              </span>
            </div>
            <p className="text-xs text-neutral-400 mt-0.5">
              Verifica o adaptador registrado para uma URL de capítulo e testa o proxy de imagens.
            </p>
          </div>
        </div>

        {/* Input & Selector Form */}
        <form onSubmit={handleProbeReader} className="space-y-3">
          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <div className="sm:col-span-2">
              <label className="block text-[11px] font-semibold text-neutral-400 mb-1">
                URL do Capítulo ou MangaDex UUID / ID
              </label>
              <input
                type="text"
                placeholder="https://mangadex.org/chapter/..."
                value={probeUrl}
                onChange={(e) => {
                  setProbeUrl(e.target.value);
                  if (e.target.value) setSelectedMangaId('');
                }}
                className="w-full bg-neutral-950 border border-neutral-800 rounded-lg px-3.5 py-2.5 sm:py-2 text-base sm:text-xs text-white placeholder-neutral-500 focus:outline-none focus:border-amber-400"
              />
            </div>

            <div>
              <label className="block text-[11px] font-semibold text-neutral-400 mb-1">
                Ou Selecione da Biblioteca
              </label>
              <select
                value={selectedMangaId}
                onChange={(e) => {
                  setSelectedMangaId(e.target.value);
                  if (e.target.value) setProbeUrl('');
                }}
                className="w-full bg-neutral-950 border border-neutral-800 rounded-lg px-3 py-2.5 sm:py-2 text-base sm:text-xs text-white focus:outline-none focus:border-amber-400"
              >
                <option value="">-- Selecionar obra salva --</option>
                {mangas.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.title} ({m.type.toUpperCase()})
                  </option>
                ))}
              </select>
            </div>
          </div>

          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 pt-1">
            <div className="flex items-center gap-2 text-xs text-neutral-400">
              <Sparkles className="w-3.5 h-3.5 text-amber-400 shrink-0" />
              <span>Heurística adaptativa de HTML ativa por padrão</span>
            </div>

            <button
              type="submit"
              disabled={probing}
              className="w-full sm:w-auto px-4 min-h-[44px] sm:min-h-0 sm:py-2 text-xs font-semibold text-neutral-950 bg-amber-400 hover:bg-amber-300 disabled:opacity-50 rounded-lg transition-colors flex items-center justify-center gap-1.5 shrink-0"
            >
              {probing ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Zap className="w-3.5 h-3.5" />}
              <span>{probing ? 'Diagnosticando...' : 'Verificar Funcionamento do Reader'}</span>
            </button>
          </div>
        </form>

        {/* Error message */}
        {probeError && (
          <div className="p-3.5 rounded-xl bg-rose-500/10 border border-rose-500/20 text-xs text-rose-300 flex items-start gap-2.5">
            <AlertCircle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <div className="space-y-1 min-w-0">
              <p className="font-semibold">Falha na verificação do leitor</p>
              <p className="text-neutral-400 break-words">{probeError}</p>
            </div>
          </div>
        )}

        {/* Probe Diagnostic Card Result */}
        {probeResult && (
          <div className="p-4 rounded-xl bg-neutral-950 border border-neutral-800 space-y-4">
            <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 pb-3 border-b border-neutral-800">
              <div className="flex items-start gap-2.5 min-w-0">
                <span className={`w-2.5 h-2.5 mt-1 rounded-full shrink-0 ${probeResult.ok ? 'bg-emerald-500' : 'bg-rose-500'}`} />
                <div className="min-w-0">
                  <h3 className="text-xs font-bold text-white break-words">
                    {probeResult.chapterTitle || 'Capítulo Analisado'}
                    {probeResult.mangaTitle && (
                      <span className="text-neutral-400 font-normal"> ({probeResult.mangaTitle})</span>
                    )}
                  </h3>
                  <p className="text-[11px] text-neutral-400 mt-0.5">
                    Fonte: <span className="text-neutral-200 font-medium">{probeResult.sourceName}</span> ·{' '}
                    <span className={`font-semibold ${probeResult.ok ? 'text-emerald-400' : 'text-rose-400'}`}>
                      {probeResult.ok ? 'Totalmente Operacional' : 'Incompatível / Parcial'}
                    </span>
                  </p>
                </div>
              </div>

              {probeResult.chapterUrl && (
                <button
                  type="button"
                  onClick={() => handleOpenInNewTab()}
                  className="w-full sm:w-auto flex items-center justify-center gap-1.5 px-3 min-h-[40px] sm:min-h-0 sm:py-1.5 text-xs font-semibold text-neutral-200 bg-neutral-800 hover:bg-neutral-700 hover:text-white rounded-lg border border-neutral-700 transition-colors shrink-0"
                >
                  <ExternalLink className="w-3.5 h-3.5 text-amber-400" />
                  <span>Abrir na Fonte Original</span>
                </button>
              )}
            </div>

            {/* Diagnostic Metrics Grid */}
            <div className="grid grid-cols-2 sm:grid-cols-4 gap-3">
              <div className="p-3 bg-neutral-900 rounded-lg border border-neutral-800">
                <span className="text-[11px] text-neutral-400 block mb-0.5">Páginas Extraídas</span>
                <span className="text-sm font-bold font-mono text-white flex items-center gap-1.5">
                  <Layers className="w-3.5 h-3.5 text-amber-400" />
                  {probeResult.pagesCount} pág.
                </span>
              </div>

              <div className="p-3 bg-neutral-900 rounded-lg border border-neutral-800">
                <span className="text-[11px] text-neutral-400 block mb-0.5">Proxy de Imagens</span>
                <span className={`text-xs font-bold ${probeResult.proxyWorking ? 'text-emerald-400' : 'text-amber-400'}`}>
                  {probeResult.proxyWorking ? 'Ativo & OK' : 'Em Teste'}
                </span>
              </div>

              <div className="p-3 bg-neutral-900 rounded-lg border border-neutral-800">
                <span className="text-[11px] text-neutral-400 block mb-0.5">Latência</span>
                <span className="text-sm font-bold font-mono text-neutral-200">
                  {probeResult.latencyMs}ms
                </span>
              </div>

              <div className="p-3 bg-neutral-900 rounded-lg border border-neutral-800">
                <span className="text-[11px] text-neutral-400 block mb-0.5">Heurística</span>
                <span className="text-xs font-bold text-amber-400 flex items-center gap-1">
                  <Sparkles className="w-3 h-3" />
                  Ativa
                </span>
              </div>
            </div>

            {/* Diagnostic Message */}
            <div className={`p-3 rounded-lg text-xs flex flex-col sm:flex-row sm:items-center justify-between gap-2 ${
              probeResult.ok ? 'bg-emerald-500/10 text-emerald-300 border border-emerald-500/20' : 'bg-rose-500/10 text-rose-300 border border-rose-500/20'
            }`}>
              <div className="flex items-start gap-2">
                {probeResult.ok ? <Check className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" /> : <AlertCircle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />}
                <span>{probeResult.message}</span>
              </div>

              {!probeResult.ok && probeResult.chapterUrl && (
                <button
                  type="button"
                  onClick={() => handleOpenInNewTab()}
                  className="underline font-semibold text-amber-400 hover:text-amber-300 shrink-0 self-start sm:self-center"
                >
                  Abrir na fonte &rarr;
                </button>
              )}
            </div>

            {/* First Page Preview if available */}
            {probeResult.firstPagePreviewUrl && (
              <div className="p-3 bg-neutral-900 rounded-lg border border-neutral-800 flex items-center gap-3.5">
                <img
                  src={proxiedImageUrl(probeResult.firstPagePreviewUrl)}
                  alt="Prévia da página 1"
                  className="w-14 h-20 object-cover rounded bg-neutral-950 border border-neutral-800 shadow shrink-0"
                />
                <div className="text-xs space-y-1 min-w-0">
                  <span className="font-semibold text-white">Prévia da Página 1 renderizada com sucesso</span>
                  <p className="text-neutral-400">
                    O proxy do MangaX carregou a imagem sem bloqueio por CORS ou Referer.
                  </p>
                </div>
              </div>
            )}
          </div>
        )}
      </div>

      {/* Sources Health Cards */}
      <div className="space-y-4">
        <h2 className="text-sm font-bold text-white flex items-center gap-2">
          <Server className="w-4 h-4 text-amber-400" />
          <span>Status dos Motores de Fontes</span>
        </h2>

        <div className="grid grid-cols-1 md:grid-cols-3 gap-3 sm:gap-4">
          {data?.health.map((h) => (
            <div key={h.id} className="p-4 rounded-xl bg-neutral-900 border border-neutral-800 flex flex-col justify-between">
              <div>
                <div className="flex items-center justify-between gap-2">
                  <h3 className="text-xs font-bold text-white truncate">{h.name}</h3>
                  <span className={`text-[11px] font-semibold px-2 py-0.5 rounded shrink-0 ${
                    h.status === 'ok' ? 'bg-emerald-500/10 text-emerald-400' : h.status === 'registered' ? 'bg-sky-500/10 text-sky-300' : 'bg-rose-500/10 text-rose-400'
                  }`}>
                    {h.status.toUpperCase()}
                  </span>
                </div>
                <p className="text-[11px] text-neutral-400 mt-1">ID: <span className="font-mono text-neutral-300">{h.id}</span></p>
              </div>

              <div className="mt-4 pt-3 border-t border-neutral-800 flex items-center justify-between text-xs text-neutral-400">
                <span>Latência:</span>
                <span className="font-mono tabular-nums text-neutral-200 font-semibold">{h.latencyMs}ms</span>
              </div>
            </div>
          ))}
        </div>
      </div>

      {/* Security & Ad-Protection Telemetry */}
      <div className="p-4 sm:p-6 rounded-2xl bg-neutral-900/60 border border-neutral-800 space-y-4">
        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
          <div className="flex items-start gap-2.5">
            <ShieldCheck className="w-5 h-5 text-emerald-400 shrink-0 mt-0.5" />
            <div>
              <h2 className="text-sm font-bold text-white">Proteção contra Anúncios &amp; Pop-ups</h2>
              <p className="text-xs text-neutral-400">Intercepta e bloqueia redirecionamentos predatórios</p>
            </div>
          </div>
          <div className="flex sm:flex-col items-baseline sm:items-end justify-between sm:justify-center gap-2 pt-2 sm:pt-0 border-t sm:border-t-0 border-neutral-800">
            <span className="text-xs text-neutral-400">Ameaças neutralizadas:</span>
            <p className="text-lg font-bold font-mono text-emerald-400">{data?.security.totalBlocked || 0}</p>
          </div>
        </div>

        <div className="pt-2">
          <h3 className="text-xs font-semibold text-neutral-300 mb-2">Últimos Eventos Bloqueados</h3>
          <div className="md:max-h-48 md:overflow-y-auto space-y-1.5 bg-neutral-950 p-3 rounded-xl border border-neutral-800 text-xs font-mono">
            {data?.security.recentLogs && data.security.recentLogs.length > 0 ? (
              data.security.recentLogs.map((log, i) => (
                <div key={i} className="flex flex-col sm:flex-row sm:items-center justify-between gap-1 sm:gap-4 text-neutral-400 py-1.5 border-b border-neutral-800/50 last:border-0">
                  <span className="text-rose-400 shrink-0">[BLOQUEADO]</span>
                  <span className="break-all sm:truncate flex-1 text-neutral-300">{log.url}</span>
                  <span className="text-neutral-500 shrink-0">{log.reason}</span>
                </div>
              ))
            ) : (
              <div className="text-neutral-500 text-center py-4 text-xs font-sans">
                Nenhum redirecionamento invasivo detectado recentemente. O leitor está seguro.
              </div>
            )}
          </div>
        </div>
      </div>

      {/* Live source adapter check */}
      <div className="p-4 sm:p-6 rounded-2xl bg-neutral-900/60 border border-neutral-800 space-y-4">
        <div className="flex items-center gap-2">
          <Terminal className="w-4 h-4 text-amber-400" />
          <h2 className="text-sm font-bold text-white">Source Adapter Check</h2>
        </div>
        <p className="text-xs text-neutral-400">
          Teste metadados, capítulos e páginas de amostra para uma URL suportada.
        </p>

        <form onSubmit={handleTestUrl} className="flex flex-col sm:flex-row gap-2">
          <input
            type="text"
            required
            placeholder="Cole a URL de um mangá ou UUID do MangaDex"
            value={testUrl}
            onChange={(e) => setTestUrl(e.target.value)}
            className="flex-1 bg-neutral-950 border border-neutral-800 rounded-lg px-3.5 py-2.5 sm:py-2 text-base sm:text-xs text-white placeholder-neutral-500 focus:outline-none focus:border-amber-400"
          />
          <button
            type="submit"
            disabled={testing}
            className="px-4 min-h-[44px] sm:min-h-0 sm:py-2 text-xs font-semibold text-neutral-950 bg-amber-400 hover:bg-amber-300 disabled:opacity-50 rounded-lg transition-colors flex items-center justify-center gap-1.5 shrink-0"
          >
            {testing ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Globe className="w-3.5 h-3.5" />}
            <span>Testar Extração</span>
          </button>
        </form>

        {testError && (
          <div className="p-3 rounded-xl bg-rose-500/10 border border-rose-500/20 text-xs text-rose-300 flex items-start gap-2">
            <AlertCircle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span className="break-words">{testError}</span>
          </div>
        )}

        {testResult && (
          <div className="p-4 rounded-xl bg-neutral-950 border border-neutral-800 text-xs space-y-2">
            <div className="flex items-center gap-2 text-emerald-400 font-semibold">
              <Check className="w-4 h-4" />
              <span>Adapter check completed: {testResult.sourceName}</span>
            </div>
            <pre className="p-3 bg-neutral-900 rounded-lg text-neutral-300 overflow-x-auto touch-scroll-x text-[11px] font-mono">
              {JSON.stringify(testResult.metadata, null, 2)}
            </pre>
          </div>
        )}
      </div>

    </div>
  );
};

