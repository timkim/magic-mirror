// GPU side of Magic Mirror. Independent of the DOM: it takes a GPUDevice and renders into
// any texture view, so the same code runs in the browser and in headless render workers.

import { PATHTRACE_WGSL } from './shaders/pathtrace.wgsl';
import { PREVIEW_WGSL } from './shaders/preview.wgsl';
import { PRESENT_WGSL } from './shaders/present.wgsl';
import { BLOOM_WGSL } from './shaders/bloom.wgsl';
import { DENOISE_WGSL } from './shaders/denoise.wgsl';
import { buildMaterialTable } from './materials';
import type { GridBox, VoxelGrid } from '../vox/scene';
import type { VoxDict } from '../vox/types';

export type Vec3 = [number, number, number];

export interface CameraParams {
  position: Vec3;
  forward: Vec3;
  right: Vec3;
  up: Vec3;
  /** tan(fov/2) for perspective, half-height for orthographic. */
  scale: number;
  orthographic: boolean;
  aperture: number;
  focusDistance: number;
}

export type SkyMode = 'uniform' | 'atmosphere' | 'hdr';

export interface LightingParams {
  sunDirection: Vec3; // towards the sun
  sunCosRadius: number;
  sunColor: Vec3; // already multiplied by intensity
  sunEnabled: boolean;
  sunDisk: boolean;
  skyMode: SkyMode;
  skyColor: Vec3; // uniform sky radiance
  rayleigh: Vec3; // atmosphere Rayleigh colour × density
  mieColor: Vec3;
  mieDensity: number;
  mieG: number;
  mieExtinction: number; // what the haze removes / what it scatters
  atmosphereSun: Vec3; // the sun as the atmosphere's scattering sees it (colour × intensity × sky gain)
  hdrIntensity: number;
  hdrRotation: number; // radians
  background: Vec3 | null; // null = show the sky behind the scene
  ground: Vec3 | null; // null = no ground plane
  groundHeight: number;
  /** How the present pass shows radiance: exposure and tone curve (see PostParams). */
  display: [number, number];
  horizonFade: number; // 0 = ground runs to the horizon
  fogColor: Vec3;
  fogDensity: number; // extinction per voxel; 0 = no fog
  fogG: number;
}

export interface PostParams {
  exposure: number; // linear multiplier
  tonemap: 'none' | 'aces' | 'reinhard';
  gamma: number;
  vignette: number;
  bloomMix: number;
  bloomScale: number; // blur size relative to image height
  bloomAspect: number; // 0.5 = round; higher = wider
  bloomThreshold: number;
  /** Denoiser strength; 0 = off. */
  denoise: number;
}

/** MagicaVoxel's sampling settings (Render tab: Bounce and Sample). */
export interface SamplingParams {
  diffuse: number;
  specular: number;
  scatter: number;
  /** Cap on indirect light per sample; 0 = none. */
  energy: number;
  stochastic: boolean;
  misReflect: boolean;
  misScatter: boolean;
  pixelated: boolean;
  antiAliasing: boolean;
  shadow: boolean;
  trShadow: boolean;
}

export interface FrameParams {
  camera: CameraParams;
  lighting: LightingParams;
  maxBounces: number;
  sampling: SamplingParams;
}

const PARAMS_BYTES = 21 * 16;

