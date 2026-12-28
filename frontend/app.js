// Interface do AJ179 Control. Fala com o motor só pelo contrato em docs/contrato-ui.md.
const $ = id => document.getElementById(id);
const TAURI = window.__TAURI__?.core ? window.__TAURI__ : null;
const SAVE_DELAY = 350;   // espera antes de gravar no mouse
const GRACE = 1500;       // depois de gravar, ignora estado atrasado do motor
const DEFAULTS = [['mouse', 'left'], ['mouse', 'right'], ['mouse', 'middle'], ['mouse', 'back'], ['mouse', 'forward'], ['dpi', 'loop']];
const TOGGLE_TABS = ['dpi', 'sensor', 'light', 'buttons', 'macros', 'hz', 'profiles'];
const MOUSE_NAMES = { left: 'Clique esquerdo', right: 'Clique direito', middle: 'Clique do meio', back: 'Voltar', forward: 'Avançar' };
const SWATCHES = ['#ff2d20', '#ff8a00', '#ffd400', '#35d07f', '#19c3ff', '#3c5bff', '#b03cff', '#ffffff'];

/* ── Estado ── */
let S = null;          // State do motor
let draft = null;      // Profile em edição
let dirty = false, saveTimer = 0, graceUntil = 0, graceTimer = 0, held = false;
let tab = 'dpi', angle = 'iso', selBtn = null, linkXY = true;
let capture = null;    // { target: 'button'|'step', index, mods }
let rec = null;        // gravação de macro
let macroId = null, stepSel = null, delayMode = 'real', fixedDelay = 50;
let hz = { active: false, currentHz: 0, peakHz: 0, avgHz: 0, avgIntervalMs: 0, totalPackets: 0, history: [] };
let viewer = null, demo = null, lastLed = '', layoutMap = null;

/* ── Ponte ── */
function post(payload) {
  if (TAURI) {
    TAURI.core.invoke('ui_action', { payload }).catch(err => toast('error', 'O motor não respondeu: ' + err));
  } else demo?.handle(structuredClone(payload));
}
const win = cmd => TAURI?.core.invoke(cmd).catch(() => {});

/* ── DOM: cria elementos sem HTML em texto e atualiza no lugar ── */
function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v === false || v === null || v === undefined) continue;
    el.setAttribute(k, v === true ? '' : v);
  }
  el.append(...kids.flat().filter(k => k !== null && k !== undefined && k !== false));
  return el;
}
// Mantém os nós existentes: foco, select aberto e rolagem sobrevivem ao state-update.
function morph(old, neu) {
  if (old.nodeName !== neu.nodeName || old.type !== neu.type) { old.replaceWith(neu); return; }
  if (old.nodeType === 3) { if (old.nodeValue !== neu.nodeValue) old.nodeValue = neu.nodeValue; return; }
  for (const a of [...old.attributes]) if (!neu.hasAttribute(a.name)) old.removeAttribute(a.name);
  for (const a of neu.attributes) if (old.getAttribute(a.name) !== a.value) old.setAttribute(a.name, a.value);
  morphKids(old, [...neu.childNodes]);
}
function morphKids(parent, kids) {
  const olds = [...parent.childNodes];
  kids.forEach((k, i) => olds[i] ? morph(olds[i], k) : parent.append(k));
  olds.slice(kids.length).forEach(n => n.remove());
}
function syncFields(root) {
  for (const el of root.querySelectorAll('input, select')) {
    if (el === document.activeElement) continue;
    if (el.tagName === 'SELECT') { if (el.dataset.value !== undefined) el.value = el.dataset.value; }
    else if (el.type === 'checkbox') el.checked = el.hasAttribute('checked');
    else if (el.hasAttribute('value')) el.value = el.getAttribute('value');
  }
}
const locked = () => !!S?.status.writeLock;
function paint(el, kids) {
  const box = h('div', null, kids);
  if (locked()) box.querySelectorAll('button, input, select').forEach(c => { if (!('free' in c.dataset)) c.setAttribute('disabled', ''); });
  morphKids(el, [...box.childNodes]);
  syncFields(el);
}

/* ── Cor do LED ── */
function luminance(hex) {
  const n = parseInt(hex.slice(1), 16);
  const c = [n >> 16 & 255, n >> 8 & 255, n & 255].map(v => { v /= 255; return v <= .03928 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4; });
  return .2126 * c[0] + .7152 * c[1] + .0722 * c[2];
}
const safeColor = c => /^#[0-9a-f]{6}$/i.test(c) ? c : '#ffffff';
function visibleColor(hex) {
  let c = safeColor(hex);
  for (let i = 0; i < 12 && luminance(c) < .16; i++) {
    const n = parseInt(c.slice(1), 16);
    c = '#' + [n >> 16 & 255, n >> 8 & 255, n & 255].map(v => Math.round(v + (255 - v) * .18).toString(16).padStart(2, '0')).join('');
  }
  return c;
}
function applyLed() {
  const c = safeColor(draft?.dpiStages[draft.activeDpiIndex]?.color);
  if (c === lastLed) return;
  lastLed = c;
  document.documentElement.style.setProperty('--led', c);
  document.documentElement.style.setProperty('--led-line', visibleColor(c));
  viewer?.setLed?.(c);
  drawChart();
}

/* ── Salvamento automático ── */
function setSave() {
  const el = $('saveState');
  el.classList.toggle('saving', dirty && !locked());
  el.classList.toggle('locked', locked());
  $('saveText').textContent = locked() ? 'Só leitura' : dirty ? 'Salvando' : 'Salvo';
}
function markDirty(delay = 0) {
  if (locked()) return;
  dirty = true;
  clearTimeout(saveTimer);
  saveTimer = setTimeout(flush, Math.max(SAVE_DELAY, delay));
  render();
}
function flush() {
  clearTimeout(saveTimer);
  if (!dirty || !draft || rec) return;
  dirty = false;
  graceUntil = Date.now() + GRACE;
  held = false;
  clearTimeout(graceTimer);
  graceTimer = setTimeout(adopt, GRACE);
  post({ action: 'applyProfile', profile: draft });
  setSave();
}
// Fim do prazo: se chegou estado enquanto a gente ignorava, ele passa a valer.
function adopt() {
  if (!held || dirty || rec) return;
  held = false;
  draft = structuredClone(S.activeProfile);
  render();
}
function onState(next) {
  S = next;
  const changed = !draft || draft.id !== S.activeProfile.id;
  if (changed) { clearTimeout(saveTimer); dirty = false; rec = null; capture = null; macroId = null; stepSel = null; }
  held = !changed && (dirty || !!rec || Date.now() < graceUntil);
  if (!held) draft = structuredClone(S.activeProfile);
  render();
}

/* ── Renderização ── */
function render() {
  if (!S || !draft) return;
  renderChrome();
  ({ dpi: renderDpi, sensor: renderSensor, light: renderLight, buttons: renderButtons, macros: renderMacros, hz: renderHz, profiles: renderProfiles })[tab]();
}

