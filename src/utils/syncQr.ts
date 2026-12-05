import { PairingQrPayload } from '../types';

export interface ParsedPairingTarget {
  hosts: string[];
  port: number;
  token: string;
  deviceId?: string;
  deviceName?: string;
  expiresAt?: number;
}

/**
 * Serialize a PairingQrPayload into a compact JSON string suitable for low-density QR codes.
 */
export function encodePairingQrPayload(payload: PairingQrPayload): string {
  return JSON.stringify({
    v: payload.v,
    deviceId: payload.deviceId,
    deviceName: payload.deviceName,
    platform: payload.platform,
    hosts: payload.hosts,
    port: payload.port,
    token: payload.token,
    expiresAt: payload.expiresAt,
  });
}

/**
 * Parse a scanned or pasted MangaX pairing payload (compact JSON or `mangax-sync://pair?...` URI).
 */
export function parsePairingQrPayload(raw: string): ParsedPairingTarget {
  const trimmed = raw.trim();
  if (!trimmed) {
    throw new Error('Código de pareamento vazio.');
  }

  let data: Record<string, unknown> | null = null;

  if (trimmed.startsWith('mangax-sync://')) {
    let url: URL;
    try {
      url = new URL(trimmed);
    } catch {
      throw new Error('Link de pareamento MangaX inválido.');
    }
    const hostParam = url.searchParams.get('host') || url.searchParams.get('hosts') || '';
    const portParam = Number(url.searchParams.get('port'));
    const tokenParam = url.searchParams.get('token') || '';
    data = {
      v: Number(url.searchParams.get('v') || 1),
      hosts: hostParam
        .split(',')
        .map((h) => h.trim())
        .filter(Boolean),
      port: portParam,
      token: tokenParam,
      deviceId: url.searchParams.get('deviceId') || undefined,
      deviceName: url.searchParams.get('deviceName') || undefined,
      expiresAt: url.searchParams.get('expiresAt')
        ? Number(url.searchParams.get('expiresAt'))
        : undefined,
    };
  } else {
    try {
      const parsed = JSON.parse(trimmed);
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        data = parsed as Record<string, unknown>;
      }
    } catch {
      throw new Error('QR Code não reconhecido como pareamento MangaX.');
    }
  }

  if (!data) {
    throw new Error('Formato de QR Code inválido.');
  }

  const version = Number(data.v ?? 1);
  if (version !== 1) {
    throw new Error(`Versão de pareamento não suportada (v${version}).`);
  }

  const rawHosts = Array.isArray(data.hosts)
    ? data.hosts.filter((h): h is string => typeof h === 'string' && h.trim().length > 0)
    : typeof data.host === 'string' && data.host.trim().length > 0
      ? [data.host.trim()]
      : [];

  const port = Number(data.port);
  const token = typeof data.token === 'string' ? data.token.trim() : '';

  if (rawHosts.length === 0) {
    throw new Error('O QR Code não contém um endereço IP local válido.');
  }
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new Error('Porta de sincronização inválida no QR Code.');
  }
  if (token.replace(/[^0-9a-fA-F]/g, '').length < 16) {
    throw new Error('Token de pareamento inválido no QR Code.');
  }

  const expiresAt = typeof data.expiresAt === 'number' ? data.expiresAt : undefined;
  if (expiresAt && expiresAt < Date.now()) {
    throw new Error('Este QR Code de pareamento expirou. Gere um novo código no dispositivo anfitrião.');
  }

  return {
    hosts: rawHosts,
    port,
    token,
    deviceId: typeof data.deviceId === 'string' ? data.deviceId : undefined,
    deviceName: typeof data.deviceName === 'string' ? data.deviceName : undefined,
    expiresAt,
  };
}

export function formatCountdown(expiresAt: number, nowMs = Date.now()): string {
  const remainingSec = Math.max(0, Math.floor((expiresAt - nowMs) / 1000));
  const mins = Math.floor(remainingSec / 60);
  const secs = remainingSec % 60;
  return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
}

export function formatSyncTimestamp(ts: number | null | undefined): string {
  if (!ts) return 'Nunca sincronizado';
  try {
    return new Date(ts).toLocaleString('pt-BR', {
      day: '2-digit',
      month: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch {
    return 'Recente';
  }
}
