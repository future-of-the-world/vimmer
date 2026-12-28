export function drawingIdentity(): Promise<(bytes: Uint8Array) => Uint8Array>;
export function validatorPlan(): Promise<(bytes: Uint8Array, work: Uint32Array, compact: boolean) => BigUint64Array>;
export function validateMintVma(bytes: Uint8Array, budget: { bytes: number; strokes: number }): Promise<Uint32Array>;
export function compileVmsToVma(source: string): Promise<Uint8Array>;
export function renderVmaPreview(svg: SVGSVGElement, bytes: Uint8Array): Promise<VmaInkSize>;
export function renderDraftPreview(svg: SVGSVGElement, bytes: Uint8Array): Promise<VmaInkSize>;

/** Tight ink bounds, including stroke width, in Vimmer cells. */
export interface InkSize {
  width: number;
  height: number;
}

export interface VmaInkSize extends InkSize {
  /** Contains a stroke with unequal, nonzero axis lengths. */
  offAxis: boolean;
}

export interface PreviewOptions {
  ink?: string;
  pen?: string;
  exactInk?: boolean;
}

export interface Preview {
  /** Bounds of the finished ink, or null for an inkless preview. */
  readonly inkSize: InkSize | null;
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
