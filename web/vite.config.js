import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

export default defineConfig({
  plugins: [vue()],
  server: {
    // Demo LAN: setel VITE_HOST=0.0.0.0. Bawaan hanya localhost (temuan audit).
    host: process.env.VITE_HOST || 'localhost',
    port: 5173,
    proxy: {
      // Saat `npm run dev`, /api diteruskan ke container api.
      '/api': {
        target: process.env.VITE_API_TARGET || 'http://localhost:8080',
        changeOrigin: true,
      },
    },
  },
})