function renderChrome() {
  const st = S.status, caps = S.caps;
  const off = !st.connected && !st.demo;
  const asleep = st.connected && !st.mouseOnline;
  $('demoTag').hidden = !st.demo;
  $('deviceName').textContent = 'Ajazz ' + st.deviceName;
  $('connBadge').className = 'conn-badge ' + (st.mouseOnline ? 'online' : asleep ? 'sleep' : '');
  $('connLabel').textContent = asleep ? 'Em repouso' : st.connectionLabel;

  const pct = st.mouseOnline && st.batteryPercent !== null && st.batteryPercent !== undefined ? Math.max(0, Math.min(100, Math.round(st.batteryPercent))) : null;
  const level = pct === null || st.isCharging ? '' : pct <= 15 ? 'crit' : pct <= 30 ? 'low' : '';
  $('batTop').className = 'bat-pill ' + (pct === null ? 'off' : level);
  $('batTopFill').style.width = (pct ?? 0) + '%';
  $('batTopPct').textContent = pct === null ? '—' : pct + '%';
  $('batTop').setAttribute('aria-label', pct === null ? 'Bateria sem leitura' : `Bateria ${pct}%`);
  $('batPct').textContent = pct === null ? '—' : pct + '%';
  $('batPct').className = 'tel-val num ' + level;
  $('batSub').textContent = pct === null ? 'sem leitura' : st.isCharging ? 'carregando' : level === 'crit' ? 'carregue agora' : level === 'low' ? 'bateria baixa' : st.connectionMode === 'usb' ? 'no cabo' : 'sem fio';

  const stage = draft.dpiStages[draft.activeDpiIndex];
  $('liveDpi').textContent = off ? '—' : stage.x;
  $('liveStage').textContent = off ? 'Estágio —' : `Estágio ${draft.activeDpiIndex + 1} de ${draft.dpiStageCount}`;
  $('liveHz').textContent = off ? '—' : draft.pollingRateHz + ' Hz';
  $('fwVer').textContent = 'FW ' + st.firmwareVersion.replace('--', '—');
  $('syncMsg').textContent = st.syncMessage;
  $('syncMsg').title = st.syncMessage;
  $('syncBtn').disabled = locked() || off || asleep;
  $('stage').classList.toggle('off', off);

  paint($('profileSelect'), S.store.profiles.map(p => h('option', { value: p.id }, p.name)));
  $('profileSelect').dataset.value = S.store.activeProfileId;
  if (document.activeElement !== $('profileSelect')) $('profileSelect').value = S.store.activeProfileId;
  $('profileSelect').disabled = locked();

  const notice = $('notice');
  const msg = st.writeLock ? ['Somente leitura.', st.writeLock] : asleep ? ['Mouse em repouso.', 'Mexa o mouse ou clique nele para acordar.'] : null;
  notice.hidden = !msg || off;
  if (msg) paint(notice, [h('b', null, msg[0]), ' ' + msg[1]]);

  for (const b of document.querySelectorAll('.nav-btn')) {
    b.hidden = (b.dataset.tab === 'light' && !caps.light) || (b.dataset.tab === 'macros' && !caps.macros);
  }
  if ((tab === 'light' && !caps.light) || (tab === 'macros' && !caps.macros)) return switchTab('dpi');

  const cover = off && tab !== 'profiles';
  $('cover').hidden = !cover;
  if (cover) {
    $('coverTitle').textContent = 'Mouse desconectado';
    $('coverText').textContent = 'Encaixe o receptor 2.4 GHz numa porta USB ou ligue o mouse pelo cabo. O app reconhece sozinho.';
    $('coverDemo').hidden = false;
  }
  applyLed();
  setSave();
  $('hzTarget').textContent = `Alvo ${draft.pollingRateHz} Hz`;
}

const head = (title, ...right) => h('header', { class: 'sec-head' }, h('h1', { class: 'sec-title' }, title), right);
const seg = (label, act, options, current) => h('div', { class: 'seg', role: 'group', 'aria-label': label },
  options.map(([v, text]) => h('button', { type: 'button', 'data-act': act, 'data-v': v, 'aria-pressed': String(v === current) }, text)));
const slider = (id, label, shown, min, max, step, value) => h('div', { class: 'field' },
  h('div', { class: 'field-head' }, h('label', { class: 'lbl', for: id }, label), h('span', { class: 'value num' }, shown)),
  h('input', { type: 'range', id, min, max, step, value, 'data-input': id, 'aria-valuetext': shown }));

/* DPI: controle deslizante em escala logarítmica */
const snapDpi = v => { const d = S.caps.dpi; return Math.min(d.max, Math.max(d.min, Math.round((v - d.min) / d.step) * d.step + d.min)); };
const toPos = v => Math.round(1000 * Math.log(v / S.caps.dpi.min) / Math.log(S.caps.dpi.max / S.caps.dpi.min));
const fromPos = p => snapDpi(S.caps.dpi.min * (S.caps.dpi.max / S.caps.dpi.min) ** (p / 1000));

function renderDpi() {
  const d = S.caps.dpi, i = draft.activeDpiIndex, st = draft.dpiStages[i], n = draft.dpiStageCount;
  const split = d.splitXY;
  const num = (id, label, value) => h('div', { class: 'field' }, h('label', { class: 'lbl', for: id }, label),
    h('input', { type: 'number', class: 'num', id, min: d.min, max: d.max, step: d.step, value, 'data-change': id, disabled: id === 'dpiY' && linkXY }));
  paint($('tab-dpi'), [
    head('Sensibilidade', h('div', { class: 'stepper', role: 'group', 'aria-label': 'Quantidade de estágios' },
      h('span', { class: 'lbl' }, 'Estágios'),
      h('button', { type: 'button', 'data-act': 'count', 'data-v': -1, 'aria-label': 'Menos um estágio', disabled: n <= 1 }, '−'),
      h('output', { class: 'num' }, String(n)),
      h('button', { type: 'button', 'data-act': 'count', 'data-v': 1, 'aria-label': 'Mais um estágio', disabled: n >= d.maxStages }, '+'))),
    h('div', { class: 'dpi-hero' },
      h('div', { class: 'dpi-big num' }, String(st.x), h('small', null, split && st.x !== st.y ? `X · Y ${st.y}` : 'DPI')),
      h('div', { class: 'dpi-mark' }, h('i', { 'aria-hidden': 'true' }), h('span', null, `Estágio ${i + 1} de ${n}`))),
    h('div', { class: 'stages', role: 'group', 'aria-label': 'Estágios de DPI' }, draft.dpiStages.slice(0, d.maxStages).map((s, k) => {
      const offStage = k >= n;
      return h('button', { type: 'button', class: 'stage-chip' + (offStage ? ' off' : ''), 'data-act': 'stage', 'data-v': k, 'aria-pressed': String(k === i),
        style: d.colors ? `--chip:${safeColor(s.color)}` : '--chip:var(--line-strong)', 'aria-label': offStage ? `Ligar estágio ${k + 1}` : `Estágio ${k + 1}, ${s.x} DPI` },
        h('span', { class: 'idx num' }, String(k + 1)), h('span', { class: 'val num' }, offStage ? '+' : String(s.x)), h('i'));
    })),
    h('div', { class: 'field' },
      h('input', { type: 'range', id: 'dpiSlider', min: 0, max: 1000, step: 1, value: toPos(st.x), 'data-input': 'dpiSlider', 'aria-label': 'DPI do estágio', 'aria-valuetext': st.x + ' DPI' }),
      h('div', { class: 'ticks num', 'aria-hidden': 'true' }, h('span', null, String(d.min)), h('span', null, String(d.max)))),
    h('div', { class: 'dpi-fields' },
      num('dpiX', split ? 'Eixo X' : 'DPI', st.x),
      split && num('dpiY', 'Eixo Y', st.y),
      split && h('label', { class: 'check' }, h('input', { type: 'checkbox', 'data-change': 'linkXY', 'data-free': true, checked: linkXY }), 'X = Y'),
      d.colors && h('div', { class: 'field' }, h('label', { class: 'lbl', for: 'dpiColor' }, 'Cor'),
        h('input', { type: 'color', id: 'dpiColor', value: safeColor(st.color), 'data-input': 'dpiColor' })),
      h('div', { class: 'field quick' }, h('span', { class: 'lbl' }, 'Atalhos'),
        seg('Atalhos de DPI', 'quick', [400, 800, 1600, 3200].filter(v => v >= d.min && v <= d.max).map(v => [v, String(v)]), st.x))),
  ]);
}

