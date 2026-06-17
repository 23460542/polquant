import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

async function openTerminal(page: Page) {
  const consoleErrors: string[] = [];
  page.on('console', (message) => {
    if (message.type() === 'error') {
      consoleErrors.push(message.text());
    }
  });
  page.on('pageerror', (error) => {
    consoleErrors.push(error.message);
  });

  await page.goto('/');
  await expect(page.getByTestId('terminal-shell')).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Terminal' })).toBeVisible();
  await expect(page.getByTestId('instrument-table')).toContainText('PKO');
  return consoleErrors;
}

test('loads the market workstation and supports symbol/module workflow', async ({ page }) => {
  const consoleErrors = await openTerminal(page);

  await expect(page.locator('[data-testid="close-chart"] .price-line')).toHaveCount(1);
  await expect(page.getByTestId('order-book')).toContainText('BID');
  await expect(page.getByTestId('market-tick')).toContainText(/PKO|KGH|PZU|WAITING/);

  await page.getByTestId('instrument-filter').fill('KGH');
  await expect(page.getByTestId('instrument-table')).toContainText('KGH');

  await page.getByTestId('command-input').fill('risk');
  await page.getByTestId('command-input').press('Enter');
  await expect(page.getByRole('heading', { name: 'Paper Snapshot' })).toBeVisible();

  expect(consoleErrors).toEqual([]);
});

test('runs a backtest and refreshes strategy, order, portfolio, and audit panes', async ({ page }) => {
  const consoleErrors = await openTerminal(page);

  await page.getByTestId('run-backtest').click();
  await expect(page.getByTestId('backtest-status')).toHaveText('COMPLETED', { timeout: 30_000 });
  await expect(page.locator('[data-testid="equity-chart"] .equity-line')).toHaveCount(1);
  await expect(page.getByTestId('signals-table')).not.toContainText('NO SIGNALS');
  await expect(page.getByTestId('orders-table')).not.toContainText('NO ORDERS');
  await expect(page.getByTestId('audit-table')).not.toContainText('NO AUDIT EVENTS');

  expect(consoleErrors).toEqual([]);
});

test('has no serious accessibility violations in the primary terminal surface', async ({ page }) => {
  const consoleErrors = await openTerminal(page);

  const results = await new AxeBuilder({ page })
    .include('[data-testid="terminal-shell"]')
    .analyze();
  const seriousViolations = results.violations.filter((violation) =>
    ['critical', 'serious'].includes(violation.impact ?? '')
  );
  expect(seriousViolations).toEqual([]);
  expect(consoleErrors).toEqual([]);
});

test('keeps the workstation responsive and screenshot-stable', async ({ page }) => {
  const consoleErrors = await openTerminal(page);

  const horizontalOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth
  );
  expect(horizontalOverflow).toBeLessThanOrEqual(2);

  await expect(page).toHaveScreenshot('terminal-workstation.png', {
    fullPage: true,
    animations: 'disabled',
    mask: [
      page.getByTestId('market-tick'),
      page.locator('[data-testid="status-md"]'),
      page.locator('[data-testid="status-oms"]')
    ]
  });

  expect(consoleErrors).toEqual([]);
});
