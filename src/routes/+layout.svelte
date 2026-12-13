<script lang="ts">
  // Inter (SIL OFL 1.1) ships inside the app; Vite bundles the .woff2 files, nothing is fetched.
  import '@fontsource-variable/inter';
  import '$lib/styles/tokens.css';
  let { children } = $props();
</script>

{@render children()}
