# Changelog

## Unreleased

HyperGlass costs the GPU far less, with the same picture (at most 2 of 255 apart on the screen). Measured with a 1770 x 1260 window at 150 % over a moving desktop on an Intel UHD: the reader 39 % → 14 % of the GPU, the Windows compositor 24 % → 12 %; over a still desktop both at 0.

- The glass is drawn in parts: the full optics only along the rim and under popups, a cheap pass in the middle, nothing under a page that stands still.
- The captured screen is read in place instead of being copied, and the blur starts at the level the frost needs.
- The glass surface is opaque, so Windows no longer composes the desktop under it.
- The window is redrawn only when something changes, not twice a second.
- On computers with two graphics cards the one that drives the display draws the window. `WGPU_POWER_PREF=high` picks the faster card instead.

The reader starts sooner and takes about half the memory, with the same picture (at most 1 of 255 apart, but for the outermost row of a page, which is now sharp). Measured with a 1475 x 1050 window on a laptop with an Intel UHD and a sleeping RTX 4060: first page on screen 2.1 s → 0.13 s, or 0.5 s → 0.12 s with the second card awake (0.25 s the very first time); at rest after paging through a text document 163 → 75 MiB, through scans 219 → 107 MiB. Scrolling is as smooth as before; it takes some 10 to 15 % more processor time.

- A second graphics card that is asleep is no longer woken at start.
- Compiled shaders are kept in `reader-data/shader-cache`, and the graphics driver starts while the window is being made.
- Pages out of view are packed without loss, and those the graphics card holds are not kept twice.
- Pictures get textures of their own size, given back as soon as they are out of view.
- Settings › Performance: **Save memory** keeps only the pages near the view (scans 107 → 70 MiB; others take a moment to sharpen), **Save power** has HyperGlass follow the desktop at 30 frames a second and pause while another window is in front. Both are off to begin with.
- The window has its rounded corners back.

## V9 — first public Windows preview

- Portable PDF/Word viewer with tabbed navigation and coherent page zoom.
- Live GPU HyperGlass (adapted from MIT RustyFiles), custom title bar, optical popup blur and edge refraction.
- Floating Settings/Find overlays, stable document position.
- Four base themes, eight independent accent presets, Windows accent and custom HEX.
- Portable local settings, PDFium pinned 151.0.7881.0, upstream update checks disabled.

Initial public package is unsigned. Windows x64; DOC/DOCX need Microsoft Word. See README for limitations and privacy details, and LICENSES.md for all third-party credits.
