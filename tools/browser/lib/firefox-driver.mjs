// Installed stock Firefox, explicitly distinct from Playwright-patched Firefox.
// Start a local geckodriver first; keep it and its fresh profile task-owned.
import { launchWebDriver } from './safari-driver.mjs';

export function launchFirefoxStock(options) {
  return launchWebDriver({
    ...options,
    browserName: 'firefox',
    reportName: 'firefox-stock',
    application: 'Firefox',
    driver: process.env.VIMMER_FIREFOX_DRIVER || 'http://127.0.0.1:4446',
    binary: process.env.VIMMER_FIREFOX_BINARY || '/Applications/Firefox.app/Contents/MacOS/firefox',
  });
}
