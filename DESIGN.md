# lite-edit — Design Ethos: *The Builder's Codex*

> A litematic is a building plan. Our interface is the engineer's notebook it's drawn in:
> parchment, ink, red chalk, construction lines, and the colours a Minecraft builder already knows.

This document is binding for anyone (human or agent) building UI in lite-edit.
Read it before adding any view, panel, widget, or colour. If a design choice conflicts
with this file, change the file deliberately — don't drift silently.

---

## 1. The Idea in One Paragraph

Picture Leonardo's notebooks after they've been through a Minecraft world. The pages are vellum or
deepslate, the lines are iron-gall ink, and the notes are in red chalk. The pigments are
**redstone, lapis, copper verdigris, and glowstone**. The 3D viewport is the drawing *plate*. Tools
sit in the page margins like a drafter's instruments. Each piece of information is laid out like
notes around a figure in a notebook. Panels don't float above the work. Everything is drawn onto or
bound into the same page. Now and then the geometry doesn't quite add up, like in an Escher drawing.
Keep that rare, and never let it get in the way of the work.

**The look comes from the metaphor. The labels do not.** A button says "Rotate", not "Turn ye
Quire". Users should feel the codex without having to translate it.

---

## 2. Non-Negotiables (Anti-Patterns)

Never ship any of these:

- ❌ Floating action buttons, floating pill toolbars, or "glass" overlays hovering over the viewport.
- ❌ Purple/indigo/violet gradients, neon glows, aurora backgrounds, or *any* decorative gradient.
- ❌ Large rounded corners (> 2px), pill-shaped buttons, or "card soup" layouts.
- ❌ Soft blurred drop shadows as the main way to show depth.
- ❌ Emoji as icons. Generic stock icon sets used unmodified.
- ❌ Centered hero layouts, oversized empty padding, marketing-site spacing.
- ❌ Literal Minecraft pastiche: pixel fonts for body text, dirt-block textures as backgrounds,
  the stone-button bevel from the game menus. We *reference* the game, we don't reskin it.
- ❌ Hard-coded colours or sizes in view code. All values come from the theme (§13).
- ❌ Toasts that stack in a corner. Messages go in the status bar (colophon) or the marginalia.

---

## 3. Layout — The Folio

The window is one open page. Every region has a fixed home and a name:

```
┌──────────────────────────────────────────────────────────────────────┐
│  RUBRIC  ── file title · region tabs ············· mode · ⚙       │  32px
├────┬──────────────────────────────────────────────────┬──────────────┤
│    │                                                  │              │
│ Q  │                                                  │  MARGINALIA  │
│ U  │                                                  │  (inspector, │
│ I  │                    THE PLATE                     │  palette,    │
│ L  │                 (3D viewport)                    │  layers,     │
│ L  │                                                  │  materials)  │
│    ├──────────────────────────────────────────────────┤              │
│ R  │  STRATA  (Y-layer slider / slice ruler)          │              │
│ A  │                                                  │              │
│ C  │                                                  │              │
│ K  │                                                  │              │
├────┴──────────────────────────────────────────────────┴──────────────┤
│  COLOPHON  ── cursor xyz · block id · selection size · messages     │  24px
└──────────────────────────────────────────────────────────────────────┘
```

| Region         | Role                                                                 | Size |
|----------------|----------------------------------------------------------------------|------|
| **Rubric**     | Title bar: document name, open regions as ledger tabs, mode, settings. Window controls follow the OS convention (left on macOS, right elsewhere) | 32px tall |
| **Quill Rack** | Tool palette, vertical, docked left, grouped (§6)                    | 48px (icons) / 200px expanded |
| **Plate**      | 3D viewport. The sacred space. Nothing overlaps it except the gizmo and the construction-line overlay | Fills the remaining space |
| **Strata**     | Y-level slice control, drawn as a horizontal ruler with tick engravings | 28px tall, collapsible |
| **Marginalia** | Right column: inspector, block palette, layers/regions, material list, environment (time of day, weather, dimension for shader packs). Stacked sections with ruled headings, never tabs-in-tabs | 280–360px, resizable |
| **Colophon**   | Status bar. Mono type. Also where *all* transient messages appear    | 24px |

**Rules**
- **No overlays on the plate** except: the orientation gizmo (bottom-left corner, drawn in ink, not
  on a disc), the construction-line grid, the selection outline, and tool previews (ghost blocks).
- Panels are **docked and ruled** (separated by ink lines), not floating and shadowed.
- Proportions: the default plate-to-margin split follows the golden ratio (~0.618 of
  non-rack width for the plate at the reference 1440px width). Don't sweat this at other sizes.
