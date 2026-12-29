# M10 terminal scrollback

On a 120 Hz Retina display at 2× scale, the original Roam build (f4987f1)
frequently presented identical terminal text. Ghostty accumulated point
deltas as pixels and advanced only after a full 30-pixel row. Roam now uses
Ghostty's revision-checked row and pixel offset API for precise scrolling
through normal shell history. Alternate screens and applications capturing
the mouse keep Ghostty wheel handling.

## Release build comparison

| Build | Changed samples out of 90 per run | Rows traversed |
| --- | --- | --- |
| Original | 6, 6 | 6 |
| Pixel offsets | 90, 90, 90 | 12 |

The temporary probe seeded an isolated zsh with 500 numbered lines. A
120 Hz timer sampled the Metal layer before each of 90 synthetic precise
two-point wheel events over 0.75–0.76 seconds. It hashed one color channel
at every third pixel across x 24–219 and rows y 100–299, counting the
initial sample and subsequent changes. A separate diagnostic run logging
individual offsets counted 89 changes. At default speed the expected
distance is 90 × 2 points × 2 pixels per point, or 12 rows.

This measures motion in rendered buffers. It does not measure compositor
FPS, keyboard latency, sustained command throughput or Rex performance.
The probe was removed to avoid GPU readback in the app. Run
`scripts/check-m10` to check fractional movement, reversal and both
scrollback limits with a live Ghostty surface.
