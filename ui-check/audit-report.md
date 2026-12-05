# UI check (ui-check method, QUICK tier) — Open Optimizer vs. original

Baseline mode: EXPLICIT — the original's own design system, read from its embedded UI
(`index.css` tokens, `Card`, `PillButton`, `PageTabs`, `Switch`, `TweakRow`, `TweaksPage`, sidebar `ll`).
Rendered evidence: screenshots of the rebuild in `app/shots/` (dash3, fps3, il, pers).
The original could not be run (needs installation + online login), so it was compared from its code.

| # | Area | Original | Before | Now |
|---|------|----------|--------|-----|
| 1 | Sidebar | floating rounded panel; order Dashboard / Otimização (FPS Boost, Input Lag, Game Boost, Apps, Memória, Rede, BIOS) / Sistema (Limpeza, Debloat, Atualizações, Processos, Personalização) / Configurações | flat panel, other order | matched |
| 2 | Active menu item | gradient-primary pill + glow, slides on spring (400/34) | tinted row + bar | matched |
| 3 | Page entrance | page-stage-rise: fade + 20px rise, 0.7s | none | matched |
| 4 | Page header | 24px semibold, 13px subtitle, divider | 28px, no divider | matched |
| 5 | Buttons | lift 2px on hover, brightness, glow, press 97%, 200ms | static | matched |
| 6 | Page tabs | text tabs, 2px underline sliding on spring (480/40) | segmented box | matched |
| 7 | Filters | rounded-full chips | segmented box | matched |
| 8 | Switch | 36×20, 16px thumb, 150ms | 40×22 | matched |
| 9 | FPS Boost layout | hero + section list (272px, progress bars) + detail card | collapsible cards | matched |
| 10 | Tweak row | icon tile, Aplicar / ✔ Aplicado → ↺ Reverter on hover / Requer reinicialização, green pulse ring .6s, rows rise in 25ms apart, risk note in tooltip | switch + inline warning | matched |

Not reproduced: the original's splash/mascot animation and logo (brand artwork), per-tweak lucide icons
(section glyphs used instead), and the Inter font (Segoe UI used). Visual match is from code, not a side-by-side
screenshot of the running original.