- Every panel can collapse to its rule line. Collapsing never makes content jump. It folds like a page.
- Context menus and popovers are **cut paper slips**: sharp corners, a 1px ink border, a 2px solid
  *offset* shadow (no blur), and they attach to the element that opened them.

---

## 4. Colour — Pigments, Not Palettes

Colours are named after pigments and their Minecraft counterparts. Every UI colour is either
**paper** (surfaces), **ink** (lines and text), or a **pigment** (meaning).

### 4.1 Theme: *Vellum* (default light)

| Token               | Hex       | Use                                              |
|---------------------|-----------|--------------------------------------------------|
| `paper.base`        | `#EDE3CF` | Window background, margins                       |
| `paper.raised`      | `#F4ECDC` | Inputs, selected list rows, slips                |
| `paper.sunken`      | `#E2D5BC` | Quill rack, colophon, wells                      |
| `paper.plate`       | `#D9CDB4` | Viewport clear colour (behind the 3D scene)      |
| `ink.primary`       | `#2B2118` | Body text, primary rules (iron-gall brown-black) |
| `ink.secondary`     | `#5C4B3B` | Secondary text, icons at rest                    |
| `ink.faint`         | `#A8977F` | Construction lines, disabled, hairline rules     |
| `pigment.sanguine`  | `#A8432F` | **Redstone / red chalk.** Active tool, primary action, X axis |
| `pigment.lapis`     | `#2F4F8F` | **Lapis / ultramarine.** Selection, focus ring, links, Z axis |
| `pigment.verdigris` | `#4E8C7A` | **Oxidised copper.** Success, "placed", Y axis   |
| `pigment.glowstone` | `#C9962E` | **Glowstone / gold leaf.** Hover, highlights, warnings |
| `pigment.nether`    | `#7A2430` | Destructive actions, errors                      |

### 4.2 Theme: *Deepslate* (default dark)

The same notebook written on slate in chalk. Not "dark mode grey".

| Token               | Hex       |
|---------------------|-----------|
| `paper.base`        | `#23211F` |
| `paper.raised`      | `#2D2A27` |
| `paper.sunken`      | `#1B1A18` |
| `paper.plate`       | `#181716` |
| `ink.primary`       | `#E6DCC8` |
| `ink.secondary`     | `#B3A68F` |
| `ink.faint`         | `#5A534A` |
| `pigment.sanguine`  | `#D2654C` |
| `pigment.lapis`     | `#6F92D6` |
| `pigment.verdigris` | `#6FB8A2` |
| `pigment.glowstone` | `#E2B54E` |
| `pigment.nether`    | `#C24A57` |

### 4.3 Theme: *Cyanotype* (optional third)

A blueprint: paper `#1F3A5C`, ink `#E8EEF5`, faint `#4F6E92`, and pigments shifted to stay readable
on blue. It's for users who want the "technical plan" mood.

The remaining tokens are provisional (derived, not yet designed). Every pigment and `ink.secondary`
meets 4.5:1 on all three Cyanotype papers.

| Token               | Hex       |
|---------------------|-----------|
| `paper.base`        | `#1F3A5C` |
| `paper.raised`      | `#27466D` |
| `paper.sunken`      | `#19304D` |
| `paper.plate`       | `#172C47` |
| `ink.primary`       | `#E8EEF5` |
| `ink.secondary`     | `#B8C7D9` |
| `ink.faint`         | `#4F6E92` |
| `pigment.sanguine`  | `#F7A48C` |
| `pigment.lapis`     | `#A9C4F0` |
| `pigment.verdigris` | `#7FD1B9` |
| `pigment.glowstone` | `#F2C75C` |
| `pigment.nether`    | `#F59AA3` |

### 4.4 Colour Rules
- **No pigment is decorative.** Each one carries exactly the meaning in the table. If you need a new
  meaning, add a token and document it here.
- At most **one large area of pigment** per region (e.g. the active tool). The rest stays paper and ink.
- Axis colours are fixed across all themes: **X = sanguine, Y = verdigris, Z = lapis.** Always pair
  them with the letter label so they work for colour-blind users.
- Text contrast must meet WCAG AA (4.5:1) against its paper. `ink.faint` is never used for text the
  user needs to read.
- Block colours in the 3D scene come from the game textures. Never tint the world with theme colours.
  Only overlays (selection, ghosts, grid) use pigments.
- When a shader pack is active, the pack draws the sky and it replaces the `paper.plate` clear
  colour. Overlays still use theme pigments.

---

## 5. Line, Form, and Depth

