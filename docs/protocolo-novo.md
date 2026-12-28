# Protocolo do firmware novo (AJ179 / AJ179P)

Obtido por leitura estática do driver oficial da AJAZZ (nenhum programa dele foi executado).
Os endereços entre parênteses apontam para o executável do driver novo e servem de prova.
**Nada aqui foi testado em um mouse real ainda.** O que não foi confirmado está marcado no fim.

## Dispositivo

| Conexão | VID:PID |
|---|---|
| Cabo USB | `248A:5C2E`, `248A:5D2E`, `248A:5E2E` |
| Receptor 2.4 GHz | `248A:5C2F`, `249A:5C2F` |

Os mesmos IDs aparecem em outros modelos da marca (AJ139 Pro, AJ139 V2 Pro, AJ159, AJ159 MC, AJ159P MC, T500), que permanecem bloqueados em somente leitura. Quem decide o modelo é o `dev_id` devolvido pelo comando `10`. O aplicativo aceita toda a família AJ179 neste protocolo:

- `M179`, `M603`, `P179` → `AJ179`
- `179P` → `AJ179P MC`
- `N624` → `AJ179 V2` (em validação real)
- `N625` → `AJ179 V2 MAX` (**confirmado em hardware real**, dongle `249A:5C2F`)

### Captura real confirmada (`AJ179 V2 MAX` / `N625`)

```
10 00 01 0B 4E 36 32 35 84 01 11 01 00 46 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 C9
```

Decodificação: `dev_id = N625`, FW `v1.84` (`0x0184`), sensor `0x11` (PAW3311, até `12.000 DPI`), limite de polling `0x01` (`1000 Hz`), carregando `00`, bateria `0x46` (`70%`), online `01`, checksum `0xC9`.

A interface certa tem `UsagePage 0x0001` e `Usage 0x0000` (004494C6, 004494D1); a configuração do driver indica `MI_02`.

## Pacote

`w` = bytes enviados, incluindo o report ID. `p` = resposta **sem** o report ID.

| Byte | Envio (`w`) |
|---|---|
| 0 | report ID, sempre `00` |
| 1 | comando |
| 2 | `00` |
| 3 | `01` para gravar, `00` para ler |
| 4 | quantidade de dados |
| 5..31 | dados (27 bytes) |
| 32 | soma de `w[5..=31]`, módulo 256 (00448E70) |

O pacote é completado com zeros até o `OutputReportByteLength` da interface (33 ou 65).

Resposta: `p[1] == 0` significa aceito; os dados começam em `p[4]`. O driver espera até 50 × 30 ms (00448E40).
Avisos espontâneos (abaixo) podem chegar no meio; eles **não** são resposta e precisam ser ignorados na espera.
O driver oficial não faz isso e pode confundir um aviso de "mouse desligado" com a resposta de uma gravação.

A versão do firmware é mostrada em hexadecimal, `v{alto}.{baixo com 2 dígitos}`: `0x0102` vira `v1.02` (0040BE47).

## Avisos espontâneos (00434640)

| Bytes | Significado |
|---|---|
| `C0 estado bateria carregando` | estado 1 = mouse ligado; bateria em % (0 = ignorar); carregando = 1 |
| `C2 x` | estágio de DPI trocado no próprio mouse: 4 bits altos = índice, 4 bits baixos = quantidade |

## Leituras (00430490)

| Cmd | Resposta |
|---|---|
| `10` | `p[4..=7]` dev_id em ASCII; `p[8]`,`p[9]` versão do firmware (baixo, alto); `p[10]` tipo do sensor; `p[11]` limite de polling (`10` = 2K, `20` = 4K, `40` = 8K, outro = 1K); `p[12]` carregando; `p[13]` bateria %; `p[14]` mouse ligado (0 = receptor sem mouse) |
| `11` | resposta ignorada pelo driver |
| `12` | `p[4]` código do polling |
| `13` | `p[4]` = (índice << 4) \| quantidade; estágio *i*: X em `p[5+4i]`,`p[6+4i]`, Y nos dois seguintes |
| `14` | cores dos estágios, 3 bytes cada (R, G, B) a partir de `p[4]` |
| `15` | `p[4]` modo da luz; `p[5]` = (brilho << 4) \| velocidade |
| `16` | `p[4]` LOD; `p[5]` correção de linha reta; `p[6]` controle de ondulação |
| `17` | `p[4]` repouso; `p[5]` acordar ao mover; `p[6]` apagar a luz ao mover; `p[7]` debounce |

Não existe comando para ler botões nem macros.

## Gravações

| Cmd | Dados a partir de `w[5]` | Prova |
|---|---|---|
| `02` polling | `01`=1000, `02`=500, `04`=250, `08`=125, `10`=2000, `20`=4000, `40`=8000 Hz | 004338D0, 0041D189 |
| `03` DPI | (índice << 4) \| quantidade; depois 6 × (X baixo, X alto, Y baixo, Y alto). O campo de tamanho vai como `25` | 00433230 |
| `04` cores | 6 × (R, G, B), tamanho `12` | 00433620 |
| `05` luz | modo, (brilho << 4) \| velocidade, extras do modo | 00433000 |
| `06` sensor | LOD (1 = 1 mm, 2 = 2 mm), linha reta, ondulação, `00`, `00` | 004339E0 |
| `07` energia | repouso (× 10 s), acordar ao mover, apagar a luz ao mover, debounce em ms (0..20) | 00433B40 |
| `08` macro | índice do botão + eventos | 00432DB0, 0041C730 |
| `09` botões | 6 × 3 bytes. O campo de tamanho vai como `0F`, embora sejam 18 bytes | 004323B0 |
| `0D` | dado `01`: restaura o polling de fábrica; esperar 100 ms | |
| `0E` | dado `01`: restaura a luz de fábrica; esperar 100 ms | |
| `0F` | dado `FF`: restaura tudo; depois reler | |

