# Identidade visual do Open World

Tudo que sai do Open World (apps, site, imagens, documentação) usa esta identidade, tirada do Open Optimizer. Quem abre qualquer projeto tem que reconhecer a família na hora.

**Arquivos:**

- [`tokens.json`](tokens.json): todos os valores (cores, degradê, cantos, sombras, fontes, animações). Para apps.
- [`tokens.css`](tokens.css): os mesmos valores como variáveis CSS, mais as peças básicas (cartão, botão, selo, rótulo). Para sites.
- [`logo.png`](logo.png): a marca (o anel em degradê).

**Regra de ouro:** não invente cor, canto ou sombra fora daqui. Precisou de algo novo? Entra primeiro no app (`src/ui.rs`), depois roda `python tools/brand_tokens.py`. O teste `brand_tokens_match_app` (`cargo test`) trava a publicação se o app e estes arquivos ficarem diferentes.

## A alma

- **Escuro por padrão, claro opcional.** Fundo quase preto azulado, nunca preto puro.
- **O degradê da logo** (`#38c8ff` → `#1d4ed8`, na diagonal, de cima à esquerda para baixo à direita) é o que dá a assinatura. Use em anéis, barras, selos e destaques, não espalhado por tudo.
- **Pontas arredondadas:** linhas, anéis e barras terminam redondos. Nada de canto vivo.
- **Sombras suaves** no lugar de bordas pretas. A profundidade vem da sombra e da luz, não do contraste duro.
- **Movimento com propósito:** tudo responde ao mouse (sobe 2px, brilha, afunda 3% no clique), e nada pisca ou pula.
- **Sempre mais bonito:** cada versão nova tem que ficar igual ou melhor que a anterior, nunca pior.

## Cores

| Uso | Nome | Escuro | Claro |
| --- | --- | --- | --- |
| Fundo da janela | `bg` | `#101214` | `#f5f7fa` |
| Fundo secundário, blocos internos | `bg2` | `#16181d` | `#eceff3` |
| Menu lateral | `sidebar` | `#191b1f` | `#ffffff` |
| Cartões | `surface` | `#22252a` | `#ffffff` |
| Cartão com o mouse em cima | `surface_hover` | `#282c33` | `#f8f9fc` |
| Item selecionado | `surface_active` | `#31363f` | `#eef3fc` |
| Cartão de destaque | `hero` | `#31363f` | `#ffffff` |
| Campos de texto | `input` | `#1b1e23` | `#ffffff` |
| Bordas | `border` | `#2d3239` | `#e3e7ed` |
| Borda em destaque | `border_strong` | `#454a54` | `#c7cfdb` |
| Texto principal | `text` | `#f2f4f7` | `#161a22` |
| Texto secundário | `text2` | `#b3b8c2` | `#596273` |
| Texto discreto, rótulos | `text3` | `#868c98` | `#7b8493` |
| Desativado | `disabled` | `#5d646f` | `#a3abb8` |
| Azul da marca | `primary` | `#4287f5` | `#4287f5` |
| Azul com o mouse em cima | `primary_hover` | `#5999f7` | `#5999f7` |
| Fundo azul suave (selos, faixas) | `primary_subtle` | `#1d3658` | `#e6efff` |
| Texto azul | `primary_ink` | `#6ea2f7` | `#0c61e9` |
| Sucesso | `success` | `#36c976` | `#36c976` |
| Fundo de sucesso | `success_subtle` | `#173b2a` | `#e7f9ed` |
| Texto de sucesso | `success_ink` | `#36c976` | `#207947` |
| Atenção | `warning` | `#f2b74a` | `#f2b74a` |
| Fundo de atenção | `warning_subtle` | `#44341d` | `#fff4db` |
| Texto de atenção | `warning_ink` | `#f2b74a` | `#8f600a` |
| Perigo | `danger` | `#f05c66` | `#f05c66` |
| Fundo de perigo | `danger_subtle` | `#46252b` | `#fde8ea` |
| Texto de perigo | `danger_ink` | `#f37c84` | `#c9131f` |
| Impacto alto | `high` | `#f78c45` | `#f67d2c` |
| Destaque especial | `booster` | `#ff75fa` | `#ff75fa` |
| Gráfico (ciano) | `chart3` | `#2bbdee` | `#1595d1` |
| Gráfico (roxo, upload) | `chart5` | `#946eed` | `#7d4ed0` |

Botão principal: `#1864dc` com texto branco e brilho azul embaixo.

**Regras:** texto sempre em `text`, `text2` ou `text3`, nunca cinza solto. Status sempre em par: fundo `*_subtle` com texto `*_ink`. O vermelho (`danger`) é só para o que é perigoso ou deu errado de verdade.

## Formas

| Peça | Canto |
| --- | --- |
| Cartões e janelas | 16px |
| Listas suspensas | 14px |
| Blocos dentro de cartões, faixas | 12px |
| Campos e controles | 10px |
| Botões | 8px |
| Selos pequenos | 6px |
| Chips e pílulas | totalmente redondo |

Cartão: fundo `surface`, borda de 1px `border`, 20px de respiro por dentro, sombra `0 8px 18px rgba(0, 0, 0, 0.27)` no escuro.

## Letras

Segoe UI (o sistema do Windows; no site, a pilha `'Segoe UI', 'Segoe UI Variable', system-ui, -apple-system, 'Inter', sans-serif`). Negrito sempre o semibold (600), nunca o bold pesado.

| Uso | Tamanho |
| --- | --- |
| Título da página | 24px negrito |
| Título de cartão | 15px negrito |
| Texto normal | 14px |
| Texto secundário | 13px, cor `text2` |
| Notas | 12px, cor `text3` |
| Rótulo de seção | 11px negrito, MAIÚSCULAS, letras espaçadas, cor `text3` |
| Números grandes (medidores) | 44px |

## Movimento

| Momento | Duração |
| --- | --- |
| Passar o mouse | 150ms (200ms nos botões) |
| Clique | 80ms (afunda para 97%) |
| Abrir listas e painéis | 220ms, desliza 8px enquanto aparece |
| Números mudando | 450ms, deslizando, nunca pulando |
| Página entrando | 700ms, sobe 20px e aparece (curva `cubic-bezier(0.16, 1, 0.3, 1)`) |
| Indicadores que acompanham (abas) | mola: rigidez 480, amortecimento 40 |

No site, respeite quem pede menos movimento (`prefers-reduced-motion`); o `tokens.css` já faz isso.

## Como escrever

- **Português do Brasil, claro e direto**, como uma empresa séria que fala com gente normal.
- **Frases curtas e confiantes.** "Mede o ping, o download e o upload em 20 segundos." e não "Esta funcionalidade permite realizar a medição…".
- **Diga o que acontece de verdade**, inclusive o que não deu: "O upload ficou de fora desta vez: o servidor recusou o envio."
- **Sem jargão sem explicação.** Se precisar de um termo técnico, explique na mesma frase.
- **Nunca prometa o que não entrega.** Se o ajuste não muda nada neste PC, diga "Não se aplica a este PC".
- **Marca:** "Open World — your universe, open source". Produtos no padrão **Open ___** (Open Optimizer, Open Forge…).
