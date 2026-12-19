import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    include: ['src/**/*.test.{ts,tsx}', 'scripts/**/*.test.mjs', 'extension/**/*.test.mjs'],
    exclude: ['node_modules/**', 'nod-original/**', 'nod-mohammed/**', 'dist/**', 'nod-rs/**'],
  },
});
