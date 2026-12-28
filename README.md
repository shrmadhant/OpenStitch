# OpenStitch

Editor de bordados leve para Linux, escrito em Rust com [egui](https://github.com/emilk/egui).
Importa imagens e vetores, transforma em pontos de bordado, permite editar
objeto por objeto e exporta arquivos **PES** para máquinas de bordar.

## O que ele faz

- **Importa** imagens (PNG, JPG, BMP, GIF, TIFF e WEBP), vetores (SVG, WMF e EMF) e bordados PES, PEC, DST, EXP, JEF, HUS, VIP, SHV, PCS, SEW, XXX e PHC (lê PES das versões 1 a 11; PHC é somente leitura). Também cola imagens direto da área de transferência (Ctrl+V) e lê do scanner pelo sistema.
- **Imagem para pontos**: transforma uma foto ou desenho em regiões de cor, já com pontos.
- **SVG objeto por objeto**: cada parte do desenho vira um objeto separado, com os furos preservados.
- **Texto**: cada letra é um objeto próprio, com cetim automático.
- **Tipos de ponto**
  - linhas: corrido, triplo e cetim;
  - regiões: preenchimento (tatami) e cetim.
- **Por objeto**: cor, densidade, comprimento do ponto, costura de base,
  compensação de puxada e direção da costura (travada em um ângulo como 45°, ou automática).
- **Direção automática**: o cetim segue a forma. Um "O" vira um anel, e um "T"
  vira barra e haste, costuradas em sequência com os pontos de ligação
  escondidos embaixo do cetim.
- **Edição de vetor**
  - mover (também pelas setas), girar por ângulo digitado, redimensionar em mm
    ou em %, mantendo a proporção, e espelhar;
  - travar objetos, seleção por laço e escolha de vários pontos de uma vez;
  - editar nós e dividir o contorno num ponto;
  - desenhar retângulo (com cantos arredondados), elipse, arco/leque/corda,
    linha/curva e traço à mão livre com o lápis (suavizado sozinho); Shift faz
    quadrado e círculo; o raio dos cantos e os ângulos do arco podem ser
    mudados depois em "Medidas da forma";
  - biblioteca com 97 formas prontas desenhadas para o projeto (básicas,
    estrelas, corações, setas, molduras, flores, folhas, animais e enfeites):
    painel **Formas** com miniaturas e busca, clique ou arraste para a tela;
    seus próprios SVGs em `~/.local/share/openstitch/formas` aparecem lá
    também;
  - separar e combinar objetos; faca para cortar arrastando uma linha;
  - aba **Organizar**: unir, interseção, remover sobreposição, região → linha,
    linhas paralelas, cópias espelhada, em linha, em grade e em círculo, e
    padrão floral (com prévia tracejada);
  - furo: o preenchimento pula o que está bordado por cima, sem mudar o desenho.
- **Régua, guias e medidas** (aba Exibir)
  - linhas-guia: arraste da régua para criar e de volta para a régua para
    apagar; os objetos e os pontos desenhados encostam nelas, e elas ficam
    salvas no projeto;
  - grade em pontos ou em linhas, com os eixos do centro do bastidor marcados;
  - **Medir**: distância, ângulo, Δx e Δy entre dois pontos (as pontas
    encostam nos pontos dos contornos);
  - medidas em milímetros ou polegadas, em toda a tela;
  - **Calibrar tela**: meça uma barra com uma régua de verdade para o zoom 1:1
    mostrar o tamanho real;
  - **Janela de referência**: o desenho inteiro pequeno, com a área visível;
    clique ou arraste nela para ir a outra parte;
  - **Visual**: ajustes do visual realista (espessura da linha, brilho e
    direção da luz), cortes de linha com ícone de tesoura separados dos
    saltos, e imagem de fundo por baixo ou por cima do bordado.
- **Ordem de costura**
  - arraste os objetos direto na lista para reordenar;
  - vista **Por cor** para arrastar cores inteiras de uma vez (a ordem dentro
    de cada cor é mantida).
- **Simulador de pontos**, bastidor, desfazer/refazer.
- **Exporta** PES (com bloco PEC), PEC, DST, EXP, JEF, HUS, SHV, PCS, SEW e XXX (VIP e PHC só abrem), converte pastas inteiras em lote (**Arquivo → Converter pasta de bordados…**, sem substituir arquivos), e salva o projeto em `.bordado` para continuar depois. Arquivos DST e EXP não guardam as cores das linhas, então o programa pede para escolhê-las ao abrir; as opções de corte do DST ficam em **Arquivo → Configurações → Arquivos DST**.

- **Assistente de IA**: escreva um pedido dentro do programa e escolha o agente
  (Claude Code, Codex ou um comando seu); ele desenha na janela, ao vivo.
- **Configurações** (Arquivo → Configurações): tema, tipo de máquina (limita os
  bastidores oferecidos e avisa se o desenho passar do limite), bastidor padrão,
  cartela de linhas, agente de IA e as linhas de comando de cada agente. As
  unidades e a calibração da tela (aba Exibir) também ficam guardadas.
- **Tecido**: seletor de tecido no desenho (**Fino**, **Médio**, **Grosso**,
  **Malha** e **Toalha**), salvo com o projeto, que ajusta densidade, costura de
  base e compensação de puxada na hora de gerar os pontos.
- **Do seu jeito**
  - cortes de linha configuráveis: escolha em que saltos cortar e a partir de
    quantos milímetros;
  - atalhos de teclado próprios e barra de acesso rápido personalizável;
  - painel de costura no modo **Iniciante** (só os ajustes principais) ou
    **Especialista** (todos os ajustes);
  - painéis laterais que encaixam à esquerda ou à direita, soltam numa janela
    ou se escondem sozinhos na borda;
  - tela de início com escolha de bastidor e lista de arquivos abertos
    recentemente;
  - cópia de recuperação automática, sem mexer no seu arquivo.

## Cores de linha

O OpenStitch vem com a cartela genérica **OpenColours** como padrão e mantém a
cartela clássica de 64 cores para compatibilidade com arquivos de bordado. Você
pode trocar a cartela em uso a qualquer momento e converter todas as cores de um
desenho para as linhas mais próximas de outra cartela, além de criar, editar e
excluir cores nas suas próprias cartelas, importando e exportando em CSV.

Cartelas de fabricantes de linha não vêm embutidas no programa: se quiser usar
uma tabela externa, importe um arquivo CSV obtido de uma fonte que você possa
usar. O formato aceito é simples:

```csv
# nome: Minha cartela
# origem: Tabela pessoal
codigo,nome,cor
001,Vermelho vivo,#d62828
002,Azul marinho,#1d3557
```

Linhas `# nome:` e `# origem:` identificam a cartela, o cabeçalho é
`codigo,nome,cor` e as cores vão em `#rrggbb`.

Os valores padrão de costura são os usuais para um tecido médio: ponto corrido
de 2 mm, cetim de 2 mm com 4,5 linhas/mm, preenchimento de 4,5 linhas/mm com
pontos de 4 mm a 45°, e letras com 5 linhas/mm. Escolher outro **tecido**
(fino, grosso, malha ou toalha) ajusta esses valores ao gerar os pontos, e
escolher o **tipo de máquina** filtra os bastidores compatíveis com ela.

O OpenStitch é um projeto independente. PES, PEC, DST, EXP, JEF, HUS, VIP, SHV,
PCS, SEW, XXX e PHC são nomes de formatos de arquivo de bordado; o app lê
e grava esses formatos para funcionar com as máquinas, sem ligação com nenhum
fabricante.

## Instalar (release)

Baixe o pacote `openstitch-<versão>-linux-x86_64.tar.gz`, descompacte e rode:

```sh
./install.sh            # instala para o seu usuário, sem senha de administrador
./install.sh --remover  # remove
```

O programa vai para `~/.local/bin/openstitch` e aparece no menu de aplicativos.

## Compilar e rodar

É preciso ter o [Rust](https://rustup.rs) e um compilador C (`gcc` ou `clang`,
que a maioria das distribuições já traz) instalados.

```sh
git clone https://github.com/shrmadhant/OpenStitch.git
cd OpenStitch
cargo build --release
./target/release/openstitch                 # abre o editor
./target/release/openstitch desenho.svg     # abre já com um arquivo
```

Para tirar uma captura de tela sem interação (usada nos testes):

```sh
./target/release/openstitch --screenshot tela.png
./target/release/openstitch --mcp           # servidor MCP para agentes de IA (veja abaixo)
```

## Criar bordados com um agente de IA (MCP)

O OpenStitch tem um servidor MCP: um agente de IA (Claude Code, Codex,
Antigravity e outros compatíveis) pode criar, ver e exportar bordados
conversando com o app. O guia completo, com a configuração de cada agente e a
lista de ferramentas, está em [`docs/AGENTES.md`](docs/AGENTES.md); receitas
prontas para agentes ficam em [`skills/`](skills/).

### Pelo próprio programa

Arquivo → **Assistente de IA…**: escolha o agente, escreva o pedido e clique em
**Enviar**. O OpenStitch inicia o agente (que precisa estar instalado e com
login feito), liga a conexão ao vivo e mostra o que ele faz. **Parar** encerra.
O Antigravity não tem modo de linha de comando; ligue-o pelas configurações de
MCP dele (veja o guia).

### Pelo Claude Code

1. Compile a versão otimizada (`cargo build --release`) ou instale a release.
2. Registre uma vez no Claude Code, com o caminho completo do programa:

   ```sh
   claude mcp add openstitch -- /caminho/para/OpenStitch/target/release/openstitch --mcp
   ```

3. Abra o Claude Code e peça, por exemplo:
   *"Crie uma matriz de uma flor bem detalhada e colorida, num bastidor de
   100 × 100 mm, mostre a prévia e exporte em ~/Bordados/flor.pes"*.

O agente desenha com SVG, formas e texto; escolhe pontos, densidades, direções
(inclusive a manual, com linhas de orientação) e cores da cartela; olha a
prévia com visual de linha real para corrigir; e grava o PES. Ele nunca
substitui um arquivo existente sem pedir `sobrescrever`. Para continuar no
editor, peça para ele salvar o projeto (`.bordado`) e abra no OpenStitch.

Ferramentas: `ajuda`, `novo_desenho`, `abrir`, `listar_objetos`,
`adicionar_svg`, `adicionar_forma`, `adicionar_texto`, `definir_costura`,
`definir_cor`, `listar_linhas`, `listar_cartelas`, `usar_cartela`,
`definir_tecido`, `definir_maquina`, `mover_objetos`, `girar_objetos`,
`redimensionar_objetos`, `espelhar_objetos`, `excluir_objetos`, `agrupar`,
`desagrupar`, `ordem_de_costura`, `otimizar_ordem`, `alinhar`, `centralizar`,
`recortar_sobreposicao`, `cortar_com_faca`, `travar_objetos`, `unir`,
`intersecao`, `regiao_para_linha`, `linhas_paralelas`, `dividir_no_ponto`,
`copiar_espelhado`, `copiar_em_linha`, `copiar_em_grade`, `copiar_em_circulo`,
`padrao_floral`, `desfazer`, `conexao`, `estatisticas`, `previa`, `salvar_projeto`, `exportar_bordado`, `exportar_pes`, `converter_pasta`.

### Ver o agente trabalhar ao vivo

Com o OpenStitch aberto, marque **Arquivo → Permitir agente de IA** (fica
desligado até você ligar, e a escolha é lembrada). A partir daí, o que o agente
fizer aparece na tela, no desenho aberto: os objetos novos ficam selecionados,
cada passo entra no desfazer (Ctrl+Z) e você pode mexer junto a qualquer
momento. A barra de status mostra "● Agente de IA conectado" e o último
comando. Só programas deste computador e do seu usuário conseguem se conectar.

Com a janela fechada (ou sem permissão), o agente continua funcionando sozinho,
num desenho separado; ele é avisado quando muda de um modo para o outro e pode
perguntar com a ferramenta `conexao`. Para abrir já permitindo só daquela vez:
`openstitch --permitir-agente`.

## Atalhos

Os atalhos podem ser alterados em **Arquivo → Configurações → Atalhos de teclado**.

| Atalho | Ação |
|---|---|
| Ctrl+O | Importar arquivo |
| Ctrl+S | Salvar projeto |
| Ctrl+E | Exportar PES |
| Ctrl+Z / Ctrl+Y (ou Ctrl+Shift+Z) | Desfazer / refazer |
| Ctrl+C / Ctrl+V / Ctrl+X / Ctrl+D | Copiar / colar (objetos ou imagem da área de transferência) / recortar / duplicar |
| Ctrl+G / Ctrl+Shift+G | Agrupar / desagrupar (num PES de várias cores, separa por cor) |
| Ctrl+A | Selecionar tudo (menos os objetos travados) |
| Setas / Shift+setas | Mover a seleção 0,5 mm / 5 mm (com Editar pontos, move os pontos escolhidos) |
| Shift enquanto arrasta | Move só na horizontal ou só na vertical |
| Organizar → Laço | Arrastar desenha uma volta livre que escolhe objetos (ou pontos, com Editar pontos) |
| Editar pontos: arrastar em volta, ou Shift+clique | Escolhe vários pontos, também de objetos diferentes; arrastar um deles move todos |
| Cadeado na ordem de costura | Trava / destrava o objeto (travado não é escolhido nem movido) |
| Arrastar e soltar com o botão direito (ou Ctrl) pressionado | Cria uma cópia no lugar onde soltou; o original fica |
| Botão direito | Menu: copiar, duplicar, colar aqui, colar atributos, espelhar, girar, centralizar, alinhar, agrupar, dividir por cor, ordem de costura… |
| Botão direito (desenhando linha/curva) | Desfaz o último ponto |
| Ferramenta Orientação: arrastar atravessando o objeto | Linha de orientação manual (Shift: de 15 em 15°). Não aceita linha cruzando outra ou quase em cima dela |
| Ferramenta Orientação: clicar numa linha | Seleciona a linha: Delete apaga só ela, arrastar uma ponta muda o ângulo, Esc desmarca (botão direito sobre a linha também apaga) |
| Ferramenta Faca: arrastar atravessando o objeto | Corta o objeto em pedaços (com seleção, só os selecionados; sem, tudo o que a linha cruzar). Shift: de 15 em 15° |
| Arrastar da régua (em cima ou à esquerda) | Cria uma linha-guia; arrastá-la de volta para a régua apaga |
| Ferramenta Medir: arrastar entre dois pontos | Mostra distância e ângulo (Shift: de 15 em 15°; Esc apaga a medida) |
| Delete | Excluir objeto (ou nó, na edição de nós) |
| Tab / Shift+Tab | Próximo / anterior objeto |
| Enter | Terminar a linha/curva |
| Esc | Cancelar / tirar seleção |

## Testes

```sh
cargo test
```

Há também testes mais lentos ou que dependem de arquivos externos, marcados como `ignore`:

```sh
cargo test -- --ignored draw_letters            # desenha letras em shots/letters.png
OPENSTITCH_PES_SAMPLES=~/meus-pes cargo test -- --ignored reads_sample_files  # lê uma pasta sua de PES
```

## Gerar uma release

```sh
tools/release.sh
```

Roda os testes, compila a versão otimizada e monta `dist/` com o programa, o
instalador, o ícone, a documentação e as skills, em `.tar.gz` com o SHA-256. O
script para se encontrar nomes de outros programas ou marcas no pacote.

## Estrutura

| Arquivo | O que tem |
|---|---|
| `src/main.rs` | início do programa e argumentos |
| `src/app.rs` | interface: faixa de ferramentas, tela, painéis, simulador |
| `src/doc.rs` | objetos, caminhos e atributos de costura |
| `src/stitch.rs` | geração de pontos (corrido, triplo, cetim, preenchimento, base) |
| `src/satin_auto.rs` | cetim automático que segue a forma (linhas centrais e árvore de colunas) |
| `src/pes.rs` | leitura e escrita de PES/PEC |
| `src/formats.rs` | formatos PES, PEC, DST, EXP e JEF e a lista de pontos comum |
| `src/formats_more.rs` | leitura e escrita de HUS, SHV, PCS, SEW e XXX e leitura de VIP e PHC |
| `src/batch.rs` | conversão em lote de pastas de bordados |
| `src/svgimp.rs` | importação de SVG |
| `src/vector.rs` | conversão de WMF e EMF para SVG |
| `src/scan.rs` | leitura de imagem do scanner pelos programas do sistema |
| `src/clip.rs` | imagem copiada na área de transferência |
| `src/trace.rs` | imagem para regiões |
| `src/text.rs` | texto a partir de fontes TrueType/OpenType |
| `src/threads.rs` | tabela de cores de linha e slots personalizados |
| `src/charts.rs` | cartelas de linha (OpenColours, clássica e CSV do usuário) e conversão de cores |
| `src/guided.rs` | direção manual (linhas de orientação) |
| `src/mcp.rs` | servidor MCP para agentes de IA (`--mcp`) |
| `src/assistant.rs` | Assistente de IA dentro do programa (inicia Claude Code, Codex…) |
| `docs/AGENTES.md`, `skills/` | guia e receitas para agentes de IA |
| `assets/` | ícone e atalho do menu de aplicativos |
| `tools/release.sh`, `tools/install.sh` | pacote de release e instalador |
| `src/agent_link.rs` | canal local entre o servidor MCP e a janela aberta |
| `src/render.rs` | prévia em imagem, sem janela, com visual de linha real |
| `src/geom.rs` | geometria básica |
| `src/measure.rs` | unidades (mm e polegadas), encaixe nas linhas-guia e medidas |
| `src/shapelib.rs`, `assets/formas/`, `build.rs` | biblioteca de formas prontas (embutida no programa) e a pasta de formas do usuário |
| `tools/gerar_formas.py` | desenha as formas da biblioteca (rodar de novo recria os SVGs) |
| `src/prims.rs` | formas com medidas editáveis (retângulo arredondado, arco/leque/corda) e suavização do lápis |
| `src/boolean.rs` | operações de áreas: recortar, unir, interseção, faca, linhas paralelas |
| `src/arrange.rs` | posições das cópias espelhada, em linha, em grade, em círculo e floral |
| `src/ops.rs` | edições usadas pela tela e pelo agente: unir, dividir no ponto, travar, cópias |
| `src/filedlg.rs` | janela de arquivos |
| `src/keys.rs` | atalhos de teclado e barra de acesso rápido |
| `src/autosave.rs` | cópias de recuperação automática |
| `LICENSE`, `NOTICE`, `tools/licencas.py` | licença Apache-2.0, aviso de autoria e a lista de licenças das bibliotecas para a release |

## Licença

Licença Apache, versão 2.0 (arquivo `LICENSE`). Você pode usar, modificar e
redistribuir o OpenStitch, também em produtos comerciais, desde que mantenha
o aviso de autoria do arquivo `NOTICE` (que referencia o OpenStitch) e diga o
que mudou nos arquivos alterados. As licenças das bibliotecas usadas vão no
pacote da release, em `LICENCAS-DE-TERCEIROS.txt`.
