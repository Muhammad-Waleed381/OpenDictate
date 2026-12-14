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

Light is the default theme, whatever the desktop prefers; Dark and System are choices in Settings.

## Type

- Display: Mona Sans variable (GitHub, OFL, vendored in `src/assets/fonts/mona-sans`), used through the `font-wide` utility at 118% width and extra-bold. Page titles 26px, stage title 28px, section and card titles 15–16px. Display type is for titles and big figures only.
- Body: Geist (vendored in `src/assets/fonts/geist`), 14px body, 12–13px meta, tabular numbers for figures. Geist Mono for code and triggers.
- Sentence case everywhere, including the dock ("Listening", "On air", "Transcribing").

## Shape and depth

- Radii: 7 / 10 / 14 / 18 / 24px (sm to 2xl). Buttons, chips, badges, nav items and toggles are full pills; panels are 18px; the stage and dialogs 24px.
- The `panel` utility is the one surface: white card, a soft violet-tinted shadow in light mode, a 1px border and no shadow in dark mode. Never both.
- `shadow-float` is for things above the page: the stage, menus, dialogs, toasts.
- Lists inside a panel use row rules, not nested boxes.

## Signature

The on-air studio. At rest the Home stage is an ink panel (violet in dark mode) with broadcast rings in the corner, the hotkey as keycaps, a rolling voice level, live captions and a glowing Record button. While recording, the stage and the sidebar both light up with the on-air colour and the sidebar's status lamp reads "On air".

The floating dock is the same sign in miniature: a violet mic at rest, a violet caption pill while listening, a lit pink "On air" pill while recording, and an ink pill while transcribing.

Onboarding opens with a violet header band carrying the same rings and a pill step track.

## Delight

Every dictation lands with a small, certain moment, and nothing else celebrates.

- When a dictation lands, the stage title reads "Inserted · 12 words" with a check, the caption shows what arrived, and the waveform settles to rest. After 4.5 seconds it returns to "Ready to dictate". Failures never land.
- Last result says how much faster than typing it was, at the same 40 words a minute History uses, only when that is at least 3 seconds.
- Word milestones appear once on Home, in violet soft, never in the on-air colour.
- Empty states show the real hotkey, not "the hotkey".

## Rules

No emoji or text glyphs as icons (lucide outline only). No uppercase tracked labels, gradient fills or gradient text, hard offset shadows, one-sided border bars or icon tiles. Tables use a muted header, row rules and right-aligned figures. Motion is feedback only (the wall flooding, lamps pinging, the level meter) and respects reduced motion. The default window is 800×600, so every screen must work there.
