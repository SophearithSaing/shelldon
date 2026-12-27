# Shelldon — design handoff

This is a static design, not a working application. Status: draft.

- images/: 18 registered app screen references at 3× native resolution, preserving each screen's authored appearance.
- design-system/colors-<mode>.png and components-<mode>.png: palettes and baseline component specimens for every registered mode (light, dark), regardless of the viewer's selected mode. Baseline specimens are not app-specific component documentation.
- design-system/brand-<mode>.png: brand identity specimen, separate from app screens. Original artwork and usage guide are in source/design-system/; structured metadata is in specification.json → brandIdentity.
- design-system/colors.png: default-mode (light) palette for compatibility.
- design-system/specification.json: resolved tokens and colors for every mode, type roles, foundations, requirements and available brand identity metadata. Default-mode fields remain at the top level.
- design-system/tokens.css: resolved CSS variables with project-scoped data-theme selectors; default mode also applies at :root.
- source/: the original complete project, including authored theme CSS, registered artwork, guidance, HTML/CSS and behavior notes.
- screens.json: mode assets, screen order, group, viewport, dimensions, and source references.

Screen selection limits app screen images only; all registered design-system modes, brand specimens and complete source are preserved. Modes change project specimens, not Workbench chrome.

Use screenshots together with source and notes. Do not assume that a drawn control describes its full behavior. Starter values are not approved decisions. Default typefaces are DM Sans Variable and Lora Variable, available through @fontsource-variable.
