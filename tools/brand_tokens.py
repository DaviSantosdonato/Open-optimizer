"""Gera brand/tokens.json e brand/tokens.css do Open Build a partir da paleta do app (src/ui.rs, Pal::new).

A identidade visual do Open World mora no repositório Open-Build
(https://github.com/DaviSantosdonato/Open-Build); o app é a fonte da verdade das cores.
Mudou uma cor no app: rode `python tools/brand_tokens.py [pasta do Open-Build]` (padrão: ../Open-Build,
ao lado deste repositório) e faça commit dos dois arquivos lá. O teste `brand_tokens_match_app`
(cargo test) falha se o app e o Open Build ficarem diferentes.
"""
import json
import math
import re
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = (ROOT / "src" / "ui.rs").read_text(encoding="utf-8")
BUILD = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT.parent / "Open-Build"
if not (BUILD / "brand").is_dir():
    sys.exit(f"Não achei o Open-Build em {BUILD}: clone https://github.com/DaviSantosdonato/Open-Build ao lado deste repositório ou passe a pasta.")


def f32(v):
    """Arredonda para a precisão de f32, como o Rust calcula."""
    return struct.unpack("f", struct.pack("f", v))[0]


def hsl(h, s, l):
    """O mesmo cálculo de ui::hsl (em f32, arredondando 0,5 para cima como o Rust), para o hex sair idêntico."""
    s, l = f32(s / 100), f32(l / 100)
    c = f32(f32(1 - abs(f32(2 * l) - 1)) * s)
    hp = f32((h % 360) / 60)
    x = f32(c * f32(1 - abs(f32(hp % 2) - 1)))
    r, g, b = [(c, x, 0), (x, c, 0), (0, c, x), (0, x, c), (x, 0, c), (c, 0, x)][min(int(hp), 5)]
    m = f32(l - f32(c / 2))
    f = lambda v: max(0, min(255, int(math.floor(abs(f32(f32(v + m) * 255)) + 0.5))))
    return "#%02x%02x%02x" % (f(r), f(g), f(b))


def palette(dark):
    start = SRC.index("if dark {")
    i = start if dark else SRC.index("} else {", start)
    j = SRC.index("}", SRC.index("chart5", i))
    out = {}
    for k, v in re.findall(r"(\w+): (hsl\([^)]*\)|Color32::WHITE)", SRC[i:j]):
        out[k] = "#ffffff" if v == "Color32::WHITE" else hsl(*[float(x) for x in re.findall(r"[\d.]+", v)])
    return out


def rgb(hexcolor):
    return ", ".join(str(int(hexcolor[i : i + 2], 16)) for i in (1, 3, 5))


