# Protocolo do firmware antigo (AJ179 / AJ179P)

Obtido só por leitura estática do driver antigo da AJAZZ (MFC, x86, 32 bits). Nenhum programa dele foi executado.
Os endereços entre parênteses são do executável do driver antigo e servem de prova.
**Nada aqui foi testado em um mouse real.** O que não foi provado está marcado como "Não confirmado".

## 1. Identificação e escolha da interface

| Item | Valor | Prova |
|---|---|---|
| VID | `0x248A` | 0042DBEE |
| PIDs | `0x5B2E` e `0x5B2F` | 0042DC01, 0042DC9B |
| Interface de configuração | `FeatureReportByteLength == 33` e `InputReportByteLength != 33` | 0042DC49, 0042DCDC |
| Interface de avisos | `InputReportByteLength == 33` | 0042DC0F, 0042DCA9 |
| Abertura | `CreateFileW`, leitura e escrita, compartilhamento 3 | enumeração em 0042DAB0 |
| Preferência | se as duas PIDs existirem, o driver envia só para `5B2E` (senão `5B2F`) | 0042DD80, 0042DF40, todos os envios |

- O driver **não** testa UsagePage, Usage nem número de interface (`MI_xx`). Valores: **Não confirmado**. Selecione por VID, PID e tamanhos de report, como o driver faz.
- Qual PID é o cabo e qual é o receptor 2.4G: **Não confirmado**. Trate as duas igual e tente `5B2E` primeiro.

## 2. Formato do pacote

Feature report de **33 bytes** (`HidD_SetFeature` / `HidD_GetFeature`, `push 21h`), **report ID `0x0C`**.

| Byte | Conteúdo |
|---|---|
| 0 | `0C` (report ID) |
| 1 | `01` |
| 2 | comando |
| 3 | `00` |
| 4 | sequência: contador de 8 bits, começa em 1 e soma 1 a cada pacote (00409E78, 00432C3B) |
| 5 | `01` nas gravações; `00` na leitura de status; na macro, `(bloco << 4) \| total_de_blocos` |
| 6 | quantidade de dados válidos a partir do byte 7 |
| 7..32 | dados; o resto é zero |

**Checksum: não existe.** O driver zera o buffer e só grava os campos listados; nenhum comando soma nem calcula nada (por exemplo 004301EE-0043023A, 00430CE2-00430E0C, 00431300-00431389).

- Não há ACK nas gravações: o retorno de `HidD_SetFeature` é ignorado e nenhuma resposta é lida.
- Espera: **60 ms** (`Sleep 0x3C`) depois de cada pacote de gravação (00430268, 00430E12, 00430FBF, 0043103D, 004310BB, 00431139, 004311C9, 0043138F, 004314E0, 0042F508). Na macro há mais 60 ms depois do último bloco (0042F51E).
- Caso lateral do código: se as duas interfaces estiverem abertas e o envio cair no ramo da `5B2F`, o byte 1 vira `00` (00432BD7-00432BE0, 00432E3E-00432E47). Na prática o ramo não é usado. Use `01`.

## 3. Leitura

**Não é possível ler a configuração de volta.** O único pacote de leitura é o status (comando `20`). DPI, polling, cores, botões, macros etc. não têm leitura; o app precisa guardar o próprio perfil e regravar.

### Status (00432C00)

1. `SetFeature`: `0C 01 20 00 seq 00 00` + zeros.
2. Espera 10 ms (00432C73).
3. Preenche o buffer com `FF`, põe `0C` no byte 0 e chama `GetFeature` (33 bytes).
4. Se o byte 6 da resposta for `00`, repete uma vez (00432CA4). Se continuar `00`, ignora.
5. Só aceita se `resp[2] == 0x20` e `resp[3] == 0x00` (00432EBD-00432ECB).

| Byte da resposta | Campo | Prova |
|---|---|---|
| 8..11 | modelo em ASCII: `4D 31 38 34` (`M184`) | 00432ED1-00432EEF |
| 15 (`0x0F`) | sensor: `04`=3104, `25`=3325, `27`=3327, `12`=3212, `11`=3311, `35`=3335, `60`=3360, `70`=3370, `89`=3389, `95`=3395, `99`=3399 | 00432F6A-004330E7 |
| 18 (`0x12`) | bateria em % | 00433203-00433207 |
| 19 (`0x13`) | `01` carregando; `02` carga completa (o driver mostra 100%); outro = sem carregar | 0043320D-00433244 |
| 21 (`0x15`) | diferente de zero = mouse ligado/conectado (inferência forte: libera a tela; há o texto "Mouse is offline") | 00432EF1-00432F2D |

