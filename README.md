# Open Optimizer

Otimizador de Windows gratuito e de código aberto, **com todas as opções liberadas**: sem conta, sem login e sem licença.
Feito em Rust com [egui](https://github.com/emilk/egui).

![Dashboard](docs/screenshots/dashboard.png)

## O que ele faz

- **Dashboard:** nota de desempenho de 0 a 100, uso ao vivo de CPU, memória, disco e ping, perfil da pontuação e "como chegar a 100".
- **Otimização Rápida:** aplica de uma vez tudo que é seguro, limpa os temporários e libera memória.
- **FPS Boost:** 159 ajustes em seções (privacidade, jogos, CPU, GPU, rede, armazenamento, serviços, mouse e teclado…), com busca e filtros.
- **Input Lag:** a cadeia periférico → sistema → vídeo → rede, com os ajustes de cada etapa.
- **Game Boost:** encontra jogos da Steam e da Epic e aplica GPU dedicada, prioridade alta e sem otimizações de tela cheia por jogo.
- **Apps:** programas instalados, cache de cada app e o que inicia com o Windows.
- **Memória e Processos:** liberar memória sem fechar nada, maiores consumidores e encerrar processos.
- **Rede:** benchmark de 21 servidores DNS, troca reversível para o mais rápido e limpeza do cache de rede.
- **BIOS / Hardware:** XMP/EXPO, dual channel, link PCIe, ReBAR, HPET, Secure Boot, TPM e BIOS, com onde ajustar cada um.
- **Limpeza:** 24 categorias medidas antes de apagar, componentes do Windows, pastas vazias, espaço em disco e dispositivos fantasma.
- **Debloat:** anúncios, telemetria e serviços parados, e remoção de apps que vêm de fábrica.
- **Atualizações:** driver da placa de vídeo, programas desatualizados (winget) e drivers do Windows Update.
- **Personalização:** visual do Windows com prévia ao vivo, e preferências.

**Tudo é reversível:** antes de cada mudança o valor anterior é salvo no Histórico (`%APPDATA%\OpenOptimizer\history.json`) e pode ser desfeito, um por um ou tudo de uma vez. Um ponto de restauração do Windows é criado antes da primeira otimização.

## Prints

### Abertura

<p align="center"><img src="assets/icon.png" alt="Logo do Open Optimizer" width="160"></p>

Ao abrir, a logo aparece solta no meio da tela: um ponto azul surge, desenha o anel e brilha enquanto o app carrega. Quando o app fica pronto, a logo se dissolve e a janela aparece.

### Telas

| FPS Boost | Input Lag |
|---|---|
| ![FPS Boost](docs/screenshots/tweaks.png) | ![Input Lag](docs/screenshots/inputlag.png) |

| Debloat | Personalização |
|---|---|
| ![Debloat](docs/screenshots/debloat.png) | ![Personalização](docs/screenshots/personalize.png) |

| Limpeza | Rede |
|---|---|
| ![Limpeza](docs/screenshots/cleanup.png) | ![Rede](docs/screenshots/network.png) |

| Configurações | Menu lateral aberto |
|---|---|
| ![Configurações](docs/screenshots/settings.png) | ![Menu aberto](docs/screenshots/menu-aberto.png) |

O menu lateral fica recolhido só com os ícones e se abre por cima da página quando o mouse passa por ele.

## Como usar

Requisitos: Windows 10 ou 11 (64 bits).

1. Baixe o **[OpenOptimizer.exe](https://github.com/DaviSantosdonato/Open-optimizer/releases/latest/download/OpenOptimizer.exe)** (página da versão: [Releases](https://github.com/DaviSantosdonato/Open-optimizer/releases/latest)).
2. Dê dois cliques no arquivo. Não precisa instalar nada.

Se o Windows SmartScreen avisar que o app é desconhecido, clique em **Mais informações → Executar assim mesmo** (o executável não é assinado digitalmente).

**Inicia com o Windows:** na primeira vez que você abre, o Open Optimizer se registra para iniciar junto com o Windows, direto na bandeja do sistema (ícones perto do relógio) e sem a animação de abertura. Para desligar: **Configurações › Geral › Iniciar com o Windows**. Com o modo administrador ele usa uma tarefa agendada, então o Windows não pede permissão toda vez que o PC liga.

**Bandeja do sistema:** enquanto está aberto, o Open Optimizer fica com um ícone na bandeja. Clique nele para abrir a janela; com o botão direito, **Sair** fecha de vez. O X da janela só esconde ela na bandeja. No Windows 11 o ícone novo aparece primeiro dentro da setinha **^**; arraste para a barra se quiser ele sempre visível.

O app abre sempre como administrador, e o Windows pede permissão (UAC). Se você recusar, ele abre em **modo limitado**: os ajustes do usuário funcionam, mas os do sistema (HKLM, serviços, drivers) não.

### Opções de linha de comando

- `--autostart`: abre minimizado e sem a animação de abertura (é como o Windows abre o app ao ligar o PC).
- `--screenshot arquivo.png`: abre, desenha a tela, salva uma imagem e fecha.
- `--self-test`: lista o estado de cada ajuste sem mudar nada.
- `--test-reads`: roda todas as leituras das telas (hardware, rede, apps, drivers…) sem mudar nada.
- `--dump-scripts`: imprime todos os scripts de PowerShell dos ajustes. Para conferir comandos e parâmetros sem executar nada:
  ```powershell
  .\OpenOptimizer.exe --dump-scripts > scripts.txt
  .\tools\check_scripts.ps1 scripts.txt
  ```
- `--test-roundtrip <ids…>`: aplica e desfaz os ajustes dados e confere se o registro voltou exatamente ao que era.

## Aviso

Use por sua conta e risco. Os ajustes marcados como **risco médio** ou **alto** têm um trade-off, que o app explica antes de você aplicar. Crie um ponto de restauração antes de mudanças grandes.

Projeto independente, sem ligação com outros otimizadores comerciais.
