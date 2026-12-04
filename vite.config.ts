import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import path from 'path';
import {defineConfig} from 'vite';

export default defineConfig(() => {
  const host = process.env.TAURI_DEV_HOST;
  const hmrDisabled = process.env.DISABLE_HMR === 'true';

  return {
    clearScreen: false,
    plugins: [react(), tailwindcss()],
    envPrefix: ['VITE_', 'TAURI_ENV_*'],
    resolve: {
      alias: {
        '@': path.resolve(__dirname, '.'),
      },
    },
    server: {
      port: 3000,
      strictPort: true,
      host: host || false,
      // HMR is disabled in AI Studio via DISABLE_HMR env var.
      // Do not modify—file watching is disabled to prevent flickering during agent edits.
      hmr: hmrDisabled
        ? false
        : host
          ? { protocol: 'ws', host, port: 3001 }
          : true,
      // Disable file watching when DISABLE_HMR is true to save CPU during agent edits.
      watch: hmrDisabled ? null : { ignored: ['**/src-tauri/**'] },
    },
  };
});