const fmtSleep = s => s >= 60 ? `${Math.floor(s / 60)} min` + (s % 60 ? ` ${s % 60} s` : '') : `${s} s`;
function sleepControl(c) {
  if (!c.options?.length) return slider('sleep', 'Hibernar após', fmtSleep(draft.sleepSeconds), c.min, c.max, c.step, draft.sleepSeconds);
  return h('div', { class: 'field' },
    h('div', { class: 'field-head' }, h('span', { class: 'lbl' }, 'Hibernar após'), h('span', { class: 'value num' }, fmtSleep(draft.sleepSeconds))),
    h('div', { class: 'seg grid', role: 'group', 'aria-label': 'Hibernar após' }, c.options.map(v =>
      h('button', { type: 'button', 'data-act': 'sleep', 'data-v': v, 'aria-pressed': String(v === draft.sleepSeconds) }, fmtSleep(v)))));
}
const ratesControl = () => h('div', { class: 'field' }, h('span', { class: 'lbl' }, 'Taxa de polling (Hz)'),
  seg('Taxa de polling em Hz', 'rate', S.caps.pollingRates.map(r => [r, String(r)]), draft.pollingRateHz));

function renderSensor() {
  const c = S.caps;
  paint($('tab-sensor'), [
    head('Sensor'),
    h('div', { class: 'cols' },
      h('div', { class: 'col' },
        ratesControl(),
        c.lodMm.length > 0 && h('div', { class: 'field' }, h('span', { class: 'lbl' }, 'Altura de corte (LOD)'),
          seg('Altura de corte em milímetros', 'lod', c.lodMm.map(v => [v, v + ' mm']), draft.lodMm)),
        c.debounce && slider('debounce', 'Debounce do clique', draft.debounceMs + ' ms', c.debounce.min, c.debounce.max, c.debounce.step, draft.debounceMs),
        c.sleep && sleepControl(c.sleep)),
      h('div', { class: 'col' }, c.toggles.length > 0 && h('div', { class: 'box' }, c.toggles.map(t =>
        h('label', { class: 'list-row' }, h('span', null, h('b', null, t.label), h('small', null, t.hint)),
          h('span', { class: 'switch' }, h('input', { type: 'checkbox', 'data-change': 'toggle', 'data-v': t.key, checked: !!draft[t.key], 'aria-label': t.label }), h('span'))))))),
  ]);
}

function renderLight() {
  const L = S.caps.light;
  if (!L) return;
  const cur = L.effects.find(e => e.id === draft.light.effect) || L.effects[0];
  const color = safeColor(draft.light.color);
  paint($('tab-light'), [
    head('Iluminação'),
    h('div', { class: 'field' }, h('span', { class: 'lbl' }, 'Efeito'),
      h('div', { class: 'effects', role: 'group', 'aria-label': 'Efeito de luz' }, L.effects.map(e =>
        h('button', { type: 'button', 'data-act': 'effect', 'data-v': e.id, 'aria-pressed': String(e.id === draft.light.effect) }, e.label)))),
    cur?.brightness && slider('brightness', 'Brilho', String(draft.light.brightness), L.brightness.min, L.brightness.max, 1, draft.light.brightness),
    cur?.speed && slider('speed', 'Velocidade', String(draft.light.speed), L.speed.min, L.speed.max, 1, draft.light.speed),
    cur?.color && h('div', { class: 'field' }, h('span', { class: 'lbl' }, 'Cor'),
      h('div', { class: 'swatches' }, SWATCHES.map(c => h('button', { type: 'button', 'data-act': 'swatch', 'data-v': c, style: 'background:' + c, 'aria-label': 'Cor ' + c, 'aria-pressed': String(c === color.toLowerCase()) })),
        h('input', { type: 'color', value: color, 'data-input': 'lightColor', 'aria-label': 'Outra cor' }))),
    cur && !cur.brightness && !cur.speed && !cur.color && h('p', { class: 'help' }, 'Este efeito não tem outros ajustes.'),
  ]);
}

/* ── Teclado (HID Usage Page 0x07) ── */
const HID = {};
'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('').forEach((c, i) => HID['Key' + c] = [4 + i, c]);
'1234567890'.split('').forEach((c, i) => HID['Digit' + c] = [30 + i, c]);
[['Enter', 40], ['Escape', 41, 'Esc'], ['Backspace', 42], ['Tab', 43], ['Space', 44, 'Espaço'], ['Minus', 45, '-'], ['Equal', 46, '='],
 ['BracketLeft', 47, '['], ['BracketRight', 48, ']'], ['Backslash', 49, '\\'], ['Semicolon', 51, ';'], ['Quote', 52, "'"], ['Backquote', 53, '`'],
 ['Comma', 54, ','], ['Period', 55, '.'], ['Slash', 56, '/'], ['CapsLock', 57, 'Caps Lock'], ['PrintScreen', 70, 'Print Screen'], ['ScrollLock', 71, 'Scroll Lock'],
 ['Pause', 72], ['Insert', 73], ['Home', 74], ['PageUp', 75, 'Page Up'], ['Delete', 76], ['End', 77], ['PageDown', 78, 'Page Down'],
 ['ArrowRight', 79, 'Seta direita'], ['ArrowLeft', 80, 'Seta esquerda'], ['ArrowDown', 81, 'Seta baixo'], ['ArrowUp', 82, 'Seta cima'],
 ['NumLock', 83, 'Num Lock'], ['NumpadDivide', 84, 'Num /'], ['NumpadMultiply', 85, 'Num *'], ['NumpadSubtract', 86, 'Num -'], ['NumpadAdd', 87, 'Num +'],
 ['NumpadEnter', 88, 'Num Enter'], ['NumpadDecimal', 99, 'Num ,'], ['IntlBackslash', 100, '\\ (ABNT)'], ['ContextMenu', 101, 'Menu'], ['NumpadEqual', 103, 'Num ='],
 ['NumpadComma', 133, 'Num .'], ['IntlRo', 135, '/ (ABNT)'], ['IntlYen', 137, '¥'],
 ['ControlLeft', 224, 'Ctrl'], ['ShiftLeft', 225, 'Shift'], ['AltLeft', 226, 'Alt'], ['MetaLeft', 227, 'Win'],
 ['ControlRight', 228, 'Ctrl direito'], ['ShiftRight', 229, 'Shift direito'], ['AltRight', 230, 'Alt direito'], ['MetaRight', 231, 'Win direito'],
].forEach(([code, n, label]) => HID[code] = [n, label || code]);
for (let i = 1; i <= 24; i++) HID['F' + i] = [i <= 12 ? 57 + i : 91 + i, 'F' + i];
for (let i = 1; i <= 9; i++) HID['Numpad' + i] = [88 + i, 'Num ' + i];
HID.Numpad0 = [98, 'Num 0'];
const HID_CODE = Object.fromEntries(Object.entries(HID).map(([code, [n]]) => [n, code]));
function keyName(n) {
  const code = HID_CODE[n];
  if (!code) return 'Tecla 0x' + n.toString(16);
  const printed = n >= 45 && n <= 56 && layoutMap?.get(code);   // pontuação conforme o teclado da pessoa (Ç, ~...)
  return printed ? printed.toUpperCase() : HID[code][1];
}
const comboName = a => [[1, 'Ctrl'], [2, 'Shift'], [4, 'Alt'], [8, 'Win']].filter(([b]) => (a.mods || 0) & b).map(m => m[1])
  .concat(a.key ? keyName(a.key) : []).join(' + ') || 'Sem tecla';
const modBit = code => code.startsWith('Control') ? 1 : code.startsWith('Shift') ? 2 : code.startsWith('Alt') ? 4 : code.startsWith('Meta') ? 8 : 0;

