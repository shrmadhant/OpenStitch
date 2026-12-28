---
name: openstitch-cores-e-acabamento
description: Cartelas de linhas, cores, tecido, tipo de máquina, ordem de costura, conferência (prévia e estatísticas) e gravação do bordado ou do projeto no OpenStitch. Use no fim de um desenho ou quando a pessoa pedir para trocar cartela/cores, ajustar para um tecido, reduzir trocas de linha ou exportar.
---

# Cores, tecido, ordem e acabamento

## Cartelas e cores
- A cartela padrão é a **OpenColours**; além dela há a cartela clássica de 64
  cores e as cartelas CSV do usuário. `listar_cartelas` mostra todas e indica
  qual está em uso.
- `usar_cartela` com `cartela` (nome ou id) troca a cartela em uso. Passe
  `converter: true` para trocar todas as cores já usadas no desenho pelas mais
  próximas da nova cartela (entra num passo de desfazer); sem `converter`, as
  cores já usadas ficam como estão.
- `listar_linhas` mostra código, nome e cor da cartela em uso (ou de outra com
  `cartela`).
- Toda chave de cor aceita código da cartela em uso (ex.: `"OC012"`),
  `"#rrggbb"` (vira a linha mais próxima da cartela em uso), número `1`–`64`
  (cartela clássica) ou nome da linha.
- `definir_cor` troca a cor de objetos, inclusive de bordados abertos; `alvo`
  escolhe preenchimento, linha ou ambos.
- Use poucas cores (até ~8–10). Degradês: 2–4 tons próximos da cartela em
  peças sobrepostas.
- Um contorno escuro em ponto corrido ou cetim estreito (1–1,5 mm) define bem
  as formas.

## Tecido e máquina
- `definir_tecido` ajusta densidade, costura de base e compensação de puxada ao
  gerar os pontos, sem alterar as formas: `fino`, `medio` (padrão), `grosso`,
  `malha` ou `toalha`. Sem parâmetro, lista os cinco com dicas.
  - Ex.: `toalha` reforça a cobertura e a costura de base para o fio não sumir
    nos laços; `malha` aumenta a compensação de puxada; `fino` reduz a
    densidade para não repuxar.
- `definir_maquina` escolhe o tipo de máquina e avisa se o bastidor passar do
  limite dela (sem parâmetro, lista os tipos disponíveis).

## Ordem de costura
- O que é costurado depois fica por cima.
- `ordem_de_costura` leva um `objeto` para uma `posicao` ("primeiro",
  "ultimo" ou número), ou aplica uma `ordem` com todos os números.
- `otimizar_ordem` junta objetos da mesma cor para ter menos trocas de linha,
  mas pode mudar o que fica por cima: confira na prévia.

## Peças sobrepostas
- Uma peça de baixo continua sendo bordada inteira por baixo da de cima (mais
  pontos, bordado duro). `recortar_sobreposicao` com `objetos` (as de baixo)
  tira a parte coberta pelas peças costuradas depois delas, deixando
  `sobreposicao` mm (padrão 1) por baixo para não aparecer o tecido.
- `por` limita quais peças recortam. Os números não mudam; objetos cobertos
  por inteiro são informados (pode excluí-los).
- Recorte depois de a ordem de costura estar certa, e confira na prévia.
- Sem mexer no desenho: `definir_costura` com `furo: true` na peça de baixo faz
  o mesmo só na hora de costurar (se a de cima mudar de lugar, o furo
  acompanha).
- Peças que se encostam e têm a mesma costura: `unir` funde numa forma só.
- Um fundo pronto que não deve mais mudar: `travar_objetos`, e `"todos"` nas
  outras ferramentas passa a deixá-lo de fora.

## Conferir
- `previa` (`realista: true`, `area: "desenho"` ou `"bastidor"`): olhe buracos,
  sobreposições erradas, cores e direção dos pontos. `salvar_em` grava o PNG.
- `estatisticas`: pontos (até ~30–40 mil é um bordado médio), trocas de cor,
  cortes, tamanho, se cabe no bastidor e tempo estimado.
- `cortes_de_linha` ajusta quando a máquina corta nos saltos (`sempre`,
  `entre_objetos` ou `nunca`) e o salto mínimo (2–50 mm): menos cortes poupam
  tempo de máquina, deixando a linha para aparar à mão.
- `centralizar` leva o desenho para o centro do bastidor.

## Gravar
- `exportar_bordado` com `caminho` e `formato` opcional (`pes`, `pec`, `dst`,
  `exp`, `jef`, `hus`, `shv`, `pcs`, `sew` ou `xxx`; sem
  `formato`, usa a extensão ou PES; `phc` é somente leitura): o arquivo para a
  máquina (`exportar_pes` continua valendo para PES). Em DST e EXP, o arquivo
  não guarda cores, então repasse à pessoa a ordem das linhas retornada.
- `converter_pasta` converte todos os bordados de uma pasta para outro formato
  gravável em `convertidos-<ext>`, sem substituir arquivos.
- `salvar_projeto`: o projeto editável (.bordado), que abre no OpenStitch.
- A pasta precisa existir. Um arquivo existente só é substituído com
  `sobrescrever: true`, e só se a pessoa pedir.
- Diga à pessoa onde gravou e o tamanho final.
