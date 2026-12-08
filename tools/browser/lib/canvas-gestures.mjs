import assert from 'node:assert/strict';

export async function checkCanvasGestures(viewer) {
  const error = viewer.locator('#error');
  const assertHealthy = async () => assert(await error.isHidden(), await error.textContent());
  await viewer.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  await assertHealthy();
  const setter = await viewer.evaluate(async () => {
    const { set_mobile_canvas_view } = await import(document.querySelector('#vimmer').dataset.module);
    return typeof set_mobile_canvas_view;
  });
  assert.equal(setter, 'function', 'the Canvas page must load a camera-capable module');
  const zoomIn = viewer.getByRole('button', { name: 'Zoom in', exact: true });
  const zoomOut = viewer.getByRole('button', { name: 'Zoom out', exact: true });
  assert(await zoomIn.isVisible() && await zoomOut.isVisible(), 'mobile Canvas exposes both zoom buttons');
  await viewer.setViewportSize({ width: 844, height: 390 });

  const cdp = await viewer.context().newCDPSession(viewer);
  try {
    const touch = (type, ...points) => cdp.send('Input.dispatchTouchEvent', {
      type, touchPoints: points.map(([x, y], id) => ({ id, x, y })),
    });
    // Sample the grid away from Vimmy so an idle blink cannot look like camera movement.
    const image = () => viewer.screenshot({ scale: 'css', clip: { x: 10, y: 10, width: 250, height: 95 } });
    const initialPageScale = await viewer.evaluate(() => visualViewport.scale);
    const initialView = await image();
    await touch('touchStart', [340, 140]);
    await touch('touchMove', [390, 180]);
    await touch('touchEnd');
    const pannedView = await image();
    await assertHealthy();
    assert.notDeepEqual(pannedView, initialView, 'a one-finger drag pans the drawing');
    await touch('touchStart', [340, 140], [440, 140]);
    await touch('touchMove', [285, 140], [495, 140]);
    await touch('touchEnd');
    assert.deepEqual(await image(), pannedView, 'two fingers neither pan nor zoom the drawing');
    assert(await zoomIn.isDisabled(), '1× is the maximum magnification');
    let previousView = pannedView;
    const zoomOutFactors = [2, 3, 5, 10, 20, 30];
    for (const factor of zoomOutFactors) {
      assert(await zoomOut.isEnabled(), `${factor}× zoom-out must be reachable`);
      await zoomOut.tap();
      const rendered = await image();
      assert.notDeepEqual(rendered, previousView, `the camera renders a new view at ${factor}×`);
      previousView = rendered;
    }
    assert(await zoomOut.isDisabled(), '30× is the widest view');
    for (const _ of zoomOutFactors) await zoomIn.tap();
    assert(await zoomIn.isDisabled(), 'the plus button takes six steps back to 1×');
    assert.deepEqual(await image(), pannedView, 'zooming back in restores the prior framing');
    await assertHealthy();
    assert.equal(await viewer.evaluate(() => visualViewport.scale), initialPageScale, 'the page itself never zooms');
  } finally {
    await cdp.detach();
  }
}
