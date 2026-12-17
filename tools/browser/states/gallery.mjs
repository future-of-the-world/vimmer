// Implements the two imports used by the gallery: local draft storage and TON.
// There is deliberately no bridge, persistence, account access or real timer for payment.
const {group, state, loadError, preview, vimmy} = window.fixture;
const is = name => state === name;
const mint = group === 'mint';
const draft = mint || ['draft-error','draft-picker','signing'].includes(state);
const held = new Promise(() => {});
const fail = message => { throw new Error(message); };
const account = {key:'mine',address:'0QAM35dKXt4ZWaQkzVLMgx15ykv_T7o5vYjr2cDKhFeDrQwB',network:'testnet'};
const other = {key:'other',address:'0QCJSGuvcQgLErFjWBpkwV_RihkJr0Y0tjfuJ9m6LxUEY5aD'};
const connected = !['disconnected','connect','retry-connect','opening','draft-error'].includes(state) &&
  (group !== 'wallet' || ['connected','invalid','network','signing'].includes(state));
const long = 'North_'.repeat(10)+'Star';
const [variant, length] = state.split('-');
const sampleName = group==='names' ? {
  16:'North_North_Star', 32:'North_'.repeat(4)+'Red_Star',
  48:'North_'.repeat(6)+'Western_Star', 64:long,
}[length] : null;
const art = import(preview).then(async ({compileVmsToVma:compile}) => Promise.all([
  compile(await (await fetch(vimmy)).text()), compile('a;kl;a;jl;a;hj;a;hk;'), compile('dlskdhsj'), compile('ljhk'),
]));
const collection = 'testnet:mock';

