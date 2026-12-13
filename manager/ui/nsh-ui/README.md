# The shared NSH page layer, vendored

These files came from `makekosmos/imago`, `crates/imago-nsh/ui`, at commit
`7a3ac531` (`feat/native-sidebar`, 15 November 2026) — the branch that supplied
`@makekosmos/imago-nsh`. Mundus no longer depends on that fork (MNDS-8): NSH
0.9.0, gpui-kit 0.13.0 and gpui-component 0.13.0 come from crates.io, and this
folder is the page layer they host.

What is here, and why each file exists:

- `types.ts` — `ApplicationTheme`, `NavGroup`, `IconName` and the metrics the
  pages space themselves with (`settingsMetrics`, `spacing`, `typography`).
- `palettes.ts` — the Manager's palette family (`cobaltFoundry`) plus the
  shared themes. The Engine stores theme ids by name in
  `runtime/src/appearance.rs` (`THEME_IDS`), so the ids here and there must
  stay in step.
- `icons.ts` — the SVG icon set, inlined as data URIs. Generated: the glyphs come
  from the Kubai icons set (`manager/ui/fetch-icons.ps1` downloads them,
  `manager/ui/prepare-assets.ps1` writes this file), the same set and variant
  Atlas draws, so both apps read alike. Do not edit it by hand; add a name to
  `manager/ui/icons.json` instead.
- `components.tsx` — titlebar, sidebar, icon, menu, dialog, text field.
- `settings.tsx` — the settings vocabulary the pages are built from: `Card`,
  `CardRow`, `FieldRow`, `PillButton`, `SectionLabel`, `StatusDot`,
  `SkeletonCard`, `Switch`, `TextInput`, `SearchField`.
- `AppearanceSettings.tsx` — the appearance control, exported for reuse.
- `index.tsx` — the single entry point every page imports from.

The app shell that lived next to them upstream (`App.tsx`) is not here: Mundus
has its own `manager/ui/App.tsx`.

Changes made while vendoring: none beyond the import path. Pages import
`./nsh-ui` (or `../nsh-ui` from `pages/`) instead of `@makekosmos/imago-nsh`.
