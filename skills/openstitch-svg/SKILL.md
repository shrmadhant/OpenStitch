---
name: openstitch-svg
description: Desenhar formas para bordado com a ferramenta adicionar_svg do OpenStitch (coordenadas, caminhos, furos, traços e posição). Use ao criar pétalas, folhas, personagens, ornamentos ou qualquer forma orgânica.
---

# Desenhar com SVG no OpenStitch

## Base
- Escreva `width="Wmm" height="Hmm" viewBox="0 0 W H"`: 1 unidade = 1 mm.
- Posicione o conjunto com `centro_x`/`centro_y` (mm, centro do bastidor é 0,0)
  e, se quiser, ajuste o tamanho com `largura_mm`.
- Cada `<path>`, `<circle>`, `<ellipse>`, `<rect>`, `<polygon>` com `fill` vira
  **um objeto preenchido** (tatami com direção automática). Um caminho com
  várias partes separadas vira um objeto por parte.
- `stroke` vira **linha**: até 1,5 mm de largura em ponto corrido, acima disso
  em cetim com aquela largura.
- A ordem no SVG é a ordem de costura: escreva primeiro o que fica embaixo.
- `costura` aplica as mesmas chaves de `definir_costura` a todos os objetos
  criados; `agrupar: true` deixa o conjunto agrupado no editor.

## Furos
Um furo (o miolo de um "O", uma janela) é um subcaminho dentro do outro no
mesmo `<path>`, com `fill-rule="evenodd"`. O furo fica com o objeto de fora.

## Formas que bordam bem
- Curvas suaves (comandos `C`/`Q`) em vez de muitos pontos retos.
- Pétala: `M0,0 C-6,-8 -6,-20 0,-26 C6,-20 6,-8 0,0 Z` e gire cópias com
  `transform="rotate(a)"` dentro de um `<g transform="translate(cx,cy)">`, ou
  desenhe uma pétala só e use `padrao_floral` (vira uma forma unida).
- Repetições sem reescrever o SVG: `copiar_espelhado` (simetria),
  `copiar_em_linha`, `copiar_em_grade`, `copiar_em_circulo`.
- Molduras e ecos de uma forma: `linhas_paralelas`.
- Evite pontas finíssimas e faixas com menos de 2 mm preenchidas; para isso use
  `stroke` (vira cetim ou corrido).
- Sobreponha peças vizinhas ~1 mm.

## Exemplo
```json
{
  "svg": "<svg xmlns='http://www.w3.org/2000/svg' width='60mm' height='60mm' viewBox='0 0 60 60'><g transform='translate(30,30)'><path fill='#e53935' d='M0,0 C-6,-8 -6,-20 0,-26 C6,-20 6,-8 0,0 Z'/><path fill='#e53935' transform='rotate(72)' d='M0,0 C-6,-8 -6,-20 0,-26 C6,-20 6,-8 0,0 Z'/><circle r='6' fill='#fdd835'/></g></svg>",
  "centro_x": 0,
  "centro_y": -10,
  "nome": "Flor"
}
```

Depois confira com `previa` e acerte a direção e as cores.
