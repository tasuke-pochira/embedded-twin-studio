# ADR 0004: Framework-free TypeScript UI with canvas rendering

## Status
Accepted

## Context
The UI is dominated by high-rate visualisations (logic analyser, power chart,
3D board) fed by a binary stream, plus modest forms. A virtual-DOM framework
adds work on the hot path and dependency weight without helping the canvas
views.

## Decision
Vanilla TypeScript modules around a small typed store/event bus; canvas for
waveforms and charts, SVG for the PCB, Three.js (lazy-loaded) for 3D. Views
redraw on requestAnimationFrame only when dirty and visible.

## Consequences
- Initial bundle ~25 KB gzip; Three.js loads on first use of the 3D tab.
- Components are plain functions returning elements, tested end-to-end with
  Playwright rather than component snapshots.
