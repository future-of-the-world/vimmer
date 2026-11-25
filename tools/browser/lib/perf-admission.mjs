// Pure admission guards: a fast/empty/wrong-view sample is not a performance win.
import assert from 'node:assert/strict';

export function validateView(view, actualDpr, requestedDpr) {
  assert.deepEqual(view.css, [960, 640], 'Requested viewport was not admitted');
  if (requestedDpr !== undefined) {
    assert.equal(actualDpr, Number(requestedDpr), 'Requested DPR was not admitted');
  }
  if (view.rust) {
    for (let axis = 0; axis < 2; axis++) {
      assert(Math.abs(view.rust.logical[axis] - view.css[axis]) < 1,
        'Bevy logical view differs from CSS view; reject this workload');
      assert.equal(view.rust.physical[axis], view.backing[axis]);
    }
  }
}

export function validatePhase(name, before, raw, requirePerf) {
  assert.deepEqual(raw.runtimeErrors, [], `${name}: runtime errors`);
  assert.equal(raw.visibility, 'visible', `${name}: backgrounded measurement`);
  assert(raw.focused, `${name}: unfocused measurement`);
  assert.deepEqual(raw.admission, { blur: 0, hidden: 0 }, `${name}: foreground interrupted during phase`);
  assert.equal(raw.droppedFrames, 0, `${name}: probe ring overflow; shorten the phase`);
  if (requirePerf) assert(raw.rust?.public && before?.public, `${name}: diagnostic admission is required`);
  if (!raw.rust?.public) return false; // Production smoke only; not comparable attribution.
  assert.deepEqual(raw.rust.view, before.view, `${name}: rendering dimensions/settings changed during phase`);
  const state = raw.rust.public;
  const expectedMode = name.startsWith('dense-') || name === 'palette-idle'
    ? 'palette' : name === 'hub-idle' ? 'hub' : 'journey';
  assert.equal(state.mode, expectedMode, `${name}: unexpected scene admission`);
  if (name.includes('active')) {
    assert.equal(state.motion, 'full', `${name}: wrong motion fixture`);
    assert(state.replaying && before.public.replaying, `${name}: playback must span the phase`);
  }
  assert.equal(state.fullmap, name.includes('fullmap-') && !name.endsWith('-exit'));
  if (name === 'dense-fullmap-active-follow') assert.equal(raw.rust.map_framing, 'follow');
  if (name === 'dense-fullmap-active-inspect') assert.equal(raw.rust.map_framing, 'inspect');
  if (name === 'journey-live') {
    assert.notDeepEqual([state.cell, state.half], [before.public.cell, before.public.half],
      'Journey hold did not move the public position');
  }
  if (name.startsWith('journey-fullmap-')) {
    assert(raw.rust.map_view?.pitch < 10, 'Journey wide fixture did not reach the furthest zoom');
  }
  if (name.endsWith('fullmap-inspect-pan')) {
    assert.equal(raw.rust.map_framing, 'inspect');
    assert(raw.rust.map_view && before.map_view, 'Pan admission needs map projection diagnostics');
    const point = view => [view.origin, view.center];
    assert.notDeepEqual(point(raw.rust.map_view), point(before.map_view), 'Pan hold did not change the displayed center');
  }
  if (name === 'dense-fullmap-settled') {
    assert(raw.rust.map_view?.settled_segments >= 10000, 'Dense crosshatch was not admitted');
  }
  return true;
}

export function validateAnchorOverlap(name, before, after, enabled) {
  const b = before?.settled_sample_shadow_census;
  const c = after?.settled_sample_shadow_census;
  assert.equal(after?.map_builder, 'split_lean', `${name}: overlap requires the split renderer`);
  const samplerCalls = after.stages.find(stage => stage.name === 'fullmap_sample')?.calls;
  assert.equal(c?.totals.requests, samplerCalls, `${name}: census must equal sampler call count`);
  assert.equal(c?.totals.invariant_failures, 0);
  assert.equal(c.actual_retained_sample_bytes, 0);
  assert(c.persistent_metadata_bytes_including_stage_totals <= 4096);
  if (name === 'dense-fullmap-active-follow' || name.endsWith('-inspect-pan')) {
    assert(samplerCalls > 0, `${name}: no settled sampling requests`);
  }
  if (name.endsWith('-active-inspect') || name.endsWith('-fullmap-settled')) {
    assert.equal(samplerCalls, 0, `${name}: fixed view resampled settled ink`);
  }
  if (!enabled) {
    assert(b?.anchor_overlap === null && c?.anchor_overlap === null, `${name}: expected overlap probe off`);
    return;
  }
  assert(b?.anchor_overlap && c?.anchor_overlap, `${name}: expected overlap probe on`);
  const groups = ['eligible_equal_key', 'eligible_changed_key', 'cold_or_post_inactivity',
    'generation_changed', 'ink_revision_changed'];
  let requests = 0;
  let anchors = 0;
  for (const key of groups) {
    const { requests: count, overlap_anchors: overlap, new_anchors: added } = c.anchor_overlap[key];
    assert([count, overlap, added].every(v => Number.isSafeInteger(v) && v >= 0), `${name}: invalid overlap counts`);
    assert.equal(b.anchor_overlap[key].requests, 0, `${name}: overlap counters did not reset`);
    if (key === 'eligible_equal_key') assert.equal(added, 0, `${name}: equal key admitted new anchors`);
    if (!key.startsWith('eligible_')) assert.equal(overlap, 0, `${name}: invalid window counted as overlap`);
    requests += count;
    anchors += overlap + added;
  }
  assert.equal(requests, samplerCalls, `${name}: overlap requests do not partition all requests`);
  assert.equal(anchors, c.totals.requested_window_anchors_q.sum, `${name}: overlap and new anchors must partition Q`);
  assert.equal(c.anchor_overlap.eligible_equal_key.requests, c.totals.matching_key_opportunities,
    `${name}: equal-key overlap contradicts key census`);
}

export async function checkPageErrors(page, report) {
  const errors = await page.evaluate(() => window.__vimmerProbe?.runtimeErrors || []);
  if (errors.length) report.errors.push(...errors);
  assert.deepEqual(errors, [], 'Page errors must not be discarded across navigation or run completion');
}

export async function verifyCopy(page, tap, expected) {
  // Never compare against the value that paste itself installed in the stub.
  // Either missing shortcut must fail instead of passing on an unchanged string.
  await page.evaluate(() => { window.__vimmerClipboard = '__vimmer_copy_not_delivered__'; });
  await tap('Control+c');
  assert.equal(await page.evaluate(() => window.__vimmerClipboard), expected,
    'Copy must replace the sentinel with the admitted command');
}
