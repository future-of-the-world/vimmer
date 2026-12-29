const byId = id => document.getElementById(id);
const text = (id, value) => {
  const element = byId(id);
  if (element.textContent !== value) element.textContent = value;
};
const notice = (message, warning) => {
  byId('notice').classList.toggle('warning', warning);
  text('notice', message);
};
const stamp = (seconds, precision = 16) =>
  new Date(seconds * 1000).toISOString().slice(0, precision).replace('T', ' ') + ' UTC';
const count = n => Number(n).toLocaleString('en-US');
function grams(n) {
  const value = BigInt(n);
  const fraction = String(value % 1000000000n)
    .padStart(9, '0')
    .replace(/0+$/, '');
  return (value / 1000000000n).toLocaleString('en-US') + (fraction ? '.' + fraction : '');
}
function node(tag, label) {
  const element = document.createElement(tag);
  if (label != null) element.textContent = label;
  return element;
}
function metrics(list, entries) {
  list.replaceChildren(
    ...entries
      .filter(([, v]) => v != null)
      .map(([label, value]) => {
        const row = node('div');
        row.className = 'metric';
        row.append(node('dt', label), node('dd', value));
        return row;
      }),
  );
}

const roles = { collection: 'Collection', controller: 'Mint Controller', pricing: 'Pricing', validator: 'Validator' };
const grants = { ...roles, workers: 'Worker pool', drawings: 'Drawing registry', names: 'Name registry' };
const articles = new Map();
function account(label, address, health, network) {
  if (!health) return;
  let section = articles.get(label);
  if (!section) {
    section = node('article');
    const heading = node('div');
    heading.className = 'heading';
    const link = node('a');
    link.setAttribute('aria-label', label + ' on Tonviewer');
    heading.append(node('h3', label), link);
    section.append(heading, node('dl'));
    articles.set(label, section);
  }
  const link = section.querySelector('a');
  link.href = 'https://' + (network === 'testnet' ? 'testnet.' : '') + 'tonviewer.com/' + encodeURIComponent(address);
  link.textContent = address.slice(0, 6) + '…' + address.slice(-5);
  link.title = address;
  const rows = [];
  if (health.status !== 'active')
    rows.push(['Status', { uninit: 'Not initialized', missing: 'Not deployed', frozen: 'Frozen' }[health.status]]);
  for (const [key, name] of Object.entries({
    balance: 'Balance',
    escrow: 'Escrow',
    recovery: 'Recovery reserve',
    cleanup: 'Cleanup reserve',
    workerEarmark: 'Worker earmark',
    workerPool: 'Backed worker pool',
    due: 'Unpaid fees',
    accrued: 'Accrued rent',
    available: 'Available',
    shortfall: 'Shortfall',
    annualRent: 'Annual rent',
  })) {
    const n = health[key + 'Nano'];
    if (n != null && (BigInt(n) > 0n || ['balance', 'available', 'annualRent'].includes(key)))
      rows.push([name, grams(n)]);
  }
  if (health.coverageYears != null) rows.push(['Coverage', health.coverageYears + ' years']);
  if (health.active != null)
    rows.push(['Active scans', health.active], ['Reserved cells', count(health.reservedCells)]);
  section.classList.toggle('warning', health.status === 'frozen' || BigInt(health.shortfallNano ?? 0) > 0n);
  metrics(section.querySelector('dl'), rows);
  return section;
}

let days = [],
  selected;
const chart = byId('chart');
function select(index) {
  const point = days[index];
  selected = point.day;
  for (const [i, button] of Array.from(chart.children).entries()) {
    button.tabIndex = index === i ? 0 : -1;
    button.setAttribute('aria-pressed', String(index === i));
  }
  text(
    'day',
    stamp(point.day).slice(0, 10) +
      ' · Registered ' +
      count(point.registered) +
      ' · Settled ' +
      count(point.settled) +
      ' · Refunded ' +
      count(point.refunded) +
      ' · ' +
      grams(point.revenue) +
      ' GRAM',
  );
}
function history(series) {
  const follow = selected === days.at(-1)?.day;
  days = series;
  const peak = Math.max(1, ...days.map(p => p.registered));
  for (const [i, point] of days.entries()) {
    let button = chart.children[i];
    if (!button) {
      button = node('button');
      button.onclick = () => select(i);
      button.onkeydown = event => {
        const target = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: days.length - 1 }[event.key];
        if (!chart.children[target]) return;
        event.preventDefault();
        select(target);
        chart.children[target].focus();
      };
      chart.append(button);
    }
    button.style.setProperty('--bar', (100 * point.registered) / peak + '%');
    button.title = stamp(point.day).slice(0, 10) + ' · ' + count(point.registered) + ' registrations';
    button.setAttribute('aria-label', button.title);
  }
  const index = days.findIndex(p => p.day === selected);
  select(follow || index < 0 ? days.length - 1 : index);
}