- **Versão do firmware: o driver não lê.** Nenhum campo dela foi encontrado.
- O driver só libera a gravação depois de ver `M184` **e** byte 21 diferente de zero (00432ED1-00432F2D; `Aplicar` testa a mesma variável em 0041D25F). O app deve exigir o mesmo, mais sensor `0x95`.

## 4. Gravação

### Ordem ao aplicar (0041D230)

1. Botões: um pacote `04` por botão (0042FF20).
2. Sensor e luz, nesta ordem: `05`, `06`, `07`, `09`, `0A`, `08` (004302A0; envios em 00430CCF, 00430E2E, 00430FD7, 00431055, 004310D3, 00431155).
3. Energia `0B` (004311F0).
4. Acordar ao mover `0C` (004313B0).
5. Dados de macro `0E` (0042F170).

O driver só envia o que mudou. O app pode enviar tudo, respeitando as esperas.

### Comandos

| Cmd | Função | Byte 5 | Byte 6 | Dados (a partir do byte 7) | Prova |
|---|---|---|---|---|---|
| `04` | botão | `01` | `04` | índice do botão, 3 bytes do código | 004301DB-00430268 |
| `05` | DPI | `01` | `12` | ver abaixo | 00430464-0043065D, 00430CE2-00430E12 |
| `06` | cores dos estágios | `01` | `18` | 8 × (R, G, B) | 0043067B-00430787, 00430E41-00430FBF |
| `07` | polling | `01` | `01` | código | 0043034B-00430380, 00430FEA |
| `08` | iluminação | `01` | L (varia) | modo, (brilho/velocidade), extras | 0043081A-00430C69, 00431155-004311C7 |
| `09` | LOD | `01` | `02` | `01` ou `02`, `00` | 004303D8, 00431068 |
| `0A` | debounce | `01` | `01` | milissegundos | 00430449, 004310E6 |
| `0B` | energia | `01` | `02` | minutos, apagar luz ao mover (0/1) | 004311F0-00431389 |
| `0C` | acordar ao mover | `01` | `01` | 0/1 | 00431470-004314E0 |
| `0E` | dados de macro | bloco | tamanho | índice da macro, 25 bytes | 0042F450-0042F508 |
| `0F` | **restaurar fábrica** | `01` | `01` | `FF` | 00432B10-00432BEA |
| `20` | ler status | `00` | `00` | nada | 00432C00 |

Essa lista é completa: são todos os pontos que chamam `HidD_SetFeature`. O driver não usa `WriteFile` para o HID.

### Polling (`07`)

`1000 Hz = 01`, `500 Hz = 02`, `250 Hz = 04`, `125 Hz = 08`. Padrão: 1000 Hz (índice 3). Prova: 0043034B-00430380, 0041AF7A-0041AFE7.

### DPI (`05`)

| Byte | Conteúdo |
|---|---|
| 7 | `((estágio_atual_base0 + 1) << 4) \| quantidade_de_estágios_ligados` |
| 8 | máscara dos estágios ligados (bit 0 = estágio 1) |
| 9..20 | 6 estágios, 16 bits little-endian cada: **índice = DPI/50 - 1** |
| 21..24 | zeros |

- PAW3395: de 50 a 26000, passo 50, 520 valores (004099C9-00409A3B, 0042E929).
- Um valor por estágio; não há X/Y separado. Máximo de 6 estágios enviados.
- A quantidade é o número de bits ligados na máscara (0043048E-0043053A).
- Padrão: 400, 800, 1200, 1600, 2400, 3200; máscara `3F`; atual = 2º estágio, 800 (0043EA9B, 0043EC6D, 0043EC95).

### Cores dos estágios (`06`)

8 cores R, G, B (o driver guarda `COLORREF`, o byte baixo é R). Padrão: `FF0000, 00FF00, 0000FF, 00FFFF, FFFF00, FF00FF, FFFFFF, FFFFFF` (0043EC9C-0043ECE2).

