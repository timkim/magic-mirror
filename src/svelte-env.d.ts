/// <reference types="svelte" />
/// <reference types="vite/client" />

// The shaders are plain text files in rust/shaders, shared with the Rust renderer. Vite and
// vitest read them through `?raw`; the esbuild bundles (package.json) use --loader:.wgsl=text.
declare module '*.wgsl?raw' {
  const source: string;
  export default source;
}
declare module '*.wgsl' {
  const source: string;
  export default source;
}
