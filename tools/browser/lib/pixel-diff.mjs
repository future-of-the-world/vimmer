// Self-contained function passed to Playwright evaluate, not Node pixel decoding.
export async function pixelDifference(images) {
  const decoded = await Promise.all(
    images.map(async image => {
      const bytes = Uint8Array.from(atob(image), c => c.charCodeAt(0));
      const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
      const ctx = canvas.getContext('2d');
      ctx.drawImage(bitmap, 0, 0);
      bitmap.close();
      return {
        width: canvas.width,
        height: canvas.height,
        data: ctx.getImageData(0, 0, canvas.width, canvas.height).data,
      };
    }),
  );
  if (decoded[0].width !== decoded[1].width || decoded[0].height !== decoded[1].height)
    throw Error('image dimensions differ');
  let pixels = 0,
    maxChannelDelta = 0;
  const examples = [];
  for (let i = 0; i < decoded[0].data.length; i += 4) {
    let changed = false;
    for (let c = 0; c < 4; c++) {
      const delta = Math.abs(decoded[0].data[i + c] - decoded[1].data[i + c]);
      maxChannelDelta = Math.max(maxChannelDelta, delta);
      changed ||= delta !== 0;
    }
    if (changed) {
      pixels++;
      if (examples.length < 10) examples.push([(i / 4) % decoded[0].width, Math.floor(i / 4 / decoded[0].width)]);
    }
  }
  return { pixels, maxChannelDelta, examples };
}
