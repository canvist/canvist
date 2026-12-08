# canvist website design

Recorded from the built site (October 2026). [PRODUCT.md](./PRODUCT.md) holds the product facts; this file holds the visual system. Tokens live in [`src/styles/tokens.css`](./src/styles/tokens.css) and the chip system in [`src/styles/global.css`](./src/styles/global.css).

## The world: a paint fan deck

The site is a fan deck of canvist's own colour, laid out calmly. The landing page has six beats, each with one idea, one visual and one or two sentences: the hero, the live editor, one document on every platform, carets writing together, free forever plus the services, and the call to action. Beats alternate between swatch chips (a rounded colour field punched with a rivet in its top-left corner) and open sections on the white page, so the chips stay special.

The hero shows the rest of the deck fanned behind the film poster as plain colour: five film-sized swatches, Ink outermost, that pivot near the poster's lower-left corner and open in stepped edges once the wordmark has painted. The poster is a still: its editor panel, cropped at source (`src/assets/film-still.png`, never scaled up in CSS) so the type is sharp and reads at that size, and dimmed a touch (`brightness(0.92)`, static) in dark mode and captioned for what it shows ("Markdown shortcuts, painted by canvist"); the whole still is one link to the playground, and nothing in it pretends to play. Detail lives elsewhere: benchmarks in the architecture doc, the platform matrix in the roadmap, API samples in the docs, and service detail on the service pages.

## Colour

- **Brand:** Ink `#17141F`, Paint `#3B2CF5`, Paper `#F5F3FF`, Paint on dark `#8A80FF` (from `assets/brand/readme.md`).
- **The ramp:** `--chip-0` to `--chip-7` step from Paper through Paint tints to Ink in light mode, and lift from Ink to pale violet in dark mode. `--chip-4` is Paint in both themes. Each section takes the next chip, so the page darkens (or lightens) as it goes, like paint drying. The landing page steps 0, 2, 6, then 4 for the call to action.
- **Focus:** on a chip the focus ring takes the chip's caret colour (`--focus: var(--chip-caret)`), so it clears 3:1 on every chip in both themes. Forced colours get the current page, selected tabs and radios, and status dots back with system colours (`global.css`).
- **Text on chips:** `--chip-fg`, and `--chip-muted` (86% of the foreground mixed into the chip) for secondary text. That is the most a muted tone can fade and still pass WCAG AA on every chip; don't go lower.
- **The caret:** only Paint, Paint on dark, or one mono colour (Paper on a Paint chip), per the brand rules.
- **Semantic exceptions:** `--error` for type errors and over-budget values. The four presence colours in the Together demo (`#3B2CF5`, `#E5484D`, `#0E9384`, `#C07A00`) are the only other hues.
- **Themes:** one `light-dark()` declaration per token, driven by `color-scheme`. `data-theme` on `<html>` pins a theme and the toggle stores it.

## Type

- **Bricolage Grotesque** (variable weight) for everything that isn't code. Display uses weights 750–800 with tight tracking (`-0.035em` to `-0.05em`). Body copy is 17 px with a 1.55 line height.
- **Optical size:** the subset is cut at Bricolage's display optical size (opsz 36) only, because adding the text optical sizes costs about 16 KB on every page. To make up for it, running text (`p`, `li`, `dd`, `td`, captions and labels) carries `0.006em` of tracking at its own size, and small captions carry `0.012em`. Mono (`pre`, `code`, `kbd`) is always tracked at zero, so box-drawing and code join.
- **Geist Mono** only for measurements, readouts and code. Captions (the hero film, the Together room) are sans at `--t-micro`, weight 500, muted. No eyebrows or section numbers.
- **The hero's hierarchy:** the wordmark is the display line, and the `h1` under it is the strapline. So the `h1` is set smaller than the section titles on purpose (38–60 px against 38–92 px); don't "fix" it. Its measure is 13ch, so it breaks into three lines that grow from a shorter first line ("The rich-text") to two full ones, never an hourglass. A section title that is a whole sentence (Free forever) stops at 4.5 rem.
- **Compounds stay whole:** wrap hyphenated compounds in short copy ("cross-platform", "100,000-block") in `.nowrap`, so a line never ends on a hyphen.
- Both are subset to the characters the copy uses (`deno task fonts`) and load with `font-display: optional`, so they never shift layout. Because an optional font that arrives late is skipped for the whole page view, every page that shows mono above or near the fold preloads Geist Mono too (`preloadMono` on Base): the landing page (status tags, the readout), pricing and the docs. The file is downloaded on those pages anyway, so preloading adds no bytes.
- Scale: `--t-mega` (hero numerals, closing titles), `--t-1` (section titles), `--t-2`, `--t-3` (ledes), body, `--t-small`, `--t-micro`.
- The wordmark is never set in a live font. It is always the outlined lockup from `assets/brand/vector`.

