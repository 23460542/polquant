import { defineConfig, devices } from '@playwright/test';

const port = Number(process.env.POLQUANT_E2E_PORT ?? '18080');
const baseURL = process.env.POLQUANT_E2E_BASE_URL ?? `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: './tests/e2e',
  fullyParallel: false,
  workers: 1,
  forbidOnly: Boolean(process.env.CI),
  reporter: process.env.CI ? [['github'], ['html', { open: 'never' }]] : 'list',
  timeout: 60_000,
  expect: {
    timeout: 12_000,
    toHaveScreenshot: {
      maxDiffPixelRatio: 0.025
    }
  },
  use: {
    baseURL,
    trace: 'retain-on-failure'
  },
  webServer: {
    command:
      `bash -lc 'rm -rf /tmp/polquant-e2e && mkdir -p /tmp/polquant-e2e && ` +
      `POLQUANT_SERVER_PORT=${port} POLQUANT_LOCAL_DATA_DIR=/tmp/polquant-e2e cargo run -p polquant-server'`,
    url: baseURL,
    reuseExistingServer: !process.env.CI,
    timeout: 120_000
  },
  projects: [
    {
      name: 'chromium-desktop',
      use: { ...devices['Desktop Chrome'], viewport: { width: 1440, height: 900 } }
    },
    {
      name: 'chromium-laptop',
      use: { ...devices['Desktop Chrome'], viewport: { width: 1280, height: 800 } }
    },
    {
      name: 'chromium-mobile',
      use: { ...devices['Pixel 5'], viewport: { width: 390, height: 844 } }
    }
  ]
});
