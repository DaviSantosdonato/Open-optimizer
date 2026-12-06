# Padrão de qualidade do Open World

O nível é o máximo, sem exceção. Cada push no `main` vira atualização no PC de todo mundo em poucas horas, então nada sai sem passar por tudo abaixo. Se uma etapa não passar, não publica: conserta primeiro.

Vale para o Open Optimizer e para todo projeto novo do Open World.

## 1. Portão automático (o GitHub trava sozinho)

O workflow [`release.yml`](.github/workflows/release.yml) roda estas etapas antes de publicar. Se qualquer uma falhar, **a versão não é publicada** e quem já tem o app continua na versão anterior, que funciona.

| Etapa | O que garante |
| --- | --- |
| Compila com `--locked` | o código compila do zero, com as mesmas dependências testadas |
| `cargo test` | os testes passam, incluindo `brand_tokens_match_app` (a identidade visual não pode divergir) |
| `--self-test` | o app abre, lê o estado de cada ajuste e fecha sem travar |
| Scripts de PowerShell | todo script que o app pode rodar não tem erro de sintaxe (`tools/check_scripts.ps1`) |
| Conferência do pacote | o `.exe` publicado e o `build.json` têm o mesmo SHA-256 |

O workflow [`quality.yml`](.github/workflows/quality.yml) roda o mesmo portão em pull requests, para ninguém de fora mandar algo quebrado.

## 2. Antes de cada push (você confere)

**Funciona de verdade, não só no código**

- [ ] Testei a função contra o mundo real: o servidor de verdade, o Windows de verdade, o arquivo de verdade. Exemplo: cada servidor do teste de velocidade foi medido; a atualização foi testada com uma cópia "antiga" se trocando sozinha.
- [ ] Testei os casos ruins: sem internet, servidor recusando, arquivo em uso, sem administrador, janela estreita. O app explica o que aconteceu em vez de travar ou mostrar número errado.
- [ ] Ajustes do sistema: `--test-roundtrip <ids>` mostra que desfazer volta o registro **exatamente** ao que era, e `--test-reads` roda sem erro.
- [ ] Nada finge funcionar: se o ajuste já estava aplicado, diz "já estava assim"; se não se aplica a este PC, diz "não se aplica".

**Bonito em qualquer tamanho**

- [ ] Olhei cada tela mexida com `--screenshot`, em janela larga (1360px) **e** estreita (900px): nada sobreposto, cortado, espremido ou desalinhado.
- [ ] Segue a [identidade visual](brand/BRAND.md): cores, cantos, sombras, letras e movimento de lá, nada inventado.
- [ ] Ficou igual ou mais bonito que a versão anterior, nunca pior.

**Privacidade e respeito ao PC de quem usa**

- [ ] Prints públicos (README, site) sem dados reais: IP, rede, provedor, cidade, nome de usuário, nada pessoal. Use `OO_DEMO_NET=1` e escolhas que não revelam a localização.
- [ ] O app não manda nenhum dado pessoal para fora. O que vai para a internet é só o necessário (ex.: bytes aleatórios do teste de velocidade).
- [ ] Os testes não deixaram rastro no PC: processos de teste fechados, arquivos temporários apagados, nenhuma entrada de registro, tarefa ou atalho criada por teste.
- [ ] Nada mexe no sistema da pessoa sem ela pedir ou confirmar.

**Publicação**

- [ ] O README está atualizado com o que mudou (texto e prints).
- [ ] O título do commit explica a mudança em português claro: ele aparece para todo mundo na faixa "Novidade: …" do app.
- [ ] Se a mudança merece número novo, subi a `version` no `Cargo.toml`.
- [ ] Depois que o GitHub publicou: baixei o `.exe` da página de download e conferi que o SHA-256 bate com o `build.json`.

## 3. Projeto novo no Open World

Todo projeto novo nasce com:

- a identidade visual (`brand/`) e um teste que trava se ela divergir;
- este `QUALITY.md` e os dois workflows (`release.yml` com o portão, `quality.yml`);
- atualização automática (como `src/update.rs`) e `build.json` publicado a cada push;
- README em português com o que faz, prints e como baixar;
- licença aberta (MIT ou Apache-2.0) e a tela de licenças com o crédito de tudo que veio de outros projetos.
