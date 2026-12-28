<p align="center">
  <img src="frontend/assets/logo.svg" alt="AJ179 Control" width="96" />
</p>

# AJ179 Control `by Ed Dev`

Configurador desktop leve e não oficial (Rust + Tauri 2 + WebView2) para toda a família **AJAZZ AJ179 e AJ179 V2** no Windows, com suporte aos **três protocolos** conhecidos (novo, antigo e SONiX `0x3151`), modelo 3D interativo, atalho para o GitHub do autor (`eduardomelo-dev`) e modo demonstração.

> **Aviso de validação:** os protocolos foram obtidos por leitura estática dos drivers oficiais e documentação pública de engenharia reversa. O **`AJ179 V2 MAX` (`N625`, `249A:5C2F`, FW `v1.84`)** já foi confirmado na conexão e leitura `ReadInfo` em hardware real; os demais modelos (`N624`, `P179`, `179P` e linha SONiX `0x3151` — `APEX / PRO / V2 TITAN`) estão prontos para validação física. O app aplica travas rígidas de identificação antes de gravar qualquer byte e inclui modo demonstração (`--demo`) e diagnóstico (`--diag`).

## Modelos suportados

| Modelo | Protocolo | VID:PID / `dev_id` | Status |
|---|---|---|---|
| **AJ179 V2 MAX** | Novo | `248A/249A` · `N625` | **Confirmado** (`ReadInfo` real: FW `v1.84`, PAW3311 12K, 1K Hz, bateria `70%`) |
| **AJ179 / AJ179P** | Novo | `248A/249A` · `M179`, `M603`, `P179` | Suportado (validação real pendente) |
| **AJ179P MC** | Novo | `248A/249A` · `179P` | Suportado (validação real pendente) |
| **AJ179 V2** | Novo | `248A/249A` · `N624` | Suportado (validação real pendente) |
| **AJ179 (v1)** | Antigo | `248A:5B2E/5B2F` · `M184` | Suportado (validação real pendente) |
| **AJ179 APEX** | SONiX | `3151:5008` / `5007` / `4026` / `4027` | Experimental (validação real pendente) |
| **AJ179 PRO** | SONiX | `3151:4026` / `4027` / `5008` | Experimental (validação real pendente) |
| **AJ179 V2 TITAN** | SONiX | `3151:5008` / `5007` / `4026` / `4027` | Experimental (validação real pendente) |

## Recursos

- **DPI (PAW3395):** até 6 estágios configuráveis de `50` a `26.000` DPI (passo 50) com cores por estágio.
- **Sensor e energia:** taxa de polling (`125 / 250 / 500 / 1000 Hz`; até `8000 Hz` no firmware novo quando suportado pelo receptor), LOD (`1` ou `2 mm`), debounce, tempo de repouso, linha reta, controle de ondulação, acordar ao mover e apagar luz ao mover.
- **Iluminação:** modos, brilho e velocidade conforme as capacidades de cada firmware.
- **Botões:** remapeamento completo de botões (mouse, DPI, luz, mídia, atalhos do Windows/Office, teclado, tiro rápido, macro ou desativado), sempre garantindo pelo menos um clique esquerdo ativo.
- **Macros:** editor e gravador de macros respeitando o limite real de blocos de cada firmware (`101` eventos no novo, `125` no antigo).
- **Teste de Polling Rate:** medição real via Windows Raw Input (`WM_INPUT`) com gráfico ao vivo, pico, média e intervalo médio.
- **Modelo 3D interativo:** mouse branco procedural em Three.js (`frontend/mouse3d.js`) com ângulos 3/4, Topo, Lado e Sola; clique nos botões no 3D para configurar.
- **Perfis e sistema:** múltiplos perfis em `%LOCALAPPDATA%\AJ179Control\profiles.json`, importar/exportar JSON, Guardião (auto-sync quando suportado), ícone de bateria dinâmico na bandeja do Windows e opção de iniciar com o Windows.
- **Modo demonstração:** botão **Ver demonstração** na tela inicial para testar todas as abas contra o mouse simulado (`src/hardware/sim.rs`) sem precisar de hardware.

## Travas de segurança

- Enumeração HID **estritamente** limitada aos VID/PID documentados da família AJ179 / AJ179 V2:
  - **Protocolo novo:** `248A:5C2E`, `248A:5D2E`, `248A:5E2E` (USB) e `248A:5C2F`, `249A:5C2F` (2.4 GHz), interface `UsagePage 0x0001 / Usage 0x0000`.
  - **Protocolo antigo:** `248A:5B2E` e `248A:5B2F`, Feature Report de 33 bytes (report ID `0x0C`).
  - **Protocolo SONiX:** `3151:5008` (USB), `3151:5007` (2.4 GHz 8K) e `3151:4026`/`4027` (2.4 GHz), interface `UsagePage 0xFFFF`, 65 bytes (report ID `0x05`, checksum BIT7).