Ordem do driver ao aplicar tudo (00432350): `09`, `05`, `03`, `04`, `02`, `06`, `07`. Macros (`08`) vão antes dos botões.

### DPI (0041DA30, 0041DAE0)

| Tipo do sensor | Valor gravado | Limites |
|---|---|---|
| padrão (PAW3395) | `dpi / 50 - 1` | 50 a 26000 |
| `11` | até 10000: `dpi / 50`; acima: `200 + (dpi - 10000) / 100` | 50 a 12000 |
| `25` | até 5000: `dpi / 100`; acima: `50 + (dpi - 5000) / 1000` | 100 a 10000 |
| `04` | `dpi / 100` | 100 a 8000 |
| `10`, `12` | `dpi / 100` | 100 a 4800 |
| `35` | `dpi / 100` | 100 a 16000 |

### Luz (00419CE0)

Brilho e velocidade vão de 0 a 4. O AJ179 usa três modos:

| Modo | Nome | Ajustes | Extras |
|---|---|---|---|
| `00` | desligada | nenhum | tamanho 2 |
| `02` | respiração | brilho e velocidade | tamanho `18`: `07` e 7 cores RGB |
| `03` | constante | brilho | tamanho 5: uma cor RGB em `w[7..=9]` |

A tela oficial não deixa escolher cor no AJ179 (00419CE0 só liga brilho e velocidade). As cores enviadas são sempre as
padrão: `FF0000` no modo constante e `FF0000 00FF00 0000FF 00FFFF FFFF00 FF00FF FFFFFF` na respiração.

### Repouso

Opções oficiais em unidades de 10 s: 1, 3, 6, 12, 30, 60, 120 e 180 (10 s a 30 min). Padrão 30 (5 min).

## Códigos dos botões (3 bytes)

Ordem no pacote: esquerdo, direito, meio, voltar, avançar, DPI.
Padrão de fábrica: `10 01 00`, `10 02 00`, `10 04 00`, `10 08 00`, `10 10 00`, `40 01 00`.

| Função | Bytes |
|---|---|
| esquerdo / direito / meio | `10 01 00` / `10 02 00` / `10 04 00` |
| voltar / avançar | `10 08 00` / `10 10 00` |
| rolar para cima / baixo | `20 01 00` / `20 FF 00` |
| rolar para a esquerda / direita | `10 00 F5` / `10 00 F6` |
| três cliques | `30 32 03` |
| tiro rápido | `30 intervalo quantidade` (5..255 ms, 0..255; 0 = enquanto segurar) |
| DPI: próximo em ciclo / + / - | `40 01 00` / `40 02 00` / `40 03 00` |
| luz: trocar efeito / ligar e desligar | `60 04 00` / `60 01 00` |
| desativado | `60 00 00` |
| teclado | `70 modificadores tecla` (só modificador: `70 máscara 00`) |
| multimídia e sistema | `80 baixo alto` (Consumer Usage) |
| macro | `90 (botão \| modo) repetições`; modo `10` até soltar, `40` até clicar, `20` N vezes |

Modificadores: 1 Ctrl, 2 Shift, 4 Alt, 8 Win à esquerda; `10`, `20`, `40`, `80` à direita. A tecla é o código HID.

Consumer Usage: player `0183`, tocar/pausar `00CD`, parar `00B7`, anterior `00B6`, próxima `00B5`, volume + `00E9`,
volume - `00EA`, mudo `00E2`, brilho + `006F`, brilho - `0070`, calculadora `0192`, meu computador `0194`,
navegador `0223`, e-mail `018A`.

Defeito do driver oficial: a configuração do AJ179 liga o botão DPI à função 1, cujo rótulo é "DPI Loop", mas a tela trata
a função 1 como "DPI +" (`40 02 00`) e o ciclo como função 3 (`40 01 00`). Este aplicativo usa `40 01 00` como padrão,
igual ao de fábrica.

## Macro (`08`)

Dados: índice do botão e depois um grupo de 4 bytes por evento: `tipo`, `espera baixa`, `espera alta`, `código`.
A espera é em ms, vale para depois do evento e é no mínimo 1.

| Tipo | Apertar | Soltar | Código |
|---|---|---|---|
| tecla | `30` | `B0` | código HID |
| modificador | `20` | `A0` | máscara de modificador |
| botão do mouse | `10` | `90` | 1 esquerdo, 2 direito, 4 meio |

Até 6 eventos cabem em um pacote (tamanho `4n + 1`). Acima disso os dados são cortados em blocos de 27 bytes, com
`w[3] = (bloco << 4) | total` (o primeiro bloco é 0) e `w[4]` = tamanho do bloco. O total tem 4 bits, então o limite real é 15 blocos,
ou **101 eventos**. O driver oficial aceita 200 na tela e estoura esse campo.

## Nunca enviar

Pacotes de atualização de firmware (00412050, 00412190, 004122D0, 00435650, 00449DE0, 00449E70) e o pacote `52 52`
deixado em 00432FA0. Este aplicativo só monta os comandos listados acima.

## Não confirmado (precisa de um mouse real)

- Se `p[0]` repete o número do comando na resposta. O aplicativo não depende disso.
- O Motion Sync aparece na tela do driver oficial, mas **nunca é enviado ao mouse**; por isso não é oferecido aqui.
- Se o firmware aceita os botões voltar e avançar dentro de macros (o driver oficial só oferece os três principais).
- A posição física do botão DPI.