// Render the installed wallet widget with no bridge, keys, signers or live links.
async function widget() {
  const imageUrl = document.querySelector('link[rel=icon]').href;
  const wallets = ['Test Wallet','Demo Wallet'].map((name,i)=>({
    name,appName:'mock'+i,imageUrl,aboutUrl:location.origin,platforms:['ios','android'],
    universalLink:location.origin,bridgeUrl:location.origin,
  }));
  const session = {account:{address:'0:'+ '1'.repeat(64),chain:'-3'},provider:'http',
    device:{appName:'mock0',platform:'ios',appVersion:'1',maxProtocolVersion:2,features:['SendTransaction']}};
  const connector = {
    connected, wallet:connected ? session:null, account:connected ? session.account:null,
    getWallets:async()=>wallets, onStatusChange:()=>()=>{}, connect:()=>location.origin,
    sendTransaction:(_,options)=>{ options.onRequestSent?.(); return held; },
  };
  const ui = new window.TON_CONNECT_UI.TonConnectUI({connector, restoreConnection:false,
    widgetRootId:'tc-widget-root',analytics:{mode:'off'}});
  if (connected) void ui.sendTransaction({validUntil:Math.floor(Date.now()/1000)+300,messages:[]});
  else await ui.openModal();
  return held;
}
export const drawingCache = {};
export const saveDraft = async () => {};
export const saveMint = async () => {};
export const renameDraft = async () => { if (is('save-error')) fail('storage'); };
export const deleteDraft = async () => { if (is('discard-error')) fail('storage'); };
export const reserveRetry = async () => !is('changed');
export async function loadDrafts() {
  const [body,diamond,box] = await art;
  const request = {collection,state:'PENDING',payer:'mine',attempt:'attempt',validUntil:1};
  if (is('drafts')) return [{id:'a',handle:'',bytes:diamond},
    {id:'b',handle:'string',bytes:box,mint:{...request,state:'MINTING',submitted:true}}];
  if (is('cached')) return [{id:'a',handle:'Vimmy',bytes:body,mint:{collection,handle:'Vimmy',address:'mock',ownerKey:'mine'}}];
  if (!draft) return [];
  const record = {id:'draft',handle:is('blank')?'':is('invalid-name')?'bad name':'string',
    bytes:is('preview-error')?new Uint8Array():diamond};
  if (['retry','wrong-wallet','retry-connect','retry-bill','changed','uncertain','confirming','approving','signing'].includes(state)) {
    record.mint = request;
    if (is('wrong-wallet')) request.payer='other';
    if (['uncertain','approving','signing'].includes(state)) request.validUntil=Math.floor(Date.now()/1000)+86400;
    if (is('confirming')) Object.assign(request,{state:'MINTING',submitted:true});
  }
  return [record];
}
export const mintBudget = {bytes:is('invalid-drawing')?1:8192,strokes:1024};
export const reader = {
  address:'mock', network:'testnet',
  async page(offset,owner) {
    if (is('loading')) return held;
    if (loadError) fail(loadError);
    const images = await art;
    const names = [sampleName ?? (is('long-name')?long:'Vimmy'),'Violet','Vi','North'];
    const items = names.map((handle,i) => {
      const user = i===1 || i===2 ? other : account;
      return {id:String(i+1),handle,bytes:is('preview') && !i?new Uint8Array():images[i],
        address:'mock-'+i,ownerKey:user.key,owner:user.address};
    });
    const empty = is('cached') || is('empty') && group === 'gallery';
    return {items:empty?[]:items.filter(x=>!owner || owner===x.ownerKey),done:true};
  },
  drawings:async rows=>rows,
  confirmedMint:()=>held,
  async prepareMint() {
    if (is('checking')) return held;
    if (is('rpc')) fail('TON RPC HTTP 429 (claim_status)');
    if (is('getter')) fail('The contract did not return get_config');
    if (is('stack')) fail('Expected a TON stack number');
    const mintCode = {'invalid-name':'INVALID_NAME', 'duplicate-name':'NAME_CLAIMED',
      'duplicate-drawing':'DRAWING_CLAIMED', paused:'MINT_PAUSED'}[state];
    if (mintCode) throw Object.assign(new Error(mintCode), {mintCode});
    return {price:1_000_000_000n,message:{amount:'1200000000'}};
  },
};
export const hasWalletSession = () => connected;
export async function createWallet(update, failed) {
  if (connected) update(is('network')?{wrongNetwork:true}:is('invalid') && group==='wallet'?{invalid:true}:account);
  return {
    async open() {
      if (is('picker') || is('draft-picker') || is('all')) return widget();
      if (is('opening')) return held;
      const name = {declined:'UserRejectsError',transport:'WalletTransportError',manifest:'ManifestNotFoundError',
        'draft-error':'WalletTransportError'}[state];
      failed({name});
    },
    send() {
      if (mint && is('unreachable')) fail('WalletTransportError');
      if (is('declined')) return Promise.reject({name:'UserRejectsError'});
      if (is('unknown')) return Promise.reject(new Error('bridge'));
      if (is('approval')) return held;
      return Promise.resolve();
    },
  };
}

// Local comparison only. The real title and TON link stay in the production layout.
function compareName(title) {
  const adaptive = variant==='adaptive';
  const text = document.createElement(adaptive?'span':'button');
  text.id = 'mock-name';
  text.textContent = sampleName;
  // Keep TON beside the first line even when the button expands to several lines.
  title.parentElement.style.alignItems = 'flex-start';
  title.nextElementSibling.style.marginTop = '.2rem';
  title.style.cssText = 'flex:1; min-width:0';
  text.style.cssText = 'font:inherit; color:inherit; padding:0; border:0; background:none; text-align:left; vertical-align:middle; overflow-wrap:anywhere';
  title.replaceChildren(text);
  let expanded = false;
  function fit() {
    // Handles use only ASCII characters, all of equal width in Fira Mono.
    const width = title.getBoundingClientRect().width;
    const font = parseFloat(getComputedStyle(title).fontSize);
    text.style.fontSize = 'inherit';
    text.style.whiteSpace = 'nowrap';
    text.textContent = sampleName;
    const natural = text.getBoundingClientRect().width;
    if (adaptive) {
      text.style.fontSize = Math.min(font, font*(width-1)/natural)+'px';
      return;
    }
    const fits = natural <= width;
    text.disabled = fits;
    text.style.cursor = fits?'auto':'pointer';
    text.setAttribute('aria-label',sampleName);
    text.setAttribute('aria-expanded',String(expanded || fits));
    if (expanded) text.style.whiteSpace = 'normal';
    else if (!fits) {
      const count = Math.floor((width-1)*sampleName.length/natural)-1;
      text.textContent = sampleName.slice(0,Math.ceil(count/2))+'…'+sampleName.slice(-Math.floor(count/2));
    }
  }
  if (!adaptive) text.onclick = () => { expanded = !expanded; fit(); };
  fit();
  new ResizeObserver(fit).observe(title);
}

