<script lang="ts">
  // Magic Mirror's shell, left to right: the palette column, the tool column (with panels such as
  // Layers under the tools), the view (timeline on top, viewport, then a rail of panels such as
  // camera, sun and sky), the assistant column and the panel column; plus the toolbar and status bar. Features fill it: their settings become panels automatically and their
  // components land in the slot they ask for (see src/core/feature.ts).
  import { ModeWatcher, toggleMode, mode } from 'mode-watcher';
  import * as Tooltip from '$lib/components/ui/tooltip';
  import { Button } from '$lib/components/ui/button';
  import { Separator } from '$lib/components/ui/separator';
  import { ScrollArea } from '$lib/components/ui/scroll-area';
  import SunIcon from '@lucide/svelte/icons/sun';
  import MoonIcon from '@lucide/svelte/icons/moon';
  import ChevronUpIcon from '@lucide/svelte/icons/chevron-up';
  import type { App } from '../app';
  import type { SettingGroup } from '../core/settings';
  import type { UiContribution } from '../core/feature';
  import Panel from './components/Panel.svelte';
  import SettingControl from './components/SettingControl.svelte';
  import Viewport from './components/Viewport.svelte';
  import Column from './components/Column.svelte';

  let { app }: { app: App } = $props();
  const status = app.status;

  type Item = { order: number; i: number; group?: SettingGroup; ui?: UiContribution };
  function column(side: 'left' | 'right' | 'rail' | 'tools'): Item[] {
    const groups = app.settings.groups.filter((g) => !g.hidden && (g.slot ?? 'right') === side).map((group) => ({ order: 0, group }));
    const panels = app.ui(side).map((ui) => ({ order: ui.order ?? 0, ui }));
    // Stable sort keeps settings in registration order among equals.
    return [...groups, ...panels].map((x, i) => ({ ...x, i })).sort((a, b) => a.order - b.order || a.i - b.i);
  }
  const left = column('left');
  const right = column('right');
  const rail = column('rail');
  const toolbar = app.ui('toolbar');
  // Untitled tool contributions are the button grid; titled ones are panels under it.
  const toolButtons = app.ui('tools').filter((u) => !u.title);
  const toolPanels = column('tools').filter((x) => x.ui?.title);
  const assistant = app.ui('assistant');
  const top = app.ui('top');

  let railOpen = $state(localStorage.getItem('mm.rail') !== '0');
  $effect(() => localStorage.setItem('mm.rail', railOpen ? '1' : '0'));

  // Which columns (and the timeline) are folded away, remembered between visits.
  const folded = $state<Record<'left' | 'tools' | 'top' | 'assistant' | 'right', boolean>>({ left: false, tools: false, top: false, assistant: false, right: false, ...JSON.parse(localStorage.getItem('mm.folded') ?? '{}') });
  $effect(() => localStorage.setItem('mm.folded', JSON.stringify(folded)));
</script>

<ModeWatcher defaultMode="dark" />