let rendered;
function render({ network, collection, observed, snapshot, activity, discovery, registered }) {
  text('network', network === 'testnet' ? 'Testnet' : 'Mainnet');
  text('updated', 'Snapshot ' + stamp(observed, 19) + ' · Discovery ' + discovery);
  // A heartbeat normally changes just the time. Leave the user's selected
  // day, focus and account elements alone when the values haven't changed.
  const values = JSON.stringify([snapshot, activity, registered, discovery]);
  if (values === rendered) return;
  const { mintFeeNano, paused, draining, health, workers = [] } = snapshot;
  text(
    'mint',
    mintFeeNano == null
      ? 'Mint price unavailable'
      : 'Mint price ' + grams(mintFeeNano) + ' GRAM' + (paused || draining ? ' · Paused' : ''),
  );
  text(
    'sync',
    activity?.through
      ? 'Activity through ' + stamp(activity.through) + (activity.complete ? '' : ' · Updating…')
      : 'Synchronizing activity history…',
  );
  byId('activity').hidden = !activity?.through;
  if (activity?.through) {
    const { totals, days } = activity;
    metrics(byId('counts'), [
      ['Registered NFTs', count(discovery === 'caught up at snapshot' ? registered : totals.registered)],
      ['Accepted requests', count(totals.admitted)],
      ['Settled', count(totals.settled)],
      ['Refunded', count(totals.refunded)],
      ['Reported declines', count(totals.declined)],
    ]);
    history(days);
    metrics(byId('revenue'), [
      ['Mint revenue', grams(totals.revenue) + ' GRAM'],
      ['Treasury', grams(totals.treasury) + ' GRAM'],
      ['Infrastructure', grams(BigInt(totals.revenue) - BigInt(totals.treasury)) + ' GRAM'],
      ['Refunded separately', grams(totals.refunds) + ' GRAM'],
    ]);
    metrics(
      byId('funding'),
      Object.entries(grants).map(([key, label]) => [label, grams(totals[key]) + ' GRAM']),
    );
  }
  const visible = [];
  for (const [role, label] of Object.entries(roles)) {
    if (health[role])
      visible.push(account(label, role === 'collection' ? collection : snapshot[role], health[role], network));
  }
  for (const w of workers) visible.push(account('Worker ' + w.slot, w.address, w.health, network));
  const accounts = byId('accounts');
  for (const element of [...accounts.children]) if (!visible.includes(element)) element.remove();
  for (const [i, element] of visible.entries())
    if (accounts.children[i] !== element) accounts.insertBefore(element, accounts.children[i] ?? null);
  byId('report').hidden = false;
  rendered = values;
}

let timer, pending, etag, observed;
async function refresh() {
  clearTimeout(timer);
  pending?.abort();
  if (document.hidden) return;
  const request = (pending = new AbortController());
  try {
    const response = await fetch('/api/status', {
      credentials: 'omit',
      cache: 'no-store',
      signal: AbortSignal.any([request.signal, AbortSignal.timeout(12000)]),
      headers: etag ? { 'If-None-Match': etag } : {},
    });
    if (response.status !== 304) {
      if (!response.ok) throw Error('Status HTTP ' + response.status);
      const data = await response.json();
      if (request.signal.aborted) return;
      render(data);
      observed = data.observed;
      etag = response.headers.get('etag');
    }
    if (!request.signal.aborted) {
      const stale = Date.now() / 1000 - observed > 30;
      notice(stale ? 'Showing an older snapshot' : '', stale);
    }
  } catch (error) {
    if (request.signal.aborted) return;
    console.warn('[status]', error);
    notice(observed ? 'Could not refresh — showing last update' : 'Status unavailable — retrying…', true);
  } finally {
    if (!request.signal.aborted && !document.hidden) timer = setTimeout(refresh, 5000);
  }
}
document.addEventListener('visibilitychange', refresh);
refresh();
