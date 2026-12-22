# OpenDictate design: On air

Mode: Operate. The window is a late-night radio studio. A solid violet wall holds the navigation, white panels float on a marshmallow floor, page titles are big and heavy, and when you record the whole wall lights up like an ON AIR sign. Settings, lists and history stay quiet and quick to scan; the colour lives in the frame, the stage and the dock.

Replaces the earlier "bright with quiet surfaces" look and the black-and-white neo-brutalist look before it.

## Colour

Three colours chosen by the owner: Marshmallow White, Galactic Violet, Bubblegum Pink, plus acid lime for Record in dark mode. Tokens live in `src/index.css`, with light and dark values for each.

| Role | Light | Dark | Used for |
|---|---|---|---|
| Floor (`--background`) | `#EFECF0` marshmallow | `#0F0C1A` | Behind the pages |
| Panel (`--card`) | `#FFFFFF` | `#1A1628` | Settings groups, lists, tables, cards |
| Wall (`--sidebar`) | `#562FF7` violet | `#2A1873` | Sidebar; text on it is white |
| Lit wall (`--sidebar-live`) | `#F354D0` pink | `#EFECF0` marshmallow | The sidebar while recording |
| Ink | `#1A1240` | `#EFECF0` | Text, default primary button |
| Muted ink | `#5A5370` | `#B5AFC6` | Secondary text |
| Violet (`--brand`) | `#562FF7` | `#A594FF` | Data, selection, links, switches |
| Record (`--record`) | Pink `#F354D0` | Lime `#C6F24E` | The Record action |
| On air (`--record-live`) | Pink `#F354D0` | Marshmallow `#EFECF0` | A live recording: stage, header lamp |
| Stage (`--stage`) | Ink `#1A1240` | Violet `#562FF7` | The Home recording panel at rest |

The on-air colour is the lamp: if it is lit, the state is about recording. While recording (not during a mic test) the sidebar and the stage flood with it together, and the active nav pill turns dark. Text on pink, lime and marshmallow is always dark ink (`#2B0524`, `#172000`, `#1A1240`), because white fails contrast there. Avoid small pink marks on violet, which vibrate. Errors use `--destructive`, a true red, so they never read as pink.

Status lamps: lime `#C6F24E` means ready, amber `#F0C274` means a model is needed.

System is the default theme. Light and Dark are available in Settings.

## Type

- Display: Bricolage Grotesque variable (OFL, vendored in `src/assets/fonts/bricolage-grotesque`), through the `font-wide` utility, bold to extra-bold. A poster grotesque with ink traps; its optical-size axis follows the type size, so big titles show the quirks and small headings stay clean. Page titles 26px, stage title 28px, section and card titles 15–18px. Display type is for titles and big figures only.
- Body: Instrument Sans variable (OFL, vendored in `src/assets/fonts/instrument-sans`), 14px body, 12–13px meta, tabular numbers for figures. Geist Mono for code and triggers.
- Not Geist, Inter or other default app sans faces for body text: they read as a template.
- Sentence case everywhere, including the dock ("Listening", "On air", "Transcribing").

## Shape and depth

- Radii: 7 / 10 / 14 / 18 / 24px (sm to 2xl). Buttons, chips, badges, nav items and toggles are full pills; panels are 18px; the stage and dialogs 24px.
- The `panel` utility is the one surface: white card, a soft violet-tinted shadow in light mode, a 1px border and no shadow in dark mode. Never both.
- `shadow-float` is for things above the page: the stage, menus, dialogs, toasts.
- Lists inside a panel use row rules, not nested boxes.

## Signature

The on-air studio. At rest the Home stage is an ink panel (violet in dark mode) with broadcast rings in the corner, the hotkey as keycaps, a rolling voice level, live captions and a glowing Record button. While recording, the stage and the sidebar both light up with the on-air colour and the sidebar's status lamp reads "On air".

The floating dock is a compact ink pill with a grip and the app icon at rest. Drag the grip or strip to place it anywhere on screen, even from a preset corner, without the strip jumping; Settings keeps the corner and edge presets. During recording, the pill takes a pink edge and glow, a pink "Rec" label sits beside the live mic meter or tail-first caption, elapsed time, and a glowing stop control beside cancel. The strip keeps its screen anchor while showing the transcription state or result.

Onboarding opens with a violet header band carrying the same rings and a pill step track.

## Settings

A long page made quick to scan. A sticky bar of section pills sits at the top and lights the section in view; clicking one scrolls there. The sections run in one column at every window size.

- The section bar is a white tray; the current section is a violet pill that slides to the next one with a slight spring. The Models view switch uses the same violet slide.
- Buttons lift a pixel on hover and press in when clicked. Outline buttons turn violet on hover; the ink primary takes a violet glow. Selected filter chips are solid ink.
- Each setting is a row: a semibold name, a one-line explanation, the control on the right. Settings a row reveals sit in a tray of the floor's colour inside that row.
- Two to four short choices are a segmented control (a sliding raised thumb), not a dropdown. Long lists (microphones, languages, GPU modes) stay dropdowns, with a violet leading icon.
- A choice that needs a sentence per option (the polish provider) is a row of cards; the chosen one is outlined in violet with a check.
- The dock position is picked on a small picture of the screen, or by dragging the dock's grip to any point on the desktop.
- The hotkey shows as keycaps. Switches carry a check on their thumb when on.

## Models

The same language as Settings: section titles with a violet icon, one column, panels of rows.

- A hero card at the top names the model you dictate with, in the display face, with the installed count and what it runs on as figures beside it.
- The view switch carries each side's count; the filter box sits on the same line, the maker chips below.
- A model row reads like a table row: the maker's logo, the name and its details, the size in a right-aligned column, then the actions. When the list is narrow, the size folds into the details. Details are separated by middle dots that never start a line.
- The model in use has a violet wash and a solid violet "In use" pill. Delete is a quiet trash icon that turns red on hover; Cancel is an outline button, not a red block.
- Group headings ("On this computer", "Available to download") carry a count, and the download-all action sits in its group's heading.
- A download shows in a tray of the floor's colour inside its row, with the percentage in violet display type.

## Delight

Every dictation lands with a small, certain moment, and nothing else celebrates.

- When a dictation lands, the stage title reads "Inserted · 12 words" with a check, the caption shows what arrived, and the waveform settles to rest. After 4.5 seconds it returns to "Ready to dictate". Failures never land.
- Last result says how much faster than typing it was, at the same 40 words a minute History uses, only when that is at least 3 seconds.
- Word milestones appear once on Home, in violet soft, never in the on-air colour.
- Empty states show the real hotkey, not "the hotkey".

## Rules

No emoji or text glyphs as icons (lucide outline only). No uppercase tracked labels, gradient fills or gradient text, hard offset shadows, one-sided border bars or icon tiles. Tables use a muted header, row rules and right-aligned figures. Motion is feedback only (the wall flooding, lamps pinging, the level meter) and respects reduced motion. The default window is 800×600, so every screen must work there.
