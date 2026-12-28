# Contrato entre a interface e o motor (AJ179 Control)

A interface (`frontend/`) é HTML/JS puro dentro do Tauri 2. O motor (`src/`) é Rust.
A interface **não conhece bytes do mouse**: ela só lê `caps` para saber o que existe e edita um `Profile` neutro.
O mouse tem dois firmwares com protocolos diferentes; o motor traduz o mesmo `Profile` para cada um.

## Transporte

- Interface → motor: `window.__TAURI__.core.invoke('ui_action', { payload })`
- Motor → interface: eventos `state-update` (payload `State`), `hz-update` (payload `HzStats`), `toast` (payload `{ kind: 'ok'|'error'|'info', text }`)
- Janela: comandos `win_minimize`, `win_close`, `win_start_drag`

## State

```ts
type State = {
  status: Status;
  caps: Caps;
  store: { activeProfileId: string; autoGuardEnabled: boolean; closeToTray: boolean; profiles: Profile[] };
  activeProfile: Profile;
  startWithWindows: boolean;
  logs: string[];               // já formatados "[HH:MM:SS] texto"
}

type Status = {
  connected: boolean;           // receptor ou cabo presente no USB
  mouseOnline: boolean;         // o mouse respondeu
  connectionMode: 'usb' | 'wireless' | 'none';
  connectionLabel: string;      // "Cabo USB", "2.4 GHz", "Desconectado"
  deviceName: string;           // "AJ179"
  protocol: 'novo' | 'antigo' | '--';
  batteryPercent: number | null;
  isCharging: boolean;
  firmwareVersion: string;      // "v1.23" ou "--"
  synced: boolean;              // memória do mouse == perfil ativo
  syncMessage: string;
  buttonsKnown: boolean;        // false = o mouse não informa os botões gravados e este app ainda não gravou nenhum
  writeLock: string | null;     // motivo de a gravação estar bloqueada (mostrar aviso) ou null
  demo: boolean;                // true quando está usando o mouse simulado
}

type Caps = {
  dpi: { min: number; max: number; step: number; maxStages: number; splitXY: boolean; colors: boolean };
  pollingRates: number[];                 // ex.: [125, 250, 500, 1000]
  lodMm: number[];                        // ex.: [1, 2]; vazio = não mostrar
  debounce: { min: number; max: number; step: number } | null;     // ms
  sleep: { min: number; max: number; step: number; options: number[] } | null;   // segundos; com options, só esses valores
  toggles: { key: ToggleKey; label: string; hint: string }[];      // só os que o mouse aceita, na ordem de exibição
  light: { effects: { id: string; label: string; color: boolean; speed: boolean; brightness: boolean }[];
           brightness: { min: number; max: number }; speed: { min: number; max: number } } | null;
  buttons: { index: number; label: string; locked?: boolean }[];   // botões físicos, na ordem de exibição
  actions: { group: string; items: { kind: ActionKind; code: string; label: string }[] }[];
  macros: { maxSteps: number; maxMacros: number; mouseButtons: ('left' | 'right' | 'middle' | 'back' | 'forward')[] } | null;
}

type ToggleKey = 'motionSync' | 'rippleControl' | 'angleSnapping' | 'highSpeedMode' | 'scrollReverse' | 'moveWakeup' | 'lightOffOnMove';

type Profile = {
  id: string; name: string;
  pollingRateHz: number;
  activeDpiIndex: number; dpiStageCount: number;
  dpiStages: { x: number; y: number; color: string }[];   // color "#RRGGBB"; sempre maxStages itens
  lodMm: number; debounceMs: number; sleepSeconds: number;
  motionSync: boolean; rippleControl: boolean; angleSnapping: boolean; highSpeedMode: boolean;
  scrollReverse: boolean; moveWakeup: boolean; lightOffOnMove: boolean;
  light: { effect: string; brightness: number; speed: number; color: string };
  buttons: { index: number; action: Action }[];
  macros: Macro[];
}

type ActionKind = 'mouse' | 'dpi' | 'media' | 'system' | 'light' | 'keyboard' | 'fire' | 'macro' | 'off';
type Action = {
  kind: ActionKind;
  code: string;            // ex.: 'left', 'loop', 'volumeUp'; '' quando não se aplica
  mods?: number;           // keyboard: 1 Ctrl, 2 Shift, 4 Alt, 8 Win (soma)
  key?: number;            // keyboard: código HID (Usage Page 0x07), ex.: 0x04 = A; 0 = só modificadores
  count?: number;          // fire: repetições 0..255 (0 = enquanto segurar)
  intervalMs?: number;     // fire: 5..255
  macroId?: string;        // macro
}

type Macro = {
  id: string; name: string;
  loop: { mode: 'count' | 'untilRelease' | 'untilAnyKey'; count: number };   // count 1..255
  steps: Step[];
}
type Step =
  | { t: 'key'; down: boolean; key: number }                 // key = código HID; modificadores usam 0xE0..0xE7
  | { t: 'mouse'; down: boolean; button: 'left' | 'right' | 'middle' | 'back' | 'forward' }
  | { t: 'delay'; ms: number };                              // 1..65535

type HzStats = { active: boolean; currentHz: number; peakHz: number; avgHz: number; avgIntervalMs: number; totalPackets: number; history: number[] };
```

## Ações enviadas pela interface (`payload.action`)

| action | campos | efeito |
|---|---|---|
| `getState` | | pede um `state-update` |
| `applyProfile` | `profile: Profile` | salva e grava no mouse |
| `switchProfile` | `id` | ativa e grava |
| `createProfile` | `name` | copia o perfil ativo |
| `renameProfile` | `id`, `name` | |
| `deleteProfile` | `id` | |
| `exportProfile` | `id` | motor salva um arquivo e responde com `toast` |
| `importProfile` | `json: string` | texto lido pela interface com `<input type="file">` |
| `forceSync` | | regrava o perfil ativo |
| `readFromMouse` | | carrega a memória do mouse no perfil ativo |
| `factoryReset` | | volta o mouse ao padrão de fábrica |
| `startHzTest` / `stopHzTest` / `resetHzTest` | | teste de polling |
| `setSettings` | `autoGuard?`, `closeToTray?`, `startWithWindows?` | |
| `setDemo` | `enabled: boolean` | liga o mouse simulado (sem hardware) |

## Índices de botão (iguais no modelo 3D)

0 esquerdo · 1 direito · 2 scroll (meio) · 3 lateral traseiro (voltar) · 4 lateral dianteiro (avançar) · 5 botão DPI
