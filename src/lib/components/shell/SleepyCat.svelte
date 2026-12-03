<script lang="ts">
  /** Still's mascot: a cat curled up asleep. `size` is the rendered width in px. */
  export let size = 120;
</script>

<svg class="cat" width={size} height={size * 0.75} viewBox="0 0 160 120" fill="none" aria-hidden="true">
  <g class="zzz" fill="currentColor">
    <text x="112" y="34" font-size="14">z</text>
    <text x="124" y="22" font-size="11">z</text>
    <text x="134" y="12" font-size="8">z</text>
  </g>
  <ellipse class="shadow" cx="82" cy="106" rx="62" ry="6" />
  <g class="body" stroke-width="3" stroke-linecap="round" stroke-linejoin="round">
    <!-- tail, wrapped round the front -->
    <path class="fur" d="M128 88c14 6 10 22-10 22H52c-10 0-12-8-4-9h66c10 0 14-6 14-13z" />
    <!-- curled body -->
    <path class="fur" d="M40 80c0-26 22-42 50-42s46 18 46 40c0 18-14 28-40 28H62c-14 0-22-10-22-26z" />
    <!-- head, resting on the body -->
    <path class="fur" d="M22 80c0-16 10-26 24-26s24 10 24 26c0 12-10 20-24 20s-24-8-24-20z" />
    <path class="fur" d="M26 66l-2-18 14 9M54 57l12-9-1 18" />
    <path class="ear" d="M27 62l-1-9 7 5zM58 58l6-5v8z" />
    <!-- closed eyes, nose, whiskers -->
    <path class="line" d="M31 80q4 3 8 0M51 80q4 3 8 0" />
    <path class="nose" d="M43 86l2 2 2-2z" />
    <path class="line thin" d="M30 89h-10M30 92l-9 3M60 89h10M60 92l9 3" />
    <!-- back stripes -->
    <path class="line thin" d="M96 42c2 6 2 10 0 14M108 46c2 5 2 9 0 12M118 52c2 4 2 8 0 10" />
  </g>
</svg>

<style>
  .cat { display: block; overflow: visible; color: var(--muted); }
  .fur { fill: var(--cat-fur); stroke: var(--cat-ink); }
  .ear { fill: var(--cat-ear); }
  .line { stroke: var(--cat-ink); }
  .thin { stroke-width: 2; opacity: 0.55; }
  .nose { fill: var(--cat-ear); stroke: var(--cat-ink); stroke-width: 1.5; }
  .shadow { fill: var(--cat-ink); opacity: 0.08; }
  .zzz text { font-family: var(--font-round); font-weight: 700; }

  /* Slow breathing and drifting z's; the only idle motion in the app. */
  .body { transform-origin: 82px 106px; animation: breathe 3.6s ease-in-out infinite; }
  .zzz text { animation: drift 3.6s ease-in-out infinite; opacity: 0; }
  .zzz text:nth-child(2) { animation-delay: 0.5s; }
  .zzz text:nth-child(3) { animation-delay: 1s; }
  @keyframes breathe { 50% { transform: scale(1.025, 0.97); } }
  @keyframes drift {
    0% { opacity: 0; transform: translate(0, 4px); }
    30%, 60% { opacity: 1; }
    100% { opacity: 0; transform: translate(4px, -6px); }
  }
  @media (prefers-reduced-motion: reduce) {
    .body, .zzz text { animation: none; }
    .zzz text { opacity: 1; }
  }
</style>
