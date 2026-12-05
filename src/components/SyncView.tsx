import React, { useCallback, useEffect, useRef, useState } from 'react';
import QRCode from 'qrcode';
import jsQR from 'jsqr';
import { listen } from '@tauri-apps/api/event';
import {
  Camera,
  Check,
  CheckCircle2,
  Copy,
  Edit3,
  KeyRound,
  Laptop,
  Loader2,
  Power,
  QrCode,
  Radio,
  RefreshCw,
  ShieldCheck,
  Smartphone,
  Trash2,
  Upload,
  Wifi,
  AlertTriangle,
  Clock,
  X,
} from 'lucide-react';
import { api, isNativeApp } from '../services/api';
import {
  DiscoveredPeer,
  PairedDeviceInfo,
  SyncHistoryEntry,
  SyncProgressEvent,
  SyncRunSummary,
  SyncStatusResponse,
} from '../types';
import {
  encodePairingQrPayload,
  formatCountdown,
  formatSyncTimestamp,
  parsePairingQrPayload,
} from '../utils/syncQr';

interface SyncViewProps {
  onSyncCompleted?: () => void;
}

type ConnectMode = 'qr' | 'discover' | 'manual';

export const SyncView: React.FC<SyncViewProps> = ({ onSyncCompleted }) => {
  const [status, setStatus] = useState<SyncStatusResponse | null>(null);
  const [history, setHistory] = useState<SyncHistoryEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  // Host & QR state
  const [hostBusy, setHostBusy] = useState(false);
  const [qrDataUrl, setQrDataUrl] = useState<string | null>(null);
  const [countdownText, setCountdownText] = useState<string>('05:00');
  const [copiedField, setCopiedField] = useState<string | null>(null);

  // Device settings inline edit
  const [editingName, setEditingName] = useState(false);
  const [deviceNameDraft, setDeviceNameDraft] = useState('');
  const [savingSettings, setSavingSettings] = useState(false);

  // Connect & Pair state
  const [connectMode, setConnectMode] = useState<ConnectMode>('qr');
  const [manualHost, setManualHost] = useState('');
  const [manualPort, setManualPort] = useState('47831');
  const [manualToken, setManualToken] = useState('');
  const [pastePayload, setPastePayload] = useState('');
  const [pairingBusy, setPairingBusy] = useState(false);

  // Camera QR Scanner state
  const [cameraActive, setCameraActive] = useState(false);
  const [cameraError, setCameraError] = useState<string | null>(null);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const streamRef = useRef<MediaStream | null>(null);
  const scanTimerRef = useRef<number | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  // LAN Discovery state
  const [discovering, setDiscovering] = useState(false);
  const [discoveredPeers, setDiscoveredPeers] = useState<DiscoveredPeer[]>([]);

  // Paired devices interaction state
  const [syncingPeerId, setSyncingPeerId] = useState<string | null>(null);
  const [progress, setProgress] = useState<SyncProgressEvent | null>(null);
  const [confirmRemoveId, setConfirmRemoveId] = useState<string | null>(null);
  const [editingPeerIpId, setEditingPeerIpId] = useState<string | null>(null);
  const [peerIpDraft, setPeerIpDraft] = useState('');
  const [peerPortDraft, setPeerPortDraft] = useState('47831');

  const loadAll = useCallback(async () => {
    try {
      setError(null);
      const [st, hist] = await Promise.all([api.getSyncStatus(), api.getSyncHistory()]);
      setStatus(st);
      setHistory(hist);
      setDeviceNameDraft(st.device.deviceName);
      if (st.activeProgress) {
        setProgress(st.activeProgress);
      }
    } catch (err: any) {
      setError(err?.message || 'Não foi possível carregar o status de sincronização.');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  // Listen for live Tauri sync events (progress, completion, incoming pairing)
  useEffect(() => {
    if (!isNativeApp()) return;
    const unlisteners: Array<() => void> = [];

    listen<SyncProgressEvent>('sync-progress', (event) => {
      setProgress(event.payload);
    })
      .then((fn) => unlisteners.push(fn))
      .catch(() => {});

    listen<SyncRunSummary>('sync-completed', (event) => {
      const s = event.payload;
      setProgress(null);
      setSyncingPeerId(null);
      setNotice(
        `Sincronização com ${s.peerName} concluída (${s.receivedCount} recebidos, ${s.sentCount} enviados, ${s.mergedCount} aplicados${
          s.coversTransferred > 0 ? `, ${s.coversTransferred} capa(s)` : ''
        }).`
      );
      void loadAll();
      onSyncCompleted?.();
    })
      .then((fn) => unlisteners.push(fn))
      .catch(() => {});

    listen<string>('sync-paired', () => {
      setNotice('Novo dispositivo pareado com sucesso!');
      void loadAll();
    })
      .then((fn) => unlisteners.push(fn))
      .catch(() => {});

    return () => {
      unlisteners.forEach((fn) => fn());
    };
  }, [loadAll, onSyncCompleted]);

  // Generate offline QR code data URL whenever active pairing session updates
  useEffect(() => {
    if (!status?.isHosting || !status.pairing) {
      setQrDataUrl(null);
      return;
    }
    const payloadStr = encodePairingQrPayload(status.pairing);
    let cancelled = false;
    QRCode.toDataURL(payloadStr, {
      errorCorrectionLevel: 'M',
      margin: 2,
      width: 240,
      color: {
        dark: '#0A0A0A',
        light: '#FFFFFF',
      },
    })
      .then((url) => {
        if (!cancelled) setQrDataUrl(url);
      })
      .catch(() => {
        if (!cancelled) setQrDataUrl(null);
      });
    return () => {
      cancelled = true;
    };
  }, [status?.isHosting, status?.pairing]);

  // Update QR expiration countdown every second
  useEffect(() => {
    const expiresAt = status?.pairing?.expiresAt;
    if (!expiresAt) return;
    const tick = () => {
      setCountdownText(formatCountdown(expiresAt));
      if (Date.now() >= expiresAt) {
        void loadAll();
      }
    };
    tick();
    const timer = window.setInterval(tick, 1000);
    return () => window.clearInterval(timer);
  }, [status?.pairing?.expiresAt, loadAll]);

  const stopCameraScanner = useCallback(() => {
    if (scanTimerRef.current !== null) {
      window.clearInterval(scanTimerRef.current);
      scanTimerRef.current = null;
    }
    if (streamRef.current) {
      streamRef.current.getTracks().forEach((t) => t.stop());
      streamRef.current = null;
    }
    if (videoRef.current) {
      videoRef.current.srcObject = null;
    }
    setCameraActive(false);
  }, []);

  useEffect(() => {
    return () => stopCameraScanner();
  }, [stopCameraScanner]);

  const copyText = async (label: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedField(label);
      window.setTimeout(() => setCopiedField((prev) => (prev === label ? null : prev)), 1800);
    } catch {
      setError('Não foi possível copiar para a área de transferência.');
    }
  };

  // ==================== HOST CONTROLS ====================

  const handleToggleHost = async () => {
    if (!status) return;
    setHostBusy(true);
    setError(null);
    setNotice(null);
    try {
      const updated = status.isHosting
        ? await api.stopSyncHost()
        : await api.startSyncHost(status.device.syncPort);
      setStatus(updated);
    } catch (err: any) {
      setError(err?.message || 'Erro ao alterar estado do servidor local.');
    } finally {
      setHostBusy(false);
    }
  };

  const handleRefreshToken = async () => {
    setHostBusy(true);
    setError(null);
    try {
      const updated = await api.refreshPairingToken();
      setStatus(updated);
      setNotice('Novo código de pareamento e QR Code gerados (válidos por 5 minutos).');
    } catch (err: any) {
      setError(err?.message || 'Erro ao gerar novo código.');
    } finally {
      setHostBusy(false);
    }
  };

  // ==================== SETTINGS ====================

  const handleSaveDeviceName = async () => {
    const trimmed = deviceNameDraft.trim();
    if (!trimmed) return;
    setSavingSettings(true);
    setError(null);
    try {
      const updated = await api.updateSyncSettings({ deviceName: trimmed });
      setStatus(updated);
      setEditingName(false);
    } catch (err: any) {
      setError(err?.message || 'Falha ao salvar nome do dispositivo.');
    } finally {
      setSavingSettings(false);
    }
  };

  const handleToggleGlobalAutoSync = async () => {
    if (!status) return;
    setSavingSettings(true);
    setError(null);
    try {
      const updated = await api.updateSyncSettings({
        autoSyncEnabled: !status.device.autoSyncEnabled,
      });
      setStatus(updated);
    } catch (err: any) {
      setError(err?.message || 'Falha ao atualizar Auto-Sync.');
    } finally {
      setSavingSettings(false);
    }
  };

  const handleTogglePeerAutoSync = async (peer: PairedDeviceInfo) => {
    setError(null);
    try {
      const updated = await api.updateSyncSettings({
        peerAutoSync: { deviceId: peer.deviceId, enabled: !peer.autoSyncEnabled },
      });
      setStatus(updated);
    } catch (err: any) {
      setError(err?.message || 'Falha ao atualizar Auto-Sync do dispositivo.');
    }
  };

  // ==================== PAIRING (QR / CAMERA / PHOTO / MANUAL) ====================

  const pairFromParsedPayload = useCallback(
    async (rawText: string) => {
      setPairingBusy(true);
      setError(null);
      setNotice(null);
      try {
        const parsed = parsePairingQrPayload(rawText);
        let lastErr: string | null = null;
        let paired: PairedDeviceInfo | null = null;

        for (const candidateHost of parsed.hosts) {
          try {
            paired = await api.pairWithDevice({
              host: candidateHost,
              port: parsed.port,
              token: parsed.token,
              expectedDeviceId: parsed.deviceId,
            });
            break;
          } catch (err: any) {
            lastErr = err?.message || 'Falha ao conectar no IP informado.';
          }
        }

        if (!paired) {
          throw new Error(lastErr || 'Não foi possível alcançar o dispositivo anfitrião na rede local.');
        }

        stopCameraScanner();
        setPastePayload('');
        setNotice(
          `Dispositivo "${paired.deviceName}" pareado (impressão digital ${paired.keyFingerprint}). Iniciando primeira sincronização...`
        );
        await loadAll();

        // Trigger initial bidirectional sync immediately after pairing
        setSyncingPeerId(paired.deviceId);
        try {
          const summary = await api.syncWithDevice(
            paired.deviceId,
            paired.lastHost || undefined,
            paired.lastPort || undefined
          );
          setNotice(
            `Pareamento e sincronização inicial concluídos com ${summary.peerName}! (${summary.receivedCount} recebidos, ${summary.sentCount} enviados).`
          );
          onSyncCompleted?.();
        } catch (syncErr: any) {
          setError(
            `Pareado com sucesso, mas a sincronização inicial falhou: ${syncErr?.message || 'erro de rede'}. Você pode clicar em "Sincronizar Agora".`
          );
        } finally {
          setSyncingPeerId(null);
          await loadAll();
        }
      } catch (err: any) {
        setError(err?.message || 'Falha no pareamento.');
      } finally {
        setPairingBusy(false);
      }
    },
    [loadAll, onSyncCompleted, stopCameraScanner]
  );

  const startCameraScanner = async () => {
    setCameraError(null);
    setError(null);
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) {
      setCameraError(
        'A câmera ao vivo não está disponível neste WebView. Use "Ler QR por Foto / Câmera" abaixo ou o modo Manual.'
      );
      return;
    }

    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: { ideal: 'environment' } },
        audio: false,
      });
      streamRef.current = stream;
      setCameraActive(true);

      // Wait a tick for the video element to mount
      window.setTimeout(() => {
        const video = videoRef.current;
        if (!video) return;
        video.srcObject = stream;
        video.setAttribute('playsinline', 'true');
        void video.play().catch(() => {});

        scanTimerRef.current = window.setInterval(() => {
          const v = videoRef.current;
          const c = canvasRef.current;
          if (!v || !c || v.readyState < 2 || v.videoWidth === 0) return;
          c.width = v.videoWidth;
          c.height = v.videoHeight;
          const ctx = c.getContext('2d', { willReadFrequently: true });
          if (!ctx) return;
          ctx.drawImage(v, 0, 0, c.width, c.height);
          const imageData = ctx.getImageData(0, 0, c.width, c.height);
          const code = jsQR(imageData.data, imageData.width, imageData.height, {
            inversionAttempts: 'dontInvert',
          });
          if (code && code.data) {
            stopCameraScanner();
            void pairFromParsedPayload(code.data);
          }
        }, 160);
      }, 60);
    } catch (err: any) {
      stopCameraScanner();
      setCameraError(
        err?.name === 'NotAllowedError'
          ? 'Permissão de câmera negada. Use "Ler QR por Foto / Câmera" ou conecte manualmente por IP e código.'
          : 'Não foi possível abrir a câmera ao vivo. Use "Ler QR por Foto / Câmera" ou o modo Manual.'
      );
    }
  };

  const handleDecodeQrImageFile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = '';
    if (!file) return;
    setCameraError(null);
    setError(null);

    try {
      const bitmapUrl = URL.createObjectURL(file);
      const img = new Image();
      img.src = bitmapUrl;
      await new Promise<void>((resolve, reject) => {
        img.onload = () => resolve();
        img.onerror = () => reject(new Error('Não foi possível abrir a imagem selecionada.'));
      });

      const canvas = document.createElement('canvas');
      const maxDim = 1400;
      const scale = Math.min(1, maxDim / Math.max(img.width, img.height));
      canvas.width = Math.max(1, Math.round(img.width * scale));
      canvas.height = Math.max(1, Math.round(img.height * scale));
      const ctx = canvas.getContext('2d');
      URL.revokeObjectURL(bitmapUrl);
      if (!ctx) throw new Error('Contexto gráfico indisponível.');

      ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
      const imageData = ctx.getImageData(0, 0, canvas.width, canvas.height);
      const code = jsQR(imageData.data, imageData.width, imageData.height, {
        inversionAttempts: 'attemptBoth',
      });
      if (!code || !code.data) {
        throw new Error('Nenhum QR Code MangaX foi detectado na foto. Tente aproximar e melhorar o foco.');
      }
      await pairFromParsedPayload(code.data);
    } catch (err: any) {
      setCameraError(err?.message || 'Falha ao ler QR Code da imagem.');
    }
  };

  const handleManualPair = async (e: React.FormEvent) => {
    e.preventDefault();
    const host = manualHost.trim();
    const port = Number(manualPort);
    const token = manualToken.trim();
    if (!host || !Number.isInteger(port) || port < 1 || port > 65535 || !token) {
      setError('Preencha o IP local, a porta e o código de pareamento.');
      return;
    }

    setPairingBusy(true);
    setError(null);
    setNotice(null);
    try {
      const paired = await api.pairWithDevice({ host, port, token });
      setManualToken('');
      setNotice(`Dispositivo "${paired.deviceName}" pareado com sucesso!`);
      await loadAll();
    } catch (err: any) {
      setError(err?.message || 'Erro ao parear manualmente.');
    } finally {
      setPairingBusy(false);
    }
  };

  // ==================== LAN DISCOVERY & MANUAL SYNC ====================

  const handleDiscoverPeers = async () => {
    setDiscovering(true);
    setError(null);
    try {
      const found = await api.discoverSyncPeers();
      setDiscoveredPeers(found);
      if (found.length === 0) {
        setNotice(
          'Nenhum dispositivo anfitrião encontrado automaticamente na rede local. Certifique-se de iniciar o servidor no outro dispositivo ou use o QR Code / IP manual.'
        );
      }
    } catch (err: any) {
      setError(err?.message || 'Falha na descoberta em rede local.');
    } finally {
      setDiscovering(false);
    }
  };

  const handleSyncWithPeer = async (
    peer: PairedDeviceInfo,
    hostOverride?: string,
    portOverride?: number
  ) => {
    setSyncingPeerId(peer.deviceId);
    setError(null);
    setNotice(null);
    try {
      const summary = await api.syncWithDevice(
        peer.deviceId,
        hostOverride ?? peer.lastHost ?? undefined,
        portOverride ?? peer.lastPort ?? undefined
      );
      setNotice(
        `Sincronizado com ${summary.peerName}: ${summary.receivedCount} recebidos, ${summary.sentCount} enviados, ${summary.mergedCount} mesclados${
          summary.conflictsResolved > 0 ? `, ${summary.conflictsResolved} conflito(s) resolvido(s)` : ''
        }${summary.coversTransferred > 0 ? `, ${summary.coversTransferred} capa(s)` : ''}.`
      );
      setEditingPeerIpId(null);
      await loadAll();
      onSyncCompleted?.();
    } catch (err: any) {
      setError(err?.message || 'Falha durante a sincronização.');
      await loadAll();
    } finally {
      setSyncingPeerId(null);
      setProgress(null);
    }
  };

  const handleRemovePeer = async (deviceId: string) => {
    setError(null);
    setNotice(null);
    try {
      await api.removePairedDevice(deviceId);
      setConfirmRemoveId(null);
      setNotice('Dispositivo revogado e removido. Ele não poderá mais sincronizar sem novo pareamento.');
      await loadAll();
    } catch (err: any) {
      setError(err?.message || 'Falha ao revogar dispositivo.');
    }
  };

  const renderPlatformIcon = (platform: string, className = 'w-4 h-4') => {
    if (platform === 'android' || platform === 'ios') {
      return <Smartphone className={className} />;
    }
    return <Laptop className={className} />;
  };

  if (loading && !status) {
    return (
      <div className="py-16 flex flex-col items-center justify-center text-neutral-400 gap-3">
        <Loader2 className="w-6 h-6 animate-spin text-amber-400" />
        <span className="text-xs">Carregando sincronização em rede local...</span>
      </div>
    );
  }

  return (
    <div className="space-y-5 sm:space-y-6 min-w-0">
      {/* Top Identity & Mode Header */}
      <div className="p-4 sm:p-5 rounded-2xl bg-neutral-900/70 border border-neutral-800 flex flex-col lg:flex-row lg:items-center justify-between gap-4">
        <div className="space-y-1.5 min-w-0">
          <div className="flex items-center gap-2.5 flex-wrap">
            <div className="w-9 h-9 rounded-xl bg-amber-500/10 border border-amber-500/30 flex items-center justify-center text-amber-400 shrink-0">
              <Wifi className="w-4.5 h-4.5" />
            </div>
            <div className="min-w-0">
              <h1 className="text-base sm:text-lg font-bold text-white tracking-tight">
                Sincronização em Rede Local
              </h1>
              <p className="text-xs text-neutral-400">
                Troca bidirecional direta entre Desktop e Android na mesma rede Wi-Fi ou Hotspot — sem nuvem e sem internet.
              </p>
            </div>
          </div>

          {status && (
            <div className="pt-2 flex flex-wrap items-center gap-x-4 gap-y-2 text-xs text-neutral-300">
              <div className="flex items-center gap-2 min-w-0">
                {renderPlatformIcon(status.device.platform, 'w-3.5 h-3.5 text-amber-400 shrink-0')}
                {editingName ? (
                  <div className="flex items-center gap-1.5">
                    <input
                      type="text"
                      value={deviceNameDraft}
                      onChange={(e) => setDeviceNameDraft(e.target.value)}
                      maxLength={48}
                      className="bg-neutral-950 border border-neutral-700 rounded-lg px-2.5 py-1 text-base sm:text-xs text-white focus:outline-none focus:border-amber-400 w-44"
                    />
                    <button
                      type="button"
                      disabled={savingSettings}
                      onClick={handleSaveDeviceName}
                      className="px-2.5 min-h-[34px] sm:min-h-0 sm:py-1 rounded-lg bg-amber-400 text-neutral-950 font-semibold text-xs"
                    >
                      Salvar
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        setEditingName(false);
                        setDeviceNameDraft(status.device.deviceName);
                      }}
                      className="p-1.5 text-neutral-400 hover:text-white"
                      aria-label="Cancelar edição"
                    >
                      <X className="w-3.5 h-3.5" />
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    onClick={() => setEditingName(true)}
                    className="flex items-center gap-1.5 text-white font-medium hover:text-amber-400 transition-colors"
                    title="Renomear este dispositivo"
                  >
                    <span className="truncate max-w-[200px]">{status.device.deviceName}</span>
                    <Edit3 className="w-3 h-3 text-neutral-500" />
                  </button>
                )}
              </div>

              <span className="text-neutral-600 hidden sm:inline">·</span>

              <div className="flex items-center gap-1.5 font-mono text-[11px] text-neutral-400">
                <span>IP Local:</span>
                <span className="text-neutral-200">
                  {status.localIps.length > 0 ? status.localIps.join(', ') : 'Sem IP LAN detectado'}
                </span>
              </div>
            </div>
          )}
        </div>

        {/* Auto-Sync global switch */}
        {status && (
          <div className="flex items-center justify-between lg:justify-end gap-3 pt-3 lg:pt-0 border-t lg:border-t-0 border-neutral-800 shrink-0">
            <div className="text-left lg:text-right">
              <div className="text-xs font-semibold text-white">Auto-Sync na Rede Local</div>
              <div className="text-[11px] text-neutral-400">
                Sincroniza automaticamente quando pareados estiverem acessíveis
              </div>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={status.device.autoSyncEnabled}
              disabled={savingSettings}
              onClick={handleToggleGlobalAutoSync}
              className={`relative inline-flex h-7 w-12 shrink-0 items-center rounded-full border transition-colors ${
                status.device.autoSyncEnabled
                  ? 'bg-amber-400 border-amber-300'
                  : 'bg-neutral-800 border-neutral-700'
              }`}
            >
              <span
                className={`inline-block h-5 w-5 transform rounded-full bg-neutral-950 transition-transform ${
                  status.device.autoSyncEnabled ? 'translate-x-6' : 'translate-x-1'
                }`}
              />
            </button>
          </div>
        )}
      </div>

      {/* Live Progress Bar */}
      {(progress || status?.isSyncing) && (
        <div className="p-4 rounded-2xl bg-amber-400/10 border border-amber-400/30 space-y-2">
          <div className="flex items-center justify-between gap-2 text-xs">
            <div className="flex items-center gap-2 font-semibold text-amber-300 min-w-0">
              <Loader2 className="w-4 h-4 animate-spin shrink-0" />
              <span className="truncate">
                {progress?.message || 'Sincronizando dados criptografados pela rede local...'}
              </span>
            </div>
            <span className="font-mono text-amber-400 tabular-nums shrink-0">
              {progress?.percent ?? 50}%
            </span>
          </div>
          <div className="h-1.5 w-full rounded-full bg-neutral-900 overflow-hidden">
            <div
              className="h-full bg-amber-400 transition-all duration-300"
              style={{ width: `${Math.min(100, Math.max(8, progress?.percent ?? 50))}%` }}
            />
          </div>
        </div>
      )}

      {/* Feedback Banners */}
      {error && (
        <div className="p-3.5 rounded-xl bg-rose-500/10 border border-rose-500/25 text-xs text-rose-200 flex items-start justify-between gap-3">
          <div className="flex items-start gap-2.5 min-w-0">
            <AlertTriangle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span className="break-words">{error}</span>
          </div>
          <button
            type="button"
            onClick={() => setError(null)}
            className="text-rose-300 hover:text-white p-1 shrink-0"
            aria-label="Fechar erro"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {notice && (
        <div className="p-3.5 rounded-xl bg-emerald-500/10 border border-emerald-500/25 text-xs text-emerald-200 flex items-start justify-between gap-3">
          <div className="flex items-start gap-2.5 min-w-0">
            <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0 mt-0.5" />
            <span className="break-words">{notice}</span>
          </div>
          <button
            type="button"
            onClick={() => setNotice(null)}
            className="text-emerald-300 hover:text-white p-1 shrink-0"
            aria-label="Fechar aviso"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* Main Two-Column Pairing & Host Grid */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4 sm:gap-5">
        {/* Column 1: Host Local Sync Server & QR Code */}
        <section className="p-4 sm:p-5 rounded-2xl bg-neutral-900/60 border border-neutral-800 flex flex-col justify-between gap-4 min-w-0">
          <div className="space-y-4">
            <div className="flex items-start justify-between gap-3">
              <div className="min-w-0">
                <h2 className="text-sm font-bold text-white flex items-center gap-2">
                  <Radio className={`w-4 h-4 ${status?.isHosting ? 'text-emerald-400' : 'text-neutral-500'}`} />
                  <span>Hospedar Sincronização Local</span>
                </h2>
                <p className="text-xs text-neutral-400 mt-1">
                  Ative neste dispositivo (geralmente o Desktop) para aceitar conexões e gerar o QR Code de pareamento.
                </p>
              </div>
              <button
                type="button"
                disabled={hostBusy}
                onClick={handleToggleHost}
                className={`px-3.5 min-h-[42px] sm:min-h-0 sm:py-2 rounded-lg text-xs font-semibold flex items-center gap-1.5 transition-colors shrink-0 ${
                  status?.isHosting
                    ? 'bg-rose-500/15 text-rose-300 border border-rose-500/30 hover:bg-rose-500/25'
                    : 'bg-amber-400 text-neutral-950 hover:bg-amber-300'
                }`}
              >
                {hostBusy ? (
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                ) : (
                  <Power className="w-3.5 h-3.5" />
                )}
                <span>{status?.isHosting ? 'Parar Servidor' : 'Iniciar Servidor'}</span>
              </button>
            </div>

            {status?.isHosting ? (
              <div className="space-y-4">
                <div className="p-3 rounded-xl bg-neutral-950/90 border border-neutral-800 grid grid-cols-1 sm:grid-cols-2 gap-2.5 text-xs">
                  <div>
                    <div className="text-[11px] text-neutral-500">Endereço(s) Local(is)</div>
                    <div className="font-mono text-white mt-0.5 break-all">
                      {status.localIps.length > 0 ? status.localIps.join(' / ') : '127.0.0.1'}
                    </div>
                  </div>
                  <div>
                    <div className="text-[11px] text-neutral-500">Porta TCP Local</div>
                    <div className="font-mono text-amber-400 font-semibold mt-0.5 tabular-nums">
                      {status.hostPort}
                    </div>
                  </div>
                </div>

                {status.pairing ? (
                  <div className="flex flex-col sm:flex-row items-center gap-4 p-4 rounded-xl bg-neutral-950 border border-neutral-800">
                    <div className="bg-white p-2.5 rounded-xl shrink-0">
                      {qrDataUrl ? (
                        <img
                          src={qrDataUrl}
                          alt="QR Code de pareamento MangaX"
                          className="w-44 h-44 sm:w-40 sm:h-40 block"
                        />
                      ) : (
                        <div className="w-44 h-44 sm:w-40 sm:h-40 flex items-center justify-center text-neutral-600">
                          <QrCode className="w-10 h-10" />
                        </div>
                      )}
                    </div>

                    <div className="flex-1 w-full min-w-0 space-y-3">
                      <div className="flex items-center justify-between gap-2 text-xs">
                        <span className="font-semibold text-white">Código Temporário</span>
                        <span className="font-mono text-[11px] text-amber-400 tabular-nums flex items-center gap-1">
                          <Clock className="w-3 h-3" />
                          Expira em {countdownText}
                        </span>
                      </div>

                      <div className="p-2.5 rounded-lg bg-neutral-900 border border-neutral-800 font-mono text-[11px] text-neutral-100 break-all select-all">
                        {status.pairing.token}
                      </div>

                      <div className="flex flex-wrap gap-2">
                        <button
                          type="button"
                          onClick={() => copyText('token', status.pairing!.token)}
                          className="flex-1 min-h-[40px] sm:min-h-0 sm:py-1.5 px-3 rounded-lg bg-neutral-800 hover:bg-neutral-700 text-xs font-medium text-neutral-100 flex items-center justify-center gap-1.5"
                        >
                          {copiedField === 'token' ? (
                            <Check className="w-3.5 h-3.5 text-emerald-400" />
                          ) : (
                            <Copy className="w-3.5 h-3.5" />
                          )}
                          <span>{copiedField === 'token' ? 'Copiado' : 'Copiar Código'}</span>
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            copyText('payload', encodePairingQrPayload(status.pairing!))
                          }
                          className="flex-1 min-h-[40px] sm:min-h-0 sm:py-1.5 px-3 rounded-lg bg-neutral-800 hover:bg-neutral-700 text-xs font-medium text-neutral-100 flex items-center justify-center gap-1.5"
                        >
                          {copiedField === 'payload' ? (
                            <Check className="w-3.5 h-3.5 text-emerald-400" />
                          ) : (
                            <QrCode className="w-3.5 h-3.5" />
                          )}
                          <span>{copiedField === 'payload' ? 'Copiado' : 'Copiar QR'}</span>
                        </button>
                      </div>

                      <button
                        type="button"
                        disabled={hostBusy}
                        onClick={handleRefreshToken}
                        className="w-full min-h-[40px] sm:min-h-0 sm:py-1.5 px-3 rounded-lg border border-neutral-700 hover:border-amber-400/60 text-xs text-neutral-300 hover:text-white flex items-center justify-center gap-1.5 transition-colors"
                      >
                        <RefreshCw className="w-3.5 h-3.5" />
                        <span>Gerar Novo Código</span>
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="p-4 rounded-xl bg-neutral-950 border border-neutral-800 flex flex-col sm:flex-row sm:items-center justify-between gap-3">
                    <div className="text-xs text-neutral-400">
                      Servidor ativo para dispositivos já pareados. Para parear um novo aparelho, gere um código temporário.
                    </div>
                    <button
                      type="button"
                      disabled={hostBusy}
                      onClick={handleRefreshToken}
                      className="px-3.5 min-h-[40px] sm:min-h-0 sm:py-2 rounded-lg bg-amber-400 text-neutral-950 font-semibold text-xs flex items-center justify-center gap-1.5 shrink-0"
                    >
                      <QrCode className="w-3.5 h-3.5" />
                      <span>Gerar QR de Pareamento</span>
                    </button>
                  </div>
                )}
              </div>
            ) : (
              <div className="p-5 rounded-xl bg-neutral-950/60 border border-dashed border-neutral-800 text-center space-y-2">
                <ShieldCheck className="w-8 h-8 text-neutral-600 mx-auto" />
                <div className="text-xs font-medium text-neutral-300">
                  Servidor local parado
                </div>
                <p className="text-[11px] text-neutral-500 max-w-sm mx-auto">
                  Clique em <strong className="text-neutral-300">Iniciar Servidor</strong> para exibir o QR Code de pareamento e permitir sincronização criptografada na rede local.
                </p>
              </div>
            )}
          </div>

          <div className="text-[11px] text-neutral-500 flex items-center gap-1.5 pt-2 border-t border-neutral-800/80">
            <KeyRound className="w-3.5 h-3.5 text-amber-400/80 shrink-0" />
            <span>
              Criptografia autenticada ChaCha20-Poly1305 com chave única de 256 bits por dispositivo pareado.
            </span>
          </div>
        </section>

        {/* Column 2: Connect & Pair with Another Device */}
        <section className="p-4 sm:p-5 rounded-2xl bg-neutral-900/60 border border-neutral-800 space-y-4 min-w-0">
          <div>
            <h2 className="text-sm font-bold text-white flex items-center gap-2">
              <QrCode className="w-4 h-4 text-amber-400" />
              <span>Conectar e Parear Dispositivo</span>
            </h2>
            <p className="text-xs text-neutral-400 mt-1">
              Escaneie o QR Code exibido no outro dispositivo, busque na rede local ou informe IP e código manualmente.
            </p>
          </div>

          {/* Segmented Connect Mode Selector */}
          <div className="grid grid-cols-3 gap-1.5 p-1 rounded-xl bg-neutral-950 border border-neutral-800">
            {[
              { id: 'qr' as const, label: 'QR Code' },
              { id: 'discover' as const, label: 'Rede Local' },
              { id: 'manual' as const, label: 'Manual' },
            ].map((tab) => (
              <button
                key={tab.id}
                type="button"
                onClick={() => {
                  if (tab.id !== 'qr') stopCameraScanner();
                  setConnectMode(tab.id);
                }}
                className={`min-h-[38px] sm:min-h-0 sm:py-1.5 rounded-lg text-xs font-semibold transition-colors ${
                  connectMode === tab.id
                    ? 'bg-amber-400 text-neutral-950'
                    : 'text-neutral-400 hover:text-white'
                }`}
              >
                {tab.label}
              </button>
            ))}
          </div>

          {/* Mode A: QR Scanner (Live Camera + Photo Fallback + Paste) */}
          {connectMode === 'qr' && (
            <div className="space-y-3">
              {cameraActive ? (
                <div className="space-y-2.5">
                  <div className="relative rounded-xl overflow-hidden bg-black border border-amber-400/50 aspect-[4/3] max-h-64 mx-auto">
                    <video
                      ref={videoRef}
                      className="w-full h-full object-cover"
                      muted
                      playsInline
                    />
                    <div className="pointer-events-none absolute inset-6 border-2 border-amber-400/80 rounded-xl" />
                    <canvas ref={canvasRef} className="hidden" />
                  </div>
                  <button
                    type="button"
                    onClick={stopCameraScanner}
                    className="w-full min-h-[42px] sm:min-h-0 sm:py-2 rounded-lg bg-neutral-800 hover:bg-neutral-700 text-xs font-medium text-neutral-200"
                  >
                    Fechar Câmera
                  </button>
                </div>
              ) : (
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                  <button
                    type="button"
                    disabled={pairingBusy}
                    onClick={startCameraScanner}
                    className="min-h-[44px] sm:min-h-0 sm:py-2.5 px-3 rounded-xl bg-amber-400 hover:bg-amber-300 text-neutral-950 font-semibold text-xs flex items-center justify-center gap-2 transition-colors"
                  >
                    <Camera className="w-4 h-4" />
                    <span>Escanear com Câmera</span>
                  </button>
                  <button
                    type="button"
                    disabled={pairingBusy}
                    onClick={() => fileInputRef.current?.click()}
                    className="min-h-[44px] sm:min-h-0 sm:py-2.5 px-3 rounded-xl bg-neutral-800 hover:bg-neutral-700 border border-neutral-700 text-neutral-100 font-semibold text-xs flex items-center justify-center gap-2 transition-colors"
                  >
                    <Upload className="w-4 h-4" />
                    <span>Ler QR por Foto / Câmera</span>
                  </button>
                  <input
                    ref={fileInputRef}
                    type="file"
                    accept="image/*"
                    capture="environment"
                    onChange={handleDecodeQrImageFile}
                    className="hidden"
                  />
                </div>
              )}

              {cameraError && (
                <div className="p-3 rounded-xl bg-amber-500/10 border border-amber-500/30 text-xs text-amber-200">
                  {cameraError}
                </div>
              )}

              {/* Direct Paste Payload Fallback */}
              <div className="pt-2 border-t border-neutral-800/80 space-y-2">
                <label className="block text-[11px] font-medium text-neutral-400">
                  Ou cole o payload copiado do botão &ldquo;Copiar QR&rdquo;:
                </label>
                <div className="flex flex-col sm:flex-row gap-2">
                  <input
                    type="text"
                    value={pastePayload}
                    onChange={(e) => setPastePayload(e.target.value)}
                    placeholder='{"v":1,"hosts":["192.168.1.10"],...}'
                    className="flex-1 min-w-0 bg-neutral-950 border border-neutral-800 rounded-lg px-3 py-2 text-base sm:text-xs text-white placeholder-neutral-600 font-mono focus:outline-none focus:border-amber-400"
                  />
                  <button
                    type="button"
                    disabled={pairingBusy || !pastePayload.trim()}
                    onClick={() => void pairFromParsedPayload(pastePayload)}
                    className="px-4 min-h-[42px] sm:min-h-0 sm:py-2 rounded-lg bg-neutral-800 hover:bg-amber-400 hover:text-neutral-950 disabled:opacity-40 text-xs font-semibold text-white transition-colors shrink-0"
                  >
                    {pairingBusy ? 'Pareando...' : 'Conectar'}
                  </button>
                </div>
              </div>
            </div>
          )}

          {/* Mode B: Automatic LAN UDP Discovery */}
          {connectMode === 'discover' && (
            <div className="space-y-3">
              <button
                type="button"
                disabled={discovering}
                onClick={handleDiscoverPeers}
                className="w-full min-h-[44px] sm:min-h-0 sm:py-2.5 px-4 rounded-xl bg-amber-400 hover:bg-amber-300 text-neutral-950 font-semibold text-xs flex items-center justify-center gap-2 transition-colors"
              >
                {discovering ? (
                  <Loader2 className="w-4 h-4 animate-spin" />
                ) : (
                  <Radio className="w-4 h-4" />
                )}
                <span>{discovering ? 'Buscando na Rede Local...' : 'Buscar Dispositivos na Rede Local'}</span>
              </button>

              {discoveredPeers.length > 0 ? (
                <div className="space-y-2">
                  {discoveredPeers.map((peer) => (
                    <div
                      key={peer.deviceId}
                      className="p-3 rounded-xl bg-neutral-950 border border-neutral-800 flex items-center justify-between gap-3"
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        {renderPlatformIcon(peer.platform, 'w-4 h-4 text-amber-400 shrink-0')}
                        <div className="min-w-0">
                          <div className="text-xs font-semibold text-white truncate">
                            {peer.deviceName}
                          </div>
                          <div className="text-[11px] font-mono text-neutral-400">
                            {peer.host}:{peer.port}
                            {peer.alreadyPaired ? ' · Já pareado' : peer.pairingActive ? ' · Pareamento ativo' : ''}
                          </div>
                        </div>
                      </div>
                      {peer.alreadyPaired ? (
                        <button
                          type="button"
                          onClick={() => {
                            const existing = status?.pairedDevices.find(
                              (d) => d.deviceId === peer.deviceId
                            );
                            if (existing) {
                              void handleSyncWithPeer(existing, peer.host, peer.port);
                            }
                          }}
                          className="px-3 min-h-[38px] sm:min-h-0 sm:py-1.5 rounded-lg bg-amber-400 text-neutral-950 text-xs font-semibold shrink-0"
                        >
                          Sincronizar
                        </button>
                      ) : (
                        <button
                          type="button"
                          onClick={() => {
                            setManualHost(peer.host);
                            setManualPort(String(peer.port));
                            setConnectMode('manual');
                          }}
                          className="px-3 min-h-[38px] sm:min-h-0 sm:py-1.5 rounded-lg bg-neutral-800 hover:bg-neutral-700 text-xs font-semibold text-white shrink-0"
                        >
                          Parear
                        </button>
                      )}
                    </div>
                  ))}
                </div>
              ) : (
                <p className="text-xs text-neutral-500 text-center py-4">
                  Inicie o servidor no outro aparelho na mesma rede Wi-Fi ou Hotspot e toque em Buscar.
                </p>
              )}
            </div>
          )}

          {/* Mode C: Manual IP + Port + Pairing Token */}
          {connectMode === 'manual' && (
            <form onSubmit={handleManualPair} className="space-y-3">
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
                <div className="sm:col-span-2">
                  <label className="block text-[11px] text-neutral-400 mb-1">
                    Endereço IP Local
                  </label>
                  <input
                    type="text"
                    value={manualHost}
                    onChange={(e) => setManualHost(e.target.value)}
                    placeholder="192.168.1.15"
                    className="w-full bg-neutral-950 border border-neutral-800 rounded-lg px-3 py-2 text-base sm:text-xs text-white font-mono focus:outline-none focus:border-amber-400"
                    required
                  />
                </div>
                <div>
                  <label className="block text-[11px] text-neutral-400 mb-1">Porta</label>
                  <input
                    type="number"
                    min={1}
                    max={65535}
                    value={manualPort}
                    onChange={(e) => setManualPort(e.target.value)}
                    className="w-full bg-neutral-950 border border-neutral-800 rounded-lg px-3 py-2 text-base sm:text-xs text-white font-mono focus:outline-none focus:border-amber-400"
                    required
                  />
                </div>
              </div>

              <div>
                <label className="block text-[11px] text-neutral-400 mb-1">
                  Código Temporário de Pareamento
                </label>
                <input
                  type="text"
                  value={manualToken}
                  onChange={(e) => setManualToken(e.target.value)}
                  placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX"
                  className="w-full bg-neutral-950 border border-neutral-800 rounded-lg px-3 py-2 text-base sm:text-xs text-white font-mono uppercase focus:outline-none focus:border-amber-400"
                  required
                />
              </div>

              <button
                type="submit"
                disabled={pairingBusy}
                className="w-full min-h-[44px] sm:min-h-0 sm:py-2.5 rounded-xl bg-amber-400 hover:bg-amber-300 disabled:opacity-50 text-neutral-950 font-semibold text-xs flex items-center justify-center gap-2 transition-colors"
              >
                {pairingBusy ? (
                  <Loader2 className="w-4 h-4 animate-spin" />
                ) : (
                  <KeyRound className="w-4 h-4" />
                )}
                <span>{pairingBusy ? 'Autenticando e Pareando...' : 'Parear Dispositivo'}</span>
              </button>
            </form>
          )}
        </section>
      </div>

      {/* Paired Devices Management */}
      <section className="p-4 sm:p-5 rounded-2xl bg-neutral-900/60 border border-neutral-800 space-y-4">
        <div className="flex items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-bold text-white">Dispositivos Pareados</h2>
            <p className="text-xs text-neutral-400 mt-0.5">
              Apenas dispositivos autorizados abaixo podem trocar dados com este MangaX.
            </p>
          </div>
          <span className="font-mono text-xs text-neutral-400 tabular-nums">
            {status?.pairedDevices.length ?? 0} pareado(s)
          </span>
        </div>

        {status && status.pairedDevices.length > 0 ? (
          <div className="space-y-3">
            {status.pairedDevices.map((peer) => {
              const isBusy = syncingPeerId === peer.deviceId;
              const isEditingIp = editingPeerIpId === peer.deviceId;
              const isConfirmingRemove = confirmRemoveId === peer.deviceId;

              return (
                <div
                  key={peer.deviceId}
                  className="p-3.5 sm:p-4 rounded-xl bg-neutral-950 border border-neutral-800 space-y-3"
                >
                  <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
                    <div className="flex items-start gap-3 min-w-0">
                      <div className="w-10 h-10 rounded-xl bg-neutral-900 border border-neutral-800 flex items-center justify-center text-amber-400 shrink-0">
                        {renderPlatformIcon(peer.platform, 'w-5 h-5')}
                      </div>
                      <div className="min-w-0 space-y-0.5">
                        <div className="flex items-center gap-2 flex-wrap">
                          <span className="text-sm font-semibold text-white truncate">
                            {peer.deviceName}
                          </span>
                          <span className="text-[11px] uppercase tracking-wider font-mono text-neutral-500">
                            {peer.platform}
                          </span>
                        </div>
                        <div className="text-[11px] font-mono text-neutral-400 flex flex-wrap items-center gap-x-3 gap-y-0.5">
                          <span>Chave: {peer.keyFingerprint}</span>
                          <span>
                            Endereço:{' '}
                            {peer.lastHost
                              ? `${peer.lastHost}:${peer.lastPort ?? 47831}`
                              : 'Aguardando conexão'}
                          </span>
                        </div>
                        <div className="text-[11px] text-neutral-500">
                          Última sincronização: {formatSyncTimestamp(peer.lastSyncAt)}
                        </div>
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center gap-2 shrink-0">
                      <button
                        type="button"
                        disabled={isBusy || status.isSyncing}
                        onClick={() => void handleSyncWithPeer(peer)}
                        className="flex-1 sm:flex-none px-3.5 min-h-[42px] sm:min-h-0 sm:py-2 rounded-lg bg-amber-400 hover:bg-amber-300 disabled:opacity-50 text-neutral-950 font-semibold text-xs flex items-center justify-center gap-1.5 transition-colors"
                      >
                        <RefreshCw className={`w-3.5 h-3.5 ${isBusy ? 'animate-spin' : ''}`} />
                        <span>{isBusy ? 'Sincronizando...' : 'Sincronizar Agora'}</span>
                      </button>

                      <button
                        type="button"
                        onClick={() => {
                          if (isEditingIp) {
                            setEditingPeerIpId(null);
                          } else {
                            setEditingPeerIpId(peer.deviceId);
                            setPeerIpDraft(peer.lastHost || '');
                            setPeerPortDraft(String(peer.lastPort ?? 47831));
                          }
                        }}
                        className="px-2.5 min-h-[42px] sm:min-h-0 sm:py-2 rounded-lg bg-neutral-900 border border-neutral-800 hover:border-neutral-700 text-xs text-neutral-300"
                        title="Alterar IP/Porta deste dispositivo"
                      >
                        IP
                      </button>

                      <button
                        type="button"
                        onClick={() => handleTogglePeerAutoSync(peer)}
                        className={`px-2.5 min-h-[42px] sm:min-h-0 sm:py-2 rounded-lg border text-xs font-medium transition-colors ${
                          peer.autoSyncEnabled
                            ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-300'
                            : 'bg-neutral-900 border-neutral-800 text-neutral-400'
                        }`}
                      >
                        Auto: {peer.autoSyncEnabled ? 'ON' : 'OFF'}
                      </button>

                      {isConfirmingRemove ? (
                        <div className="flex items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() => void handleRemovePeer(peer.deviceId)}
                            className="px-3 min-h-[42px] sm:min-h-0 sm:py-2 rounded-lg bg-rose-500 text-white text-xs font-semibold"
                          >
                            Confirmar Revogação
                          </button>
                          <button
                            type="button"
                            onClick={() => setConfirmRemoveId(null)}
                            className="px-2.5 min-h-[42px] sm:min-h-0 sm:py-2 rounded-lg bg-neutral-800 text-neutral-300 text-xs"
                          >
                            Cancelar
                          </button>
                        </div>
                      ) : (
                        <button
                          type="button"
                          onClick={() => setConfirmRemoveId(peer.deviceId)}
                          className="min-w-[42px] min-h-[42px] sm:min-w-0 sm:min-h-0 sm:p-2 rounded-lg bg-neutral-900 border border-neutral-800 hover:border-rose-500/40 hover:text-rose-400 text-neutral-400 flex items-center justify-center transition-colors"
                          title="Revogar e remover dispositivo"
                          aria-label="Revogar e remover dispositivo"
                        >
                          <Trash2 className="w-4 h-4" />
                        </button>
                      )}
                    </div>
                  </div>

                  {/* Inline IP/Port Override Form (handy when router DHCP reassigns IP) */}
                  {isEditingIp && (
                    <div className="pt-3 border-t border-neutral-800 flex flex-col sm:flex-row items-stretch sm:items-end gap-2">
                      <div className="flex-1">
                        <label className="block text-[11px] text-neutral-400 mb-1">
                          Novo IP local para {peer.deviceName}
                        </label>
                        <input
                          type="text"
                          value={peerIpDraft}
                          onChange={(e) => setPeerIpDraft(e.target.value)}
                          placeholder="192.168.1.15"
                          className="w-full bg-neutral-900 border border-neutral-700 rounded-lg px-3 py-2 text-base sm:text-xs text-white font-mono focus:outline-none focus:border-amber-400"
                        />
                      </div>
                      <div className="w-full sm:w-28">
                        <label className="block text-[11px] text-neutral-400 mb-1">Porta</label>
                        <input
                          type="number"
                          value={peerPortDraft}
                          onChange={(e) => setPeerPortDraft(e.target.value)}
                          className="w-full bg-neutral-900 border border-neutral-700 rounded-lg px-3 py-2 text-base sm:text-xs text-white font-mono focus:outline-none focus:border-amber-400"
                        />
                      </div>
                      <button
                        type="button"
                        disabled={!peerIpDraft.trim() || isBusy}
                        onClick={() =>
                          void handleSyncWithPeer(
                            peer,
                            peerIpDraft.trim(),
                            Number(peerPortDraft) || 47831
                          )
                        }
                        className="px-4 min-h-[42px] sm:min-h-0 sm:py-2 rounded-lg bg-amber-400 text-neutral-950 font-semibold text-xs shrink-0"
                      >
                        Sincronizar neste IP
                      </button>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        ) : (
          <div className="py-8 text-center text-xs text-neutral-500">
            Nenhum dispositivo pareado ainda. Inicie o servidor em um aparelho e escaneie o QR Code no outro.
          </div>
        )}
      </section>

      {/* Bottom Grid: Recent Sync History + Sync Scope Transparency */}
      <div className="grid grid-cols-1 lg:grid-cols-3 gap-4 sm:gap-5">
        <section className="lg:col-span-2 p-4 sm:p-5 rounded-2xl bg-neutral-900/60 border border-neutral-800 space-y-3 min-w-0">
          <h2 className="text-sm font-bold text-white">Histórico Recente de Sincronização</h2>
          {history.length > 0 ? (
            <div className="divide-y divide-neutral-800/80">
              {history.slice(0, 8).map((item) => (
                <div
                  key={item.id}
                  className="py-2.5 flex flex-col sm:flex-row sm:items-center justify-between gap-1.5 text-xs"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <span
                        className={`w-2 h-2 rounded-full shrink-0 ${
                          item.status === 'success' ? 'bg-emerald-400' : 'bg-rose-400'
                        }`}
                      />
                      <span className="font-semibold text-white truncate">{item.peerName}</span>
                      <span className="text-[11px] font-mono text-neutral-500">
                        {formatSyncTimestamp(item.finishedAt)}
                      </span>
                    </div>
                    {item.errorMessage && (
                      <p className="text-[11px] text-rose-300 mt-0.5 pl-4 break-words">
                        {item.errorMessage}
                      </p>
                    )}
                  </div>
                  {item.status === 'success' && (
                    <div className="text-[11px] font-mono text-neutral-400 pl-4 sm:pl-0 shrink-0 tabular-nums">
                      ↑{item.sentCount} · ↓{item.receivedCount} · mesclados {item.mergedCount}
                      {item.conflictsResolved > 0 ? ` · conflitos ${item.conflictsResolved}` : ''}
                    </div>
                  )}
                </div>
              ))}
            </div>
          ) : (
            <p className="text-xs text-neutral-500 py-4">
              Nenhuma sincronização registrada ainda.
            </p>
          )}
        </section>

        <section className="p-4 sm:p-5 rounded-2xl bg-neutral-900/60 border border-neutral-800 space-y-3 min-w-0">
          <h2 className="text-sm font-bold text-white">Escopo da Sincronização</h2>
          <div className="space-y-2 text-xs">
            <div>
              <div className="text-[11px] font-semibold uppercase tracking-wider text-emerald-400 mb-1">
                Sincronizado (Bidirecional)
              </div>
              <ul className="space-y-1 text-neutral-300">
                <li>• Obras da biblioteca e metadados</li>
                <li>• Fontes associadas por obra</li>
                <li>• Capítulos, progresso e última página</li>
                <li>• Preferências de leitura por obra</li>
                <li>• Configurações do monitor e notificações</li>
                <li>• Capas locais (WebP) e exclusões</li>
              </ul>
            </div>
            <div className="pt-2 border-t border-neutral-800">
              <div className="text-[11px] font-semibold uppercase tracking-wider text-neutral-500 mb-1">
                Mantido Apenas Localmente
              </div>
              <ul className="space-y-1 text-neutral-500">
                <li>• Cache temporário de páginas (page_cache)</li>
                <li>• Logs locais de verificação (check_logs)</li>
                <li>• Chaves privadas de pareamento</li>
              </ul>
            </div>
          </div>
        </section>
      </div>
    </div>
  );
};