export class Renderer {
  readonly device: GPUDevice;
  private format: GPUTextureFormat;
  private tracePipeline: GPUComputePipeline;
  private presentPipeline: GPURenderPipeline;
  private bloomPrep: GPUComputePipeline;
  private bloomBlur: GPUComputePipeline;
  private bloomAcc: GPUComputePipeline;
  private params: GPUBuffer;
  private post: GPUBuffer;
  private bloomUniforms: GPUBuffer[];
  private materials: GPUBuffer;
  /** Glowing voxels the tracer aims at (SparseGrid.lamps), and the material table they came from. */
  private lamps: GPUBuffer;
  private materialTable: Float32Array | null = null;
  private sampler: GPUSampler;
  /** Voxel bricks (512 bytes each) and the brick map pointing into them; see vox/grid.ts. */
  private pool: GPUBuffer | null = null;
  private brickTex: GPUTexture | null = null;
  private envTex: GPUTexture;
  private envTable: GPUBuffer;
  private envSampleSize: [number, number] = [0, 0];
  private accum: GPUBuffer | null = null;
  private bloomA: GPUTexture | null = null;
  private bloomB: GPUTexture | null = null;
  /** The bloom sum, ping-ponged; the last level always lands in bloomD. */
  private bloomC: GPUTexture | null = null;
  private bloomD: GPUTexture | null = null;
  /** Where a level is blurred to when the level before it must be kept (see bloomSteps). */
  private bloomE: GPUTexture | null = null;
  private traceGroup: GPUBindGroup | null = null;
  private presentGroup: GPUBindGroup | null = null;
  private bloomGroups: GPUBindGroup[] = [];
  /** Per bloom level: blur across, blur down, add to the sum; then the same three leaving the
   *  level's source as it was (for wide blurs, see bloomSteps). */
  private bloomLevels: GPUBindGroup[][] = [];
  // Denoiser: first-hit guides, two ping-pong buffers, one uniform buffer per pass.
  private feat: GPUBuffer | null = null;
  private pingA: GPUBuffer | null = null;
  private pingB: GPUBuffer | null = null;
  private denoiseLayout: GPUBindGroupLayout;
  private denoisePipes: { prep: GPUComputePipeline; atrous: GPUComputePipeline; finish: GPUComputePipeline };
  private denoiseUniforms: GPUBuffer[];
  private denoiseGroups: GPUBindGroup[] = [];
  private presentDenoised: GPUBindGroup | null = null;
  private bloomPrepDenoised: GPUBindGroup | null = null;
  private denoised: GPUBuffer | null = null;
  private lastDenoise = '';
  /** Bumped on every reset, so a restarted render is denoised again even at the same sample count. */
  private renderId = 0;
  // Model view (preview.wgsl.ts): one flat-shaded pass into its own buffer, redrawn only
  // when something changed, so the path tracer's progress survives switching views.
  private previewPipeline: GPUComputePipeline;
  private previewParams: GPUBuffer;
  private previewFocus: GPUBuffer;
  /** Selected voxels for the model view (none in the web app yet). */
  private previewSelection: GPUBuffer;
  private previewBuf: GPUBuffer | null = null;
  /** The model view's own size: it fills the viewport, whatever the render's resolution. */
  modelWidth = 1;
  modelHeight = 1;
  private previewGroup: GPUBindGroup | null = null;
  private presentPreview: GPUBindGroup | null = null;
  /** Bumped whenever the picture would change (camera, scene, size). */
  private version = 0;
  private previewVersion = -1;
  static readonly DENOISE_PASSES = 5;
  private grid: VoxelGrid | null = null;
  private frame: FrameParams | null = null;
  private staging: GPUBuffer[] = [];
  hasEnvironment = false;
  width = 0;
  height = 0;
  /** Samples accumulated per pixel since the last reset. */
  samples = 0;
  private seed = 1;

  constructor(device: GPUDevice, format: GPUTextureFormat) {
    this.device = device;
    this.format = format;
    const traceShader = device.createShaderModule({ label: 'pathtrace', code: PATHTRACE_WGSL });
    this.tracePipeline = device.createComputePipeline({ label: 'pathtrace', layout: 'auto', compute: { module: traceShader, entryPoint: 'main' } });
    const previewShader = device.createShaderModule({ label: 'preview', code: PREVIEW_WGSL });
    this.previewPipeline = device.createComputePipeline({ label: 'preview', layout: 'auto', compute: { module: previewShader, entryPoint: 'preview' } });
    const presentShader = device.createShaderModule({ label: 'present', code: PRESENT_WGSL });
    this.presentPipeline = device.createRenderPipeline({
      label: 'present',
      layout: 'auto',
      vertex: { module: presentShader, entryPoint: 'vs' },
      fragment: { module: presentShader, entryPoint: 'fs', targets: [{ format }] },
      primitive: { topology: 'triangle-list' },
    });
    const bloomShader = device.createShaderModule({ label: 'bloom', code: BLOOM_WGSL });
    this.bloomPrep = device.createComputePipeline({ label: 'bloom-prep', layout: 'auto', compute: { module: bloomShader, entryPoint: 'prep' } });
    this.bloomBlur = device.createComputePipeline({ label: 'bloom-blur', layout: 'auto', compute: { module: bloomShader, entryPoint: 'blur' } });
    this.bloomAcc = device.createComputePipeline({ label: 'bloom-acc', layout: 'auto', compute: { module: bloomShader, entryPoint: 'accumulate' } });
    const dn = device.createShaderModule({ label: 'denoise', code: DENOISE_WGSL });
    const S = GPUShaderStage.COMPUTE;
    this.denoiseLayout = device.createBindGroupLayout({
      label: 'denoise',
      entries: [
        { binding: 0, visibility: S, buffer: { type: 'uniform' } },
        { binding: 1, visibility: S, buffer: { type: 'read-only-storage' } },
        { binding: 2, visibility: S, buffer: { type: 'read-only-storage' } },
        { binding: 3, visibility: S, buffer: { type: 'read-only-storage' } },
        { binding: 4, visibility: S, buffer: { type: 'storage' } },
      ],
    });
    const dl = device.createPipelineLayout({ bindGroupLayouts: [this.denoiseLayout] });
    const pipe = (entryPoint: string) => device.createComputePipeline({ label: `denoise-${entryPoint}`, layout: dl, compute: { module: dn, entryPoint } });
    this.denoisePipes = { prep: pipe('prep'), atrous: pipe('atrous'), finish: pipe('finish') };
    this.denoiseUniforms = Array.from({ length: Renderer.DENOISE_PASSES + 2 }, () => device.createBuffer({ size: 32, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST }));

    const U = GPUBufferUsage;
    this.params = device.createBuffer({ size: PARAMS_BYTES, usage: U.UNIFORM | U.COPY_DST });
    this.previewParams = device.createBuffer({ size: PARAMS_BYTES, usage: U.UNIFORM | U.COPY_DST });
    this.previewFocus = device.createBuffer({ size: 32, usage: U.UNIFORM | U.COPY_DST });
    this.previewSelection = device.createBuffer({ size: 64, usage: U.STORAGE | U.COPY_DST });
    this.post = device.createBuffer({ size: 32, usage: U.UNIFORM | U.COPY_DST });
    this.bloomUniforms = Array.from({ length: 1 + 3 * BLOOM_LEVELS }, () => device.createBuffer({ size: 48, usage: U.UNIFORM | U.COPY_DST }));
    this.materials = device.createBuffer({ size: 256 * 64, usage: U.STORAGE | U.COPY_DST });
    this.lamps = device.createBuffer({ label: 'lamps', size: 16, usage: U.STORAGE | U.COPY_DST });
    this.sampler = device.createSampler({ magFilter: 'linear', minFilter: 'linear' });
    this.envTex = this.makeEnvTexture(1, 1, new Uint16Array(4));
    this.envTable = this.makeEnvTable(new Float32Array(4));
  }

