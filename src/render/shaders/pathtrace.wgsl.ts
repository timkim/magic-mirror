// Progressive voxel path tracer. The shader itself is rust/shaders/pathtrace.wgsl, the single
// copy shared with the Rust renderer (see rust/shaders/README.md).

import PATHTRACE_WGSL from '../../../rust/shaders/pathtrace.wgsl?raw';

export { PATHTRACE_WGSL };
