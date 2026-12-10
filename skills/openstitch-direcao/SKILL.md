---
name: openstitch-direcao
description: Escolher a direção dos pontos no OpenStitch (automática, travada num ângulo ou manual com linhas de orientação) e o tipo de preenchimento. Use quando um preenchimento parecer chapado, torto ou com redemoinho, ou para dar relevo a folhas, pétalas e letras.
---

# Direção dos pontos

## Os três modos (chave `direcao`)
- **`automatica`**: os pontos seguem a forma, atravessando a linha do meio
  dela. Ótimo para faixas curvas, pétalas, folhas estreitas, letras e um "S"
  ou "O". Formas redondas (um disco, um coração) recebem o melhor ângulo único.
- **`travada`** com `angulo` (graus; 0 = horizontal, 90 = vertical): todos os
  pontos no mesmo ângulo. Bom para fundos, retângulos e para contrastar peças
  vizinhas (ex.: 45° numa, 135° na outra).
- **`manual`** com `linhas_orientacao`: controle total. Os pontos correm ao
  longo de cada linha e mudam suavemente de uma para outra.

## Linhas de orientação (modo manual)
- Cada linha é `[x1, y1, x2, y2]` em mm e precisa **atravessar o objeto de
  borda a borda**: as duas pontas fora dele (ou num furo).
- Não podem se cruzar dentro do objeto nem ficar quase em cima de outra
  (menos de 10° e 1,5 mm de distância). Linhas recusadas são informadas na
  resposta: ajuste e tente de novo.
- Linhas vizinhas com mais de 60° de diferença viram partes separadas, com
  uma emenda entre elas. É assim que uma estrela fica com cada ponta limpa.
- Exemplo, folha com nervuras: 3 a 5 linhas atravessando a folha, inclinadas
  como as nervuras, mudando o ângulo aos poucos da base para a ponta.
- Para ver as linhas de um objeto: `listar_objetos`.

## Preenchimento (chave `preenchimento`)
- **`cetim`**: brilhante, para faixas de até ~7 mm (acima disso os pontos
  ficam longos e são divididos).
- **`tatami`**: para áreas maiores; `densidade` 4–5 linhas/mm,
  `comprimento_ponto` 3–4 mm.
- Linha (`linha`): `corrido` para traços finos e detalhes, `triplo` para um
  traço mais grosso, `cetim` (com `largura_cetim` 1–4 mm) para contornos e caules.

## Dicas
- Peças vizinhas com direções diferentes realçam o relevo.
- Se aparecer um redemoinho no modo manual, há duas linhas quase em ângulo
  reto muito perto uma da outra: afaste-as ou tire uma.
- Deixe `costura_base: true` em preenchimentos.