  /** Check shaders compiled; returns error messages (empty when fine). */
  static async shaderErrors(device: GPUDevice): Promise<string[]> {
    const errs: string[] = [];
    for (const [label, code] of [['pathtrace', PATHTRACE_WGSL], ['present', PRESENT_WGSL], ['bloom', BLOOM_WGSL], ['denoise', DENOISE_WGSL], ['preview', PREVIEW_WGSL]]) {
      const info = await device.createShaderModule({ label, code }).getCompilationInfo();
      for (const m of info.messages) if (m.type === 'error') errs.push(`${label}:${m.lineNum}:${m.linePos} ${m.message}`);
    }
    return errs;
  }

  setScene(grid: VoxelGrid, palette: Uint8Array, materials: Map<number, VoxDict>) {
    const d = this.device;
    const max = d.limits.maxTextureDimension3D;
    if (grid.bdims.some((n) => n > max)) throw new Error(`Scene is ${grid.dims.join('×')} voxels; this GPU allows ${max * 8} per axis.`);
    this.brickTex?.destroy();
    this.grid = grid;
    const [bx, by, bz] = grid.bdims;
    // The brick map: one u32 per brick, 0 = empty, else 1 + its slot in the pool.
    this.brickTex = d.createTexture({ size: [bx, by, bz], dimension: '3d', format: 'r32uint', usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST });
    d.queue.writeTexture({ texture: this.brickTex }, grid.map as Uint32Array<ArrayBuffer>, { bytesPerRow: bx * 4, rowsPerImage: by }, [bx, by, bz]);
    this.uploadPool(true);
    this.materialTable = buildMaterialTable(palette, materials);
    d.queue.writeBuffer(this.materials, 0, this.materialTable as Float32Array<ArrayBuffer>);
    this.updateLamps(false);
    this.rebind();
    this.reset();
  }

  /** Rebuild the lamp list from the grid (after the scene, an edit or the materials changed). */
  private updateLamps(rebind = true) {
    if (!this.grid || !this.materialTable) return;
    const data = this.grid.lamps(this.materialTable);
    if (this.lamps.size < data.byteLength) {
      this.lamps.destroy();
      this.lamps = this.device.createBuffer({ label: 'lamps', size: Math.ceil((data.byteLength * 1.5) / 16) * 16, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST });
      if (rebind) this.rebind();
    }
    this.device.queue.writeBuffer(this.lamps, 0, data as Float32Array<ArrayBuffer>);
  }

  /** Re-upload the palette and materials (after colour or material edits). */
  setMaterials(palette: Uint8Array, materials: Map<number, VoxDict>) {
    this.materialTable = buildMaterialTable(palette, materials);
    this.device.queue.writeBuffer(this.materials, 0, this.materialTable as Float32Array<ArrayBuffer>);
    this.updateLamps();
    this.reset();
  }

  /** Make sure the GPU pool holds every slot; grows (and rebinds) when the grid outgrew it. */
  private uploadPool(all: boolean, slots?: Iterable<number>) {
    const g = this.grid!, d = this.device;
    const need = Math.max(1, g.slots) * 512;
    if (!this.pool || this.pool.size < need) {
      this.pool?.destroy();
      // Room to grow, so editing doesn't reallocate on every new brick.
      const size = Math.min(d.limits.maxStorageBufferBindingSize, Math.max(need * 1.5, 1 << 20));
      if (size < need) throw new Error(`This scene needs ${Math.round(need / 1048576)} MB of voxel bricks; this GPU allows ${Math.round(d.limits.maxStorageBufferBindingSize / 1048576)} MB.`);
      this.pool = d.createBuffer({ label: 'voxel bricks', size: Math.ceil(size / 4) * 4, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST });
      all = true;
      if (this.brickTex) this.rebind();
    }
    if (all) {
      d.queue.writeBuffer(this.pool, 0, g.pool.buffer as ArrayBuffer, g.pool.byteOffset, Math.ceil(need / 4) * 4);
      return;
    }
    for (const slot of slots ?? []) d.queue.writeBuffer(this.pool, slot * 512, g.pool.buffer as ArrayBuffer, g.pool.byteOffset + slot * 512, 512);
  }

