<script lang="ts">
  // A collapsible side panel (shadcn Collapsible).
  import type { Snippet } from 'svelte';
  import * as Collapsible from '$lib/components/ui/collapsible';
  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';

  let { title, collapsed = false, children }: { title: string; collapsed?: boolean; children: Snippet } = $props();
  // The prop only sets where the panel starts; after that it's the user's to open and close.
  let open = $state(true);
  $effect.pre(() => {
    open = !collapsed;
  });
</script>

<Collapsible.Root bind:open class="border-b border-border">
  <Collapsible.Trigger
    class="group flex h-10 w-full items-center justify-between px-4 text-xs font-semibold text-foreground outline-none focus-visible:bg-muted"
  >
    {title}
    <ChevronRightIcon class="size-3.5 text-muted-foreground transition-transform group-hover:text-foreground {open ? 'rotate-90' : ''}" />
  </Collapsible.Trigger>
  <Collapsible.Content class="flex flex-col gap-3 px-4 pt-0.5 pb-5">
    {@render children()}
  </Collapsible.Content>
</Collapsible.Root>