{#snippet columnPanels(items: Item[])}
  {#each items as item (item.i)}
    {#if item.group}
      <Panel title={item.group.label}>
        {#each item.group.defs as def (def.key)}
          <SettingControl settings={app.settings} {def} />
        {/each}
      </Panel>
    {:else if item.ui}
      <Panel title={item.ui.title ?? ''} collapsed={item.ui.collapsed}>
        <item.ui.component {app} />
      </Panel>
    {/if}
  {/each}
{/snippet}

<Tooltip.Provider delayDuration={400}>
  <div
    class="grid h-full grid-cols-[auto_auto_minmax(0,1fr)_auto_auto] grid-rows-[44px_minmax(0,1fr)_26px] bg-background text-foreground [grid-template-areas:'bar_bar_bar_bar_bar''left_tools_view_assistant_right''status_status_status_status_status']"
  >
    <header class="flex items-center gap-1.5 border-b border-border bg-card px-3 [grid-area:bar]">
      <div class="mr-2 text-[15px] font-semibold">Magic Mirror</div>
      <Separator orientation="vertical" class="mx-1 h-5!" />
      {#each toolbar as t, i (i)}
        <t.component {app} />
      {/each}
      <div class="flex-1"></div>
      <Button variant="ghost" size="icon-sm" onclick={toggleMode} aria-label="Switch light or dark theme" title="Switch light or dark theme">
        {#if mode.current === 'dark'}<SunIcon />{:else}<MoonIcon />{/if}
      </Button>
    </header>

    <Column side="left" label="Palette and lighting" width="w-[264px]" area="[grid-area:left]" bind:collapsed={folded.left}>
      <ScrollArea class="h-full">{@render columnPanels(left)}</ScrollArea>
    </Column>

    <Column side="left" label="Tools" width="w-[136px]" area="[grid-area:tools]" bind:collapsed={folded.tools}>
      <nav class="h-full overflow-x-hidden overflow-y-auto" aria-label="Tools">
        {#each toolButtons as t, i (i)}<t.component {app} />{/each}
        {#if toolPanels.length}<div class="border-t border-border">{@render columnPanels(toolPanels)}</div>{/if}
      </nav>
    </Column>

    <div class="flex min-h-0 min-w-0 flex-col [grid-area:view]">
      {#if top.length}
        <!-- The timeline folds up to a slim bar. -->
        <section class="border-b border-border bg-card" aria-label="Timeline">
          <button
            type="button"
            class="group flex h-7 w-full items-center justify-between px-3 text-xs font-medium text-muted-foreground outline-none hover:text-foreground focus-visible:bg-muted {folded.top ? '' : 'border-b border-border'}"
            aria-expanded={!folded.top}
            onclick={() => (folded.top = !folded.top)}
          >
            Timeline
            <ChevronUpIcon class="size-3.5 transition-transform {folded.top ? 'rotate-180' : ''}" />
          </button>
          {#if !folded.top}{#each top as t, i (i)}<t.component {app} />{/each}{/if}
        </section>
      {/if}
      <Viewport {app} />
      {#if rail.length}
        <section class="border-t border-border bg-card" aria-label="View settings">
          <button
            type="button"
            class="group flex h-8 w-full items-center justify-between px-3 text-[13px] font-semibold text-foreground outline-none focus-visible:bg-muted"
            aria-expanded={railOpen}
            onclick={() => (railOpen = !railOpen)}
          >
            View settings
            <ChevronUpIcon class="size-3.5 text-muted-foreground transition-transform group-hover:text-foreground {railOpen ? 'rotate-180' : ''}" />
          </button>
          {#if railOpen}
            <div class="flex max-h-60 overflow-x-auto border-t border-border">
              {#each rail as item (item.i)}
                <div class="flex min-w-72 flex-1 flex-col gap-2.5 overflow-y-auto border-r border-border px-3 py-2.5 last:border-r-0">
                  <h3 class="m-0 text-xs font-semibold text-muted-foreground">{item.group?.label ?? item.ui?.title}</h3>
                  {#if item.group}
                    <!-- Controls flow into as many columns as the rail has room for. -->
                    <div class="grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-x-6 gap-y-2.5">
                      {#each item.group.defs as def (def.key)}
                        <SettingControl settings={app.settings} {def} />
                      {/each}
                    </div>
                  {:else if item.ui}
                    <item.ui.component {app} />
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        </section>
      {/if}
    </div>

    {#if assistant.length}
      <Column side="right" label="Assistant" width="w-[340px]" area="[grid-area:assistant]" bind:collapsed={folded.assistant}>
        <div class="flex h-full flex-col">
          {#each assistant as a, i (i)}<div class="min-h-0 flex-1 p-3"><a.component {app} /></div>{/each}
        </div>
      </Column>
    {/if}

    <Column side="right" label="Scene and settings" width="w-[300px]" area="[grid-area:right]" bind:collapsed={folded.right}>
      <ScrollArea class="h-full">{@render columnPanels(right)}</ScrollArea>
    </Column>

    <footer class="flex items-center gap-5 overflow-hidden border-t border-border bg-card px-3 text-xs whitespace-nowrap text-muted-foreground [grid-area:status]">
      {#each Object.entries($status) as [id, text] (id)}
        {#if text}<span>{text}</span>{/if}
      {/each}
    </footer>
  </div>
</Tooltip.Provider>
