// Render the real Wasm Canvas and export dialog. Freeze transient labels rather
// than accessing the clipboard, starting a download, or opening a real handoff.
export async function show({$,key,wait,sleep}) {
  const {group,state,label} = window.fixture;
  const canvas = $('#vimmer');
  if (group==='canvas' && state==='loading') {
    $('#canvas-loading p').style.visibility='visible';
    return;
  }
  if (group==='canvas' && ['error','missing'].includes(state)) {
    $('#canvas-loading').remove();
    $('#error').hidden=false;
    $('#error').textContent='Could not start Vimmer. Use a WebGL2-capable browser with hardware acceleration enabled.\n'+
      (state==='missing'?label:'WebGL2 is unavailable.');
    return;
  }
  await wait(()=>!$('#canvas-loading'));
  if (!$('#error').hidden) throw Error($('#error').textContent);
  const wasm = await import(canvas.dataset.module);
  if (group==='playback') {
    if (state==='key' || state==='tap') {
      $('#sound-hint span').textContent=label;
      $('#sound-hint').hidden=false;
    } else {
      await wait(()=>!$('#canvas-map').hidden);
      wasm.queue_paste('a;kl;a;jl;a;hj;a;hk;');
      if (state==='map') {
        $('#canvas-map').click();
        await wait(()=>$('#canvas-map').textContent==='Canvas');
      }
      if (state.startsWith('speed-')) {
        const speed=$('#canvas-speed');
        speed.hidden=false;
        speed.textContent=`Speed ${state.slice(6)}×`;
        speed.setAttribute('aria-disabled',String(state==='speed-10'));
      }
    }
    return;
  }
  if (state.startsWith('doom-')) {
    $('#doom-status').hidden=false;
    $('#doom-status').textContent=label;
    return;
  }
  if (group==='text') {
    await wait(()=>wasm.canvas_key_scope() & 64);
    key(canvas,'t','KeyT');
    await wait(()=>!$('#canvas-text').hidden);
    if (state!=='recording') $('#canvas-text-input').value=state==='multiline'?'Hello\nVimmy':
      ['font','symbol'].includes(state)?'✧':'Hello';
    if (!['recording','multiline'].includes(state)) $('#canvas-text output').textContent=label;
    return;
  }
  if (state!=='empty') {
    wasm.queue_paste('a;kl;a;jl;a;hj;a;hk;');
    await sleep(900);
  }
  if (state==='fullmap') {
    for (let i=0;i<4;i++) {
      canvas.dispatchEvent(new KeyboardEvent('keydown',{key:'=',code:'Equal',bubbles:true}));
      await sleep(i<3?90:1250);
      canvas.dispatchEvent(new KeyboardEvent('keyup',{key:'=',code:'Equal',bubbles:true}));
      await sleep(100);
    }
    await wait(()=>wasm.canvas_key_scope() & 2);
  }
  if (group!=='export') return;
  await wait(()=>wasm.canvas_key_scope() & 4);
  key(canvas,'e','KeyE');
  const dialog=$('#drawing-export'), status=dialog.querySelector('[role=status]');
  await wait(()=>dialog.open && status.textContent!=='Preparing drawing…');
  const footer=dialog.querySelector('footer'), preview=$('#drawing-preview'), copy=$('#copy-vms');
  if (state==='empty') return;
  if (preview.hidden) throw Error('Missing Canvas export preview');
  if (state==='ready') return;
  if (state==='copied') { copy.textContent=label; copy.focus(); return; }
  status.textContent=label;
  preview.hidden=['preparing','preview'].includes(state);
  footer.hidden=['preparing','unfinished'].includes(state);
  if (footer.hidden) dialog.focus();
  if (['image','grid','size','range','vms'].includes(state)) {
    copy.hidden=copy.disabled=true;
    $('#open-vimmers-draft').hidden=state!=='vms';
  }
  if (state==='clipboard') copy.focus();
  if (['timeout','blocked','invalid'].includes(state)) $('#open-vimmers-draft').focus();
}
