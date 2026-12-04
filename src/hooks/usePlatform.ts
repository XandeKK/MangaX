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
 * Integrates modal/overlay dismissal with Android hardware/gesture Back navigation.
 * Pushes a lightweight history marker when an overlay opens and calls `onBack` on popstate.
 */
export function useBackNavigation(isOpen: boolean, onBack: () => void, key: string): void {
  const onBackRef = useRef(onBack);
  onBackRef.current = onBack;
  const pushedRef = useRef(false);

  useEffect(() => {
    if (!isOpen || typeof window === 'undefined') return;

    const marker = { mangaxOverlay: key };
    window.history.pushState(marker, '');
    pushedRef.current = true;

    const handlePopState = () => {
      if (pushedRef.current) {
        pushedRef.current = false;
        onBackRef.current();
      }
    };

    window.addEventListener('popstate', handlePopState);
    return () => {
      window.removeEventListener('popstate', handlePopState);
      if (pushedRef.current) {
        pushedRef.current = false;
        // Clean up our synthetic history entry when closed via UI button instead of Back
        if (window.history.state?.mangaxOverlay === key) {
          window.history.back();
        }
      }
    };
  }, [isOpen, key]);
}