/* ── Botões ── */
const actionOf = idx => draft.buttons.find(b => b.index === idx)?.action || { kind: 'off', code: '' };
function setAction(idx, action) {
  const rest = draft.buttons.filter(b => b.index !== idx);
  const hasLeft = [...rest, { index: idx, action }].some(b => b.action.kind === 'mouse' && b.action.code === 'left');
  if (!hasLeft) {
    toast('error', 'O mouse precisa de pelo menos um clique esquerdo. Coloque o clique esquerdo em outro botão antes.');
    return false;
  }
  const slot = draft.buttons.find(b => b.index === idx);
  if (slot) slot.action = action; else draft.buttons.push({ index: idx, action });
  return true;
}
function newAction(kind, code) {
  if (kind === 'keyboard') return { kind, code, mods: 0, key: 0 };
  if (kind === 'fire') return { kind, code, count: 3, intervalMs: 50 };
  if (kind === 'macro') return { kind, code, macroId: draft.macros[0]?.id || '' };
  return { kind, code };
}
function actionSelect(btn, a) {
  const value = `${a.kind}:${a.code}`;
  const known = S.caps.actions.some(g => g.items.some(i => `${i.kind}:${i.code}` === value));
  return h('select', { 'data-change': 'action', 'data-v': btn.index, 'data-value': value, 'aria-label': 'Ação do botão ' + btn.label, disabled: btn.locked },
    !known && h('option', { value }, 'Ação desconhecida'),
    S.caps.actions.map(g => h('optgroup', { label: g.group }, g.items.map(i => h('option', { value: `${i.kind}:${i.code}` }, i.label)))));
}
function actionExtra(btn, a) {
  if (btn.locked) return h('span', { class: 'help' }, 'Fixo neste modelo');
  if (a.kind === 'keyboard') {
    const on = capture?.target === 'button' && capture.index === btn.index;
    return [h('button', { type: 'button', class: 'btn capture' + (on ? ' on' : ''), 'data-act': 'capture', 'data-v': btn.index, 'aria-label': on ? 'Aperte a combinação' : `Atalho: ${comboName(a)}. Clique para gravar outro` },
      h('span', { class: 'combo' }, on ? 'Aperte agora' : comboName(a))),
      on && h('button', { type: 'button', class: 'btn sm', 'data-act': 'capture-cancel' }, 'Cancelar')];
  }
  if (a.kind === 'fire') {
    const f = (label, key, min, max, value) => h('label', null, label, h('input', { type: 'number', class: 'num', min, max, value, 'data-change': key, 'data-v': btn.index }));
    return [f('Vezes (0 = segurando)', 'fireCount', 0, 255, a.count ?? 0), f('Intervalo (ms)', 'fireInterval', 5, 255, a.intervalMs ?? 50)];
  }
  if (a.kind === 'macro') {
    if (!draft.macros.length) return h('button', { type: 'button', class: 'btn sm', 'data-act': 'go-macros', 'data-free': true }, 'Criar uma macro');
    return h('select', { 'data-change': 'btnMacro', 'data-v': btn.index, 'data-value': a.macroId || '', 'aria-label': 'Macro do botão ' + btn.label },
      !draft.macros.some(m => m.id === a.macroId) && h('option', { value: a.macroId || '' }, 'Escolha a macro'),
      draft.macros.map(m => h('option', { value: m.id }, m.name)));
  }
  return null;
}
function renderButtons() {
  paint($('tab-buttons'), [
    head('Botões', h('button', { type: 'button', class: 'btn sm', 'data-act': 'restore-buttons' }, 'Restaurar padrão')),
    S.status.buttonsKnown === false && h('p', { class: 'info' }, 'O mouse não informa os botões que tem gravados. Eles só mudam quando você alterar algum aqui.'),
    h('div', { class: 'btn-list' }, S.caps.buttons.map((btn, n) => {
      const a = actionOf(btn.index);
      return h('div', { class: 'btn-row' + (selBtn === btn.index ? ' active' : ''), 'data-row': btn.index },
        h('button', { type: 'button', class: 'btn-num num', 'data-act': 'select-btn', 'data-v': btn.index, 'data-free': true, 'aria-label': `Mostrar ${btn.label} no modelo`, 'aria-pressed': String(selBtn === btn.index) }, String(n + 1)),
        h('b', null, btn.label), actionSelect(btn, a), h('div', { class: 'extra' }, actionExtra(btn, a)));
    })),
    h('p', { class: 'help' }, 'Clique num botão do modelo 3D para achar a linha dele. O botão de DPI fica na sola.'),
  ]);
}
function selectButton(idx) {
  selBtn = idx;
  if (tab !== 'buttons') switchTab('buttons');
  setAngle(idx === 5 ? 'bottom' : idx === 3 || idx === 4 ? 'side' : 'top');
  viewer?.highlight(idx);
  render();
}

/* ── Macros ── */
const curMacro = () => draft.macros.find(m => m.id === macroId) || draft.macros[0];
const newId = () => 'm' + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
const usedBy = id => draft.buttons.filter(b => b.action.kind === 'macro' && b.action.macroId === id)
  .map(b => S.caps.buttons.find(c => c.index === b.index)?.label || 'botão ' + b.index);
const macroButtons = () => S.caps.macros.mouseButtons || Object.keys(MOUSE_NAMES);
const clampMs = v => Math.min(65535, Math.max(1, Math.round(v) || 1));