### Iluminação (`08`)

Byte 7 = modo. Byte 8 = `((brilho + 1) << 4) \| (velocidade + 1)`, com brilho 0..3 (valores 1..4) e velocidade 0..2 (valores 1..3). O driver guarda brilho e velocidade separados por modo (00413E10, 004142AE, 0042B1F7, 0042B250).

| Modo | Nome na tela | L (byte 6) | Extras | Prova |
|---|---|---|---|---|
| 0 | None (desligada) | `02` | nenhum | 00430C69 |
| 1 | Colorful Streaming | `03` | byte 9 = direção (padrão 1) | 00430874 |
| 2 | Breathing | `3n+3` | byte 9 = n cores, depois n × RGB (n até 7) | 0043081A-00430C69 |
| 3 | Steady | `05` | RGB nos bytes 9..11 | 00430A9E |
| 4 | Neon | `02` | nenhum | 00430C69 |
| 5 | Snake | `02` | nenhum | 00430C69 |
| 6 | Colorful Steady | `17` | 7 posições RGB nos bytes 9..29 (não escolhida = zeros) | 00430ADE |
| 7 | Flicker | `08` | 2 posições RGB nos bytes 9..14 | 00430C0A |
| 8 | Stars Twinkle | `02` | nenhum | 00430C69 |
| 9 | Wave | `02` | nenhum | 00430C69 |

Os nomes vêm da ordem do menu (00460400, tabela 0062032C) e batem com a forma dos parâmetros de cada modo. O valor de direção diferente de 1: **Não confirmado**.

### LOD, debounce, energia

- LOD (`09`): `01` = 1 mm, `02` = 2 mm. Padrão 2 mm (0043E0E0, 0043F060).
- Debounce (`0A`): 0 a 30 ms de 2 em 2. Padrão 12 (004185F5, 0041BEAA, 0043E0FE).
- Energia (`0B`): desligar após 3 a 10 minutos (padrão 5) e "apagar a luz ao mover" 0/1 (00444040-00444074).
- Acordar ao mover (`0C`): 0/1, padrão 0 (0043F1C0).

### O que não existe no firmware antigo

- **Angle snapping**: o driver guarda no perfil, mas **nunca envia** (00429A41, 0042B07A). O mesmo vale para `LiftDetectionValue`.
- **Ripple control** e **motion sync**: sem comando e sem texto.
- **Modos de energia** (Power Saving, Office, Gaming, E-sport): só há textos; nenhum comando próprio foi encontrado. **Não confirmado** se são rótulos dos tempos.
- Velocidade do ponteiro, rolagem e clique duplo são ajustes do Windows, não vão para o mouse.

## 5. Modelo, firmware, bateria, ligado

Tudo pelo comando `20` (seção 3). Modelo `M184` + sensor no byte 15; bateria no byte 18; carga no byte 19; ligado no byte 21; firmware não é lido.

## 6. Avisos espontâneos

Na interface de avisos, `ReadFile` de 33 bytes (leitores 0042E180 e 0042E4C0). Só um formato é tratado (0042E3A9-0042E3FF):

| Byte | Conteúdo |
|---|---|
| 0 | `05` |
| 1 | `06` |
| 3 | polling atual: `08`=125, `04`=250, `02`=500, outro=1000 |
| 4 | estágio de DPI atual, começando em 1 |

Ignore qualquer outro report. Aviso espontâneo de bateria ou desconexão: não encontrado.

## 7. Botões e macros

### Índices no comando `04`

| Índice | Botão | Padrão |
|---|---|---|
| 0 | esquerdo | `10 01 00` |
| 1 | direito | `10 02 00` |
| 2 | meio | `10 04 00` |
| 3 | voltar | `10 08 00` |
| 4 | avançar | `10 10 00` |

Ordem de envio provada em 0042FFD7-004300C8 e 0042F675-0042F6B6 (troca dos itens 3 e 4 em relação à tela); padrões em 0043E1A2-0043E3F4. O botão de DPI não é configurável neste driver (só 5 botões).

**Regra do driver:** pelo menos um botão precisa continuar como `10 01` (clique esquerdo); senão ele força `10 01 00` (0041E672-0041E6D8). O app deve fazer o mesmo.