- Nunca abre nem envia pacotes para outros mouses (por exemplo `VID 0x3554`), bootloaders ou teclados (`3151:4001`, `3151:4002`).
- Antes de gravar, exige confirmação de identidade do modelo:
  - **Novo:** `dev_id` igual a `M179`, `M603`, `P179` (`AJ179`), `179P` (`AJ179P MC`), `N624` (`AJ179 V2`) ou `N625` (`AJ179 V2 MAX`). Outros IDs (`AJ139`, `AJ159`, `T500` etc.) ficam em somente leitura.
  - **Antigo:** `dev_id` igual a `M184` **e** sensor `0x95` (PAW3395).
  - **SONiX:** bloqueia escrita caso o nome do produto identifique outro modelo não-AJ179 (`AJ159`, `AJ139`, `AJ199`, `AK`, `keyboard`).
- Caso o dispositivo conectado não corresponda, o app entra em **somente leitura** e bloqueia gravações e restauração de fábrica.
- Nenhum comando de atualização de firmware, bootloader ou pareamento existe no código.

## Documentação técnica

- [docs/protocolo-novo.md](docs/protocolo-novo.md) — formato de pacote, comandos, leituras, captura real do `N625` e limites do firmware novo + vetores em [tests/vetores-novo.json](tests/vetores-novo.json).
- [docs/protocolo-antigo.md](docs/protocolo-antigo.md) — feature reports de 33 bytes (ID `0x0C`), status (`0x20`), comandos e limites do firmware antigo + vetores em [tests/vetores-antigo.json](tests/vetores-antigo.json).
- [docs/protocolo-sonix.md](docs/protocolo-sonix.md) — protocolo `VID 0x3151` (65 bytes, Report ID `0x05`, BIT7) para AJ179 APEX / PRO / V2 TITAN.
- [docs/contrato-ui.md](docs/contrato-ui.md) — contrato neutro entre a interface (`frontend/`) e o motor Rust (`src/`).

## Como usar

1. Baixe `aj179-control.exe` na [página de Releases](https://github.com/eduardomelo-dev/aj179-control/releases/latest) (Windows 10/11 com WebView2).
2. Execute o arquivo diretamente (portátil, sem instalador).
   - Se o mouse ainda não estiver conectado, clique em **Ver demonstração** para explorar o app com o mouse simulado.
3. Flags de linha de comando:
   - `--demo` — inicia diretamente no modo demonstração com o mouse simulado.
   - `--diag` — imprime logs, status e bytes crus de identificação (`RawIdentity`) no terminal e encerra (útil para validar um mouse real pela primeira vez).
   - `--minimized` — inicia minimizado na bandeja do sistema.

## Compatibilidade com drivers oficiais e validação isolada

Os protocolos implementados foram conferidos estaticamente contra o pacote oficial da AJAZZ (nenhum instalador oficial foi executado no PC):

| Arquivo oficial | Papel | SHA-256 |
|---|---|---|
| `AJAZZ Driver (X)-1.0.1.4-2024.01.04.exe` | Firmware novo | `90835391F12F2572AF7E324B49CBD9B1348AFE57AD356189D7F6C436DED568BA` |
| `AJAZZ AJ179（AJ179P） Mouse V1.1.1.exe` | Firmware antigo | `F7EEA136C28318055EA2A1EBB2249AE46923D94FC1744FC19BF27C20851E1B05` |
| `Description of Driver versions.png` | Matriz de versões | `9A10729F9D752032E79472991B77EE5BFBE42A6DF02CE78CB75014F70D80E82F` |

- **Validado em ambiente simulado isolado:**
  - Protocolo novo e protocolo antigo contra 100% dos vetores em `tests/vetores-novo.json` e `tests/vetores-antigo.json`.
  - Fluxo completo do `MouseManager` com mouse simulado para os dois firmwares (gravação, leitura, reset de fábrica e trava `write_lock` para dispositivos diferentes).
  - `--diag` executado no host confirmando `Connected=false` (nenhum acesso ao Redragon M917-PRO `VID 0x3554`).
- **Pendente:** teste físico em uma unidade real do **AJAZZ AJ179 / AJ179P** (enumeração real no Windows, resposta do receptor 2.4 GHz, bateria e persistência pós-reinício).

## Como compilar e testar

Pré-requisitos: Rust (toolchain MSVC) no Windows.

```powershell
cargo test
cargo clippy --all-targets
cargo build --release
```

O executável portátil é gerado em `target\release\aj179-control.exe`.

---

Feito por **Ed Dev** (`eduardomelo-dev`). Baseado na arquitetura do M917-PRO Control.
