<script lang="ts">
  // Animation timeline: scrub, step and play keyframes and flipbooks, and export every frame as
  // a PNG sequence (straight into a folder in Chrome/Edge). Hidden for static scenes.
  import { onMount } from 'svelte';
  import type { App } from '../../app';
  import { download } from '../../app';
  import { settingStore } from '../../ui/stores';
  import { Button } from '$lib/components/ui/button';
  import { Slider } from '$lib/components/ui/slider';
  import { Input } from '$lib/components/ui/input';
  import { Switch } from '$lib/components/ui/switch';
  import SkipBackIcon from '@lucide/svelte/icons/skip-back';
  import SkipForwardIcon from '@lucide/svelte/icons/skip-forward';
  import StepBackIcon from '@lucide/svelte/icons/step-back';
  import StepForwardIcon from '@lucide/svelte/icons/step-forward';
  import PlayIcon from '@lucide/svelte/icons/play';
  import PauseIcon from '@lucide/svelte/icons/pause';
  import FilmIcon from '@lucide/svelte/icons/film';
  import XIcon from '@lucide/svelte/icons/x';
  import VideoIcon from '@lucide/svelte/icons/video';
  import TrashIcon from '@lucide/svelte/icons/trash-2';
  import * as NativeSelect from '$lib/components/ui/native-select';
  import { captureKey, getKeys, withKey } from '../../anim/camera';
  import { setCameraKeys, setTimelineEnd } from '../../edit/cameraKeys';

  let { app }: { app: App } = $props();
  const s = app.settings;
  const scene = app.scene;
  const frame = settingStore<number>(s, 'anim.frame');
  const fps = settingStore<number>(s, 'anim.fps');
  const playSamples = settingStore<number>(s, 'anim.playSamples');
  const exportSamples = settingStore<number>(s, 'anim.exportSamples');
  const loop = settingStore<boolean>(s, 'anim.loop');
  const camKeys = settingStore<string>(s, 'cam.keys');
  const end = settingStore<number>(s, 'anim.end');
  const history = app.history.state;

  let keys = $derived.by(() => { void $camKeys; return getKeys(s); });
  let length = $derived.by(() => { void $history; void $end; void $camKeys; return $scene ? app.animationEnd() : 0; });
  let current = $derived(keys.find((k) => k.frame === $frame));

  function keyCamera() {
    const prev = [...keys].reverse().find((k) => k.frame <= $frame) ?? keys[0];
    const k = captureKey(s, $frame, prev?.yaw);
    if (current?.ease) k.ease = current.ease;
    setCameraKeys(app, withKey(keys, k), current ? `Update camera key ${$frame}` : `Camera key ${$frame}`);
  }
  function deleteKey() {
    setCameraKeys(app, keys.filter((k) => k.frame !== $frame), `Delete camera key ${$frame}`);
  }
  function setEase(ease: string) {
    if (current) setCameraKeys(app, keys.map((k) => (k === current ? { ...k, ease: ease as 'smooth' | 'linear' } : k)), `Camera key ${$frame}: ${ease}`);
  }
  let playing = $state(false);
  let exporting = $state(false);
  let cancelExport = false;
  let lastAdvance = 0;

  function setFrame(f: number) {
    if (length <= 0) return;
    if (f > length) f = $loop ? 0 : length;
    if (f < 0) f = $loop ? length : 0;
    if (f !== $frame) $frame = f;
  }

  function togglePlay() {
    if (exporting || length <= 0) return;
    playing = !playing;
    lastAdvance = 0;
  }

  onMount(() => {
    const offScene = app.on('sceneLoaded', (file) => {
      playing = false;
      void file;
      if (s.num('anim.frame') > app.animationEnd()) s.set('anim.frame', 0);
    });
    // Playback moves on once the frame has enough samples, at most `fps` times a second.
    const offFrame = app.on('frame', () => {
      if (!playing || exporting) return;
      const now = performance.now();
      // The model view draws each frame at once; the render view waits for some samples.
      const ready = !app.tracing || app.renderer.samples >= Math.min(s.num('anim.playSamples'), s.num('rt.maxSamples'));
      if (ready && now - lastAdvance >= 1000 / s.num('anim.fps')) {
        lastAdvance = now;
        if (!s.bool('anim.loop') && s.num('anim.frame') >= length) {
          playing = false;
          return;
        }
        setFrame(s.num('anim.frame') + 1);
      }
    });
    return () => {
      offScene();
      offFrame();
    };
  });

  function keydown(e: KeyboardEvent) {
    if (!$scene || (e.target as HTMLElement).closest('input, select, textarea, [contenteditable]')) return;
    if (e.key === ' ') {
      e.preventDefault();
      togglePlay();
    }
    if (e.key === ',') setFrame($frame - 1);
    if (e.key === '.') setFrame($frame + 1);
    if (e.key === 'k' && !e.ctrlKey && !e.metaKey) keyCamera();
  }

  const waitFor = (cond: () => boolean) =>
    new Promise<void>((resolve) => {
      const tick = () => (cond() ? resolve() : requestAnimationFrame(tick));
      tick();
    });

  async function exportFrames() {
    if (exporting) {
      cancelExport = true;
      return;
    }
    if (!app.renderer.ready) return;
    const target = s.num('anim.exportSamples');
    const picker = (window as unknown as { showDirectoryPicker?: (o?: object) => Promise<FileSystemDirectoryHandle> }).showDirectoryPicker;
    let dir: FileSystemDirectoryHandle | null = null;
    if (picker) {
      try {
        dir = await picker({ mode: 'readwrite' });
      } catch {
        return; // cancelled
      }
    }
    exporting = true;
    cancelExport = false;
    playing = false;
    const savedMax = s.num('rt.maxSamples');
    const release = app.holdTrace();
    s.set('rt.maxSamples', Math.max(savedMax, target));
    const base = app.fileName.replace(/\.vox$/i, '') || 'render';
    try {
      for (let f = 0; f <= length && !cancelExport; f++) {
        s.set('anim.frame', f);
        await waitFor(() => cancelExport || app.renderer.samples >= target);
        if (cancelExport) break;
        const blob = await app.renderPng();
        const name = `${base}_${String(f).padStart(4, '0')}.png`;
        if (dir) {
          const w = await (await dir.getFileHandle(name, { create: true })).createWritable();
          await w.write(blob);
          await w.close();
        } else download(blob, name);
        app.setStatus('msg', `Exported ${name} (${f + 1}/${length + 1})`);
      }
      app.setStatus('msg', cancelExport ? 'Export cancelled' : `Exported ${length + 1} frames${dir ? ` to ${dir.name}` : ''}`);
    } catch (e) {
      app.setStatus('msg', `Export failed: ${(e as Error).message}`);
    } finally {
      s.set('rt.maxSamples', savedMax);
      release();
      exporting = false;
    }
  }

  const numberField = 'h-7 w-16 px-1.5 text-xs tabular-nums';
