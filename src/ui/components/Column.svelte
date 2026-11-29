<script lang="ts">
  // A side column that folds away towards its outer edge: a left-hand column to the left, a
  // right-hand one to the right. Folded, it's a slim strip with its name; click it to open again.
  import type { Snippet } from 'svelte';
  import PanelLeftCloseIcon from '@lucide/svelte/icons/panel-left-close';
  import PanelLeftOpenIcon from '@lucide/svelte/icons/panel-left-open';
  import PanelRightCloseIcon from '@lucide/svelte/icons/panel-right-close';
  import PanelRightOpenIcon from '@lucide/svelte/icons/panel-right-open';

  let {
    side,
    label,
    collapsed = $bindable(false),
    width,
    area,
    children,
  }: { side: 'left' | 'right'; label: string; collapsed?: boolean; width: string; area: string; children: Snippet } = $props();

  const border = side === 'left' ? 'border-r' : 'border-l';
</script>

{#if collapsed}
  <button
    type="button"
    class="flex w-8 min-h-0 flex-col items-center gap-3 {border} border-border bg-card py-2 text-muted-foreground hover:bg-muted hover:text-foreground {area}"
    aria-label="Open the {label} column"
    title="Open {label}"
    onclick={() => (collapsed = false)}
  >
    {#if side === 'left'}<PanelLeftOpenIcon class="size-4 shrink-0" />{:else}<PanelRightOpenIcon class="size-4 shrink-0" />{/if}
    <span class="text-xs font-medium whitespace-nowrap [writing-mode:vertical-rl] {side === 'left' ? 'rotate-180' : ''}">{label}</span>
  </button>
{:else}
  <aside class="flex min-h-0 flex-col {width} {border} border-border bg-card {area}" aria-label={label}>
    <div class="flex h-9 shrink-0 items-center border-b border-border px-2 {side === 'left' ? 'flex-row' : 'flex-row-reverse'}">
      <span class="flex-1 truncate px-2 text-[10px] font-medium tracking-wide text-muted-foreground {side === 'left' ? '' : 'text-right'}">{label}</span>
      <button
        type="button"
        class="grid size-6 place-items-center rounded text-muted-foreground hover:bg-muted hover:text-foreground"
        aria-label="Fold the {label} column away"
        title="Fold away"
        onclick={() => (collapsed = true)}
      >
        {#if side === 'left'}<PanelLeftCloseIcon class="size-4" />{:else}<PanelRightCloseIcon class="size-4" />{/if}
      </button>
    </div>
    <div class="min-h-0 flex-1">{@render children()}</div>
  </aside>
{/if}
