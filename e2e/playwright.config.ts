import { defineConfig, devices } from '@playwright/test';

const pnpmBin = process.platform === 'win32' ? 'pnpm.cmd' : 'pnpm';

const webServerEnv = Object.fromEntries(
  Object.entries({
    ...process.env,
    VITE_MOCK_TAURI: '1',
  }).filter((entry): entry is [string, string] => typeof entry[1] === 'string'),
);

export default defineConfig({
  testDir: '.',
  testMatch: /.*\.spec\.ts$/,
  fullyParallel: false,
  workers: 1,
  forbidOnly: Boolean(process.env.CI),
  retries: process.env.CI ? 1 : 0,
  reporter: 'list',
  timeout: 30_000,
  expect: {
    timeout: 10_000,
  },
  use: {
    baseURL: 'http://127.0.0.1:4173',
    headless: true,
    viewport: { width: 1280, height: 820 },
    trace: 'retain-on-failure',
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] },
    },
  ],
  webServer: {
    command: `${pnpmBin} exec vite --port 4173 --strictPort --host 127.0.0.1`,
    url: 'http://127.0.0.1:4173',
    reuseExistingServer: false,
    timeout: 60_000,
    env: webServerEnv,
  },
});