## Space and shape

- 4 px rhythm (`--s-1` to `--s-9`), with fluid section padding (`--chip-pad`) and gutters (`--gutter`).
- Chips use `--r-chip` (20–36 px). Inner panels use `--r-2` (12 px). Buttons are pills.
- Two-column layouts use `.split` (5:7) or `.split--rev` (7:5) from `global.css`, with one gap (`--s-7` / `--s-8`), so a second column starts on the same line on every page. Below 64 rem they stack to one column. Don't hand-roll another ratio or gap.
- The deck is as wide as the header and centred: both use `--frame-max` (`--content` plus chip padding and gutters), and so does the docs shell, so on wide screens every page's left edge lines up with the logo.
- Interior pages open with one `.page-title` (`--t-1`, weight 780, tight leading, -0.035em): pricing, services, changelog, the playground and the 404 share it rather than tuning their own.
- Chips sit `--section-gap` apart everywhere, the last one included.

## Components

- **Chip** (`.chip[data-chip=N]`): a content-sized colour field with a rivet. No label strips, no clipping, no viewport heights. The rivet sits `--rivet-inset` from the corner (`max(--s-3, 0.42 × --chip-pad)`, so it never crowds the curve on a phone), and the top padding always leaves 1.5 rem (`--s-5`) of air under it, the same on a phone as on a desktop chip, so it never crowds the first line.
- **Split beats** (`.beat-copy`): in a two-column beat the title sizes to its column (container query), so it breaks in two lines.
- **Beat** (`.beat`): an open section on the page, between chips.
- **Buttons** (`.btn`, `.btn--ghost`): pills that lift 2 px on hover. Every hover transform (buttons, the film still, the theme toggle) sits behind `(hover: hover) and (pointer: fine)`, so a tap on a phone never leaves anything stuck up. On touch the press is the feedback instead: a button gives a little (`scale(0.97)`, transform only) and the browser's grey tap flash is off.
- **Edges:** `--line` for hairlines that only separate; `--line-strong` (at least 3:1 on the page and chips 0–3) for the edge of a control that has to be seen, such as an unselected platform pill.
- **Footer:** on the deck's grid. The brand starts at the chip edge (where the header logo sits) and the links start on the shared 5:7 split line; it stacks where `.split` does.
- **Platform frames** (the Everywhere tour): the note inside each frame follows the theme (`--raised`, `--text`, accent marks), and the Ink bezel carries a hairline ring so it holds on the dark deck. The frames are pictures, hidden from assistive tech; each panel says in words what it shows. A phone screen tall enough to read (`@container (min-height: 22rem)`) sets the note larger and runs it one line longer, so it fills the screen down to its formatting bar instead of leaving a third of it blank. On a small screen the note keeps a bottom margin at least as wide as its top one: the closing quote is the line that goes. Stacked (below 64 rem), the stage stops at 40 rem like the Together room, so a tablet never gets a tall, half-empty window.
- **Status tags** (`.status[data-status=live|building|planned]`): a filled dot means it exists or is being built, a hollow ring means planned. Every claim about a platform or service carries one.
- **Swatch cards** (plans on the pricing page): a rounded panel with a small rivet. On the landing page the services are a ruled list, not cards: each column is three shared subgrid rows (name and arrow, status, tagline), so names, tags and taglines line up across the columns whatever wraps, and each row ends in the same arrow as the services page, so it reads as a link before any hover. The Free forever chip puts its title and lede on the shared 5:7 split (the lede settles to the foot of the title), and from 40 rem up "Free forever." takes its own line.
- **Live editor sheet:** tall enough for its document at every width, so it never scrolls at rest and shows no scrollbar; once the visitor types past the bottom it scrolls, and its top edge fades. Its sample document has no heading of its own (a bold first line instead), so the page's outline stays the page's.
- **Readout** (under the live editor): mono numbers in tabular figures. Its label gains a word once the visitor types ("Your keystroke…"); a hidden copy of the longer label holds the width from the start, so the change never moves the number. It shares one row with the "Load the editor" button, in the same grid cell, so swapping one for the other never moves anything. It times a keystroke to its painted frame in this browser, which is a different number from the core's per-keystroke cost quoted beside it; the copy says which is which.

## Motion

