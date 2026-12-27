# Shelldon assets

All files here are registered in `project.json` and included under `source/assets/` in handoff ZIPs. Screen PNGs embed the artwork as rendered; standalone screen exports do not bundle separate files.

## Images

| File                         | Used by                                            |
| ---------------------------- | -------------------------------------------------- |
| `mascot-quiz.svg`            | Thinking turtle for Quiz Generate/loading          |
| `mascot-semantic-review.svg` | Laptop turtle for Semantic review Generate/loading |

The header mark and favicon are listed in the [brand guide](../design-system/brand/README.md) and exported under `source/design-system/brand/`.

The two mascots are editable, transparent SVGs based on the terminal-shell turtle. The same files work on light and dark surfaces. The earlier raster mascots are preserved in `shelldon-archived`.

## Icons and fonts

- `material/*.svg` are the canonical source artwork for the matching, used entries in `material/symbols.js`. Keep both: the renderer consumes the string table, while editable SVG sources accompany the handoff. `material/README.md` records provenance; `material/LICENSE` is required attribution.
- `fonts/DMSans-Variable.ttf`: desktop and preview interface font from [Google Fonts](https://github.com/google/fonts/tree/main/ofl/dmsans). `fonts/DMSans-Latin-Variable.woff2` is a browser fallback. License in `fonts/DM-Sans-LICENSE.txt`.
- `fonts/JetBrainsMono-Variable.ttf`: source-code font; license in `fonts/JetBrains-Mono-LICENSE.txt`.

The project tests check asset registration, image/font references and correspondence between used icon entries and their SVG sources. Managed preview/export checks verify every registered source byte-for-byte inside the ZIP. Every remaining project file is registered as a screen, stylesheet, specification, asset, documentation, prototype module, test or snapshot-build source.