function renderMacros() {
  const lim = S.caps.macros;
  if (!lim) return;
  const m = curMacro();
  macroId = m?.id || null;
  const mini = (act, k, label, text, disabled) => h('button', { type: 'button', class: 'mini', 'data-act': act, 'data-v': k, 'aria-label': label, title: label, disabled }, text);
  const stepRow = (s, k, total) => h('div', { class: 'step' + (stepSel === k ? ' sel' : '') },
    h('button', { type: 'button', class: 'n num', 'data-act': 'step-select', 'data-v': k, 'data-free': true, 'aria-pressed': String(stepSel === k), 'aria-label': 'Selecionar evento ' + (k + 1) }, String(k + 1)),
    h('div', { class: 'what' },
      s.t === 'delay' ? ['Esperar ', h('input', { type: 'number', class: 'num', min: 1, max: 65535, value: s.ms, 'data-change': 'stepDelay', 'data-v': k, 'aria-label': `Atraso do evento ${k + 1} em milissegundos` }), ' ms']
        : [s.down ? '↓ Apertar ' : '↑ Soltar ', h('b', null, s.t === 'key' ? keyName(s.key) : MOUSE_NAMES[s.button])]),
    h('div', { class: 'row' }, mini('step-up', k, 'Subir', '↑', k === 0), mini('step-down', k, 'Descer', '↓', k === total - 1), mini('step-del', k, 'Excluir evento', '×', false)));

  let editor;
  if (!m) editor = h('div', { class: 'editor' }, h('p', { class: 'empty' }, 'Nenhuma macro neste perfil. Crie uma, grave as teclas e depois escolha a macro num botão.'));
  else {
    const recording = !!rec;
    const addingKey = capture?.target === 'step';
    editor = h('div', { class: 'editor' },
      h('div', { class: 'row' }, h('span', { class: 'name' }, m.name),
        h('button', { type: 'button', class: 'btn sm', 'data-act': 'macro-rename', disabled: recording }, 'Renomear'),
        h('button', { type: 'button', class: 'btn sm danger', 'data-act': 'macro-delete', disabled: recording }, 'Excluir')),
      h('div', { class: 'row' },
        h('button', { type: 'button', class: 'btn primary', 'data-act': 'rec' }, recording ? 'Parar gravação' : 'Gravar'),
        h('select', { 'data-change': 'delayMode', 'data-value': delayMode, 'aria-label': 'Atraso na gravação', disabled: recording },
          h('option', { value: 'real' }, 'Atraso real'), h('option', { value: 'none' }, 'Sem atraso'), h('option', { value: 'fixed' }, 'Atraso fixo')),
        delayMode === 'fixed' && h('input', { type: 'number', class: 'num', style: 'width:72px', min: 1, max: 65535, value: fixedDelay, 'data-change': 'fixedDelay', 'aria-label': 'Atraso fixo em milissegundos', disabled: recording })),
      h('div', { class: 'row' },
        h('span', { class: 'lbl' }, 'Repetir'),
        h('select', { 'data-change': 'loopMode', 'data-value': m.loop.mode, 'aria-label': 'Modo de repetição' },
          h('option', { value: 'count' }, 'Um número de vezes'), h('option', { value: 'untilRelease' }, 'Enquanto segurar'), h('option', { value: 'untilAnyKey' }, 'Até apertar outra tecla')),
        m.loop.mode === 'count' && h('input', { type: 'number', class: 'num', style: 'width:72px', min: 1, max: 255, value: m.loop.count, 'data-change': 'loopCount', 'aria-label': 'Número de repetições' })),
      recording && h('div', { class: 'rec-area on', id: 'recArea' }, 'Gravando. Digite no teclado; para gravar cliques, clique dentro desta área.'),
      h('div', { class: 'steps' }, m.steps.length ? m.steps.map((s, k) => stepRow(s, k, m.steps.length)) : h('p', { class: 'empty' }, 'Sem eventos. Grave ou insira abaixo.')),
      h('div', { class: 'row' },
        h('button', { type: 'button', class: 'btn sm' + (addingKey ? ' capture on' : ''), 'data-act': 'add-key', disabled: recording }, addingKey ? 'Aperte a tecla' : '+ Tecla'),
        addingKey ? h('button', { type: 'button', class: 'btn sm', 'data-act': 'capture-cancel' }, 'Cancelar') : [
          h('select', { class: 'add-click', 'data-change': 'addClick', 'data-value': '', 'aria-label': 'Inserir clique', disabled: recording },
            h('option', { value: '' }, '+ Clique'), macroButtons().map(v => h('option', { value: v }, MOUSE_NAMES[v]))),
          h('button', { type: 'button', class: 'btn sm', 'data-act': 'add-delay', disabled: recording }, '+ Atraso')],
        h('span', { class: 'help num', style: 'margin-left:auto' }, `${m.steps.length} de ${lim.maxSteps} eventos`)));
  }
  paint($('tab-macros'), [
    head('Macros', h('button', { type: 'button', class: 'btn sm', 'data-act': 'macro-new', disabled: draft.macros.length >= lim.maxMacros || !!rec }, 'Nova macro')),
    h('div', { class: 'macro-cols' },
      h('div', { class: 'macro-list' }, draft.macros.map(x => h('button', { type: 'button', class: 'macro-item', 'data-act': 'macro-pick', 'data-v': x.id, 'data-free': true, 'aria-pressed': String(x.id === macroId) },
        h('span', null, x.name), h('small', null, `${x.steps.length} eventos`)))),
      editor),
  ]);
}
function insertSteps(...steps) {
  const m = curMacro();
  if (m.steps.length + steps.length > S.caps.macros.maxSteps) return toast('error', 'A macro chegou ao limite de eventos.');
  const at = stepSel === null || stepSel >= m.steps.length ? m.steps.length : stepSel + 1;
  m.steps.splice(at, 0, ...steps);
  if (stepSel !== null) stepSel = at + steps.length - 1;
  markDirty(0);
}
function startRec() {
  const m = curMacro();
  capture = null;
  rec = { macro: m, last: 0, held: new Map(), before: m.steps.length };
  m.steps = [];
  stepSel = null;
  clearTimeout(saveTimer);
  render();
}
function record(step) {
  const m = rec.macro, now = performance.now();
  const gap = rec.last && delayMode !== 'none' ? { t: 'delay', ms: clampMs(delayMode === 'fixed' ? fixedDelay : now - rec.last) } : null;
  // reserva espaço para soltar o que estiver apertado
  const need = (gap ? 1 : 0) + 1 + rec.held.size + (step.down ? 1 : -1);
  if (step.down && m.steps.length + need > S.caps.macros.maxSteps) { toast('error', 'Limite de eventos atingido. Gravação encerrada.'); return stopRec(); }
  if (gap) m.steps.push(gap);
  m.steps.push(step);
  rec.last = now;
  const id = step.t + (step.key ?? step.button);
  step.down ? rec.held.set(id, step) : rec.held.delete(id);
  renderMacros();
  const list = document.querySelector('#tab-macros .steps');
  list.scrollTop = list.scrollHeight;
}
function stopRec() {
  if (!rec) return;
  for (const s of rec.held.values()) rec.macro.steps.push({ ...s, down: false });
  rec = null;
  markDirty(0);
}

/* ── Perfis ── */
function ghIcon() {
  const ns = 'http://www.w3.org/2000/svg';
  const s = document.createElementNS(ns, 'svg');
  s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('aria-hidden', 'true');
  const p = document.createElementNS(ns, 'path');
  p.setAttribute('d', 'M12 2C6.48 2 2 6.58 2 12.26c0 4.53 2.87 8.37 6.84 9.73.5.09.68-.22.68-.49 0-.24-.01-.88-.01-1.72-2.78.62-3.37-1.37-3.37-1.37-.45-1.18-1.11-1.49-1.11-1.49-.91-.64.07-.63.07-.63 1 .07 1.53 1.06 1.53 1.06.89 1.56 2.34 1.11 2.91.85.09-.66.35-1.11.63-1.37-2.22-.26-4.56-1.14-4.56-5.08 0-1.12.39-2.04 1.03-2.76-.1-.26-.45-1.3.1-2.71 0 0 .84-.28 2.75 1.05A9.36 9.36 0 0 1 12 6.84c.85 0 1.71.12 2.51.35 1.91-1.33 2.75-1.05 2.75-1.05.55 1.41.2 2.45.1 2.71.64.72 1.03 1.64 1.03 2.76 0 3.95-2.34 4.82-4.57 5.07.36.32.68.94.68 1.9 0 1.37-.01 2.48-.01 2.82 0 .27.18.59.69.49A10.27 10.27 0 0 0 22 12.26C22 6.58 17.52 2 12 2Z');
  s.append(p);
  return s;
}
function renderProfiles() {
  const list = S.store.profiles;
  const b = (act, id, text, cls = '', extra = {}) => h('button', { type: 'button', class: 'btn sm ' + cls, 'data-act': act, 'data-v': id, 'data-free': true, ...extra }, text);
  const pref = (key, title, hint, checked) => h('label', { class: 'list-row' }, h('span', null, h('b', null, title), h('small', null, hint)),
    h('span', { class: 'switch' }, h('input', { type: 'checkbox', 'data-change': 'setting', 'data-v': key, 'data-free': true, checked, 'aria-label': title }), h('span')));
  const log = document.querySelector('.log');
  const stick = !log || log.scrollTop + log.clientHeight >= log.scrollHeight - 4;
  paint($('tab-profiles'), [
    head('Perfis e sistema',
      h('button', { type: 'button', class: 'btn sm gh-btn', 'data-act': 'open-github', 'data-free': true, title: 'github.com/eduardomelo-dev', 'aria-label': 'Abrir GitHub de eduardomelo-dev' }, ghIcon(), 'eduardomelo-dev')),
    h('div', { class: 'prof-cols' },
      h('div', { class: 'col' },
        h('div', { class: 'row' },
          h('input', { type: 'text', id: 'newName', maxlength: 40, placeholder: 'Nome do novo perfil', 'aria-label': 'Nome do novo perfil', 'data-free': true, style: 'flex:1' }),
          b('profile-new', '', 'Criar', 'primary'), b('import', '', 'Importar')),
        h('div', { class: 'prof-list' }, list.map(p => {
          const on = p.id === S.store.activeProfileId;
          return h('div', { class: 'prof-item' + (on ? ' active' : '') },
            h('div', { class: 'prof-top' }, h('b', { title: p.name }, p.name), h('small', { class: 'num' }, (on ? 'Ativo · ' : '') + `${p.dpiStages[p.activeDpiIndex]?.x ?? '—'} DPI · ${p.pollingRateHz} Hz`)),
            h('div', { class: 'row' },
              !on && b('profile-use', p.id, 'Ativar', 'primary', { disabled: locked() }),
              b('profile-rename', p.id, 'Renomear'), b('profile-export', p.id, 'Exportar'),
              list.length > 1 && b('profile-delete', p.id, 'Excluir', 'danger push')));
        })),
        h('div', { class: 'row' }, b('read-mouse', '', 'Ler do mouse'),
          b('factory', '', 'Restaurar de fábrica', 'danger', { disabled: locked() }))),
      h('div', { class: 'col' },
        h('div', { class: 'box', style: 'flex-shrink:0' },
          pref('autoGuard', 'Guardião', 'Regrava o perfil se o mouse mudar', S.store.autoGuardEnabled),
          pref('startWithWindows', 'Iniciar com o Windows', 'Abre junto com o computador', S.startWithWindows),
          pref('closeToTray', 'Fechar para a bandeja', 'Continua perto do relógio', S.store.closeToTray),
          pref('anim', 'Animações', 'Transições da tela', document.documentElement.dataset.animacoes === 'on')),
        h('span', { class: 'lbl', style: 'margin-top:8px' }, 'Atividade'),
        h('div', { class: 'log', tabindex: 0, 'aria-label': 'Registro de atividade' }, S.logs.slice(-60).map(l => h('div', null, l))))),
  ]);
  if (stick) { const el = document.querySelector('.log'); el.scrollTop = el.scrollHeight; }
}

