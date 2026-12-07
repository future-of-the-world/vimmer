export function compileVmsToVma(source: string): Promise<Uint8Array>;
export function renderVmaPreview(svg: SVGSVGElement, bytes: Uint8Array): Promise<void>;
export function renderDraftPreview(svg: SVGSVGElement, bytes: Uint8Array): Promise<void>;

export interface PreviewOptions {
  ink?: string;
  pen?: string;
  exactInk?: boolean;
}

export interface Preview {
  /** Playback duration in milliseconds. Zero for still or empty pictures. */
  readonly duration: number;
  /** Render at a playback time, or omit the time to draw the complete picture. */
  render(elapsedMs?: number, showPen?: boolean): void;
}

export function createVmsPreview(
  canvas: HTMLCanvasElement | OffscreenCanvas, source: string, options?: PreviewOptions,
): Promise<Preview>;

export function createVmsPractice(
  canvas: HTMLCanvasElement | OffscreenCanvas, source: string,
): Promise<Preview & { timeAtOffset(offset: number): number }>;

export function createVmaPreview(
  canvas: HTMLCanvasElement | OffscreenCanvas, bytes: Uint8Array, options?: PreviewOptions,
): Promise<Preview>;
