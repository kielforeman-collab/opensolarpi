<script lang="ts">
  // Settings panel primitive (Phase 2.2): the uniform panel shell
  // every Settings group panel used inline — header with title/sub
  // on the left, optional actions on the right, body below.
  import type { Snippet } from 'svelte';

  let {
    id = undefined,
    title,
    sub = undefined,
    actions = undefined,
    children
  }: {
    id?: string;
    title: string;
    sub?: Snippet;
    actions?: Snippet;
    children: Snippet;
  } = $props();
</script>

<section class="panel" {id}>
  <div class="panel-header">
    <div>
      <h2 class="panel-title">{title}</h2>
      {#if sub}<div class="panel-sub">{@render sub()}</div>{/if}
    </div>
    {#if actions}{@render actions()}{/if}
  </div>
  {@render children()}
</section>
