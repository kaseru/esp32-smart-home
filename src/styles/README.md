# Fonts and icons of the 7" screen styles

The `.dat` files are outlines made by `tools/genstyle.py` (quantised, packed with raw deflate). The panel draws
them at the sizes a style needs when that style is loaded (`src/outline.rs`, `src/theme.rs`). They hold a subset:
Vietnamese and Latin letters, digits and signs; some weights only have what a clock or a temperature needs.

| Files | Made from | Licence |
|---|---|---|
| `jakarta500/600/700.dat` | Plus Jakarta Sans (styles A2, B1) | SIL Open Font License 1.1, see `OFL.txt` |
| `bevietnam300/400/500/600.dat` | Be Vietnam Pro (styles A4, B2, C2) | SIL Open Font License 1.1, see `OFL.txt` |
| `manrope200/400/500/600/700.dat` | Manrope (styles A1, B3, E2) | SIL Open Font License 1.1, see `OFL.txt` |
| `plex300/400.dat` | IBM Plex Sans (styles A3) | SIL Open Font License 1.1, see `OFL.txt` |
| `lexend300/400/500/600.dat` | Lexend (styles A5, B5, C3) | SIL Open Font License 1.1, see `OFL.txt` |
| `nunito600/700/800.dat` | Nunito (styles B4) | SIL Open Font License 1.1, see `OFL.txt` |
| `grotesk300/400/500.dat` | Space Grotesk (styles D2) | SIL Open Font License 1.1, see `OFL.txt` |
| `inter200/300/500/600.dat` | Inter (styles D1, E3) | SIL Open Font License 1.1, see `OFL.txt` |
| `solar.dat`, `solarduo.dat` | [Solar](https://www.figma.com/community/file/1166831539721848736) by 480 Design, a few icons, some changed or added by hand (styles A2, B4, C2) | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `lucide.dat`, `thin.dat` | [Lucide](https://github.com/lucide-icons/lucide), other line widths, some changed or added by hand (styles A1, A3, B2, B5, C3, D1, D2) | ISC, © Lucide Contributors |
| `phosphor.dat` | [Phosphor](https://github.com/phosphor-icons/core), two tones, some changed or added by hand (styles A4, B1) | MIT, © Phosphor Icons |
| `material.dat` | [Material Symbols](https://github.com/google/material-design-icons), some changed or added by hand (styles A5, B3, E2, E3) | Apache License 2.0, © Google |

Every style names its own on the web page, next to its colour choices.