/* ── Teste de Hz ── */
function renderHz() {
  paint($('hzRates'), [ratesControl()]);
  drawChart();
}
function onHz(st) {
  if (!st) return;
  hz = st;
  $('hzStartBtn').textContent = st.active ? 'Parar teste' : 'Iniciar teste';
  $('hzStartBtn').className = 'btn ' + (st.active ? 'danger' : 'primary');
  $('hzCurrent').textContent = st.currentHz || 0;
  $('hzPeak').textContent = st.peakHz || 0;
  $('hzAvg').textContent = st.avgHz || 0;
  $('hzInterval').textContent = st.avgIntervalMs > 0 ? st.avgIntervalMs.toFixed(2) + ' ms' : '— ms';
  $('hzPackets').textContent = (st.totalPackets || 0).toLocaleString('pt-BR');
  drawChart();
}
function drawChart() {
  const canvas = $('hzChart');
  if (tab !== 'hz' || !draft) return;
  const w = canvas.clientWidth, hh = canvas.clientHeight, dpr = Math.min(devicePixelRatio || 1, 2);
  if (!w || !hh) return;
  canvas.width = w * dpr; canvas.height = hh * dpr;
  const ctx = canvas.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const line = visibleColor(draft.dpiStages[draft.activeDpiIndex]?.color);
  const history = hz.history || [], target = draft.pollingRateHz;
  const peak = Math.max(target, ...history, 125) * 1.1;
  const top = 4 * ([50, 100, 250, 500, 1000, 2000, 2500].find(s => s * 4 >= peak) || Math.ceil(peak / 4));
  const l = 46, r = 4, t = 10, b = 8, gw = w - l - r, gh = hh - t - b;
  const y = v => t + gh - Math.min(1, v / top) * gh;
  ctx.font = '600 11px "Barlow Semi Condensed", sans-serif';
  ctx.fillStyle = '#9b968e'; ctx.strokeStyle = '#2a2825'; ctx.lineWidth = 1;
  for (let i = 0; i <= 4; i++) {
    const v = top / 4 * i;
    ctx.beginPath(); ctx.moveTo(l, y(v)); ctx.lineTo(w - r, y(v)); ctx.stroke();
    ctx.fillText(v + ' Hz', 0, y(v) + 4);
  }
  ctx.setLineDash([4, 4]); ctx.strokeStyle = '#9b968e';
  ctx.beginPath(); ctx.moveTo(l, y(target)); ctx.lineTo(w - r, y(target)); ctx.stroke();
  ctx.setLineDash([]);
  ctx.textAlign = 'right'; ctx.fillStyle = '#c9c5be'; ctx.fillText('ALVO ' + target + ' HZ', w - r, y(target) - 6); ctx.textAlign = 'left';
  if (!history.length) return;
  ctx.beginPath();
  history.forEach((v, i) => ctx[i ? 'lineTo' : 'moveTo'](l + (history.length > 1 ? i / (history.length - 1) * gw : gw), y(v)));
  ctx.strokeStyle = line; ctx.lineWidth = 2; ctx.shadowColor = line; ctx.shadowBlur = 8;
  ctx.stroke();
  ctx.shadowBlur = 0;
}

/* ── Avisos e diálogo ── */
function toast(kind, text) {
  const el = h('div', { class: 'toast ' + kind, role: kind === 'error' ? 'alert' : null }, text);
  const box = $('toasts');
  box.append(el);
  while (box.children.length > 3) box.firstChild.remove();
  setTimeout(() => el.remove(), kind === 'error' ? 7000 : 3500);
}
function ask({ title, text = '', ok = 'Confirmar', danger = false, input = null }) {
  const dlg = $('dialog'), field = $('dlgInput');
  if (dlg.open) return Promise.resolve(null);
  $('dlgTitle').textContent = title;
  $('dlgText').textContent = text;
  $('dlgText').hidden = !text;
  $('dlgOk').textContent = ok;
  $('dlgOk').className = 'btn ' + (danger ? 'danger' : 'primary');
  field.hidden = input === null;
  field.value = input ?? '';
  dlg.returnValue = '';
  dlg.showModal();
  if (input !== null) field.select(); else $('dlgCancel').focus();
  return new Promise(done => dlg.addEventListener('close', () => {
    done(dlg.returnValue !== 'ok' ? null : input === null ? true : field.value.trim() || null);
  }, { once: true }));
}

/* ── Navegação ── */
function switchTab(next) {
  if (next === tab) return;
  stopRec();
  capture = null;
  if (tab === 'hz' && hz.active) { post({ action: 'stopHzTest' }); onHz({ ...hz, active: false }); }
  if (tab === 'buttons') { selBtn = null; viewer?.highlight(null); setAngle('iso'); }
  tab = next;
  for (const b of document.querySelectorAll('.nav-btn')) {
    const on = b.dataset.tab === tab;
    b.setAttribute('aria-selected', String(on));
    b.tabIndex = on ? 0 : -1;
  }
  for (const p of document.querySelectorAll('.panel')) p.classList.toggle('active', p.id === 'tab-' + tab);
  if (tab === 'buttons') setAngle('top');
  render();
}
function markAngle(name) {
  for (const b of document.querySelectorAll('.angle-btn')) b.setAttribute('aria-pressed', String(b.dataset.angle === name));
}
function setAngle(name) { angle = name; markAngle(name); viewer?.setView(name); }