### Códigos (3 bytes)

| Função | Bytes | Prova |
|---|---|---|
| Desativado | `00 00 00` | tabela do menu 620357/620347/620337, item 16 |
| Clique esquerdo / direito / meio | `10 01 00` / `10 02 00` / `10 04 00` | idem, itens 1 a 3 |
| Avançar / Voltar | `10 10 00` / `10 08 00` | idem, itens 4 e 5 |
| Três cliques | `30 32 03` (intervalo 50, 3 vezes) | item 8 |
| Fire key | `30 ii nn`: `ii` = intervalo (tela: 5 a 255), `nn` = repetições (0 = enquanto segurar) | 0044F6B6-0044F6FD |
| Trocar efeito de luz | `60 04 00` | item 14 |
| DPI+ / DPI- / DPI loop | `40 02 00` / `40 03 00` / `40 01 00` | 00464EC8-00464EE5, tabelas 620377/620373 |
| DPI lock (travar em 200..1200, passo 100) | `50 nn 00`, `nn` = 01..0B | 004644C2-004644DC, textos em 00406192-0040623C |
| Teclado (tecla ou combinação) | `70 mm kk`: `mm` bits Ctrl=01, Shift=02, Alt=04, Win=08; `kk` = usage HID | 00437C00-00437CBC, 00437F13-00437F20, tabela 620220 |
| Multimídia | `80 lo hi` (usage Consumer) | 004660AC-004660D3 |
| Macro | `90 mc rr` (ver abaixo) | 0042F11E-0042F14A |

Multimídia: Media player `80 83 01`, faixa anterior `80 B6 00`, próxima `80 B5 00`, parar `80 B7 00`, tocar/pausar `80 CD 00`, mudo `80 E2 00`, volume+ `80 E9 00`, volume- `80 EA 00`, e-mail `80 8A 01`, calculadora `80 92 01`.

Office (00466B9C-00466BC3): copiar `70 01 06`, colar `70 01 19`, recortar `70 01 1B`, selecionar tudo `70 01 04`, novo `70 01 11`, salvar `70 01 16`, imprimir `70 01 13`, abrir `70 08 08` (é o que o driver envia, embora seja Win+E), desfazer `70 01 1D`.

Janelas (0046864C-00468673): Meu computador `80 94 01`, fechar janela `70 04 3D`, área de trabalho `70 08 07`, executar `70 08 15`, minimizar `70 08 51`, maximizar `70 08 52`.

O menu "Profile Cycle / Up / Down" (códigos `10`, `11`, `12` no primeiro byte) existe no código, mas a mensagem que o abriria nunca é enviada. **Não confirmado**; não ofereça.

### Macro

**Botão** (comando `04`): `90`, `(modo << 4) | id`, repetições.

- `id`: o driver numera as macros 1, 2, 3... na ordem dos botões (0042ECF0).
- `modo`: `1` = repetir até soltar; `4` = repetir até apertar uma tecla; `2` = número fixo de vezes (00455FD6-00455FF8, 00457350-0045738D, controles 7EF/7F0/7F1 em 00444796-004447DA). A ligação de 1 e 4 com os textos é inferência pela ordem dos botões de opção.
- Terceiro byte: repetições se `modo = 2`, senão `00`.

**Dados** (comando `0E`), enviados depois dos botões:

| Byte | Conteúdo |
|---|---|
| 5 | `(bloco << 4) \| total_de_blocos` (bloco começa em 0) |
| 6 | se o que falta for até 25: `falta + 1`; senão `1A` |
| 7 | id da macro |
| 8..32 | 25 bytes dos eventos (bytes `25*bloco` em diante; o resto zero) |

`total_de_blocos = teto(n * 3 / 25)`, no mínimo 1, com `n` = número de eventos (0042F3F8-0042F443).

**Cada evento tem 3 bytes** (0042F260-0042F340):

| Byte | Conteúdo |
|---|---|
| 0 | bit 7: `1` = soltar, `0` = apertar (004562E5-004562EC); bits 4..6: tipo; bits 0..3: bits 8..11 da pausa |
| 1 | bits 0..7 da pausa |
| 2 | código |

