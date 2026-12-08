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
    const zoomedView = await image();
    await assertHealthy();
    assert.notDeepEqual(zoomedView, pannedView, 'a two-finger pinch zooms the drawing');
    assert.equal(await viewer.evaluate(() => visualViewport.scale), initialPageScale, 'the page itself never zooms');
  } finally {
    await cdp.detach();
  }
}
