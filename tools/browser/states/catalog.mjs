import { readFileSync } from 'node:fs';

// Snapshots review the testnet build, the default of the web build script.
const origins = JSON.parse(readFileSync(new URL('../../../deploy/origins.json', import.meta.url), 'utf8')).testnet;
export const domains = {vimmer:new URL(origins.vimmer).hostname, vimmers:new URL(origins.vimmers).hostname};

// Keys are stable review URLs. Labels double as searchable examples of dynamic errors.
const loadError = 'Could not load drawings — reload page';
export const galleryErrors = {
  error: 'TON RPC HTTP 429 (nft/items)',
  'invalid-response': 'Invalid TON index response',
  'invalid-entry': 'Invalid Vimmers index entry',
  'claim-mismatch': 'Item does not match its claim',
  'hash-mismatch': 'Drawing does not match its on-chain ID',
  'cell-chain': 'Invalid drawing cell chain',
  cell: 'Invalid drawing cell',
  stack: 'Invalid TON stack cell',
  number: 'Expected a TON stack number',
  getter: 'The contract did not return get_nft_data',
  timeout: 'The operation was aborted due to timeout',
};
export const gallery = {
  mint: {
    'invalid-drawing': 'Drawing too complex',
    draft: 'Draft · edit name', blank: 'Blank name · Mint disabled', connect: 'Connect · disconnected draft',
    discard: 'Discard focused', checking: 'Checking…',
    bill: 'Attached (testnet) · Mint fee · Execution + storage · Open wallet',
    'invalid-name': 'Letters, numbers and underscores only',
    'duplicate-name': 'Name already taken',
    'duplicate-drawing': 'Drawing already claimed',
    paused: 'Minting paused — try again later', rpc: 'Mint unavailable — try again',
    changed: 'Mint changed — reload to sync',
    unreachable: 'Reconnect your wallet',
    confirming: 'Waiting for confirmation',
    retry: 'Expired · Mint', 'retry-connect': 'Expired · Connect',
    'wrong-wallet': 'Reconnect the original wallet', 'retry-bill': 'Expired · fresh bill',
    'preview-loading': 'Loading…', 'preview-error': 'Invalid drawing', 'save-error': 'Could not save draft',
    'discard-error': 'Could not discard draft',
    'canvas-error': 'Allow pop-ups to open Canvas',
  },
  gallery: {
    my: 'My · connected', disconnected: 'My · Connect', loading: 'My · reading index',
    empty: 'No drawings found for this wallet', drafts: 'DRAFT · Untitled draft · MINTING',
    'long-name': '64-character drawing name', preview: 'Preview unavailable',
    ...Object.fromEntries(Object.keys(galleryErrors).map(key=>[key, loadError])),
    unconfigured: 'TON is not configured in this build',
    unavailable: loadError,
    noscript: 'Enable JavaScript to view the drawings', missing: `Page not found · Sad Vimmy · ${domains.vimmers} →`,
  },
  find: { empty: 'Type or paste a name', loading: 'Searching · no results yet', prefix: 'Prefix matches',
    exact: 'Exact match first', missing: 'No names start with missing',
    error: loadError, 'long-query': 'No names start with a long search query' },
  wallet: { picker:'Connect your TON wallet · Scan with your mobile wallet · Available wallets', all:'View all wallets · TON Connect', 'draft-picker':'Connect wallet inside draft',
    signing:'Confirm transaction in your wallet · TON Connect', opening: 'Opening…', connected: 'Connected · address and Reset',
    network: 'Switch to a testnet wallet',
    invalid: 'Wallet address or network unavailable', declined: 'Connection canceled in the wallet',
    transport: 'Wallet unreachable — check your connection',
    manifest: 'Wallet setup failed — reload page',
    error: 'Wallet connection failed — try again', 'draft-error': 'Wallet connection error inside draft' },
  names: Object.fromEntries([16,32,48,64].flatMap(size=>[
    [`reveal-${size}`, `A · ${size} characters · Tap shortened name to expand`],
    [`adaptive-${size}`, `B · ${size} characters · Adaptive font size`],
  ])),
  drawing: { detail: 'Drawing · TON →', cached: 'Restored drawing',
    'long-name': 'Long drawing title', preview: 'Preview unavailable',
    'canvas-error': 'Allow pop-ups to open Canvas' },
};

export const webglScreens = {
  error: 'WebGL2 required',
  heart: 'WebGL2 required · Broken heart experiment',
  glance: 'WebGL2 required · Longing glance',
};

export const site = {
  home: { canvas: 'Canvas selected', tour: 'Interactive tour selected', gallery: 'Vimmers selected', missing: `Page not found · Sad Vimmy · ${domains.vimmer} →` },
  canvas: { loading: 'Loading…', empty: 'Blank Canvas', drawing: 'Drawing on Canvas', fullmap: 'Fullmap',
    ...webglScreens,
    missing: 'No drawing received',
    'doom-loading': 'Doom loading · Shift+Esc return', 'doom-error': 'Doom unavailable · R retry · Shift+Esc return' },
  export: {
    ready: 'Download · Copy · Make it yours', copied: 'Copied', preparing: 'Preparing drawing…',
    empty: 'There is no ink to export yet', unfinished: 'Let Vimmy finish, then press E',
    complex: 'Drawing too complex to export',
    failed: 'Could not export this drawing', preview: 'Could not export this drawing',
    clipboard: 'Could not copy VMS. Check clipboard permissions.', download: 'Could not download WebP.',
    blocked: 'Allow pop-ups to open this drawing.', timeout: 'The drawing handoff timed out. Try opening it again.',
    invalid: 'The drawing is empty or too large to open.',
  },
  text: { recording: 'Recording text · Enter / draw · Shift+Enter / new line · Esc / cancel', multiline: 'Multiple lines',
    busy: 'Wait for Vimmy to finish',
    size: 'Text is too long',
    render: 'Could not draw text', symbol: 'Cannot draw symbol ✧' },
  playback: { key: 'Press any key to start drawing.', tap: 'Tap to start drawing.',
    viewer: 'Mobile · zoom and Fullmap', map: 'Mobile · zoom and Canvas',
    ...Object.fromEntries([1,2,3,5,10].map(n => [`speed-${n}`, `Mobile · Speed ${n}×`])) },
  tour: { intro: 'From a single step to nested cycles', play: 'Play on canvas → selected',
    left:'Press h (left)', down:'Press j (down)', up:'Press k (up)', reverse:'Press apostrophe (reverse ink)',
    wrong: 'Not quite. Step 1 · wrong key', drawing: 'Drawing…', complete: 'Lesson complete.',
    error: 'Practice could not load. Close and reopen it to retry.' },
};