  /**
   * Re-upload only the changed parts of the grid set with setScene (same grid object,
   * e.g. after SceneBaker.setTime or an edit). Much faster than setScene for animation.
   */
  updateRegions(boxes: GridBox[]) {
    const g = this.grid, d = this.device;
    if (!g || !this.brickTex || boxes.length === 0) return;
    const [bx, by] = g.bdims;
    const grew = !this.pool || this.pool.size < g.slots * 512;
    if (grew) this.uploadPool(true);
    for (const b of boxes) {
      const lo = b.min.map((v) => Math.max(0, v >> 3)), hi = b.max.map((v, i) => Math.min(g.bdims[i] - 1, v >> 3));
      const sx = hi[0] - lo[0] + 1, sy = hi[1] - lo[1] + 1, sz = hi[2] - lo[2] + 1;
      if (sx <= 0 || sy <= 0 || sz <= 0) continue;
      const sub = new Uint32Array(sx * sy * sz);
      const slots: number[] = [];
      for (let k = 0; k < sz; k++)
        for (let j = 0; j < sy; j++) {
          const src = lo[0] + bx * (lo[1] + j + by * (lo[2] + k));
          const row = g.map.subarray(src, src + sx);
          sub.set(row, sx * (j + sy * k));
          for (const m of row) if (m) slots.push(m - 1);
        }
      d.queue.writeTexture({ texture: this.brickTex, origin: lo as [number, number, number] }, sub, { bytesPerRow: sx * 4, rowsPerImage: sy }, [sx, sy, sz]);
      if (!grew) this.uploadPool(false, slots);
    }
    this.updateLamps();
    this.reset();
  }

  setEnvironment(env: { width: number; height: number; data: Uint16Array; sampling?: { width: number; height: number; table: Float32Array } } | null) {
    this.envTex.destroy();
    this.envTable.destroy();
    this.envTex = env ? this.makeEnvTexture(env.width, env.height, env.data) : this.makeEnvTexture(1, 1, new Uint16Array(4));
    this.envTable = this.makeEnvTable(env?.sampling?.table ?? new Float32Array(4));
    this.envSampleSize = env?.sampling ? [env.sampling.width, env.sampling.height] : [0, 0];
    this.hasEnvironment = !!env;
    this.rebind();
    this.reset();
  }

  private makeEnvTexture(w: number, h: number, data: Uint16Array) {
    const max = this.device.limits.maxTextureDimension2D;
    if (w > max || h > max) throw new Error(`HDR image is ${w}×${h}; this GPU allows ${max} per side.`);
    const t = this.device.createTexture({ size: [w, h], format: 'rgba16float', usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST });
    this.device.queue.writeTexture({ texture: t }, data as Uint16Array<ArrayBuffer>, { bytesPerRow: w * 8 }, [w, h]);
    return t;
  }

  private makeEnvTable(table: Float32Array) {
    const b = this.device.createBuffer({ size: Math.max(16, table.byteLength), usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST });
    this.device.queue.writeBuffer(b, 0, table as Float32Array<ArrayBuffer>);
    return b;
  }

  resize(width: number, height: number) {
    width = Math.max(1, Math.floor(width));
    height = Math.max(1, Math.floor(height));
    if (width === this.width && height === this.height && this.accum) return;
    this.width = width;
    this.height = height;
    this.accum?.destroy();
    this.accum = this.device.createBuffer({ size: width * height * 16, usage: GPUBufferUsage.STORAGE });
    for (const b of [this.feat, this.pingA, this.pingB]) b?.destroy();
    this.feat = this.device.createBuffer({ size: width * height * 32, usage: GPUBufferUsage.STORAGE });
    this.pingA = this.device.createBuffer({ size: width * height * 16, usage: GPUBufferUsage.STORAGE });
    this.pingB = this.device.createBuffer({ size: width * height * 16, usage: GPUBufferUsage.STORAGE });
    this.bloomA?.destroy();
    this.bloomB?.destroy();
    this.bloomC?.destroy();
    this.bloomD?.destroy();
    this.bloomE?.destroy();
    const bw = Math.max(1, Math.ceil(width / 4)), bh = Math.max(1, Math.ceil(height / 4));
    const usage = GPUTextureUsage.STORAGE_BINDING | GPUTextureUsage.TEXTURE_BINDING;
    this.bloomA = this.device.createTexture({ size: [bw, bh], format: 'rgba16float', usage });
    this.bloomB = this.device.createTexture({ size: [bw, bh], format: 'rgba16float', usage });
    this.bloomC = this.device.createTexture({ size: [bw, bh], format: 'rgba16float', usage });
    this.bloomD = this.device.createTexture({ size: [bw, bh], format: 'rgba16float', usage });
    this.bloomE = this.device.createTexture({ size: [bw, bh], format: 'rgba16float', usage });
    this.rebind();
    this.reset();
  }

  setFrame(frame: FrameParams) {
    this.frame = frame;
    this.reset();
  }

  reset() {
    this.samples = 0;
    this.renderId++;
    this.version++;
  }