dark, light = palette(True), palette(False)
p = rgb(dark["primary"])
tokens = {
    "$comment": "Identidade visual do Open World (Open Build), tirada do Open Optimizer (src/ui.rs) pelo tools/brand_tokens.py de lá. Não edite à mão: mude o app e gere de novo. O teste brand_tokens_match_app do Open Optimizer confere que os dois batem.",
    "brand": {"name": "Open World", "tagline": "your universe, open source", "logo": "brand/logo.png"},
    "color": {"dark": dark, "light": light},
    "gradient": {
        "logo": {"from": "#38c8ff", "to": "#1d4ed8", "angle": "135deg", "use": "anéis, logo, barras e destaques: do canto de cima à esquerda para o de baixo à direita"},
        "action": hsl(217, 80, 48),
    },
    "radius": {"pill": "999px", "small": "6px", "button": "8px", "control": "10px", "inner": "12px", "popover": "14px", "card": "16px", "window": "16px"},
    "shadow": {
        "card_dark": "0 8px 18px rgba(0, 0, 0, 0.27)",
        "card_light": "0 6px 16px rgba(15, 23, 42, 0.09)",
        "popover": "0 14px 36px rgba(0, 0, 0, 0.59)",
        "glow_primary": f"0 6px 14px rgba({p}, 0.35)",
        "glow_primary_hover": f"0 12px 24px rgba({p}, 0.65)",
    },
    "font": {
        "family": "'Segoe UI', 'Segoe UI Variable', system-ui, -apple-system, 'Inter', sans-serif",
        "family_bold": "'Segoe UI Semibold', 'Segoe UI', system-ui, sans-serif",
        "weight_bold": 600,
        "size": {"micro_label": "11px", "small": "12px", "muted": "13px", "body": "14px", "title": "15px", "page_title": "24px", "heading": "26px", "big_number": "44px"},
        "micro_label": {"transform": "uppercase", "letter_spacing": "0.12em", "weight": 600, "color": "text3"},
    },
    "space": {"item": "8px", "card_padding": "20px", "inner_padding": "14px", "page_header_gap": "22px"},
    "motion": {
        "hover": "150ms", "hover_button": "200ms", "press": "80ms", "open": "220ms", "value_glide": "450ms", "page_enter": "700ms",
        "ease_out_expo": "cubic-bezier(0.16, 1, 0.3, 1)",
        "button_hover_lift": "-2px", "button_press_scale": 0.97, "page_enter_rise": "20px",
        "spring": {"stiffness": 480, "damping": 40, "mass": 1},
    },
}
(BUILD / "brand" / "tokens.json").write_text(json.dumps(tokens, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def css_vars(d):
    return "\n".join(f"  --{k.replace('_', '-')}: {v};" for k, v in d.items())


t = tokens
css = f"""/* Identidade visual do Open World. Gerado de brand/tokens.json pelo tools/brand_tokens.py do Open Optimizer: não edite à mão.
   Uso: <link rel="stylesheet" href="tokens.css"> e <html data-theme="dark"> (padrão) ou "light". */
:root, [data-theme="dark"] {{
{css_vars(dark)}
  --shadow-card: {t["shadow"]["card_dark"]};
  color-scheme: dark;
}}
[data-theme="light"] {{
{css_vars(light)}
  --shadow-card: {t["shadow"]["card_light"]};
  color-scheme: light;
}}
:root {{
  --gradient-logo: linear-gradient(135deg, {t["gradient"]["logo"]["from"]}, {t["gradient"]["logo"]["to"]});
  --action: {t["gradient"]["action"]};
{chr(10).join(f"  --radius-{k}: {v};" for k, v in t["radius"].items())}
  --shadow-popover: {t["shadow"]["popover"]};
  --glow-primary: {t["shadow"]["glow_primary"]};
  --glow-primary-hover: {t["shadow"]["glow_primary_hover"]};
  --font: {t["font"]["family"]};
  --font-bold: {t["font"]["family_bold"]};
{chr(10).join(f"  --text-{k.replace('_', '-')}: {v};" for k, v in t["font"]["size"].items())}
  --ease-out-expo: {t["motion"]["ease_out_expo"]};
  --dur-hover: {t["motion"]["hover"]};
  --dur-open: {t["motion"]["open"]};
  --dur-page: {t["motion"]["page_enter"]};
}}

/* As peças básicas, iguais às do app */
body {{ background: var(--bg); color: var(--text); font: var(--text-body)/1.5 var(--font); }}
.card {{ background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius-card); padding: 20px; box-shadow: var(--shadow-card); }}
.micro-label {{ font: 600 var(--text-micro-label) var(--font-bold); text-transform: uppercase; letter-spacing: .12em; color: var(--text3); }}
.btn-primary {{ background: var(--action); color: #fff; border: 0; border-radius: var(--radius-button); padding: 0 16px; height: 36px; font: 600 13.5px var(--font-bold);
  box-shadow: var(--glow-primary); transition: transform var(--dur-hover) var(--ease-out-expo), box-shadow var(--dur-hover), filter var(--dur-hover); cursor: pointer; }}
.btn-primary:hover {{ transform: translateY(-2px); box-shadow: var(--glow-primary-hover); filter: brightness(1.1); }}
.btn-primary:active {{ transform: scale(.97); }}
.pill {{ display: inline-block; padding: 3px 7px; border-radius: var(--radius-small); font: 600 11px var(--font-bold); }}
.gradient-text {{ background: var(--gradient-logo); -webkit-background-clip: text; background-clip: text; color: transparent; }}
@keyframes page-enter {{ from {{ opacity: 0; transform: translateY(20px); }} to {{ opacity: 1; transform: none; }} }}
.page-enter {{ animation: page-enter var(--dur-page) var(--ease-out-expo) both; }}
@media (prefers-reduced-motion: reduce) {{ * {{ animation: none !important; transition: none !important; }} }}
"""
(BUILD / "brand" / "tokens.css").write_text(css, encoding="utf-8")
print(f"ok: {len(dark)} cores no escuro, {len(light)} no claro")