The codex shows depth with **lines and layered paper**, not with light and blur.

- **Rules:** 1px `ink.faint` hairlines separate sections. Major region boundaries use a
  **double rule** (1px, 2px gap, 1px), like a manuscript frame.
- **Corners:** 0px radius by default; 2px maximum for inputs. Never pills.
- **Elevation:** a raised surface (slip, menu, dialog) is `paper.raised` with a 1px `ink.secondary`
  border and a **solid 2px offset shadow** down-right in `ink.faint`. It should look like a scrap of
  paper laid on the page. Never blur.
- **Hatching:** pressed or selected states can use a subtle 45° hatch pattern (thin `ink.faint`
  lines) instead of a flat fill. Disabled states use a sparse hatch overlay.
- **Pounce selection:** Leonardo moved drawings onto walls by pricking holes along the outline and
  dusting charcoal through them. In the viewport, the selection outline is drawn as **evenly spaced
  dots** in `pigment.lapis` that slowly travel along the edges. It's our signature motif.
- **Construction lines:** the viewport grid is drawn as faint drafting lines. Every 16th line (one
  chunk) is slightly heavier. Plumb lines drop from the cursor block to the ground plane.

---

## 6. The Quill Rack — Tool Palette

Tools are grouped into **trays** separated by short engraved rules. Group names show as small
caps on hover and in the expanded rack.

| Tray        | Tools                                                                      |
|-------------|----------------------------------------------------------------------------|
| **Survey**  | Select, Box Marquee, Magic Select (same block), Eyedropper, Orbit/Pan      |
| **Masonry** | Place, Brush, Fill, Replace, Erase                                         |
| **Joinery** | Move, Copy/Paste, Rotate, **Mirror** (icon nods to Leonardo's mirror writing), Array |
| **Measure** | Ruler, Protractor, Bounding Info                                           |
| **Strata**  | Layer Slice, Layer Isolate, X-ray                                          |

**Rules**
- Icons are **engraved line drawings**: 16px grid, 1.5px stroke, square caps, using hatching instead
  of solid fills. They're drawn at rest in `ink.secondary`.
- The **active tool** sits on a `paper.raised` well with a 2px `pigment.sanguine` bar on its left
  edge, like a ribbon bookmark. No glow, no background pigment fill.
- Hover: the icon becomes `ink.primary` and a 1px `pigment.glowstone` underline appears.
- Every tool has a keyboard shortcut, shown in the tooltip slip in mono type.
- Tool options appear at the **top of the marginalia** under the heading "Tool". They never appear
  as a floating bar.

---

## 7. Typography

| Role             | Face (bundle, OFL)                          | Size / weight                                  | Notes |
|------------------|---------------------------------------------|------------------------------------------------|-------|
| Display/headings | **Cormorant Garamond** or **EB Garamond**   | 15–18px, 600, small caps for section headings  | Rubric title and section headings only |
| UI / body        | **Alegreya Sans**                           | 13px / 400, 500 for labels                     | Humanist, warm, legible at small sizes |
| Numeric / data   | **JetBrains Mono** or **Iosevka**           | 12px / 400, tabular                            | Coordinates, block IDs, NBT, shortcuts |

Bundled in `assets/fonts/` with their OFL licences: EB Garamond SemiBold, Alegreya Sans Regular and
Medium, JetBrains Mono Regular. Add a file there (and to `src/fonts.rs`) before using a new weight.

- Section headings use small caps, and their rule runs out to the edge of the panel:
  `MATERIALS ─────────────`.
- Numbers that change (coordinates, counts) are **always** mono and tabular, so they don't jitter.
- No all-caps body text. No letter-spaced "tech" labels.
- Drop caps are allowed **only** in empty states and the About page. They're a treat. Use them rarely.

---

## 8. Motion

Motion should feel like ink settling, not springs bouncing.

- Durations: **90ms** (hover/press), **140ms** (panel fold, menu open), **220ms** (theme change cross-fade).
- Easing: ease-out only. No overshoot, no bounce, no parallax.
- Panels fold along their rule line. Menus "unroll" from their anchor edge.
- The pounce selection drifts at a steady, slow pace. It pauses when "Reduce motion" is on.
- The camera may ease to a target (frame selection) in ≤ 300ms. Users can always interrupt it.

---

## 9. Ornament — Use Sparingly

The impossible-geometry flavour is a **seasoning**:
- **Maker's mark:** the app icon and About page show an impossible block (a Penrose-like cube
  made of three Minecraft block faces).
- **Empty viewport:** when no schematic is loaded, the plate shows a faint tessellation watermark
  of interlocking isometric blocks. A Penrose stair fades into it near one corner. It disappears
  once a file is open.
