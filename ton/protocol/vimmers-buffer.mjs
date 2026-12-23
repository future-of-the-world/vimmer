// @ton/core uses the Node Buffer global. esbuild injects this browser shim.
export { Buffer } from 'buffer';
