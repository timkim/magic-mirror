<script lang="ts">
  // Pixel rulers along the top and left of the render (Render view), in output pixels, with
  // the cursor's position marked on both and read out in the corner.
  let { width, height, outW, outH, cursor }: { width: number; height: number; outW: number; outH: number; cursor: [number, number] | null } = $props();

  const SIZE = 18;
  // Ticks at least 8 screen pixels apart; a labelled tick every fifth.
  let step = $derived.by(() => {
    const scale = width / outW;
    return [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000].find((s) => s * scale >= 8) ?? 1000;
  });
  const ticks = (len: number, out: number) => {
    const scale = len / out, list: { at: number; px: number; major: boolean }[] = [];
    for (let px = 0; px <= out; px += step) list.push({ at: px * scale, px, major: px % (step * 5) === 0 });
    return list;
  };
  let across = $derived(ticks(width, outW));
  let down = $derived(ticks(height, outH));
  let px = $derived(cursor ? [Math.floor((cursor[0] / width) * outW), Math.floor((cursor[1] / height) * outH)] : null);
</script>

<div class="pointer-events-none absolute inset-0 text-[9px] text-muted-foreground tabular-nums select-none" aria-hidden="true">
  <svg class="absolute top-0 right-0 bg-card/85" style:left="{SIZE}px" height={SIZE} width={width - SIZE}>
    {#each across as t (t.px)}
      {#if t.at >= SIZE}
        <line x1={t.at - SIZE} x2={t.at - SIZE} y1={t.major ? 6 : 12} y2={SIZE} stroke="currentColor" stroke-opacity={t.major ? 0.8 : 0.45} />
        {#if t.major}<text x={t.at - SIZE + 2} y={9} fill="currentColor">{t.px}</text>{/if}
      {/if}
    {/each}
    {#if cursor}<line x1={cursor[0] - SIZE} x2={cursor[0] - SIZE} y1="0" y2={SIZE} style:stroke="var(--primary)" stroke-width="1.5" />{/if}
  </svg>
  <svg class="absolute bottom-0 left-0 bg-card/85" style:top="{SIZE}px" width={SIZE} height={height - SIZE}>
    {#each down as t (t.px)}
      {#if t.at >= SIZE}
        <line y1={t.at - SIZE} y2={t.at - SIZE} x1={t.major ? 6 : 12} x2={SIZE} stroke="currentColor" stroke-opacity={t.major ? 0.8 : 0.45} />
        {#if t.major}<text transform="translate(9 {t.at - SIZE + 2}) rotate(90)" fill="currentColor">{t.px}</text>{/if}
      {/if}
    {/each}
    {#if cursor}<line y1={cursor[1] - SIZE} y2={cursor[1] - SIZE} x1="0" x2={SIZE} style:stroke="var(--primary)" stroke-width="1.5" />{/if}
  </svg>
  <div class="absolute top-0 left-0 grid place-items-center border-r border-b border-border bg-card" style:width="{SIZE}px" style:height="{SIZE}px">px</div>
  {#if px}
    <div class="absolute rounded bg-card/90 px-1.5 py-0.5 text-[10px] text-foreground shadow" style:left="{SIZE + 4}px" style:top="{SIZE + 4}px">{px[0]}, {px[1]}</div>
  {/if}
</div>
