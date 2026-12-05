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

export type BackDecision = 'handled' | 'exit';

declare global {
  interface Window {
    __mangaxNativeBackBridge?: boolean;
    __mangaxHandleAndroidBack?: () => BackDecision;
  }
}

export interface ExitBackController {
  handleBack: (nowMs?: number) => BackDecision;
  reset: () => void;
  isArmed: (nowMs?: number) => boolean;
}

/**
 * Pure double-back-to-exit state machine so timing, reset, and navigation
 * priority rules are deterministic and directly verifiable in automated tests.
 */
export function createExitBackController(options: {
  exitWindowMs?: number;
  onNavigateBack: () => boolean;
  onShowExitPrompt: () => void;
  onHideExitPrompt: () => void;
}): ExitBackController {
  const exitWindowMs = options.exitWindowMs ?? 2200;
  let armedUntil = 0;

  const reset = () => {
    if (armedUntil !== 0) {
      armedUntil = 0;
      options.onHideExitPrompt();
    }
  };

  const isArmed = (nowMs = Date.now()) => armedUntil > 0 && nowMs < armedUntil;

  const handleBack = (nowMs = Date.now()): BackDecision => {
    if (options.onNavigateBack()) {
      reset();
      return 'handled';
    }

    if (armedUntil > 0 && nowMs < armedUntil) {
      armedUntil = 0;
      options.onHideExitPrompt();
      return 'exit';
    }

    armedUntil = nowMs + exitWindowMs;
    options.onShowExitPrompt();
    return 'handled';
  };

  return { handleBack, reset, isArmed };
}

/**
 * Centralized Android hardware/system Back button coordinator with double-back-to-exit.
 *
 * - On Android Tauri APKs, `MainActivity.kt`'s `OnBackPressedDispatcher` calls
 *   `window.__mangaxHandleAndroidBack()` directly, avoiding `window.history.back()`
 *   race conditions and guaranteeing one back press triggers at most one action.
 * - On non-native browsers, a single synthetic history guard keeps browser Back
 *   aligned with the same in-app navigation stack.
 */
export function useAndroidBackNavigation(options: {
  isAtInitialScreen: boolean;
  onNavigateBack: () => boolean;
  exitWindowMs?: number;
}): {
  showExitToast: boolean;
  resetExitConfirmation: () => void;
} {
  const exitWindowMs = options.exitWindowMs ?? 2200;
  const [showExitToast, setShowExitToast] = useState(false);

  const onNavigateBackRef = useRef(options.onNavigateBack);
  onNavigateBackRef.current = options.onNavigateBack;
  const isAtInitialScreenRef = useRef(options.isAtInitialScreen);
  isAtInitialScreenRef.current = options.isAtInitialScreen;

  const toastTimerRef = useRef<number | null>(null);
  const hasBrowserGuardRef = useRef(false);
  const ignorePopCountRef = useRef(0);

  const clearToastTimer = () => {
    if (toastTimerRef.current !== null) {
      window.clearTimeout(toastTimerRef.current);
      toastTimerRef.current = null;
    }
  };

  const controllerRef = useRef<ExitBackController | null>(null);
  if (!controllerRef.current) {
    controllerRef.current = createExitBackController({
      exitWindowMs,
      onNavigateBack: () => {
        if (typeof window !== 'undefined') {
          const dismissEvent = new CustomEvent('mangax:dismiss-transient', { cancelable: true });
          const notCancelled = window.dispatchEvent(dismissEvent);
          if (!notCancelled) {
            return true;
          }
        }
        return onNavigateBackRef.current();
      },
      onShowExitPrompt: () => {
        clearToastTimer();
        setShowExitToast(true);
        toastTimerRef.current = window.setTimeout(() => {
          toastTimerRef.current = null;
          controllerRef.current?.reset();
        }, exitWindowMs);
      },
      onHideExitPrompt: () => {
        clearToastTimer();
        setShowExitToast(false);
      },
    });
  }

  const resetExitConfirmation = () => {
    controllerRef.current?.reset();
  };

  // Navigating away from the initial screen always resets exit confirmation
  useEffect(() => {
    if (!options.isAtInitialScreen) {
      controllerRef.current?.reset();
    }
  }, [options.isAtInitialScreen]);

  // Register native Android bridge (`MainActivity.kt` -> `window.__mangaxHandleAndroidBack`)
  useEffect(() => {
    if (typeof window === 'undefined') return;

    window.__mangaxHandleAndroidBack = (): BackDecision => {
      return controllerRef.current ? controllerRef.current.handleBack() : 'exit';
    };

    return () => {
      clearToastTimer();
      delete window.__mangaxHandleAndroidBack;
    };
  }, []);

  // Browser fallback (skipped on native Android Tauri where MainActivity.kt owns OnBackPressedDispatcher)
  useEffect(() => {
    if (typeof window === 'undefined') return;
    const isNativeAndroid = isTauri() && /android/i.test(navigator.userAgent || '');
    if (isNativeAndroid) return;

    const handlePopState = () => {
      if (ignorePopCountRef.current > 0) {
        ignorePopCountRef.current -= 1;
        return;
      }
      if (window.__mangaxNativeBackBridge) {
        return;
      }
      hasBrowserGuardRef.current = false;
      if (!isAtInitialScreenRef.current) {
        controllerRef.current?.handleBack();
      }
    };

    window.addEventListener('popstate', handlePopState);
    return () => window.removeEventListener('popstate', handlePopState);
  }, []);

  useEffect(() => {
    if (typeof window === 'undefined') return;
    const isNativeAndroid = isTauri() && /android/i.test(navigator.userAgent || '');
    if (isNativeAndroid || window.__mangaxNativeBackBridge) return;

    if (!options.isAtInitialScreen) {
      if (!hasBrowserGuardRef.current) {
        window.history.pushState({ mangaxBackGuard: true }, '');
        hasBrowserGuardRef.current = true;
      }
    } else if (hasBrowserGuardRef.current) {
      hasBrowserGuardRef.current = false;
      if (window.history.state?.mangaxBackGuard === true) {
        ignorePopCountRef.current += 1;
        window.history.back();
      }
    }
  }, [options.isAtInitialScreen]);

  return { showExitToast, resetExitConfirmation };
}

