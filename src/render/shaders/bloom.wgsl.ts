// Bloom (weights: bloomWeights in renderer.ts). The shader itself is rust/shaders/bloom.wgsl,
// the single copy shared with the Rust renderer.

import BLOOM_WGSL from '../../../rust/shaders/bloom.wgsl?raw';

export { BLOOM_WGSL };