  get ready() {
    return !!(this.traceGroup && this.presentGroup && this.frame && this.grid);
  }

  private rebind() {
    if (!this.previewBuf) this.resizeModel(this.width || 1, this.height || 1);
    if (!this.pool || !this.brickTex || !this.accum || !this.bloomA || !this.bloomB || !this.bloomC || !this.bloomD || !this.bloomE || !this.feat || !this.pingA || !this.pingB) return;
    const d = this.device;
    this.traceGroup = d.createBindGroup({
      layout: this.tracePipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: this.params } },
        { binding: 1, resource: { buffer: this.pool } },
        { binding: 2, resource: this.brickTex.createView() },
        { binding: 3, resource: { buffer: this.materials } },
        { binding: 4, resource: { buffer: this.accum } },
        { binding: 5, resource: this.envTex.createView() },
        { binding: 6, resource: { buffer: this.envTable } },
        { binding: 7, resource: { buffer: this.feat } },
        { binding: 9, resource: { buffer: this.lamps } },
      ],
    });
    // Denoiser: prep → A, then à-trous A→B, B→A, … , then finish into A (read by present).
    const A = this.pingA, B = this.pingB, feat = this.feat;
    const dgroup = (u: number, src: GPUBuffer, dst: GPUBuffer) =>
      d.createBindGroup({
        layout: this.denoiseLayout,
        entries: [
          { binding: 0, resource: { buffer: this.denoiseUniforms[u] } },
          { binding: 1, resource: { buffer: this.accum! } },
          { binding: 2, resource: { buffer: feat } },
          { binding: 3, resource: { buffer: src } },
          { binding: 4, resource: { buffer: dst } },
        ],
      });
    this.denoiseGroups = [dgroup(0, B, A)];
    let from = A, to = B;
    for (let k = 0; k < Renderer.DENOISE_PASSES; k++) {
      this.denoiseGroups.push(dgroup(k + 1, from, to));
      [from, to] = [to, from];
    }
    // `from` holds the last pass's result; finish writes into the other buffer.
    this.denoiseGroups.push(dgroup(Renderer.DENOISE_PASSES + 1, from, to));
    this.denoised = to;
    this.presentGroup = d.createBindGroup({
      layout: this.presentPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: this.post } },
        { binding: 1, resource: { buffer: this.accum } },
        { binding: 2, resource: this.bloomD.createView() },
        { binding: 3, resource: this.sampler },
      ],
    });
    this.previewGroup = d.createBindGroup({
      layout: this.previewPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: this.previewParams } },
        { binding: 1, resource: { buffer: this.pool } },
        { binding: 2, resource: this.brickTex.createView() },
        { binding: 3, resource: { buffer: this.materials } },
        { binding: 4, resource: { buffer: this.previewBuf! } },
        { binding: 8, resource: { buffer: this.previewFocus } },
        { binding: 10, resource: { buffer: this.previewSelection } },
      ],
    });
    this.presentPreview = d.createBindGroup({
      layout: this.presentPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: this.post } },
        { binding: 1, resource: { buffer: this.previewBuf! } },
        { binding: 2, resource: this.bloomD.createView() },
        { binding: 3, resource: this.sampler },
      ],
    });
    this.presentDenoised = d.createBindGroup({
      layout: this.presentPipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: this.post } },
        { binding: 1, resource: { buffer: this.denoised } },
        { binding: 2, resource: this.bloomD.createView() },
        { binding: 3, resource: this.sampler },
      ],
    });
    this.bloomPrepDenoised = d.createBindGroup({
      layout: this.bloomPrep.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: this.bloomUniforms[0] } },
        { binding: 1, resource: { buffer: this.denoised } },
        { binding: 2, resource: this.bloomA.createView() },
      ],
    });
    this.bloomGroups = [
      d.createBindGroup({
        layout: this.bloomPrep.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: { buffer: this.bloomUniforms[0] } },
          { binding: 1, resource: { buffer: this.accum } },
          { binding: 2, resource: this.bloomA.createView() },
        ],
      }),
    ];
    const BA = this.bloomA, BB = this.bloomB, C = this.bloomC, D = this.bloomD, BE = this.bloomE;
    const blur = (i: number, dst: GPUTexture, src: GPUTexture) => d.createBindGroup({
      layout: this.bloomBlur.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: this.bloomUniforms[i] } },
        { binding: 2, resource: dst.createView() },
        { binding: 3, resource: src.createView() },
      ],
    });
    this.bloomLevels = [];
    for (let k = 0; k < BLOOM_LEVELS; k++) {
      const u = 1 + 3 * k;
      // The sum ping-pongs so that the last level ends in D.
      const [dst, prev] = (BLOOM_LEVELS - 1 - k) % 2 === 0 ? [D, C] : [C, D];
      const acc = (from: GPUTexture) => d.createBindGroup({
        layout: this.bloomAcc.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: { buffer: this.bloomUniforms[u + 2] } },
          { binding: 2, resource: dst.createView() },
          { binding: 3, resource: from.createView() },
          { binding: 4, resource: prev.createView() },
        ],
      });
      this.bloomLevels.push([blur(u, BB, BA), blur(u + 1, BA, BB), acc(BA), blur(u + 1, BE, BB), acc(BE)]);
    }
  }

  private writeParams(target: GPUBuffer, size: [number, number] = [this.width, this.height]) {
    const f = this.frame!, g = this.grid!, c = f.camera, l = f.lighting;
    const buf = new ArrayBuffer(PARAMS_BYTES);
    const fv = new Float32Array(buf);
    const uv = new Uint32Array(buf);
    const put = (slot: number, v: Vec3, w: number) => fv.set([v[0], v[1], v[2], w], slot * 4);
    put(0, c.position, c.orthographic ? 0 : c.aperture);
    put(1, c.forward, c.focusDistance);
    put(2, c.right, c.scale);
    put(3, c.up, c.orthographic ? 1 : 0);
    put(4, l.sunDirection, l.sunCosRadius);
    put(5, l.sunColor, l.sunEnabled ? 1 : 0);
    put(7, l.background ?? [0, 0, 0], l.background ? 1 : 0);
    put(8, l.ground ?? [0, 0, 0], l.ground ? 1 : 0);
    put(9, g.origin, l.groundHeight);
    uv.set([g.dims[0], g.dims[1], g.dims[2], this.samples], 40);
    uv.set([size[0], size[1], f.maxBounces, this.seed], 44);
    put(12, l.rayleigh, l.mieDensity);
    put(13, l.mieColor, l.mieG);
    // HDR mode without an image loaded falls back to the atmosphere.
    const mode = l.skyMode === 'hdr' ? (this.hasEnvironment ? 2 : 1) : l.skyMode === 'atmosphere' ? 1 : 0;
    // Slot 6 is the uniform sky's radiance, or with the atmosphere the sun that lights it.
    put(6, mode === 1 ? l.atmosphereSun : l.skyColor, 0);
    fv.set([mode, l.hdrIntensity, l.hdrRotation, l.mieExtinction], 56);
    fv.set([Math.hypot(g.dims[0], g.dims[1]) / 2, l.horizonFade, l.sunDisk ? 1 : 0, l.fogG], 60);
    uv.set([this.envSampleSize[0], this.envSampleSize[1], this.envSampleSize[0] > 0 ? 1 : 0, 0], 64);
    put(17, l.fogColor, l.fogDensity);
    const sm = f.sampling;
    fv.set([sm.diffuse, sm.specular, sm.scatter, sm.energy], 72);
    const bits = [sm.stochastic, sm.misReflect, sm.misScatter, sm.pixelated, sm.antiAliasing, sm.shadow, sm.trShadow].reduce((a, on, i) => a | (on ? 1 << i : 0), 0);
    uv.set([bits, 0, 0, 0], 76);
    fv.set([l.display[0], l.display[1], 0, 0], 80);
    this.device.queue.writeBuffer(target, 0, buf);
  }

  /** Trace `count` more samples per pixel. Encodes into the given encoder. */
  trace(encoder: GPUCommandEncoder, count = 1) {
    if (!this.ready) return;
    for (let i = 0; i < count; i++) {
      // writeBuffer lands at submit time, before the encoder runs, so several samples in one
      // submit would all see the last value. Each sample copies from its own staging buffer.
      const idx = this.samples % 64;
      if (!this.staging[idx]) this.staging[idx] = this.device.createBuffer({ size: PARAMS_BYTES, usage: GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST });
      this.writeParams(this.staging[idx]);
      encoder.copyBufferToBuffer(this.staging[idx], 0, this.params, 0, PARAMS_BYTES);
      const pass = encoder.beginComputePass();
      pass.setPipeline(this.tracePipeline);
      pass.setBindGroup(0, this.traceGroup!);
      pass.dispatchWorkgroups(Math.ceil(this.width / 8), Math.ceil(this.height / 8));
      pass.end();
      this.samples++;
    }
  }

  private encodeDenoise(encoder: GPUCommandEncoder, strength: number) {
    const n = Renderer.DENOISE_PASSES;
    for (let u = 0; u < n + 2; u++) {
      const buf = new ArrayBuffer(32);
      new Uint32Array(buf).set([this.width, this.height], 0);
      new Float32Array(buf).set([Math.max(1, this.samples), u >= 1 && u <= n ? 2 ** (u - 1) : 1, strength], 2);
      this.device.queue.writeBuffer(this.denoiseUniforms[u], 0, buf);
    }
    const wg: [number, number] = [Math.ceil(this.width / 8), Math.ceil(this.height / 8)];
    const pass = encoder.beginComputePass({ label: 'denoise' });
    pass.setPipeline(this.denoisePipes.prep);
    pass.setBindGroup(0, this.denoiseGroups[0]);
    pass.dispatchWorkgroups(...wg);
    pass.setPipeline(this.denoisePipes.atrous);
    for (let k = 1; k <= n; k++) {
      pass.setBindGroup(0, this.denoiseGroups[k]);
      pass.dispatchWorkgroups(...wg);
    }
    pass.setPipeline(this.denoisePipes.finish);
    pass.setBindGroup(0, this.denoiseGroups[n + 1]);
    pass.dispatchWorkgroups(...wg);
    pass.end();
  }

  /** Bloom (see bloom.wgsl.ts): threshold to quarter resolution, then for each level blur a
   *  little wider and add it to the sum. Mirrors encode_bloom in rust/src/renderer.rs. */
  private encodeBloom(encoder: GPUCommandEncoder, post: PostParams, samples: number) {
    const bw = this.bloomA!.width, bh = this.bloomA!.height;
    const write = (i: number, radius: number, dir: [number, number]) => {
      const buf = new ArrayBuffer(48);
      const u = new Uint32Array(buf), f = new Float32Array(buf);
      u.set([this.width, this.height, bw, bh], 0);
      f.set([samples, post.exposure, post.bloomThreshold, radius, dir[0], dir[1]], 4);
      this.device.queue.writeBuffer(this.bloomUniforms[i], 0, buf);
    };
    write(0, 0, [0, 0]);
    const weights = bloomWeights(post.bloomScale);
    const steps = bloomSteps(post.bloomAspect, bw, bh);
    steps.forEach(([sx, sy], k) => {
      const [rx, stepX] = bloomStride(sx), [ry, stepY] = bloomStride(sy);
      write(1 + 3 * k, rx, [stepX, 0]);
      write(2 + 3 * k, ry, [0, stepY]);
      const w = weights[k];
      write(3 + 3 * k, k === 0 ? -w : w, [0, 0]);
    });
    const pass = encoder.beginComputePass();
    const wg: [number, number] = [Math.ceil(bw / 8), Math.ceil(bh / 8)];
    pass.setPipeline(this.bloomPrep);
    pass.setBindGroup(0, post.denoise > 0 ? this.bloomPrepDenoised! : this.bloomGroups[0]);
    pass.dispatchWorkgroups(...wg);
    this.bloomLevels.forEach((g, k) => {
      const h = g[0], [v, acc] = steps[k][2] ? [g[3], g[4]] : [g[1], g[2]];
      pass.setPipeline(this.bloomBlur);
      pass.setBindGroup(0, h);
      pass.dispatchWorkgroups(...wg);
      pass.setBindGroup(0, v);
      pass.dispatchWorkgroups(...wg);
      pass.setPipeline(this.bloomAcc);
      pass.setBindGroup(0, acc);
      pass.dispatchWorkgroups(...wg);
    });
    pass.end();
  }

  /** Draw the current average into a texture view (canvas or offscreen). */
  present(encoder: GPUCommandEncoder, target: GPUTextureView, post: PostParams) {
    if (!this.ready) return;
    const denoise = post.denoise > 0 && this.samples > 0;
    // The view is redrawn every frame; only denoise again when there's something new.
    const key = `${this.samples}|${post.denoise}|${this.width}x${this.height}|${this.renderId}`;
    if (denoise && key !== this.lastDenoise) {
      this.encodeDenoise(encoder, post.denoise);
      this.lastDenoise = key;
    }
    // The denoised image is already an average; the raw one is a sum of samples.
    const samples = denoise ? 1 : Math.max(1, this.samples);
    if (post.bloomMix > 0) this.encodeBloom(encoder, { ...post, denoise: denoise ? post.denoise : 0 }, samples);
    const buf = new ArrayBuffer(32);
    const fv = new Float32Array(buf), uv = new Uint32Array(buf);
    uv.set([this.width, this.height], 0);
    fv.set([samples, post.exposure], 2);
    uv[4] = { none: 0, aces: 1, reinhard: 2 }[post.tonemap];
    fv.set([post.gamma, post.vignette, post.bloomMix], 5);
    this.device.queue.writeBuffer(this.post, 0, buf);
    const pass = encoder.beginRenderPass({ colorAttachments: [{ view: target, loadOp: 'clear', storeOp: 'store', clearValue: [0, 0, 0, 1] }] });
    pass.setPipeline(this.presentPipeline);
    pass.setBindGroup(0, denoise ? this.presentDenoised! : this.presentGroup!);
    pass.draw(3);
    pass.end();
  }

  /** Size the model view (pixels). Its camera framing matches the render's: same vertical view. */
  resizeModel(width: number, height: number) {
    width = Math.max(1, Math.floor(width));
    height = Math.max(1, Math.floor(height));
    if (width === this.modelWidth && height === this.modelHeight && this.previewBuf) return;
    this.modelWidth = width;
    this.modelHeight = height;
    this.previewBuf?.destroy();
    this.previewBuf = this.device.createBuffer({ size: width * height * 16, usage: GPUBufferUsage.STORAGE });
    this.version++;
    this.rebind();
  }

  /** Dim the model view outside a world-space voxel box (inclusive), or nothing with null. */
  setFocus(box: { lo: number[]; hi: number[] } | null) {
    const f = new Float32Array(8);
    if (box) f.set([box.lo[0], box.lo[1], box.lo[2], 0, box.hi[0], box.hi[1], box.hi[2], 1]);
    this.device.queue.writeBuffer(this.previewFocus, 0, f);
    this.version++;
  }

  /**
   * Draw the model view (flat shading, edges, ground grid) to a texture view. The shading
   * pass only runs again when the camera, scene or size changed since the last call.
   */
  presentModel(encoder: GPUCommandEncoder, target: GPUTextureView) {
    if (!this.ready || !this.previewGroup || !this.presentPreview) return;
    const w = this.modelWidth, h = this.modelHeight;
    if (this.previewVersion !== this.version) {
      this.previewVersion = this.version;
      this.writeParams(this.previewParams, [w, h]);
      const pass = encoder.beginComputePass({ label: 'preview' });
      pass.setPipeline(this.previewPipeline);
      pass.setBindGroup(0, this.previewGroup);
      pass.dispatchWorkgroups(Math.ceil(w / 8), Math.ceil(h / 8));
      pass.end();
    }
    const buf = new ArrayBuffer(32);
    const fv = new Float32Array(buf), uv = new Uint32Array(buf);
    uv.set([w, h], 0);
    fv.set([1, 1], 2);
    uv[4] = 0;
    fv.set([2.2, 0, 0], 5);
    this.device.queue.writeBuffer(this.post, 0, buf);
    const pass = encoder.beginRenderPass({ colorAttachments: [{ view: target, loadOp: 'clear', storeOp: 'store', clearValue: [0, 0, 0, 1] }] });
    pass.setPipeline(this.presentPipeline);
    pass.setBindGroup(0, this.presentPreview);
    pass.draw(3);
    pass.end();
  }

  get outputFormat() {
    return this.format;
  }
}

