# OpenStitch para agentes de IA

Este guia é para quem quer ligar um agente de IA (Claude Code, Codex,
Antigravity ou outro compatível com MCP) ao OpenStitch, e para o próprio
agente saber como trabalhar com o editor. As receitas por assunto estão em
`skills/` (veja o fim deste arquivo).

## Como o agente conversa com o app

O programa `openstitch` tem um modo servidor: `openstitch --mcp`. Ele não abre
janela e fala o Model Context Protocol (JSON-RPC 2.0, uma mensagem por linha na
entrada e saída padrão). O agente inicia esse processo e chama as ferramentas.

- **Com a janela aberta e o agente permitido** (Arquivo → Permitir agente de IA,
  ou o Assistente de IA, que liga isso sozinho), cada chamada vai para a janela:
  a pessoa vê o desenho mudar ao vivo, e cada passo entra no desfazer (Ctrl+Z).
- **Sem janela**, o servidor trabalha num desenho só dele, na memória. Ele avisa
  o agente quando muda de um modo para o outro; a ferramenta `conexao` diz em
  qual modo está.

A ligação com a janela usa um soquete local na pasta privada do usuário, com
permissão só para o dono. Nenhuma porta de rede é aberta.

## Três jeitos de usar

### 1. Assistente de IA dentro do programa

Arquivo → **Assistente de IA…**. Escolha o agente, escreva o pedido e clique em
**Enviar** (ou Ctrl+Enter). O OpenStitch inicia o programa do agente direto
(sem terminal), já apontado para o servidor do OpenStitch, e mostra o que ele
diz e quais ferramentas usa. **Parar** encerra o agente.

