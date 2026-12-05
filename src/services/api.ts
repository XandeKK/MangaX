import { invoke, isTauri } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import {
  Manga,
  Source,
  Chapter,
  ReaderPreferences,
  NotificationItem,
  CheckLog,
  MonitoringStatus,
  SyncStatusResponse,
  DiscoveredPeer,
  PairedDeviceInfo,
  SyncRunSummary,
  SyncHistoryEntry,
} from '../types';

const LOCAL_COVER_URL_PATTERN = /^\/api\/covers\/([a-z0-9][a-z0-9_-]*\.webp)$/i;

function getCustomProtocolBase(): string {
  if (typeof navigator !== 'undefined' && /windows|android/i.test(navigator.userAgent)) {
    return 'http://mangax.localhost';
  }
  return 'mangax://localhost';
}

export function isMobilePlatform(): boolean {
  if (typeof navigator === 'undefined') return false;
  const ua = navigator.userAgent || '';
  return (
    /android|iphone|ipad|ipod/i.test(ua) ||
    (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1)
  );
}

export function isDesktopApp(): boolean {
  return isTauri();
}

export function isNativeApp(): boolean {
  return isTauri();
}

export function proxiedImageUrl(rawUrl: string | null | undefined): string {
  if (!rawUrl) return '';
  const trimmed = rawUrl.trim();
  const base = getCustomProtocolBase();

  const localMatch = trimmed.match(LOCAL_COVER_URL_PATTERN);
  if (localMatch) {
    return isTauri() ? `${base}/covers/${localMatch[1]}` : trimmed;
  }

  try {
    const url = new URL(trimmed);
    if (!['http:', 'https:'].includes(url.protocol)) return '';
    return `${base}/proxy?url=${encodeURIComponent(url.href)}`;
  } catch {
    return '';
  }
}

export async function openExternalUrl(rawUrl: string): Promise<void> {
  const trimmed = rawUrl.trim();
  if (!trimmed) return;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return;
  }
  if (!['http:', 'https:'].includes(parsed.protocol)) {
    throw new Error('Somente URLs HTTP e HTTPS podem ser abertas externamente.');
  }
  if (isTauri()) {
    await openUrl(parsed.href);
  }
}

function pickImageViaBrowserInput(): Promise<Uint8Array | null> {
  return new Promise((resolve, reject) => {
    const input = document.createElement('input');
    input.type = 'file';
    input.accept = 'image/png,image/jpeg,image/webp,image/gif,image/bmp,image/*';
    input.style.display = 'none';

    const cleanup = () => {
      if (input.parentNode) input.parentNode.removeChild(input);
    };

    input.onchange = async () => {
      try {
        const file = input.files?.[0];
        cleanup();
        if (!file) {
          resolve(null);
          return;
        }
        const buffer = await file.arrayBuffer();
        resolve(new Uint8Array(buffer));
      } catch (err) {
        cleanup();
        reject(err);
      }
    };

    input.oncancel = () => {
      cleanup();
      resolve(null);
    };

    document.body.appendChild(input);
    input.click();
  });
}

export async function pickLocalCoverImage(): Promise<string | null> {
  if (!isTauri()) {
    throw new Error('A seleção de arquivo local está disponível apenas no aplicativo nativo.');
  }

  // On Android/iOS, native photo/gallery pickers return content URIs rather than direct filesystem paths;
  // read the selected image bytes in the WebView and hand them to Rust for Lanczos3 WebP resizing.
  if (isMobilePlatform()) {
    const bytes = await pickImageViaBrowserInput();
    if (!bytes || bytes.length === 0) return null;
    const res = await invoke<{ coverUrl: string }>('import_local_cover_bytes', {
      bytes: Array.from(bytes),
    });
    return res.coverUrl;
  }

  const selected = await open({
    multiple: false,
    directory: false,
    title: 'Selecionar imagem de capa',
    filters: [
      {
        name: 'Imagens',
        extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp'],
      },
    ],
  });

  if (!selected || Array.isArray(selected)) {
    return null;
  }

  const res = await invoke<{ coverUrl: string }>('import_local_cover', {
    filePath: selected,
  });
  return res.coverUrl;
}

function normalizeError(err: unknown, fallback: string): Error {
  if (err instanceof Error) return err;
  if (typeof err === 'string' && err.trim()) return new Error(err);
  if (err && typeof err === 'object' && 'message' in err && typeof (err as any).message === 'string') {
    return new Error((err as any).message);
  }
  return new Error(fallback);
}

async function callCommand<T>(command: string, args?: Record<string, unknown>, fallback = 'Erro interno'): Promise<T> {
  if (!isTauri()) {
    throw new Error(
      'Backend desktop Tauri não detectado. Execute o aplicativo nativo com "npm run tauri dev".'
    );
  }
  try {
    return await invoke<T>(command, args);
  } catch (err) {
    throw normalizeError(err, fallback);
  }
}

