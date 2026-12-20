# Interface concept

## What people do with this unit (and what was clumsy)

| Task | How often | Clumsy in the original |
|---|---|---|
| Watch levels during a sound check | constantly | LED ladders, only on some pages, no peak hold, no clip latch |
| Mute / listen to one driver | constantly | one mute per window, no solo |
| Tune EQ on an output (by ear or from REW) | often | spin boxes per band, graph only for looking |
| Set crossovers between ways | setup | separate filter dialog, no view of how the ways sum |
| Route inputs to outputs | setup | hidden matrix dialog |
| Levels, delay, polarity to align drivers | setup | numbers without context (no distance, no sum) |
| Limiter / gate | setup | numeric fields, no idea what the curve does |
| Recall / store presets | sometimes | modal dialogs |
| Try something and go back | often | no undo, no compare |

## Layout — one screen, three bands

```
┌ top bar ── unit · preset · undo/redo · A|B · warnings · web/API ──────────────────────┐
│                                                                                       │
│  EDITOR  (what the selected block does, edited directly on a graph)       INSPECTOR   │
│                                                                           fine-tune   │
├ SIGNAL FLOW / CONSOLE (always visible) ───────────────────────────────────────────────┤
│  In A  In B  In C  In D  →  ROUTING 4×4  →  Out 1  Out 2  Out 3  Out 4                │
│  gate  gate  …              dots = links    EQ·XO·DYN·DLY blocks per output           │
│  fader+meter …                              fader+meter, M S Ø                         │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

* **The console is the navigation.** Every strip shows its processing blocks in signal
  order (In: gate → level; Out: EQ → crossover → dynamics → delay → level). Clicking a
  block opens it in the editor; clicking a routing dot links or unlinks an input. The
  selected block is highlighted, so you always know where you are in the chain.
* **Meters are always visible** for all 8 channels, on the original unit's meter scale:
  dB scale, falling bar, peak hold, numeric peak, clip light that stays on until clicked.
* **Editors are graphs you drag.**
  * Frequency: EQ points (drag = frequency/gain, wheel = Q, double-click empty space =
    add a band, double-click a point = flat, right-click = type), crossover handles
    (drag = frequency, wheel = slope), level tab on the right edge (drag = gain). Other
    ways of the same speaker and their acoustic sum (with polarity and delay) are drawn
    faintly, so crossover alignment is visible.
  * Dynamics: transfer curve (drag the knee = threshold, drag above it = ratio) next to a
    10-second level history with the threshold line on it.
  * Channel: name, level, polarity, delay with distance, sources, copy to another channel.
* **Inspector** on the right holds the numeric fields for the selected thing — only for
  fine-tuning.

## Interaction rules

* Frequent things are one click: mute, solo, polarity, routing, preset recall, A/B, undo.
* Rare things are tucked into popovers: connection settings, storing presets, snapshots.
* Every change is sent immediately (only what changed, coalesced while dragging).
* Undo/redo (Ctrl+Z / Ctrl+Shift+Z) groups a drag into one step.
* A/B: two complete settings; switching sends only the differences. The bar shows how many
  values differ.
* Warnings: a tweeter-like way without high-pass, more than +6 dB of boost, gain above 0 dB
  without a limiter, clipping, an output with no source. Shown in the top bar and as a dot
  on the strip concerned.

## Look

Near-black graphite surfaces in three steps, hairline separators, no gradients or
ornaments. One accent (cool blue) for selection and focus; the four outputs keep four
muted identity colours used for their curves and strip headers. Amber for warnings, red
only for clip and danger. System UI font (Segoe UI on Windows) with a semibold weight for
labels; tabular numbers in fields and meters.