/* ── Eventos ── */
const profile = id => S.store.profiles.find(p => p.id === id);
const ACTS = {
  'win-min': () => win('win_minimize'),
  'win-close': () => { stopRec(); flush(); win('win_close'); },
  'open-github': () => {
    if (TAURI) win('open_github');
    else window.open('https://github.com/eduardomelo-dev', '_blank', 'noopener');
  },
  'demo-on': () => post({ action: 'setDemo', enabled: true }),
  'demo-off': () => post({ action: 'setDemo', enabled: false }),
  sync: () => { flush(); post({ action: 'forceSync' }); },
  angle: (v, el) => setAngle(el.dataset.angle),
  count: v => {
    draft.dpiStageCount = Math.min(S.caps.dpi.maxStages, Math.max(1, draft.dpiStageCount + +v));
    draft.activeDpiIndex = Math.min(draft.activeDpiIndex, draft.dpiStageCount - 1);
    markDirty();
  },
  stage: v => { draft.dpiStageCount = Math.max(draft.dpiStageCount, +v + 1); draft.activeDpiIndex = +v; markDirty(); },
  quick: v => { const s = draft.dpiStages[draft.activeDpiIndex]; s.x = s.y = snapDpi(+v); markDirty(); },
  rate: v => { draft.pollingRateHz = +v; markDirty(); },
  lod: v => { draft.lodMm = +v; markDirty(); },
  sleep: v => { draft.sleepSeconds = +v; markDirty(); },
  effect: v => { draft.light.effect = v; markDirty(); },
  swatch: v => { draft.light.color = v; markDirty(); },
  'select-btn': v => selectButton(+v),
  capture: v => { capture = { target: 'button', index: +v, mods: 0 }; render(); },
  'capture-cancel': () => { capture = null; render(); },
  'go-macros': () => switchTab('macros'),
  'restore-buttons': async () => {
    if (!await ask({ title: 'Restaurar os botões?', text: 'Todos os botões voltam à função original neste perfil.', ok: 'Restaurar' })) return;
    capture = null;
    draft.buttons = S.caps.buttons.map(b => ({ index: b.index, action: b.locked ? actionOf(b.index) : newAction(...DEFAULTS[b.index] || ['off', '']) }))
      .sort((x, y) => x.index - y.index);
    markDirty();
  },
  'macro-pick': v => { stopRec(); capture = null; macroId = v; stepSel = null; render(); },
  'macro-new': async () => {
    const name = await ask({ title: 'Nova macro', input: 'Macro ' + (draft.macros.length + 1), ok: 'Criar' });
    if (!name) return;
    const m = { id: newId(), name, loop: { mode: 'count', count: 1 }, steps: [] };
    draft.macros.push(m); macroId = m.id; stepSel = null; markDirty();
  },
  'macro-rename': async () => {
    const m = curMacro();
    const name = await ask({ title: 'Renomear macro', input: m.name, ok: 'Renomear' });
    if (!name) return;
    const cur = draft.macros.find(x => x.id === m.id);
    if (cur) { cur.name = name; markDirty(); }
  },
  'macro-delete': async () => {
    const m = curMacro(), used = usedBy(m.id);
    const text = used.length ? `Ela está em uso em: ${used.join(', ')}. Esses botões voltam à função original.` : 'Não dá para desfazer.';
    if (!await ask({ title: `Excluir "${m.name}"?`, text, ok: 'Excluir', danger: true })) return;
    for (const b of draft.buttons) if (b.action.kind === 'macro' && b.action.macroId === m.id) b.action = newAction(...DEFAULTS[b.index] || ['off', '']);
    draft.macros = draft.macros.filter(x => x.id !== m.id);
    macroId = null; stepSel = null; markDirty();
  },
  rec: () => rec ? stopRec() : startRec(),
  'step-select': v => { stepSel = stepSel === +v ? null : +v; render(); },
  'step-up': v => moveStep(+v, -1),
  'step-down': v => moveStep(+v, 1),
  'step-del': v => { curMacro().steps.splice(+v, 1); stepSel = null; markDirty(); },
  'add-key': () => { capture = { target: 'step', mods: 0 }; render(); },
  'add-delay': () => insertSteps({ t: 'delay', ms: 50 }),
  'hz-toggle': () => { const on = !hz.active; onHz({ ...hz, active: on }); post({ action: on ? 'startHzTest' : 'stopHzTest' }); },
  'hz-reset': () => { onHz({ active: hz.active, currentHz: 0, peakHz: 0, avgHz: 0, avgIntervalMs: 0, totalPackets: 0, history: [] }); post({ action: 'resetHzTest' }); },
  'profile-new': () => {
    const inp = $('newName');
    post({ action: 'createProfile', name: inp.value.trim() || 'Novo perfil' });
    inp.value = '';
  },
  'profile-use': id => useProfile(id),
  'profile-rename': async id => {
    const name = await ask({ title: 'Renomear perfil', input: profile(id).name, ok: 'Renomear' });
    if (!name) return;
    if (draft.id === id) draft.name = name;
    post({ action: 'renameProfile', id, name });
  },
  'profile-export': id => { flush(); post({ action: 'exportProfile', id }); },
  'profile-delete': async id => {
    if (await ask({ title: `Excluir "${profile(id).name}"?`, text: 'O perfil é apagado do computador. Não dá para desfazer.', ok: 'Excluir', danger: true })) post({ action: 'deleteProfile', id });
  },
  import: () => $('importFile').click(),
  'read-mouse': async () => {
    if (!await ask({ title: 'Ler do mouse?', text: 'O que está na memória do mouse substitui o perfil ativo.', ok: 'Ler do mouse' })) return;
    clearTimeout(saveTimer); dirty = false; graceUntil = 0;
    post({ action: 'readFromMouse' });
  },
  factory: async () => {
    if (!await ask({ title: 'Restaurar de fábrica?', text: 'O mouse volta ao padrão de fábrica: DPI, botões, luz e sensor.', ok: 'Restaurar de fábrica', danger: true })) return;
    clearTimeout(saveTimer); dirty = false; graceUntil = 0;
    post({ action: 'factoryReset' });
  },
};
function moveStep(k, d) {
  const s = curMacro().steps;
  [s[k], s[k + d]] = [s[k + d], s[k]];
  stepSel = k + d;
  markDirty();
}
function useProfile(id) {
  stopRec(); flush(); graceUntil = 0;
  post({ action: 'switchProfile', id });
}

const CHANGES = {
  profile: el => useProfile(el.value),
  dpiX: el => setDpiAxis('x', el),
  dpiY: el => setDpiAxis('y', el),
  linkXY: el => { linkXY = el.checked; if (linkXY) { const s = draft.dpiStages[draft.activeDpiIndex]; if (s.y !== s.x) { s.y = s.x; return markDirty(); } } render(); },
  toggle: el => { draft[el.dataset.v] = el.checked; markDirty(); },
  action: el => {
    const [kind, code = ''] = el.value.split(':');
    capture = null;
    selBtn = +el.dataset.v;
    if (!setAction(selBtn, newAction(kind, code))) { el.value = el.dataset.value; return render(); }
    el.dataset.value = el.value;
    markDirty();
  },
  btnMacro: el => { actionOf(+el.dataset.v).macroId = el.value; el.dataset.value = el.value; markDirty(); },
  fireCount: el => setFire(el, 'count', 0, 255),
  fireInterval: el => setFire(el, 'intervalMs', 5, 255),
  addClick: el => {
    const button = el.value;
    el.value = '';
    if (button) insertSteps({ t: 'mouse', down: true, button }, { t: 'mouse', down: false, button });
  },
  delayMode: el => { delayMode = el.value; el.dataset.value = el.value; render(); },
  fixedDelay: el => { fixedDelay = el.value = clampMs(+el.value); },
  loopMode: el => { curMacro().loop.mode = el.value; el.dataset.value = el.value; markDirty(); },
  loopCount: el => { curMacro().loop.count = el.value = Math.min(255, Math.max(1, Math.round(+el.value) || 1)); markDirty(); },
  stepDelay: el => { curMacro().steps[+el.dataset.v].ms = el.value = clampMs(+el.value); markDirty(); },
  setting: el => {
    const key = el.dataset.v;
    if (key === 'anim') {
      document.documentElement.dataset.animacoes = el.checked ? 'on' : 'off';
      try { localStorage.setItem('aj179_anim', el.checked ? 'on' : 'off'); } catch {}
      return;
    }
    if (key === 'startWithWindows') S.startWithWindows = el.checked;
    else S.store[key === 'autoGuard' ? 'autoGuardEnabled' : key] = el.checked;
    post({ action: 'setSettings', [key]: el.checked });
  },
};
function setDpiAxis(axis, el) {
  const s = draft.dpiStages[draft.activeDpiIndex];
  if (el.value === '') { el.value = s[axis]; return; }
  const v = snapDpi(+el.value);
  s[axis] = el.value = v;
  if (axis === 'x' && (linkXY || !S.caps.dpi.splitXY)) s.y = v;
  markDirty();
}
function setFire(el, key, min, max) {
  const v = Math.min(max, Math.max(min, Math.round(+el.value) || 0));
  actionOf(+el.dataset.v)[key] = el.value = v;
  markDirty();
}