export const api = {
  // Manga commands
  async getMangas(params?: {
    type?: string;
    status?: string;
    search?: string;
    sort?: string;
  }): Promise<Manga[]> {
    return callCommand<Manga[]>(
      'list_mangas',
      {
        filter: {
          type: params?.type && params.type !== 'all' ? params.type : undefined,
          status: params?.status && params.status !== 'all' ? params.status : undefined,
          search: params?.search || undefined,
          sort: params?.sort || undefined,
        },
      },
      'Falha ao listar obras'
    );
  },

  async getManga(id: string): Promise<{
    manga: Manga;
    sources: Source[];
    chapters: Chapter[];
    preferences: ReaderPreferences;
  }> {
    return callCommand('get_manga', { id }, 'Falha ao obter detalhes da obra');
  },

  async createManga(data: {
    url?: string;
    title?: string;
    description?: string;
    coverUrl?: string;
    type?: string;
    status?: string;
    author?: string;
    artist?: string;
    genres?: string[];
    altTitles?: string[];
  }): Promise<{ id: string; title: string; chaptersCount: number; existing?: boolean }> {
    return callCommand('create_manga', { input: data }, 'Erro ao cadastrar obra');
  },

  async updateManga(id: string, data: Partial<Manga> & { coverUrl?: string }): Promise<void> {
    await callCommand(
      'update_manga',
      {
        id,
        input: {
          title: data.title,
          description: data.description,
          coverUrl: data.coverUrl !== undefined ? data.coverUrl : data.cover_url,
          type: data.type,
          status: data.status,
          author: data.author,
          artist: data.artist,
          genres: data.genres,
          altTitles: data.alt_titles,
        },
      },
      'Erro ao atualizar obra'
    );
  },

  async deleteManga(id: string): Promise<void> {
    await callCommand('delete_manga', { id }, 'Erro ao excluir obra');
  },

  async refreshManga(id: string): Promise<{
    checkedCount: number;
    newChaptersCount: number;
    errors: string[];
  }> {
    return callCommand('refresh_manga', { id }, 'Erro ao atualizar capítulos da obra');
  },

  // Sources commands
  async addSource(
    mangaId: string,
    data: { name?: string; url: string; checkInterval?: number }
  ): Promise<void> {
    await callCommand('add_source', { mangaId, input: data }, 'Erro ao adicionar fonte');
  },

  async deleteSource(sourceId: string): Promise<void> {
    await callCommand('delete_source', { id: sourceId }, 'Erro ao remover fonte');
  },

  async previewUrl(url: string): Promise<{
    metadata: any;
    sourceName: string;
    sourceId: string;
    chaptersCount: number;
    health: Record<string, string>;
    warnings: string[];
  }> {
    return callCommand('preview_url', { url }, 'Erro ao extrair prévia da URL');
  },

  async searchMangaDex(query: string): Promise<
    {
      id: string;
      title: string;
      description: string;
      coverUrl: string;
      type: string;
      url: string;
    }[]
  > {
    return callCommand('search_mangadex', { query }, 'Não foi possível conectar ao MangaDex para busca.');
  },

  // Reading progress
  async setChapterRead(
    chapterId: string,
    isRead?: boolean,
    lastPageRead?: number
  ): Promise<{ isRead: boolean; unreadCount: number }> {
    return callCommand(
      'set_chapter_read',
      { id: chapterId, isRead, lastPageRead },
      'Erro ao alterar status do capítulo'
    );
  },

  async markPreviousAsRead(chapterId: string): Promise<{ success: boolean; unreadCount: number }> {
    return callCommand(
      'mark_previous_as_read',
      { id: chapterId },
      'Erro ao marcar capítulos anteriores'
    );
  },

  async updatePreferences(
    mangaId: string,
    preferences: Partial<ReaderPreferences>
  ): Promise<void> {
    await callCommand(
      'update_preferences',
      {
        mangaId,
        input: {
          readingMode: preferences.reading_mode,
          direction: preferences.direction,
          nightFilter: preferences.night_filter,
          scrollSnap:
            preferences.scroll_snap !== undefined ? Boolean(preferences.scroll_snap) : undefined,
          fitMode: preferences.fit_mode,
          autoMarkRead:
            preferences.auto_mark_read !== undefined
              ? Boolean(preferences.auto_mark_read)
              : undefined,
          lastPage: preferences.last_page,
        },
      },
      'Erro ao salvar preferências do reader'
    );
  },

  // Reader pages & covers
  async getChapterPages(chapterId: string): Promise<{
    chapter: Chapter;
    manga: Manga;
    preferences: ReaderPreferences;
    pages: { index: number; url: string; width?: number; height?: number }[];
    nextChapter: { id: string; chapter_number: number | null; chapter_number_text: string } | null;
    prevChapter: { id: string; chapter_number: number | null; chapter_number_text: string } | null;
  }> {
    return callCommand('get_chapter_pages', { id: chapterId }, 'Falha ao carregar páginas do capítulo');
  },

  async probeReader(data: { chapterId?: string; url?: string }): Promise<{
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
  }> {
    return callCommand('probe_reader', { input: data }, 'Falha ao testar leitor');
  },

  async syncLocalCovers(): Promise<{ migrated: number; skipped: number; failed: number }> {
    return callCommand('sync_local_covers', undefined, 'Falha ao sincronizar capas locais');
  },

  async getCacheStats(): Promise<{ entryCount: number; totalBytes: number; maxBytes: number }> {
    return callCommand('get_cache_stats', undefined, 'Falha ao consultar cache de páginas');
  },

  async clearPageCache(): Promise<number> {
    return callCommand('clear_page_cache', undefined, 'Falha ao limpar cache de páginas');
  },

  // Monitoring
  async getMonitorStatus(): Promise<MonitoringStatus> {
    return callCommand('get_monitor_status', undefined, 'Erro ao consultar status do monitor');
  },

  async runMonitor(): Promise<{
    checkedCount: number;
    newChaptersCount: number;
    errors: string[];
  }> {
    return callCommand('run_monitor', undefined, 'Erro ao disparar verificação');
  },

  async getMonitorLogs(): Promise<CheckLog[]> {
    return callCommand('get_monitor_logs', undefined, 'Erro ao obter logs');
  },

  async updateMonitorConfig(data: {
    intervalMinutes: number;
    concurrency: number;
    notificationsEnabled: boolean;
  }): Promise<void> {
    await callCommand(
      'update_monitor_config',
      { input: data },
      'Erro ao atualizar configurações do monitor'
    );
  },

  // Notifications
  async getNotifications(): Promise<NotificationItem[]> {
    if (!isTauri()) return [];
    try {
      return await invoke<NotificationItem[]>('get_notifications');
    } catch {
      return [];
    }
  },

  async markNotificationRead(id: string): Promise<void> {
    await callCommand('mark_notification_read', { id }, 'Erro ao marcar notificação como lida');
  },

  async clearNotifications(): Promise<void> {
    await callCommand('clear_notifications', undefined, 'Erro ao limpar notificações');
  },

  // Diagnostic
  async getDiagnostics(): Promise<{
    health: {
      id: string;
      name: string;
      status: 'ok' | 'degraded' | 'offline' | 'registered';
      latencyMs: number;
      error?: string;
    }[];
    security: {
      totalBlocked: number;
      recentLogs: { timestamp: number; url: string; reason: string }[];
    };
  }> {
    return callCommand('get_diagnostics', undefined, 'Erro ao obter diagnóstico');
  },

  async getRegisteredSources(): Promise<
    { id: string; name: string; domains: string[]; allowSubdomains: boolean }[]
  > {
    const result = await callCommand<{
      sources: { id: string; name: string; domains: string[]; allowSubdomains: boolean }[];
    }>('get_registered_sources', undefined, 'Could not load registered source adapters.');
    return result.sources;
  },

  // Local Network Bidirectional Sync (P2P LAN)
  async getSyncStatus(): Promise<SyncStatusResponse> {
    return callCommand('get_sync_status', undefined, 'Erro ao consultar status da sincronização local');
  },

  async startSyncHost(port?: number): Promise<SyncStatusResponse> {
    return callCommand('start_sync_host', { port }, 'Erro ao iniciar servidor local de sincronização');
  },

  async stopSyncHost(): Promise<SyncStatusResponse> {
    return callCommand('stop_sync_host', undefined, 'Erro ao parar servidor local de sincronização');
  },

  async refreshPairingToken(): Promise<SyncStatusResponse> {
    return callCommand('refresh_pairing_token', undefined, 'Erro ao gerar novo código de pareamento');
  },

  async discoverSyncPeers(): Promise<DiscoveredPeer[]> {
    return callCommand('discover_sync_peers', undefined, 'Erro ao buscar dispositivos na rede local');
  },

  async pairWithDevice(input: {
    host: string;
    port: number;
    token: string;
    expectedDeviceId?: string;
  }): Promise<PairedDeviceInfo> {
    return callCommand('pair_with_device', { input }, 'Erro ao parear com o dispositivo');
  },

  async syncWithDevice(
    deviceId: string,
    host?: string,
    port?: number
  ): Promise<SyncRunSummary> {
    return callCommand(
      'sync_with_device',
      { deviceId, host, port },
      'Erro ao sincronizar com o dispositivo'
    );
  },

  async removePairedDevice(deviceId: string): Promise<void> {
    await callCommand('remove_paired_device', { deviceId }, 'Erro ao revogar dispositivo pareado');
  },

  async updateSyncSettings(input: {
    deviceName?: string;
    autoSyncEnabled?: boolean;
    syncPort?: number;
    peerAutoSync?: { deviceId: string; enabled: boolean };
  }): Promise<SyncStatusResponse> {
    return callCommand('update_sync_settings', { input }, 'Erro ao salvar configurações de sincronização');
  },

  async getSyncHistory(): Promise<SyncHistoryEntry[]> {
    return callCommand('get_sync_history', undefined, 'Erro ao carregar histórico de sincronização');
  },
};
