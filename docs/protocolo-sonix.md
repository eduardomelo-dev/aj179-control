# Protocolo SONiX / `iot_driver` (AJ179 APEX / PRO / V2 TITAN)

Referência compilada a partir das especificações públicas de engenharia reversa do projeto `Aiacos/ajazz-control-center` (`aj_series_opcode_table.md`, `aj_series_device_matrix.md` e `aj_series_protocol.cpp`). **Ainda pendente de validação em hardware físico** nos modelos AJ179 APEX, AJ179 PRO e AJ179 V2 TITAN.

## Dispositivos permitidos (`VID 0x3151`)

| Conexão | VID:PID | Polling máx | Observação |
|---|---|---|---|
| Cabo USB | `3151:5008` | 8000 Hz | AJ179 APEX (e aliases compatíveis) |
| 2.4 GHz 8K | `3151:5007` | 8000 Hz | Receptor/base com telemetria de bateria |
| 2.4 GHz | `3151:4026`, `3151:4027` | 1000 Hz | Receptor 2.4 GHz padrão |

Interface HID selecionada: `UsagePage 0xFFFF`, `OutputReportByteLength >= 65` (priorizando cabo USB, `Usage 0x0002` e `MI_02`).

> **Exclusões de segurança:** PIDs de bootloader (`0x4001`, `0x5024`, `0x5025`), teclados (`0x4002`, `0x4003`, `0x4012`) e outros fabricantes (ex.: `VID 0x3554`) nunca são abertos. Se a string de produto identificar outro modelo não-AJ179 (ex.: `AJ159`, `AJ139`, `AK820`, `keyboard`), o app entra em **somente leitura**.

## Pacote (65 bytes)

| Índice | Conteúdo |
|---|---|
| `pkt[0]` | Report ID `0x05` |
| `pkt[1]` | Opcode (byte 0 do protocolo do fabricante) |
| `pkt[2..64]` | Payload (62 bytes) |
| `pkt[64]` | Checksum **BIT7**: `sum(pkt[1..64]) & 0x7F` (exclui Report ID e o próprio byte 64) |

## Opcodes implementados

| Opcode | Nome | Uso |
|---|---|---|
| `0x80` | `GetRev` | Versão do firmware (`u16 LE` em `body[1..3]`) |
| `0x02` | `SetReset` | Restauração de fábrica |
| `0x04` | `SetReport` | Taxa de polling (`125=0x08`, `250=0x04`, `500=0x02`, `1000=0x01`, `2000=0x84`, `4000=0x82`, `8000=0x81`) |
| `0x07` / `0x87` | `SetLedParam` / `GetLedParam` | Iluminação (brilho `0..6`, velocidade invertida `4 - speed`, branco `#FFFFFF` enviado como `#FAFAFA`) |
| `0x50` | `MouseSetKeyMatrix` | Remapeamento de botão (ação de 4 bytes em `pkt[9..13]`) |
| `0x53` / `0xD3` | `MouseSetOption0` / `Get` | Pacote omnibus (polling, debounce `0..10 ms`, `Motion Sync`, repouso, LOD `1..3 mm`, linha reta) |
| `0x54` / `0xD4` | `MouseSetOption1` / `Get` | Tabela de 8 estágios DPI (`50..42000`, `u16 LE` em `pkt[9..25]` + RGB em `pkt[41..64]`) |

> **Observação sobre o 8º estágio de DPI:** o canal azul da cor do 8º estágio coincide com o byte de checksum `pkt[64]`; o app evita comparar/ler esse byte.

## Bateria (modos sem fio)

No modo com fio (`3151:5008`), o app **não envia** comando de bateria. Nos receptores sem fio (`0x5007`, `0x4026`, `0x4027`), envia `SET_FEATURE` `[0x00, 0xF7, ...]` seguido de `GET_FEATURE` do report `0x05` (65 bytes) após 30 ms. Exemplo real documentado: `05 00 00 64 01 01 01 02` → `100%`.

## Nunca enviar

Comandos de OTA/atualização (`0x40`, `0x41`), bootloader OLED (`0x30`, `0x31`), apagamento de flash (`0x2C`) e anti-features (`0x55`, `0x60`).