</script>

<svelte:window onkeydown={keydown} />

{#if $scene}
  <div class="flex flex-wrap items-center gap-1.5 border-b border-border bg-card px-3 py-2">
    <Button variant="ghost" size="icon-sm" title="First frame" aria-label="First frame" onclick={() => setFrame(0)}><SkipBackIcon /></Button>
    <Button variant="ghost" size="icon-sm" title="Previous frame (,)" aria-label="Previous frame" onclick={() => setFrame($frame - 1)}><StepBackIcon /></Button>
    <Button size="icon-sm" title="Play / pause (Space)" aria-label={playing ? 'Pause' : 'Play'} onclick={togglePlay} disabled={exporting}>
      {#if playing}<PauseIcon />{:else}<PlayIcon />{/if}
    </Button>
    <Button variant="ghost" size="icon-sm" title="Next frame (.)" aria-label="Next frame" onclick={() => setFrame($frame + 1)}><StepForwardIcon /></Button>
    <Button variant="ghost" size="icon-sm" title="Last frame" aria-label="Last frame" onclick={() => setFrame(length)}><SkipForwardIcon /></Button>

    <div class="relative mx-2 flex-1">
      <Slider type="single" min={0} max={Math.max(1, length)} step={1} value={$frame} onValueChange={(v: number) => setFrame(v)} disabled={length <= 0} aria-label="Frame" />
      <!-- Camera keyframes -->
      {#each keys as k (k.frame)}
        <button
          type="button"
          class="absolute -top-3 size-2.5 -translate-x-1/2 rotate-45 border border-background {k.frame === $frame ? 'bg-amber-400' : 'bg-amber-600/80 hover:bg-amber-400'}"
          style:left="{(k.frame / Math.max(1, length)) * 100}%"
          title="Camera key at frame {k.frame} ({k.ease ?? 'smooth'})"
          aria-label="Go to camera key {k.frame}"
          onclick={() => setFrame(k.frame)}
        ></button>
      {/each}
    </div>
    <span class="min-w-16 text-center text-xs tabular-nums">{$frame} / {length}</span>
    <label class="flex items-center gap-1.5 text-xs text-muted-foreground" title="Last frame of the timeline (it also grows to fit scene and camera keyframes)">
      End <Input type="number" min={0} value={length} onchange={(e: Event & { currentTarget: HTMLInputElement }) => setTimelineEnd(app, Number(e.currentTarget.value) || 0)} class={numberField} />
    </label>
    <Button size="sm" variant={current ? 'secondary' : 'outline'} title="Key the camera at this frame (K). Move the camera, then press again to update it." onclick={keyCamera}>
      <VideoIcon />{current ? 'Update key' : 'Key camera'}
    </Button>
    {#if current}
      <NativeSelect.Root size="sm" value={current.ease ?? 'smooth'} onchange={(e: Event & { currentTarget: HTMLSelectElement }) => setEase(e.currentTarget.value)} aria-label="Easing to the next key" title="How the camera moves from this key to the next">
        <NativeSelect.Option value="smooth">Smooth</NativeSelect.Option>
        <NativeSelect.Option value="linear">Linear</NativeSelect.Option>
      </NativeSelect.Root>
      <Button size="icon-sm" variant="ghost" title="Delete this camera key" aria-label="Delete camera key" onclick={deleteKey}><TrashIcon /></Button>
    {/if}

    <label class="flex items-center gap-1.5 text-xs text-muted-foreground" title="Playback speed (frames per second, at most)">
      FPS <Input type="number" min={1} max={60} value={$fps} onchange={(e: Event & { currentTarget: HTMLInputElement }) => ($fps = Math.max(1, Number(e.currentTarget.value) || 1))} class={numberField} />
    </label>
    <label class="flex items-center gap-1.5 text-xs text-muted-foreground" title="Samples per frame before playback moves on">
      Preview spp <Input type="number" min={1} value={$playSamples} onchange={(e: Event & { currentTarget: HTMLInputElement }) => ($playSamples = Math.max(1, Number(e.currentTarget.value) || 1))} class={numberField} />
    </label>
    <label class="flex items-center gap-1.5 text-xs text-muted-foreground">
      <Switch checked={$loop} onCheckedChange={(c: boolean) => ($loop = c)} /> Loop
    </label>
    <label class="flex items-center gap-1.5 text-xs text-muted-foreground" title="Samples per frame when exporting">
      Export spp <Input type="number" min={1} value={$exportSamples} onchange={(e: Event & { currentTarget: HTMLInputElement }) => ($exportSamples = Math.max(1, Number(e.currentTarget.value) || 1))} class={numberField} />
    </label>
    <Button
      size="sm"
      variant={exporting ? 'destructive' : 'outline'}
      title="Render every frame to PNG (pick a folder in Chrome or Edge). Set Preview scale to 1 for full size."
      onclick={exportFrames}
    >
      {#if exporting}<XIcon />Cancel export{:else}<FilmIcon />Export frames{/if}
    </Button>
  </div>
{/if}
