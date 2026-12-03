// Model view: a fast, non-path-traced look for editing, like MagicaVoxel's Model tab.
//
// It reuses the path tracer's header, bindings and voxel traversal (everything before the
// materials section), so both views always agree on the scene and the camera. Its own half is
// rust/shaders/preview.wgsl, the single copy shared with the Rust renderer, which puts the two
// together the same way (preview_wgsl in rust/src/renderer.rs).

import { PATHTRACE_WGSL } from './pathtrace.wgsl';
import PREVIEW_MAIN from '../../../rust/shaders/preview.wgsl?raw';

const MARK = '// ---------- materials ----------';

export const PREVIEW_WGSL = PATHTRACE_WGSL.slice(0, PATHTRACE_WGSL.indexOf(MARK)) + PREVIEW_MAIN;
