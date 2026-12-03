// Denoiser: an edge-avoiding à-trous wavelet filter. The shader itself is
// rust/shaders/denoise.wgsl, the single copy shared with the Rust renderer.

import DENOISE_WGSL from '../../../rust/shaders/denoise.wgsl?raw';

export { DENOISE_WGSL };