- **Corner fleurons:** small engraved corner marks on dialog slips only.
- Nowhere else. If you're adding ornament to a working surface, stop.

---

## 10. Settings & Preferences — The Bound Ledger

- Preferences open as a **docked view that replaces the plate**, not as a modal on top of it. The
  rubric and colophon stay visible.
- The left edge shows **thumb-index tabs** (like an old ledger): Appearance, Viewport, Packs
  (resource pack order, shader pack and its options), Controls & Keybinds, Tools, Files & Paths,
  Performance, About.
- Each setting is one row: a label (sans), an optional help line (`ink.secondary`, 12px), and the
  control on the right. Rows are separated by hairlines. There are no cards.
- **Appearance** includes: theme (Vellum / Deepslate / Cyanotype / follow system), UI scale
  (90–150%), font size offset, reduce motion, show construction lines, pounce vs. solid
  selection, and axis label visibility.
- Changes apply live. A "Revert" link sits in the colophon while there are unsaved changes.
- Themes must be **user-extendable** with a TOML file that overrides any token in §4. Unknown keys
  produce a warning in the colophon, never a crash.

---

## 11. Controls Vocabulary

| Control            | Codex treatment |
|--------------------|-----------------|
| Button (primary)   | Text in `pigment.sanguine`, 1px sanguine border, square corners. Pressed: hatched fill |
| Button (secondary) | `ink.primary` text, 1px `ink.faint` border |
| Text input         | `paper.raised` well, bottom rule only (like a line on a form); focus turns the rule `pigment.lapis` and 2px |
| Slider             | An engraved ruler with tick marks; the thumb is a small plumb-bob ▼ |
| Checkbox           | Square ink box; checked = an ink "✕" stroke (a drafter's tick), not a rounded check |
| Toggle             | Avoid. Use a checkbox |
| Tabs               | Ledger tabs: the active tab joins the page (no bottom border) and the rest sit behind on `paper.sunken` |
| List row           | 24px tall; selected = `paper.raised` + 2px lapis bar on the left |
| Tooltip            | Small paper slip with offset shadow; shortcut in mono on the right |
| Block swatch       | 24×24 game texture, 1px ink frame; selected = lapis pounce dots around it |

---

## 12. Spacing & Sizing

The module is the **block: 16px**, split into 4px "pixels".

- Spacing scale: `2, 4, 8, 12, 16, 24, 32`. Nothing else.
- Control heights: 24px (dense rows), 28px (inputs, buttons), 32px (rubric).
- Icon sizes: 16px (inline), 20px (quill rack).
- The marginalia's inner padding is 12px. Section headings get 16px above and 8px below.
- The UI should be **dense like a professional tool**, not airy like a website.

---

## 13. Implementation Rules (GPUI)

- **The theme is a GPUI global.** Define a `Theme` struct with nested `paper`, `ink`, `pigment`,
  `space`, `radius`, `font`, and `motion` token groups. `impl gpui::Global for Theme {}`, install
  it with `cx.set_global(...)`, and read it with `cx.global::<Theme>()`. Views never call
  `rgb(...)` or `px(...)` with literal design values. They use theme tokens.
- **Primitives first.** Build small reusable elements (`rule()`, `double_rule()`, `slip()`,
  `section_heading()`, `tool_button()`, `ledger_tab()`, `ruler_slider()`) in a `ui/` module. Views
  are put together from these.
- **One home per region.** Each folio region (§3) is its own view/entity. Don't let one region
  render inside another.
- **Viewport overlays** (grid, pounce selection, gizmo, ghosts) are drawn by the renderer in the
  3D pass using theme colours passed in as uniforms. They are not GPUI elements stacked on the plate.
- **Theme switching** swaps the global and calls `cx.refresh()`. No view should cache colours.
- **Project lints apply:** no `unwrap`/`expect`/`as` casts/panics in theme loading or UI code.
  Bad theme files fall back to the built-in theme token by token and report a problem in the colophon.
- Fonts are bundled with the app and registered at startup. Don't rely on system fonts.

---

## 14. The Litmus Test

Before merging any UI change, ask:

1. Could this be a page in a Renaissance engineer's notebook that happens to use Minecraft pigments?
2. Is anything floating that should be docked?
3. Is every pigment carrying a meaning?
4. Did I use a gradient, blur shadow, pill, or rounded card? (Remove it.)
5. Is the plate still the most important thing on screen?
6. Would a builder with 500 hours in Litematica find this *faster*, not just prettier?

If any answer is wrong, revise.