**Vários pedidos na mesma conversa.** Depois do primeiro pedido, os seguintes
continuam a mesma conversa: o agente lembra do que fez e do que foi dito, então
dá para pedir correções e ajustes ("as pétalas laranjas cobrem as rosas,
recorte só o que se sobrepõe"). **Nova conversa** recomeça do zero; trocar de
agente também.

**Aprovação de comandos.** Pelo Assistente não há ninguém para aprovar
comandos, então o agente só pode usar as ferramentas do OpenStitch (nada de
terminal ou scripts). Se ele tentar outra coisa, o painel mostra "recusado".
Tudo o que um bordado precisa está nas ferramentas; para recortes, por exemplo,
existe `recortar_sobreposicao`.

As linhas de comando ficam em Arquivo → **Configurações…** e podem ser
editadas. Marcadores aceitos:

| Marcador | Vira |
|---|---|
| `{prompt}` | o pedido (uma palavra só, mesmo com espaços) |
| `{openstitch}` | o caminho deste programa |
| `{mcp_config}` | um arquivo JSON, criado na pasta privada do usuário, que diz como iniciar `openstitch --mcp` |
| `{sessao}` | a conversa em andamento (só na linha "continuar") |

Padrões do primeiro pedido:

```text
Claude Code: claude -p {prompt} --mcp-config {mcp_config} --strict-mcp-config --allowedTools mcp__openstitch --output-format stream-json --verbose
Codex:       codex exec --skip-git-repo-check -c mcp_servers.openstitch.command={openstitch} -c 'mcp_servers.openstitch.args=["--mcp"]' {prompt}
```

Padrões dos pedidos seguintes (continuar a conversa):

```text
Claude Code: claude -p {prompt} --resume {sessao} --mcp-config {mcp_config} --strict-mcp-config --allowedTools mcp__openstitch --output-format stream-json --verbose
Codex:       codex exec resume --skip-git-repo-check -c mcp_servers.openstitch.command={openstitch} -c 'mcp_servers.openstitch.args=["--mcp"]' {sessao} {prompt}
```

O OpenStitch lê o número da conversa do que o agente imprime (`session_id` no
Claude Code, `session id:` no Codex). Deixe a linha "continuar" vazia para que
cada pedido comece do zero.

O agente precisa estar instalado e com login feito (no terminal: `claude` e
depois `/login`, ou `codex login`). O Antigravity não tem modo de linha de
comando para um pedido só; use o jeito 2 com ele.

### 2. Registrar o OpenStitch no agente

Troque `/caminho/openstitch` pelo caminho do programa (por exemplo
`~/.local/bin/openstitch` depois de instalar a release).

**Claude Code**

```sh
claude mcp add openstitch -- /caminho/openstitch --mcp
```

**Codex** (`~/.codex/config.toml`)

```toml
[mcp_servers.openstitch]
command = "/caminho/openstitch"
args = ["--mcp"]
```

**Antigravity**: no painel do agente, abra o gerenciamento de servidores MCP,
escolha editar a configuração bruta (`mcp_config.json`) e acrescente:

```json
{
  "mcpServers": {
    "openstitch": { "command": "/caminho/openstitch", "args": ["--mcp"] }
  }
}
```

**Outros clientes MCP**: qualquer um que inicie um servidor por stdio serve;
o comando é `/caminho/openstitch` com o argumento `--mcp`.

Depois, abra o OpenStitch, ligue Arquivo → Permitir agente de IA e converse
pelo agente: o que ele fizer aparece na janela.

### 3. Sem janela

Sem a janela aberta, o agente cria o desenho sozinho e grava o resultado com
`exportar_pes` (para a máquina) ou `salvar_projeto` (para abrir no editor
depois). Útil para gerar várias matrizes em sequência.

## Regras que o agente precisa saber

- **Medidas em milímetros.** (0, 0) é o centro do bastidor; x cresce para a
  direita e **y cresce para baixo**. Bastidor padrão 130 × 180 mm (x de −65 a 65,
  y de −90 a 90). Deixe uns 5 mm de folga das bordas.
- **Objetos são numerados a partir de 1, na ordem de costura.** O que é
  costurado depois fica por cima. Excluir objetos muda os números dos seguintes:
  use `listar_objetos` de novo depois.
- **Cores e cartelas**: a cartela padrão é a **OpenColours** (`listar_cartelas`
  mostra as cartelas disponíveis, incluindo as do usuário em CSV; `usar_cartela`
  troca a cartela em uso e, com `converter: true`, converte as cores do desenho;
  `listar_linhas` lista as linhas). Toda chave de cor aceita código da cartela
  em uso (ex.: `"OC012"`), `"#rrggbb"` (vira a linha mais próxima da cartela em
  uso), número de 1 a 64 (cartela clássica de 64 cores) ou o nome da linha.
- **Tecido e máquina**: `definir_tecido` (`fino`, `medio`, `grosso`, `malha`,
  `toalha`) ajusta densidade, costura de base e compensação ao gerar pontos;
  `definir_maquina` define o limite de bastidor da máquina e avisa se o bastidor
  passar dele.
- **Arquivos**: um arquivo existente nunca é substituído sem
  `"sobrescrever": true`; a pasta precisa existir; a extensão é acrescentada.
- **Confira sempre** com `previa` (imagem PNG com visual de linha real) e
  `estatisticas` (pontos, trocas de cor, se cabe no bastidor, tempo).
- Limites: 3000 objetos, 2 MB de SVG, 5000 pontos por forma, 500 caracteres de
  texto, 50 linhas de orientação por objeto, 50 passos de desfazer.

## Ferramentas

`*` = obrigatório. As chaves de costura (lista no fim) valem em
`adicionar_forma`, `adicionar_texto`, `definir_costura` e no objeto `costura`
de `adicionar_svg`.

| Ferramenta | Para quê | Parâmetros |
|---|---|---|
| `ajuda` | guia e boas práticas de bordado; leia antes de começar | — |
| `conexao` | diz se está ligado à janela aberta | — |
| `novo_desenho` | desenho vazio | `largura_bastidor`, `altura_bastidor`, `nome` |
| `abrir` | abre bordados (.pes, .pec, .dst, .exp, .jef, .hus, .vip, .shv, .pcs, .sew, .xxx, .phc), vetores (.svg, .wmf, .emf), imagens (.png, .jpg, .bmp, .gif, .tiff, .webp — viram regiões de cor) ou .bordado | `caminho*`, `adicionar`, `cores`, `largura_mm`, `cores_blocos`, `saltos_corte` |
| `listar_objetos` | objetos com número, tipo, cores, centro, tamanho, costura | — |
| `listar_formas` | biblioteca de formas prontas por categoria (básicas, estrelas, corações, setas, molduras, flores, folhas, animais, enfeites e as do usuário), com o `nome` para usar em `adicionar_forma` | `categoria`, `busca` |
| `adicionar_svg` | desenha com SVG; cada caminho vira um objeto | `svg*`, `largura_mm`, `centro_x`, `centro_y`, `nome`, `agrupar`, `costura` |
| `adicionar_forma` | retângulo (cantos arredondados com `raio_canto`), elipse/círculo, arco/leque/corda, estrela, polígono, linha, curva, ou qualquer forma da biblioteca pelo nome (`coracao`, `flor-5`, `animais/gato`; veja `listar_formas`): lado maior 40 mm se não der `largura`/`altura`, e peças várias vêm agrupadas | `tipo*`, `x`, `y`, `largura`, `altura`, `rotacao`, `raio_canto`, `angulo_inicial`, `angulo_final`, `pontos`, `pontas`, `raio_interno`, `fechado`, `suave`, `nome` + costura |
| `editar_forma` | muda as medidas de retângulos e arcos já criados (raio dos cantos, ângulos, tipo do arco), mantendo posição, rotação e costura; `listar_objetos` mostra `medidas` quando dá | `objetos*`, `raio_canto`, `angulo_inicial`, `angulo_final`, `tipo_arco` |
| `adicionar_texto` | texto com as fontes do computador, uma letra por objeto | `texto*`, `tamanho_mm`, `fonte`, `espacamento`, `x`, `y` + costura |
| `definir_costura` | muda a costura de objetos | `objetos*` + costura |
| `definir_cor` | troca a cor (também de bordados prontos) | `objetos*`, `cor*`, `alvo` |
| `listar_linhas` | a cartela de linhas em uso (ou a pedida): código, nome e cor | `cartela` |
| `listar_cartelas` | lista todas as cartelas de linhas (do programa e do usuário em CSV) e qual está em uso | — |
| `usar_cartela` | escolhe a cartela em uso; com `converter: true`, troca as cores já usadas no desenho pelas mais próximas da nova cartela | `cartela*`, `converter` |
| `definir_tecido` | define o tipo de tecido do desenho (ajusta densidade, costura de base e compensação de puxada ao gerar pontos); sem parâmetro, lista os tipos | `tecido` (`fino`, `medio`, `grosso`, `malha`, `toalha`) |
| `definir_maquina` | define o tipo de máquina para avisar quando o bastidor passar do limite; sem parâmetro, lista os tipos | `maquina` |
| `mover_objetos` | move por dx/dy ou leva o centro a um ponto | `objetos*`, `dx`, `dy`, `centro_x`, `centro_y` |
| `girar_objetos` | gira (graus, horário na tela) | `objetos*`, `graus*`, `centro_x`, `centro_y` |
| `redimensionar_objetos` | escala ou largura/altura em mm | `objetos*`, `escala`, `largura`, `altura`, `manter_proporcao` |
| `espelhar_objetos` | espelha | `objetos*`, `eixo` (horizontal/vertical) |
| `excluir_objetos` | exclui | `objetos*` |
| `agrupar` / `desagrupar` | grupos (movem juntos no editor) | `objetos*` |
| `ordem_de_costura` | leva um ou vários objetos juntos a uma posição, ou aplica uma ordem inteira | `objeto` ou `objetos` + `posicao` ("primeiro", "ultimo" ou número), ou `ordem` |
| `otimizar_ordem` | junta cores iguais para ter menos trocas (mantém a ordem dentro de cada cor e avisa sobreposições que viraram) | `cores` (lista opcional de códigos da cartela, 1–64, `"#rrggbb"` ou nomes) |
| `alinhar` | alinha objetos entre si | `objetos*`, `modo*` |
| `centralizar` | leva ao centro do bastidor | `objetos` |
| `medir` | mede sem mudar nada: distância e ângulo entre dois pontos, tamanho e bordas de 1 objeto, ou distância entre os centros e espaço (ou sobreposição) entre as bordas de 2 objetos | `de` + `ate` (`[x, y]`), ou `objetos` (1 ou 2) |
| `linhas_guia` | linhas-guia do desenho (as da régua, onde os objetos encostam na janela); salvas no projeto, nunca bordadas | `acao` (listar, adicionar, remover, limpar), `verticais` (x), `horizontais` (y) |
| `cortar_com_faca` | corta objetos em pedaços ao longo de uma linha que os atravessa (reta ou em zigue-zague) | `linha*` (`[x1, y1, x2, y2]` ou `[[x, y], ...]`), `objetos` |
| `recortar_sobreposicao` | tira de cada objeto a área coberta pelas peças costuradas depois dele, deixando uma faixa por baixo | `objetos*`, `por`, `sobreposicao` (mm, padrão 1) |
| `travar_objetos` | trava (ou destrava com `travar: false`) objetos: na janela não são escolhidos nem movidos, e `"todos"` os deixa de fora | `objetos*`, `travar` |
| `unir` | funde formas fechadas numa só área (no lugar e com a costura da primeira na ordem; as outras somem) | `objetos*` |
| `intersecao` | deixa só a área que todas as formas cobrem | `objetos*` |
| `regiao_para_linha` | o preenchimento vira só o contorno costurado | `objetos*` |
| `linhas_paralelas` | contornos paralelos por fora ou por dentro, como linhas de ponto corrido logo depois da forma | `objetos*`, `distancia` (mm, padrão 2), `quantidade` (padrão 1), `lado` (fora/dentro) |
| `dividir_no_ponto` | abre um contorno fechado num ponto, ou corta uma linha aberta em duas | `objeto*`, `ponto*` (a partir de 1), `linha` (padrão 1) |
| `copiar_espelhado` | cópia espelhada ao lado | `objetos*`, `lado` (direita/esquerda/abaixo/acima), `espaco` (mm, padrão 2) |
| `copiar_em_linha` | cópias em fila | `objetos*`, `quantidade` (cópias, padrão 3), `espaco`, `angulo` (graus; 0 = direita, 90 = para baixo) |
| `copiar_em_grade` | cópias em linhas e colunas (o original é a primeira casa) | `objetos*`, `linhas`, `colunas`, `espaco`, `espaco_vertical` |
| `copiar_em_circulo` | cópias em volta de um círculo ou elipse; o original fica no alto | `objetos*`, `quantidade` (conta o original, padrão 6), `raio` ou `raio_x`/`raio_y`, `girar` (padrão true) |
| `padrao_floral` | uma pétala vira flor: cópias giradas em volta de um centro logo abaixo dela, unidas numa forma | `objetos*`, `petalas` (padrão 6), `distancia` (mm), `unir` (padrão true) |
| `desfazer` | desfaz a última alteração | — |
| `estatisticas` | pontos, cores (com código da cartela e cartela), cortes, tamanho, tecido, máquina e tempo | — |
| `cortes_de_linha` | consulta ou muda quando a máquina corta a linha nos saltos (sem corte, a linha fica para aparar à mão; cada corte toma tempo) | `quando` (`sempre`/`entre_objetos`/`nunca`), `minimo_mm` (2–50) |
| `previa` | imagem PNG do bordado (com visual realista ajustável, cortes/saltos e imagem de fundo opcional para comparação) | `realista`, `largura_px`, `area` (desenho/bastidor), `espessura_linha_mm`, `brilho`, `luz_graus`, `cortes`, `saltos`, `imagem_fundo` (`caminho*`, `largura_mm`, `centro_x`, `centro_y`, `opacidade`, `por_cima`), `salvar_em`, `sobrescrever` |
| `salvar_projeto` | grava o projeto editável (.bordado) | `caminho*`, `sobrescrever` |
| `exportar_bordado` | grava o bordado em PES, PEC, DST, EXP, JEF, HUS, SHV, PCS, SEW ou XXX para a máquina (VIP e PHC só abrem) (formato por `formato` ou pela extensão; padrão PES; PHC é somente leitura) | `caminho*`, `formato`, `sobrescrever`, `marcar_cortes`, `saltos_corte` |
| `exportar_pes` | grava o PES para a máquina | `caminho*`, `sobrescrever` |
| `converter_pasta` | converte todos os arquivos de bordado de uma pasta (sem subpastas) para outro formato gravável, em `convertidos-<ext>`, sem substituir arquivos existentes | `pasta*`, `formato*`, `marcar_cortes`, `saltos_corte` |

`objetos` aceita uma lista de números (`[1, 3]`) ou `"todos"` (que deixa de fora
os objetos travados). As cópias entram no fim da ordem de costura, cada lote
com seu próprio grupo.

### Chaves de costura

| Chave | Valores |
|---|---|
| `preenchimento` | `nenhum`, `tatami`, `cetim` |
| `linha` | `nenhuma`, `corrido`, `triplo`, `cetim` |
| `cor`, `cor_preenchimento`, `cor_linha` | código da cartela em uso (ex.: `"OC012"`), 1–64 (cartela clássica), `"#rrggbb"` ou nome |
| `densidade` | linhas por mm do preenchimento (4–5 é o normal) |
| `comprimento_ponto` | mm, pontos do tatami (3–4) |
| `densidade_cetim`, `largura_cetim` | linha em cetim: linhas/mm e largura em mm |
| `passo_corrido` | mm, ponto corrido e triplo |
| `direcao` | `travada` (usa `angulo`), `automatica` (segue a forma), `manual` (usa `linhas_orientacao`) |
| `angulo` | graus; 0 = horizontal, 90 = vertical |
| `linhas_orientacao` | lista de `[x1, y1, x2, y2]` em mm, cada uma atravessando o objeto de borda a borda |
| `costura_base` | `true`/`false` (deixe ligada em preenchimentos) |
| `compensacao` | mm de compensação de puxada |
| `furo` | `true`: ao costurar, o preenchimento pula o que as formas fechadas costuradas depois cobrem (deixa 1 mm por baixo); o desenho não muda |

## Um exemplo completo

1. `novo_desenho` com `largura_bastidor: 100, altura_bastidor: 100`.
2. `adicionar_svg` com folhas e caule (verde), depois as pétalas, depois o miolo.
3. `definir_costura` nas pétalas: `direcao: "automatica"`; no caule:
   `linha: "cetim", largura_cetim: 2.5`.
4. `previa` → olhar → corrigir o que estiver estranho.
5. `estatisticas` → cabe? quantos pontos?
6. `exportar_pes` com `caminho: "~/Bordados/flor"`.

## Skills

Receitas curtas, em Markdown, que um agente pode carregar quando precisar:

| Pasta | Assunto |
|---|---|
| `skills/openstitch-bordado/` | o fluxo inteiro, do pedido ao PES |
| `skills/openstitch-svg/` | desenhar bem com SVG |
| `skills/openstitch-direcao/` | direção dos pontos: automática, travada e manual |
| `skills/openstitch-cores-e-acabamento/` | cores, ordem de costura, conferência e exportação |

Para o Claude Code, copie as pastas para `~/.claude/skills/` (cada uma tem um
`SKILL.md` com nome e descrição no topo). Outros agentes podem ler os arquivos
como instruções.
