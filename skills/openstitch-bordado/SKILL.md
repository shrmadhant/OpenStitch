---
name: openstitch-bordado
description: Criar ou editar uma matriz de bordado no OpenStitch pelas ferramentas MCP "openstitch" (desenho, pontos, cores, prévia e PES). Use quando a pessoa pedir um bordado, uma matriz, um arquivo PES ou mudanças num desenho aberto no OpenStitch.
---

# Fazer um bordado no OpenStitch

## Antes de começar
1. Chame `conexao`. Se estiver ligado à janela, a pessoa vê tudo ao vivo e o
   desenho dela já pode ter objetos: chame `listar_objetos` antes de mexer.
2. Se não conhecer as ferramentas, chame `ajuda` uma vez.
3. Pergunte só o que mudar muito o resultado e não estiver no pedido
   (tamanho final, bastidor, onde gravar). Se der para decidir, decida e diga.

## Fluxo
1. **Bastidor, máquina e tecido**: `novo_desenho` com o tamanho pedido (padrão
   130 × 180 mm). Se a pessoa informou o tipo de máquina ou o tecido, use
   `definir_maquina` e `definir_tecido` (`fino`, `medio`, `grosso`, `malha`,
   `toalha`). Não comece um desenho novo se a pessoa pediu para mexer no que
   está aberto.
2. **Planeje as camadas** do fundo para a frente: o que é costurado depois
   fica por cima. Ex.: folhas e caule → pétalas de trás → pétalas da frente →
   miolo → detalhes e contornos → texto.
3. **Desenhe** com `adicionar_svg` (formas orgânicas, veja a skill
   openstitch-svg), `adicionar_forma` (círculos, estrelas, linhas) e
   `adicionar_texto`. Antes de desenhar à mão um coração, flor, folha,
   seta, moldura ou bichinho, veja `listar_formas`: há 97 formas prontas,
   usadas com `adicionar_forma` e `tipo` = o nome (ex.: `flor-com-miolo`).
4. **Costura**: escolha preenchimento e direção por peça (skill
   openstitch-direcao). Faixas de até 7 mm em cetim; áreas maiores em tatami.
5. **Confira** com `previa` e corrija: buracos entre peças, peças fora do
   lugar, cores trocadas, pontos atravessando a forma. `medir` dá distâncias
   e espaços entre objetos sem mudar nada; se a pessoa marcou linhas-guia
   (`linhas_guia`), alinhe as peças a elas. Para copiar uma referência, use
   `previa` com `imagem_fundo`; com `cortes: true` aparecem tesouras onde a
   linha é cortada.
6. **Acabamento**: cartela de linhas (`listar_cartelas`, `usar_cartela`),
   tecido (`definir_tecido`), `estatisticas`, ordem de costura e exportação com
   `exportar_bordado` em PES, PEC, DST, EXP, JEF, HUS, SHV, PCS, SEW
   ou XXX, ou `converter_pasta` para converter uma pasta inteira (skill
   openstitch-cores-e-acabamento).

## Regras fixas
- Milímetros sempre (mesmo que a pessoa veja polegadas na janela); (0, 0) é
  o centro do bastidor; **y cresce para baixo**.
- Objetos numerados a partir de 1 na ordem de costura; depois de excluir,
  liste de novo.
- Detalhes preenchidos com menos de ~2 mm não bordam bem: use linha em cetim
  (1–4 mm) ou ponto corrido.
- Peças vizinhas se sobrepõem ~1 mm para não aparecer o tecido.
- Texto com pelo menos 5–6 mm de altura nas maiúsculas.
- Nunca use `sobrescrever: true` sem a pessoa pedir.
- Se algo der errado, `desfazer` volta um passo (a pessoa também pode usar
  Ctrl+Z na janela).

## Ao terminar
Diga em poucas frases o que foi feito, o tamanho, o número de pontos e de
cores, e onde o arquivo foi gravado.