export async function show({$,wait,input}) {
  if (is('noscript') || is('unconfigured') || is('unavailable')) return;
  await wait(()=>$('#wallet-button:enabled'));
  if (group==='wallet' && !connected && !draft) $('#wallet-button').click();
  if (group==='gallery' || group==='wallet' && !draft) {
    if (is('drafts')) await wait(()=>$('.drawing-mark:not([hidden])'));
    if (is('picker') || is('all')) await wait(()=>$('#tc-widget-root [aria-modal=true]'));
    if (is('all')) {
      // Mobile pickers already display all the fixture wallets.
      await wait(()=>$('#tc-widget-root').innerText.includes('Test Wallet'));
      const more = [...document.querySelectorAll('#tc-widget-root button')].find(b=>b.textContent.includes('View all'));
      more?.click();
    }
    if (loadError || is('empty')) await wait(()=>$('#shelf-status').textContent);
    if (connected && ['my','connected','long-name','preview'].includes(state)) await wait(()=>$('#drawings li'));
    return;
  }
  if (draft) {
    const card = await wait(()=>$('.drawing-mark:not([hidden])'));
    card.closest('li').click();
    const name = $('#draft-name-input');
    const action = $('#draft-action');
    await wait(()=>$('#draft-picture svg path, #draft-picture .preview-message') || $('#draft-note').textContent);
    if (is('discard')) $('#discard-draft').focus();
    if (is('save-error')) input(name,'string');
    if (is('discard-error')) $('#discard-draft').click();
    if (is('canvas-error')) $('#draft-picture').click();
    if (is('draft-error') || is('draft-picker')) action.click();
    if (is('signing')) void widget();
    if (['bill','checking','invalid-name','invalid-drawing','duplicate-name','duplicate-drawing','paused','rpc','getter','stack',
      'changed','unreachable','declined','retry-bill'].includes(state)) {
      await wait(()=>!action.disabled);
      action.click();
      if (!is('checking')) await wait(()=>!action.disabled);
      if (is('invalid-drawing')) name.focus();
      if (['changed','unreachable','declined'].includes(state)) action.click();
    }
    if (is('signing') || is('draft-picker')) await wait(()=>$('#tc-widget-root [aria-modal=true]'));
    return;
  }
  if (group==='find') {
    $('#find-items').click();
    input($('#find-name'),{empty:'',prefix:'v',exact:'Vi',missing:'missing','long-query':long}[state]??'vi');
    if (['prefix','exact'].includes(state)) await wait(()=>$('#drawings li:not([hidden])'));
    if (['missing','long-query','error'].includes(state)) await wait(()=>$('#shelf-status').textContent);
    return;
  }
  const card = await wait(()=>$('#drawings li:not([hidden])'));
  card.click();
  await wait(()=>$('#detail-picture path') || $('#detail-picture span'));
  if (sampleName) {
    await document.fonts.ready;
    compareName($('#detail-name'));
  }
  if (is('canvas-error')) $('#detail-picture').click();
}