- **One authored moment:** the caret painting the wordmark. The hero mark is a Rive file generated from the brand master (`deno task rive`). If Rive misses its 2.2 s deadline, a CSS stroke paints the wordmark instead. The caret blinks in hard steps (about 1 s, no fade) a few times, then rests solid. Rive plays for about four to five seconds after load, then its canvas fades out (`--dur-2`) over the still lockup, caret solid, so the handover never ticks. The handover waits for the state machine to report `Blink` and then starts 60 ms into a shown phase of the one-second blink, so the fade ends while Rive's caret is lit and its drip has landed: the still takes over an identical frame. The stage is a whole number of pixels wide, so the canvas and the still land on the same pixel grid, and the Rive drawing surface is sized by rounding the canvas box up (Rive's own resizer floors the height, which painted the wordmark 0.4% narrower than the still), so the letters end on the same pixel before and after the handover.
- **One easing:** `--ease-wet`, `cubic-bezier(0.16, 1, 0.3, 1)`: a fast start and a long, wet settle.
- **Only `transform` and `opacity` move things.** The one exception is a state colour on a control (a hover, a selected pill, a pressed button), which may change over `--dur-1` or `--dur-2` and never longer. There are no scroll-linked scripts, no pinned sections and no GSAP.
- **Durations are tokens:** `--dur-1` (140 ms) and `--dur-2` (280 ms) for presses, state and hand-overs; `--dur-3` (600 ms) and `--dur-4` (900 ms) for arrivals (a chip settling, a platform frame fading in).
  - Chips below the fold settle once as they scroll in. They start 2.5 rem low and transparent, and a CSS transition brings them home.
  - The platform frames crossfade.
  - The fan opens once, after the wordmark has painted: `.hero[data-paint]` mirrors the stage's state, and the fan waits while it is `waiting`, then opens once the drip has fallen (about 1.45 s after Rive starts painting). Each swatch is the film's size and turns on the centre of the film's lower-left corner radius, so no edge shows past the film. Stacked (below 56 rem) the deck is compact: three swatches in smaller steps.
- **Nothing moves for long (WCAG 2.2.2):** every blink and loop stops within about five seconds, or has a visible control.
  - The hero caret rests solid after a few blinks, on both the Rive and CSS paths.
  - The platform tour goes round once and rests on the first platform. A "Pause the tour" button stops or replays it, and it also pauses while a pointer is over the frames or focus is on the tabs. Picking a platform ends it.
  - The live editor's demo caret stops blinking a few seconds after it has typed its sentence, until the visitor clicks in.
  - The Together room plays its sentence once. The carets appear where they type (a fade and a 4 px settle), never flying across the room. About 1.5 s after the edits merge, the name flags and the carets fade out and the space held for the flags closes, so the room rests as a plain paragraph. The room is centred on its resting paragraph, the frame people see longest, and hangs from there: the title and the lines above the shared line never move, and only the lines below it open for the flags and close up again. Stacked, the room keeps its wide 2:1 shape and stops at 40 rem; only phones (below 40 rem) get 3:2. The caption links its two next steps (the `canvist-sync` server guide and Sync's early access). While they show, flags never cover text: the shared line has two flags' height of space above it, and a flag that would collide flips to the caret's left before it rises one level. A flag that would run into the room's text inset at the right edge flips to the caret's left first. Flag labels are Ink on the three light presence colours and white on Paint (each at least 4.5:1). The caption's live log is sized by a hidden copy of its longest message, so it wraps instead of being cut off and the demo never shifts the page.
- **Loops run only on screen:** the caret demos run only while visible. The live editor starts only when its section is on screen and scrolling has paused, so its start-up never lands on a scrolling frame.
- **Reduced motion:** nothing animates, Rive is never requested, and the editor loads only when the visitor asks for it. Every section's resting state is its final state, so nothing is missing without motion.

## Performance rules

- Static HTML with inlined CSS. Scripts are small modules per section, and anything heavy (Rive, the wasm editor) loads only when it's needed.
- The editor (`@canvist/web`, under 350 KB gzipped) loads only when its section is on screen and scrolling has paused. Under Save-Data or reduced motion it loads only when the visitor presses the document or its button.
- Scrolling the landing page stays inside one 60 Hz frame with no long tasks, on desktop and with the CPU throttled 4× (`deno task perf:scroll`, reported in CI).
- Nothing may be cut off at any common screen size. A Playwright check scrolls every page across nine viewports, from 360 × 640 to 2560 × 1440 including landscape phones. It fails on clipped content or horizontal overflow.
- CI runs Lighthouse on every PR (`deno task lighthouse`) and prints the scores in the run summary. Desktop must reach 95+ in every category, LCP under 1.5 s and CLS 0. Mobile (slow 4G, 4× CPU) must reach the scores and CLS 0, and LCP over 1.5 s shows as a warning.
