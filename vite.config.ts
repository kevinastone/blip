import adapter from '@sveltejs/adapter-static'
import { sveltekit } from '@sveltejs/kit/vite'
import tailwindcss from '@tailwindcss/vite'
import { defineConfig } from 'vitest/config'

const backend = 'http://127.0.0.1:8080'

export default defineConfig({
  plugins: [
    sveltekit({
      adapter: adapter({
        pages: 'dist',
        assets: 'dist',
        fallback: 'index.html',
      }),
      appDir: 'assets',
      files: {
        src: 'web',
        assets: 'web/public',
      },
      csp: {
        mode: 'hash',
        directives: {
          'script-src': ['self'],
        },
      },
    }),
    tailwindcss(),
  ],
  resolve: process.env.VITEST ? { conditions: ['browser'] } : undefined,
  server: {
    proxy: {
      '/api': backend,
      '/healthz': backend,
      '/readyz': backend,
      '/metrics': backend,
    },
  },
  test: {
    environment: 'happy-dom',
    setupFiles: ['./web/test-setup.ts'],
    include: ['web/**/*.test.ts'],
  },
})
