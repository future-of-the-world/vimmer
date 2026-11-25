const playwrightBrowsers = ['chrome', 'firefox', 'webkit'];

export function resolveCheckBrowsers(requested, headlessSetting, headedOnly) {
  if (headlessSetting !== undefined && !['0', '1'].includes(headlessSetting)) {
    throw new Error('VIMMER_HEADLESS must be 0 (headed) or 1 (headless)');
  }
  const headless = headlessSetting !== '0';
  const names = requested.length ? requested : playwrightBrowsers;
  for (const name of names) {
    if (playwrightBrowsers.includes(name)) continue;
    if (!headedOnly.includes(name)) throw new Error(`Unknown browser ${name}`);
    if (headless) throw new Error(`${name} requires a visible window; rerun with VIMMER_HEADLESS=0`);
  }
  return { headless, names };
}
