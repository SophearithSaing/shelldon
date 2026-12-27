# Google Material Symbols

The desktop library adds `inbox`, `view_list`, `folder_code`, `search`, `keyboard_arrow_up`, `keyboard_arrow_down`, and `keyboard_return`. Branch, diff, panel and feature cues use `account_tree`, `code`, `difference`, `forum`, `library_books`, and `quiz`. All use the same official source and license below.

Theme switch uses the official `light_mode` (sun) and `dark_mode` (moon) symbols under the same Apache-2.0 license. Their SVG paths inherit each theme's current text color; no additional icon font is loaded.

Source/analysis refresh uses the official `refresh` symbol from the same upstream source and Apache-2.0 license.

Reviewer avatar uses official `person` artwork (`person.svg` and the matching entry in `symbols.js`), replacing the old demo initials. Agent avatars continue to use `smart_toy`; PR author initials identify the fictional author, not the reviewer.

Official **Material Symbols Outlined**, default 24px optical size, distributed under Apache-2.0 (see `LICENSE`). Retrieved from Google's `material-design-icons` repository on 2026-11-08.

Source pattern: `https://raw.githubusercontent.com/google/material-design-icons/master/symbols/web/<name>/materialsymbolsoutlined/<name>_24px.svg`.

The original SVG files are retained alongside `symbols.js`, a generated string table of the same artwork used by the shared static/prototype renderer. The renderer adds `currentColor`, a sizing class, and `aria-hidden`/`focusable` attributes; path geometry is unchanged. No font service, CDN, runtime fetching, or custom-drawn icons.

Mappings: PR → `merge`; library → `list_alt`; close → `close`; next/continue → `arrow_forward`; submit → `arrow_upward`; source/Open in panel → `north_east`; disclosures/panel toggles/conversation markers → `expand_more`; folders → `folder` / `folder_open`; files → `description`; understood file-tree mark → `check`; file-understanding toggle → `circle` / `check_circle`; agent → `smart_toy`; commit → `commit`; successful checks → `check_circle`; harness status → `circle`. Labels remain readable; icon-only close controls have accessible names. Source diff plus/minus signs and file-status M are data notation, not UI icon substitutes.