/** Bloom, fitted in scene light against MagicaVoxel's renders of lamp-test.vox at Mix 25-100,
 *  Size 1-100 and Aspect 0-100 (within about 9% of its glow everywhere it can be measured). The
 *  glow is the light above the threshold spread by a fixed kernel: nine Gaussians whose sigma
 *  doubles from 0.21% of the image height, in the amounts below. Mix scales the whole glow, Size
 *  adds a tighter halo on top of the base one (it doesn't widen anything) and Aspect stretches
 *  every blur across. Mirrors renderer.rs. */
const BLOOM_LEVELS = 9;
/** Sigma of the first level, as a fraction of the image height. */
const BLOOM_SIGMA = 2 / 960;
/** Share of the light above the threshold each level spreads at Mix 1: the base glow (about even
 *  per octave, so it falls off as 1 / distance², with a tight core)... */
const BLOOM_BASE = [0.042, 0.0261, 0.0064, 0.0102, 0.0089, 0.0098, 0.0095, 0.0099, 0.016];
/** ...and what Size 100 (_scale 1) adds: a halo that halves per octave. */
const BLOOM_HALO = [0, 0, 0.112, 0.0308, 0.021, 0.0113, 0.0044, 0.0039, 0.001];
/** Aspect 100 makes every blur this many times wider than tall (Aspect 50: its square root). */
const BLOOM_STRETCH = 16;
/** Blur the image already has at level 0: the quarter-size average and the present pass's
 *  bilinear filter (variance in quarter-res pixels). */
