import { useEffect, useRef, useState } from 'react';
import { isTauri } from '@tauri-apps/api/core';

export interface PlatformInfo {
  isNativeApp: boolean;
  isAndroid: boolean;
  isIOS: boolean;
  isMobileOS: boolean;
  isTouchDevice: boolean;
  isCompactViewport: boolean;
  orientation: 'portrait' | 'landscape';
}

function detectPlatform(): PlatformInfo {
  if (typeof window === 'undefined' || typeof navigator === 'undefined') {
    return {
      isNativeApp: false,
      isAndroid: false,
      isIOS: false,
      isMobileOS: false,
      isTouchDevice: false,
      isCompactViewport: false,
      orientation: 'portrait',
    };
  }

  const ua = navigator.userAgent || '';
  const isAndroid = /android/i.test(ua);
  const isIOS =
    /iphone|ipad|ipod/i.test(ua) ||
    (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
  const isMobileOS = isAndroid || isIOS;
  const isTouchDevice =
    isMobileOS ||
    navigator.maxTouchPoints > 0 ||
    window.matchMedia?.('(pointer: coarse)').matches === true;
  const width = window.innerWidth;
  const height = window.innerHeight;

  return {
    isNativeApp: isTauri(),
    isAndroid,
    isIOS,
    isMobileOS,
    isTouchDevice,
    isCompactViewport: width < 768,
    orientation: width > height ? 'landscape' : 'portrait',
  };
}

export function usePlatform(): PlatformInfo {
  const [info, setInfo] = useState<PlatformInfo>(() => detectPlatform());

  useEffect(() => {
    const update = () => setInfo(detectPlatform());
    window.addEventListener('resize', update);
    window.addEventListener('orientationchange', update);
    return () => {
      window.removeEventListener('resize', update);
      window.removeEventListener('orientationchange', update);
    };
  }, []);

  return info;
}

/**
 * Pause/resume helper for mobile lifecycle events so background tabs/apps
 * conserve battery and refresh state immediately upon returning to foreground.
 */
export function useAppResume(onResume: () => void): void {
  const cbRef = useRef(onResume);
  cbRef.current = onResume;

  useEffect(() => {
    const handleVisibility = () => {
      if (document.visibilityState === 'visible') {
        cbRef.current();
      }
    };
    document.addEventListener('visibilitychange', handleVisibility);
    return () => document.removeEventListener('visibilitychange', handleVisibility);
  }, []);
}

/**
 * Single centralized Android hardware/gesture Back navigation coordinator.
 *
 * Maintains at most ONE synthetic history guard entry whenever any overlay or
 * sub-view is open. Switching directly between overlays (e.g., closing the
 * chapter list modal and opening the Reader) keeps the single guard active
 * without calling `window.history.back()`, avoiding the asynchronous `popstate`
 * race that previously dismissed the newly opened Reader.
 */
export function useOverlayBackNavigation(
  activeOverlayKey: string | null,
  onBack: () => void,
): void {
  const onBackRef = useRef(onBack);
  onBackRef.current = onBack;
  const activeKeyRef = useRef<string | null>(activeOverlayKey);
  activeKeyRef.current = activeOverlayKey;
  const hasGuardRef = useRef(false);
  const ignorePopCountRef = useRef(0);

  useEffect(() => {
    if (typeof window === 'undefined') return;

    const handlePopState = () => {
      if (ignorePopCountRef.current > 0) {
        ignorePopCountRef.current -= 1;
        return;
      }
      if (!activeKeyRef.current) {
        hasGuardRef.current = false;
        return;
      }

      hasGuardRef.current = false;
      onBackRef.current();
    };

    window.addEventListener('popstate', handlePopState);
    return () => window.removeEventListener('popstate', handlePopState);
  }, []);

  useEffect(() => {
    if (typeof window === 'undefined') return;

    if (activeOverlayKey) {
      if (!hasGuardRef.current) {
        window.history.pushState({ mangaxBackGuard: true }, '');
        hasGuardRef.current = true;
      }
    } else if (hasGuardRef.current) {
      hasGuardRef.current = false;
      if (window.history.state?.mangaxBackGuard === true) {
        ignorePopCountRef.current += 1;
        window.history.back();
      }
    }
  }, [activeOverlayKey]);
}

