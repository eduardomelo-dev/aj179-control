// Estado de mentira para abrir a interface num navegador comum (fora do Tauri).
// ?estado=desconectado|repouso|bloqueado|demo|sem-botoes troca o cenário.
const items = (kind, list) => list.map(([code, label]) => ({ kind, code, label }));

const caps = {
  dpi: { min: 50, max: 26000, step: 50, maxStages: 6, splitXY: true, colors: true },
  pollingRates: [125, 250, 500, 1000],
  lodMm: [1, 2],
  debounce: { min: 0, max: 30, step: 1 },
  sleep: { min: 10, max: 1800, step: 10, options: [10, 30, 60, 120, 300, 600, 1200, 1800] },
  toggles: [
    { key: 'motionSync', label: 'Motion Sync', hint: 'Alinha o sensor ao polling' },
    { key: 'rippleControl', label: 'Ripple Control', hint: 'Suaviza tremores em DPI alto' },
    { key: 'angleSnapping', label: 'Angle Snapping', hint: 'Endireita linhas retas' },
    { key: 'highSpeedMode', label: 'Modo alta velocidade', hint: 'Gasta mais bateria' },
    { key: 'scrollReverse', label: 'Inverter rolagem', hint: 'Roda ao contrário' },
    { key: 'moveWakeup', label: 'Acordar ao mover', hint: 'Sai do repouso sem clicar' },
    { key: 'lightOffOnMove', label: 'Apagar luz ao mover', hint: 'Economiza bateria' },
  ],
  light: {
    effects: [
      { id: 'off', label: 'Desligada', color: false, speed: false, brightness: false },
      { id: 'static', label: 'Fixa', color: false, speed: false, brightness: true },
      { id: 'breathing', label: 'Respiração', color: false, speed: true, brightness: true },
      { id: 'neon', label: 'Neon', color: false, speed: true, brightness: true },
      { id: 'wave', label: 'Onda', color: false, speed: true, brightness: true },
      { id: 'dpi', label: 'Cor do DPI', color: false, speed: false, brightness: true },
    ],
    brightness: { min: 0, max: 4 }, speed: { min: 0, max: 4 },
  },
  buttons: [
    { index: 0, label: 'Esquerdo', locked: true }, { index: 1, label: 'Direito' }, { index: 2, label: 'Clique da roda' },
    { index: 4, label: 'Lateral dianteiro' }, { index: 3, label: 'Lateral traseiro' }, { index: 5, label: 'Botão DPI' },
  ],
  actions: [
    { group: 'Mouse', items: items('mouse', [['left', 'Clique esquerdo'], ['right', 'Clique direito'], ['middle', 'Clique do meio'], ['back', 'Voltar'], ['forward', 'Avançar']]) },
    { group: 'DPI', items: items('dpi', [['loop', 'Alternar DPI'], ['up', 'Aumentar DPI'], ['down', 'Diminuir DPI']]) },
    { group: 'Mídia', items: items('media', [['playPause', 'Tocar ou pausar'], ['volumeUp', 'Aumentar volume'], ['volumeDown', 'Diminuir volume'], ['mute', 'Mudo']]) },
    { group: 'Avançado', items: [{ kind: 'keyboard', code: '', label: 'Atalho de teclado' }, { kind: 'fire', code: '', label: 'Tiro rápido' }, { kind: 'macro', code: '', label: 'Macro' }, { kind: 'off', code: '', label: 'Desativado' }] },
  ],
  macros: { maxSteps: 70, maxMacros: 8, mouseButtons: ['left', 'right', 'middle'] },
};

const colors = ['#ff2d20', '#19c3ff', '#35d07f', '#ffd400', '#b03cff', '#ffffff'];
const action = (kind, code, extra) => ({ kind, code, ...extra });
const makeProfile = (id, name) => ({
  id, name, pollingRateHz: 1000, activeDpiIndex: 1, dpiStageCount: 4,
  dpiStages: [400, 800, 1600, 3200, 6400, 26000].map((v, i) => ({ x: v, y: v, color: colors[i] })),
  lodMm: 1, debounceMs: 8, sleepSeconds: 300,
  motionSync: true, rippleControl: false, angleSnapping: false, highSpeedMode: false, scrollReverse: false, moveWakeup: true, lightOffOnMove: false,
  light: { effect: 'breathing', brightness: 3, speed: 2, color: '#ff2d20' },
  buttons: [
    { index: 0, action: action('mouse', 'left') }, { index: 1, action: action('mouse', 'right') }, { index: 2, action: action('mouse', 'middle') },
    { index: 3, action: action('keyboard', '', { mods: 3, key: 6 }) }, { index: 4, action: action('macro', '', { macroId: 'm1' }) }, { index: 5, action: action('dpi', 'loop') },
  ],
  macros: [{ id: 'm1', name: 'Recarregar e agachar', loop: { mode: 'count', count: 1 }, steps: [
    { t: 'key', down: true, key: 21 }, { t: 'delay', ms: 45 }, { t: 'key', down: false, key: 21 }, { t: 'delay', ms: 120 },
    { t: 'key', down: true, key: 224 }, { t: 'mouse', down: true, button: 'left' }, { t: 'mouse', down: false, button: 'left' }, { t: 'key', down: false, key: 224 },
  ] }],
});