const INPUTS = {
  dpiSlider: el => setSliderDpi(fromPos(+el.value)),
  dpiColor: el => { draft.dpiStages[draft.activeDpiIndex].color = el.value; markDirty(300); },
  lightColor: el => { draft.light.color = el.value; markDirty(300); },
  debounce: el => { draft.debounceMs = +el.value; markDirty(); },
  sleep: el => { draft.sleepSeconds = +el.value; markDirty(); },
  brightness: el => { draft.light.brightness = +el.value; markDirty(); },
  speed: el => { draft.light.speed = +el.value; markDirty(); },
};
function setSliderDpi(v) {
  const s = draft.dpiStages[draft.activeDpiIndex];
  s.x = v;
  if (linkXY || !S.caps.dpi.splitXY) s.y = v;
  markDirty();
}

document.addEventListener('click', e => {
  const el = e.target.closest('[data-act]');
  if (!el || el.disabled) return;
  if (S || el.dataset.act.startsWith('win-') || el.dataset.act === 'open-github') {
    return ACTS[el.dataset.act]?.(el.dataset.v, el);
  }
});
document.addEventListener('change', e => { if (draft) CHANGES[e.target.dataset.change]?.(e.target); });
document.addEventListener('input', e => { if (draft) INPUTS[e.target.dataset.input]?.(e.target); });

document.querySelectorAll('.nav-btn').forEach(b => {
  b.tabIndex = b.dataset.tab === tab ? 0 : -1;
  b.addEventListener('click', () => switchTab(b.dataset.tab));
});
document.querySelector('.nav').addEventListener('keydown', e => {
  const dir = e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1 : e.key === 'ArrowUp' || e.key === 'ArrowLeft' ? -1 : 0;
  if (!dir) return;
  e.preventDefault();
  const tabs = [...document.querySelectorAll('.nav-btn:not([hidden])')];
  const next = tabs[(tabs.indexOf(document.activeElement) + dir + tabs.length) % tabs.length];
  next.focus();
  switchTab(next.dataset.tab);
});

// Captura de atalho e gravação de macro vêm antes de qualquer outro tratamento de teclado.
window.addEventListener('keydown', e => {
  if (capture || rec) {
    e.preventDefault(); e.stopPropagation();
    const key = HID[e.code]?.[0];
    if (e.repeat || !key) return;
    if (rec) return record({ t: 'key', down: true, key });
    if (modBit(e.code)) { capture.mods |= modBit(e.code); return; }
    const mods = (e.ctrlKey ? 1 : 0) | (e.shiftKey ? 2 : 0) | (e.altKey ? 4 : 0) | (e.metaKey ? 8 : 0) | capture.mods;
    return endCapture(mods, key);
  }
  if (tab === 'dpi' && e.target.id === 'dpiSlider' && e.key.startsWith('Arrow')) {
    e.preventDefault();
    const dir = e.key === 'ArrowUp' || e.key === 'ArrowRight' ? 1 : -1;
    const v = snapDpi(draft.dpiStages[draft.activeDpiIndex].x + dir * S.caps.dpi.step);
    e.target.value = toPos(v);
    return setSliderDpi(v);
  }
  if ($('dialog').open || e.ctrlKey || e.altKey || e.metaKey || ['INPUT', 'SELECT'].includes(e.target.tagName)) return;
  const next = TOGGLE_TABS[+e.key - 1];
  if (next && !document.querySelector(`[data-tab="${next}"]`).hidden) switchTab(next);
}, true);
window.addEventListener('keyup', e => {
  if (!capture && !rec) return;
  e.preventDefault(); e.stopPropagation();
  const key = HID[e.code]?.[0];
  if (!key) return;
  if (rec) { if (rec.held.has('key' + key)) record({ t: 'key', down: false, key }); return; }
  if (modBit(e.code) && capture.mods) endCapture(capture.mods, 0);   // só modificadores
}, true);
function endCapture(mods, key) {
  const c = capture;
  capture = null;
  if (c.target === 'step') {
    const bits = [[1, 224], [2, 225], [4, 226], [8, 227]].filter(([b]) => mods & b).map(m => m[1]);
    const keys = key ? [...bits, key] : bits;
    return insertSteps(...keys.map(k => ({ t: 'key', down: true, key: k })), ...[...keys].reverse().map(k => ({ t: 'key', down: false, key: k })));
  }
  setAction(c.index, { ...actionOf(c.index), mods, key });
  markDirty();
}
const MOUSE_BUTTONS = ['left', 'middle', 'right', 'back', 'forward'];
for (const type of ['mousedown', 'mouseup']) {
  window.addEventListener(type, e => {
    if (!rec) return;
    if (e.button > 2) e.preventDefault();   // botões laterais não voltam a página
    const button = MOUSE_BUTTONS[e.button];
    if (!button || !macroButtons().includes(button)) return;
    const down = type === 'mousedown';
    if (down ? !e.target.closest('#recArea') : !rec.held.has('mouse' + button)) return;
    e.preventDefault();
    record({ t: 'mouse', down, button });
  }, true);
}
window.addEventListener('contextmenu', e => e.preventDefault());
window.addEventListener('blur', () => { if (capture) { capture = null; render(); } stopRec(); });

$('titlebar').addEventListener('mousedown', e => {
  if (e.button === 0 && !e.target.closest('button, select, input, .demo-tag, .win-controls')) win('win_start_drag');
});
$('importFile').addEventListener('change', async e => {
  const file = e.target.files[0];
  e.target.value = '';
  if (!file) return;
  if (file.size > 1024 * 1024) return toast('error', 'Arquivo grande demais para ser um perfil.');
  try {
    const json = await file.text();
    JSON.parse(json);
    post({ action: 'importProfile', json });
  } catch { toast('error', 'Esse arquivo não é um perfil válido.'); }
});
new ResizeObserver(() => drawChart()).observe($('hzChart'));

/* ── Início ── */
try { if (localStorage.getItem('aj179_anim') === 'off') document.documentElement.dataset.animacoes = 'off'; } catch {}
navigator.keyboard?.getLayoutMap?.().then(m => { layoutMap = m; render(); }).catch(() => {});

import('./mouse3d.js').then(({ mountMouseViewer }) => {
  viewer = mountMouseViewer($('mouse3d'), {
    view: angle,
    onPick: btn => { if (S && draft) selectButton(btn); },
    onViewChange: name => markAngle(name),
  });
  if (lastLed) viewer.setLed?.(lastLed);
  if (selBtn !== null) viewer.highlight(selBtn);
}).catch(err => {
  console.warn('3D indisponível', err);
  $('mouse3d').hidden = true; $('stageHint').hidden = true; $('no3d').hidden = false;
});

if (TAURI) {
  const { listen } = TAURI.event;
  Promise.all([
    listen('state-update', e => onState(e.payload)),
    listen('hz-update', e => onHz(e.payload)),
    listen('toast', e => toast(e.payload.kind, e.payload.text)),
  ]).then(() => post({ action: 'getState' }));
} else {
  import('./demo-state.js').then(({ createDemo }) => {
    demo = createDemo(new URLSearchParams(location.search).get('estado'), { onState, onHz, toast });
    post({ action: 'getState' });
  });
}