A pausa é o tempo **depois** do evento, em ms, máximo `0xFFF` (4095).

| Tipo (byte 0 & 0x70) | Significado | Código |
|---|---|---|
| `30` | tecla comum | usage HID |
| `20` | modificador | máscara: LCtrl `01`, LShift `02`, LAlt `04`, LWin `08`, RCtrl `10`, RShift `20`, RAlt `40`, RWin `80` |
| `10` | botão do mouse | `01` esquerdo, `02` direito, `04` meio, `08` X1, `10` X2 |
| `40` | movimento X | deslocamento (1 byte) |
| `50` | movimento Y | deslocamento (1 byte) |
| `60` | roda | deslocamento (1 byte) |

**Limites:** o editor aceita até 168 eventos (00456388), mas acima de 125 eventos o total de blocos passa de 15 e não cabe nos 4 bits do byte 5 (defeito do driver). **O app deve limitar a 125 eventos.** Aceitação desse tamanho pelo firmware: **Não confirmado**.

## 8. Valores que a tela oficial oferece

| Ajuste | Valores |
|---|---|
| Polling | 125, 250, 500, 1000 Hz |
| DPI | 6 estágios, ligáveis por máscara; 50 a 26000, passo 50 |
| Cores de DPI | 8 cores de 24 bits |
| LOD | 1 ou 2 mm |
| Debounce | 0 a 30 ms, passo 2 |
| Desligamento | 3 a 10 min |
| Acordar ao mover / apagar luz ao mover | liga/desliga |
| Luz | 10 modos; brilho 1 a 4; velocidade 1 a 3 |
| Fire key | intervalo 5 a 255, repetições 0 a 255 |
| Perfis | até 5, guardados só no PC |

## 9. O que nunca enviar

- **Nenhum comando fora de `04`..`0C`, `0E`, `0F`, `20`**, nenhum outro report ID e nenhum `WriteFile`/output report. O efeito dos outros comandos é desconhecido (pode haver bootloader ou pareamento no firmware).
- Este driver **não contém** atualização de firmware, entrada em bootloader nem pareamento.
- **`0F` apaga a configuração** (`0C 01 0F 00 seq 01 01 FF` + zeros). O driver só envia após confirmação do usuário (004188A8) e depois regrava o perfil padrão. No app, só por ação explícita com confirmação.
- Nunca envie nada se VID/PID, `M184` e sensor `0x95` não conferirem.
- Nunca envie o protocolo novo (report ID `00`) para este mouse, nem este para o mouse de firmware novo.

## 10. Firmware antigo ou novo?

O driver antigo não lê versão de firmware. A diferença está na identificação USB e na interface (comparação com `docs/protocolo-novo.md`, feito sobre o driver novo):

| | Antigo (este documento) | Novo |
|---|---|---|
| PIDs | `5B2E`, `5B2F` | `5C2E`, `5D2E`, `5E2E`, `5C2F` (ver o outro documento) |
| Transporte | feature report de 33 bytes, ID `0C`, sem checksum | output/input report, ID `00`, com checksum |
| Modelo | `M184` | `M179` / `M603` |

Regra para o app: PID `5B2E`/`5B2F` com interface de feature report de 33 bytes = antigo; confirme com o comando `20` (`M184`, sensor `95`, ligado) antes da primeira gravação. PID desconhecida = não grave nada. Se duas revisões de firmware antigo se comportam de forma diferente: **Não confirmado** (não há como ler a versão).

## Não confirmado

1. UsagePage, Usage e `MI_xx` da interface.
2. Qual PID é cabo e qual é 2.4G, e se o `GetFeature` de status funciona igual nas duas.
3. Versão de firmware (o driver não lê).
4. Byte 21 do status = "mouse ligado" (inferência forte).
5. Ligação dos modos de macro `1` e `4` com "até soltar" e "até apertar".
6. Valores de direção da luz além de 1 (modo 1).
7. Tamanho máximo de macro aceito pelo firmware.
8. Modos de energia nomeados e menu "Profile Cycle".
9. Se o firmware rejeita valores fora dos limites da tela (envie só os da seção 8).
10. Se o byte de sequência é verificado pelo mouse (o driver sempre incrementa).
11. Comportamento em um mouse real: nada foi testado.