export function createState(scenario) {
  const profiles = [makeProfile('p1', 'Padrão'), makeProfile('p2', 'FPS competitivo')];
  const state = {
    status: { connected: true, mouseOnline: true, connectionMode: 'wireless', connectionLabel: '2.4 GHz', deviceName: 'AJ179', protocol: 'novo',
      batteryPercent: 82, isCharging: false, firmwareVersion: 'v1.23', synced: true, syncMessage: 'Mouse igual ao perfil', writeLock: null, demo: false, buttonsKnown: true },
    caps: structuredClone(caps),
    store: { activeProfileId: 'p1', autoGuardEnabled: true, closeToTray: true, profiles },
    activeProfile: profiles[0],
    startWithWindows: false,
    logs: ['[21:14:02] Receptor 2.4 GHz encontrado', '[21:14:02] Mouse respondeu (firmware v1.23)', '[21:14:03] Perfil "Padrão" gravado'],
  };
  const st = state.status;
  if (scenario === 'desconectado') Object.assign(st, { connected: false, mouseOnline: false, connectionMode: 'none', connectionLabel: 'Desconectado', protocol: '--', batteryPercent: null, firmwareVersion: '--', synced: false, syncMessage: 'Aguardando o mouse' });
  if (scenario === 'repouso') Object.assign(st, { mouseOnline: false, batteryPercent: null, synced: false, syncMessage: 'Sem resposta do mouse' });
  if (scenario === 'bloqueado') Object.assign(st, { writeLock: 'Este firmware ainda não foi reconhecido, então o app não grava nada nele.', syncMessage: 'Gravação desligada' });
  if (scenario === 'sem-botoes') st.buttonsKnown = false;
  if (scenario === 'demo') Object.assign(st, { demo: true, connectionLabel: 'Mouse simulado', syncMessage: 'Demonstração: nada é gravado' });
  return state;
}

// Imita o motor o bastante para clicar pela interface.
export function createDemo(scenario, { onState, onHz, toast }) {
  let state = createState(scenario), timer = 0, history = [], packets = 0;
  const emit = () => {
    state.activeProfile = state.store.profiles.find(p => p.id === state.store.activeProfileId);
    onState(structuredClone(state));
  };
  const stop = () => { clearInterval(timer); timer = 0; };
  return {
    handle(m) {
      const list = state.store.profiles;
      const found = list.find(p => p.id === m.id);
      switch (m.action) {
        case 'applyProfile': list[list.findIndex(p => p.id === m.profile.id)] = m.profile; break;
        case 'switchProfile': state.store.activeProfileId = m.id; break;
        case 'createProfile': list.push({ ...structuredClone(state.activeProfile), id: 'p' + Date.now(), name: m.name }); break;
        case 'renameProfile': found.name = m.name; break;
        case 'deleteProfile':
          state.store.profiles = list.filter(p => p.id !== m.id);
          if (state.store.activeProfileId === m.id) state.store.activeProfileId = state.store.profiles[0].id;
          break;
        case 'setSettings':
          if ('autoGuard' in m) state.store.autoGuardEnabled = m.autoGuard;
          if ('closeToTray' in m) state.store.closeToTray = m.closeToTray;
          if ('startWithWindows' in m) state.startWithWindows = m.startWithWindows;
          break;
        case 'setDemo': state = createState(m.enabled ? 'demo' : 'desconectado'); break;
        case 'startHzTest':
          stop();
          timer = setInterval(() => {
            const target = state.activeProfile.pollingRateHz;
            const now = Math.round(target * (.93 + Math.random() * .09));
            history = [...history, now].slice(-80); packets += now / 10 | 0;
            const avg = Math.round(history.reduce((a, b) => a + b, 0) / history.length);
            onHz({ active: true, currentHz: now, peakHz: Math.max(...history), avgHz: avg, avgIntervalMs: 1000 / avg, totalPackets: packets, history });
          }, 100);
          return;
        case 'stopHzTest': stop(); return;
        case 'resetHzTest': history = []; packets = 0; return;
        case 'exportProfile': case 'importProfile': case 'forceSync': case 'readFromMouse': case 'factoryReset':
          toast('info', 'Na demonstração nada é gravado.'); break;
      }
      emit();
    },
  };
}