const BLOOM_PRE_BLUR = 0.3;

/** How much of each level the present pass adds, per unit of Mix (which it multiplies by). */
function bloomWeights(scale: number): number[] {
  const s = Math.min(1, Math.max(0, scale));
  return BLOOM_BASE.map((w, k) => w + s * BLOOM_HALO[k]);
}

/** Per level, the extra Gaussian sigma (across, down; quarter-res pixels) to blur its source by,
 *  and whether that source is kept. A level is blurred from the one before it, until a blur gets
 *  wide against the frame: light that has left the frame can't come back, so blurring a wide blur
 *  again would lose far more at the edges than one blur of the full width does. From there on
 *  every level is blurred straight from the last narrow one, which is kept.
 *  Aspect 0.5 is round (MagicaVoxel's 0); towards 1 the glow stretches across (its 100), keeping
 *  its height; towards 0 the same upright. */
function bloomSteps(aspect: number, width: number, height: number): [number, number, boolean][] {
  const b = Math.min(1, Math.max(-1, 2 * aspect - 1));
  const [fx, fy] = b >= 0 ? [BLOOM_STRETCH ** b, 1] : [1, BLOOM_STRETCH ** -b];
  let px = BLOOM_PRE_BLUR, py = BLOOM_PRE_BLUR; // variances of the source
  let hold = false;
  return Array.from({ length: BLOOM_LEVELS }, (_, k) => {
    const s = BLOOM_SIGMA * height * 2 ** k;
    const tx = Math.max((s * fx) ** 2, px), ty = Math.max((s * fy) ** 2, py);
    hold ||= k > 0 && (Math.sqrt(tx) > width / 4 || Math.sqrt(ty) > height / 4);
    const step: [number, number, boolean] = [Math.sqrt(tx - px), Math.sqrt(ty - py), hold];
    if (!hold) [px, py] = [tx, ty];
    return step;
  });
}

/** The blur shader takes a radius (2 × sigma) of at most 48 taps: wider blurs step over pixels. */
function bloomStride(sigma: number): [number, number] {
  const r = sigma * 2, step = Math.max(1, Math.ceil(r / 48));
  return [r / step, step];
}
