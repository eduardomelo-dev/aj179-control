// Modelo 3D procedural do AJAZZ AJ179 branco (feito só com código, sem malha baixada).
// Eixos: frente = +Z, cima = +Y, lado esquerdo do mouse = +X. Unidade: 1 = 100 mm.
// Planta medida na foto oficial de cima; altura e sola inferidas das fotos em ângulo.
import * as THREE from './vendor/three.module.min.js';

const L = 1.21, HALF_W = 0.325, H = 0.39;
const PI = Math.PI;
const PLAN_P = 2.5, TOP_Q = 2.15;   // expoentes da seção em "ovo"
const R_EDGE = 0.905;               // borda lateral dos botões (fração da meia largura)
const T_SPLIT = 0.462, CORNER = 0.072, R_CORNER = 0.58;
const CH_HALF = 0.047, CH_END = 0.362; // canal da roda
const ACCENT = 0xd92b23;

// Perfis (t = 0 na ponta da frente, 1 na traseira).
const WIDTH_PTS = [[0, .92], [.15, .92], [.3, .93], [.42, .94], [.52, .968], [.65, 1], [.75, .995], [.85, .97], [1, .93]];
const HEIGHT_PTS = [[0, .50], [.1, .58], [.22, .69], [.36, .84], [.5, .965], [.61, 1], [.72, .975], [.83, .86], [.92, .75], [1, .6]];

const clamp = (v, a, b) => Math.min(b, Math.max(a, v));

// Hermite monotônico (PCHIP): curva lisa que não cria ondulação entre os pontos medidos.
function spline(pts) {
  const n = pts.length, d = [], m = [];
  for (let i = 0; i < n - 1; i++) d.push((pts[i + 1][1] - pts[i][1]) / (pts[i + 1][0] - pts[i][0]));
  for (let i = 0; i < n; i++) {
    if (i === 0) m.push(d[0]);
    else if (i === n - 1) m.push(d[n - 2]);
    else m.push(d[i - 1] * d[i] <= 0 ? 0 : 2 / (1 / d[i - 1] + 1 / d[i]));
  }
  return t => {
    let i = 0;
    while (i < n - 2 && t > pts[i + 1][0]) i++;
    const h = pts[i + 1][0] - pts[i][0], k = clamp((t - pts[i][0]) / h, 0, 1), k2 = k * k, k3 = k2 * k;
    return (2 * k3 - 3 * k2 + 1) * pts[i][1] + (k3 - 2 * k2 + k) * h * m[i] + (3 * k2 - 2 * k3) * pts[i + 1][1] + (k3 - k2) * h * m[i + 1];
  };
}
const widthAt = spline(WIDTH_PTS), heightAt = spline(HEIGHT_PTS);

// Fechamento das pontas em superelipse.
const endRound = (t, len, p) => Math.pow(1 - Math.pow(1 - clamp(t / len, 0, 1), p), 1 / p);
const halfWidth = t => HALF_W * widthAt(t) * endRound(t, .19, 2.2) * endRound(1 - t, .31, 2.15);
const zOf = t => L / 2 - t * L;
// Ao quadrado, o fechamento fica liso no eixo central (sem quina em V no nariz e na traseira).
const tipDrop = (t, len) => (1 - clamp(t / len, 0, 1)) ** 2;
const topY = t => H * heightAt(t) * (1 - 0.2 * tipDrop(t, .05)) * (1 - 0.66 * tipDrop(1 - t, .2));
const botY = t => 0.034 + 0.02 * tipDrop(t, .07) + 0.03 * tipDrop(1 - t, .12);
const waistY = t => botY(t) + (topY(t) - botY(t)) * 0.24;

// Ponto da casca. a em [0, PI] cobre da cintura esquerda à direita; a < 0 ou > PI desce até a sola (até ±1).
function shellPoint(t, a, out = new THREE.Vector3()) {
  const w = halfWidth(t), ym = waistY(t);
  const side = a > PI / 2 ? -1 : 1;
  const b = a > PI / 2 ? PI - a : a;
  if (b >= 0) {
    const c = Math.max(Math.cos(b), 0), s = Math.max(Math.sin(b), 0);
    return out.set(side * w * Math.pow(c, 2 / PLAN_P), ym + (topY(t) - ym) * Math.pow(s, 2 / TOP_Q), zOf(t));
  }
  const k = Math.min(-b, 1);
  return out.set(side * w * (1 - 0.075 * k * k), ym - (ym - botY(t)) * k, zOf(t));
}

// Normal analítica (diferenças finitas na superfície): contínua entre peças separadas.
const _a = new THREE.Vector3(), _b = new THREE.Vector3(), _c = new THREE.Vector3(), _d = new THREE.Vector3();
function shellNormal(t, a, out = new THREE.Vector3()) {
  const e = 1e-4;
  const tc = clamp(t, 2e-4, 1 - 2e-4);
  const ac = Math.abs(a - PI / 2) < 1e-3 ? PI / 2 : a;
  shellPoint(tc, ac + e, _a); shellPoint(tc, ac - e, _b);
  shellPoint(tc + e, ac, _c); shellPoint(tc - e, ac, _d);
  out.crossVectors(_c.sub(_d), _a.sub(_b)).normalize();
  shellPoint(tc, ac, _a);
  _b.set(_a.x, _a.y - waistY(tc), 0);
  if (out.dot(_b) < 0) out.negate();
  return out;
}

// Ângulo a partir de x/meia-largura (parte de cima da casca).
const aFromR = r => {
  const c = Math.pow(clamp(Math.abs(r), 0, 1), PLAN_P / 2);
  return r >= 0 ? Math.acos(c) : PI - Math.acos(c);
};
const A_EDGE = aFromR(R_EDGE);

// Fim do botão principal (em t) para uma dada fração lateral: corte quase reto com canto arredondado.
function buttonEnd(r) {
  const x = Math.abs(r);
  const base = T_SPLIT + 0.006 * (1 - Math.min(x / R_CORNER, 1) ** 2);
  if (x <= R_CORNER) return base;
  const k = clamp((x - R_CORNER) / (R_EDGE - R_CORNER), 0, 1);
  return T_SPLIT - CORNER * (1 - Math.sqrt(1 - k * k));
}

// Meia largura do canal (pílula que vai até a ponta).
function channelHalf(t) {
  if (t >= CH_END) return 0;
  const cap = CH_HALF / L; // fim semicircular
  const k = clamp((t - (CH_END - cap)) / cap, 0, 1);
  return CH_HALF * Math.sqrt(1 - k * k);
}
const channelR = t => Math.min(channelHalf(t) / Math.max(halfWidth(t), 1e-6), R_EDGE);

// Grade paramétrica f(u, v) -> {p, n}. Corrige o sentido dos triângulos para a face da frente ser a de fora.
function grid(nu, nv, f) {
  const pos = [], nor = [], uv = [], idx = [];
  const p = new THREE.Vector3(), n = new THREE.Vector3();
  for (let i = 0; i <= nu; i++) for (let j = 0; j <= nv; j++) {
    f(i / nu, j / nv, p, n);
    pos.push(p.x, p.y, p.z); nor.push(n.x, n.y, n.z); uv.push(j / nv, i / nu);
  }
  let vote = 0;
  const va = new THREE.Vector3(), vb = new THREE.Vector3(), vc = new THREE.Vector3();
  for (let i = 0; i < nu; i++) for (let j = 0; j < nv; j++) {
    const a = i * (nv + 1) + j, b = a + nv + 1;
    for (const tri of [[a, b, a + 1], [a + 1, b, b + 1]]) {
      idx.push(...tri);
      va.fromArray(pos, tri[0] * 3); vb.fromArray(pos, tri[1] * 3).sub(va); vc.fromArray(pos, tri[2] * 3).sub(va);
      vote += vb.cross(vc).dot(va.fromArray(nor, tri[0] * 3));
    }
  }
  if (vote < 0) for (let k = 0; k < idx.length; k += 3) [idx[k + 1], idx[k + 2]] = [idx[k + 2], idx[k + 1]];
  const g = new THREE.BufferGeometry();
  g.setAttribute('position', new THREE.Float32BufferAttribute(pos, 3));
  g.setAttribute('normal', new THREE.Float32BufferAttribute(nor, 3));
  g.setAttribute('uv', new THREE.Float32BufferAttribute(uv, 2));
  g.setIndex(idx);
  return g;
}

// Amostragem mais densa nas pontas, onde a curvatura é grande.
const ease = (k, a, b) => a + (b - a) * (1 - Math.cos(PI * k)) / 2;

function onShell(t, a, lift, p, n) {
  shellPoint(t, a, p); shellNormal(t, a, n);
  p.addScaledVector(n, lift);
}

// Amostras em t do canal (k de 0 a 1), concentradas na ponta e no fim redondo para o contorno não virar um V.
// Botões, peça central e paredes usam as mesmas, então os vértices coincidem e não sobra fresta.
const CH_ROWS = 96;
function channelT(k) {
  const cap = CH_HALF / L;
  if (k < 0.375) return 0.1 * (1 - Math.cos(k / 0.375 * PI / 2));
  if (k < 0.6875) return 0.1 + (CH_END - cap - 0.1) * (k - 0.375) / 0.3125;
  return CH_END - cap + cap * Math.sin((k - 0.6875) / 0.3125 * PI / 2);
}

// Botão principal: s vai do canal (0) à borda lateral (1); t vai da ponta até o corte curvo.
function mainButton(sign) {
  const rows = CH_ROWS + 24;
  return grid(rows, 56, (u, v, p, n) => {
    const s = Math.sin(v * PI / 2);               // mais colunas no canto arredondado
    const i = Math.round(u * rows);
    const t = i <= CH_ROWS ? channelT(i / CH_ROWS) : CH_END + (buttonEnd(s * R_EDGE) - CH_END) * (i - CH_ROWS) / 24;
    const rin = channelR(t);
    onShell(t, aFromR(sign * (rin + s * (R_EDGE - rin))), 0, p, n);
  });
}

// Dorso: tudo que fica atrás do corte dos botões.
function back() {
  return grid(120, 128, (u, v, p, n) => {
    const r = R_EDGE * Math.sin((v * 2 - 1) * PI / 2);
    const t0 = buttonEnd(r);
    const t = u < 0.55 ? t0 + (0.8 - t0) * (u / 0.55) : 0.8 + 0.2 * Math.sin((u - 0.55) / 0.45 * PI / 2);
    onShell(t, aFromR(r), 0, p, n);
  });
}

// Lateral contínua (frente à traseira), da sola até a borda dos botões.
function flank(sign) {
  return grid(180, 30, (u, v, p, n) => {
    const t = ease(u, 0, 1);
    const b = -1 + v * (A_EDGE + 0.004 + 1);
    onShell(t, sign > 0 ? b : PI - b, 0, p, n);
  });
}

// Faixa fina sobre uma curva da casca (emenda). pts(u) devolve [t, a].
function seam(pts, radius = 0.0021, seg = 160) {
  const list = [], p = new THREE.Vector3(), n = new THREE.Vector3();
  for (let i = 0; i <= seg; i++) {
    const [t, a] = pts(i / seg);
    onShell(t, a, radius * 0.15, p, n);
    list.push(p.clone());
  }
  return new THREE.TubeGeometry(new THREE.CatmullRomCurve3(list), seg * 2, radius, 6);
}

// Ponto da casca para uma altura y na lateral (b) e para (x, y) na frente.
function aFromY(t, y) {
  const ym = waistY(t);
  if (y >= ym) return Math.asin(Math.pow(clamp((y - ym) / (topY(t) - ym), 0, 1), TOP_Q / 2));
  return -clamp((ym - y) / (ym - botY(t)), 0, 1);
}
function frontPoint(x, y, lift, p, n) {
  let lo = 0, hi = 0.3;
  for (let i = 0; i < 40; i++) {
    const t = (lo + hi) / 2, a = aFromY(t, y);
    if (Math.abs(shellPoint(t, a, _c.set(0, 0, 0)).x) < Math.abs(x)) lo = t; else hi = t;
  }
  const t = Math.max(hi, 2e-4);
  const a = aFromY(t, y);
  onShell(t, x >= 0 ? a : PI - a, lift, p, n);
}

// Pílula em relevo sobre a lateral esquerda (botões laterais e seus rebaixos).
function sidePill(tc, halfLenT, halfH, lift, base = -0.003) {
  const yc = t => topY(t) * 0.535 + 0.004;
  return grid(48, 20, (u, v, p, n) => {
    const q = v * 2 - 1;
    const capT = halfH / L;
    const sx = -Math.cos(u * PI);                       // concentra amostras nas pontas
    const t = tc + sx * halfLenT;
    const over = Math.max(0, Math.abs(sx * halfLenT) - (halfLenT - capT)) / capT;
    const hh = halfH * Math.sqrt(Math.max(1 - over * over, 0));
    const y = yc(t) + q * hh;
    const d = Math.max(Math.abs(q), over ? Math.hypot(over, q * hh / halfH) : 0);
    const bump = base + (lift - base) * Math.pow(Math.max(1 - Math.pow(Math.min(d, 1), 4), 0), 0.5);
    onShell(t, aFromY(t, y), bump, p, n);
  });
}

// Recalcula as normais de peças em relevo, mantendo o sentido já corrigido.
const relief = g => { g.computeVertexNormals(); return g; };

function canvasTexture(w, h, draw) {
  const c = document.createElement('canvas');
  c.width = w; c.height = h;
  draw(c.getContext('2d'), w, h);
  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.anisotropy = 8;
  return tex;
}

export function createAJ179Model() {
  const root = new THREE.Group();
  root.name = 'aj179';

  const std = o => new THREE.MeshStandardMaterial(o);
  const white = new THREE.MeshPhysicalMaterial({ color: 0xe4e6e9, roughness: 0.52, clearcoat: 0.18, clearcoatRoughness: 0.45 });
  const mat = {
    white,
    insert: new THREE.MeshPhysicalMaterial({ color: 0xd3d5d9, roughness: 0.45, clearcoat: 0.2, clearcoatRoughness: 0.4 }),
    black: std({ color: 0x0d0e10, roughness: 0.55 }),
    base: std({ color: 0x1d1f23, roughness: 0.55 }),
    gloss: std({ color: 0x0b0c0e, roughness: 0.22 }),
    rubber: std({ color: 0x141518, roughness: 0.62 }),
    rib: std({ color: 0x50545b, roughness: 0.4 }),
    skate: std({ color: 0xa4a8af, roughness: 0.6 }),
    seam: new THREE.MeshBasicMaterial({ color: 0x2a2c30 }),
    hole: new THREE.MeshBasicMaterial({ color: 0x040405 }),
    led: new THREE.MeshBasicMaterial({ color: ACCENT, toneMapped: false }),
  };

  const part = (geo, m, name, btn, parent = root) => {
    const mesh = new THREE.Mesh(geo, m);
    mesh.name = name;
    if (btn !== undefined) mesh.userData.btn = btn;
    parent.add(mesh);
    return mesh;
  };
  const deco = (...args) => {             // emendas e decalques não bloqueiam o clique
    const mesh = part(...args);
    mesh.raycast = () => {};
    return mesh;
  };

  // Casca.
  part(mainButton(1), mat.white, 'lmb', 0);
  part(mainButton(-1), mat.white, 'rmb', 1);
  part(back(), mat.white, 'body');
  part(flank(1), mat.white, 'flank-left');
  part(flank(-1), mat.white, 'flank-right');

  // Peça central do canal da roda, um pouco rebaixada, com as paredes escuras cobrindo o degrau.
  const chLift = -0.004, sink = t => chLift * Math.min(t / 0.03, 1); // no nariz o degrau some
  part(grid(CH_ROWS, 12, (u, v, p, n) => {
    const t = channelT(u), r = channelR(t);
    onShell(t, aFromR((v * 2 - 1) * r), sink(t), p, n);
  }), mat.insert, 'channel');
  for (const sign of [-1, 1]) {
    deco(grid(CH_ROWS, 1, (u, v, p, n) => {
      const t = channelT(u);
      onShell(t, aFromR(sign * channelR(t)), v ? 0 : sink(t), p, n);
    }), mat.seam, 'channel-wall');
    mat.seam.side = THREE.DoubleSide;
    deco(seam(u => {
      const t = ease(u, 0, CH_END);
      return [t, aFromR(sign * channelR(t))];
    }, 0.0021, 220), mat.seam, 'channel-seam');
    // Contorno do botão: borda lateral, canto arredondado e corte transversal.
    deco(seam(u => {
      if (u < 0.45) { const t = buttonEnd(R_EDGE) * (u / 0.45) ** 3; return [t, aFromR(sign * R_EDGE)]; }
      const k = (u - 0.45) / 0.55;
      const r = k < 0.5 ? R_CORNER + (R_EDGE - R_CORNER) * Math.cos(k / 0.5 * PI / 2) : R_CORNER * (1 - (k - 0.5) / 0.5);
      return [buttonEnd(r), aFromR(sign * r)];
    }, 0.0023, 220), mat.seam, 'button-seam');
  }
  deco(seam(u => [CH_END - 0.001 + u * (buttonEnd(0) - CH_END + 0.001), PI / 2], 0.0018, 30), mat.seam, 'middle-seam');

  // LED do estágio de DPI: fenda fina logo abaixo do canal.
  deco(grid(4, 24, (u, v, p, n) => {
    const s = v * 2 - 1;
    const t = 0.382 + (u - 0.5) * 0.009 * Math.sqrt(Math.max(1 - s ** 8, 0));
    onShell(t, aFromR(s * 0.033 / halfWidth(t)), 0.0028, p, n);
  }), mat.led, 'dpi-led');

  // Abertura preta da roda dentro do canal.
  const slot = (halfW, t0, t1, lift) => grid(48, 12, (u, v, p, n) => {
    const s = -Math.cos(u * PI), half = (t1 - t0) / 2, cap = halfW / L;
    const t = (t0 + t1) / 2 + s * half;
    const over = Math.max(0, Math.abs(s * half) - (half - cap)) / cap;
    const w = halfW * Math.sqrt(Math.max(1 - over * over, 0));
    onShell(t, aFromR((v * 2 - 1) * w / halfWidth(t)), lift, p, n);
  });
  deco(slot(0.043, 0.072, 0.272, chLift + 0.0012), mat.hole, 'wheel-slot');

  // Roda: pneu arredondado com estrias transversais.
  const wheel = new THREE.Group(); wheel.name = 'scroll-wheel';
  const R = 0.098, HW = 0.033, tWheel = 0.172;
  const profile = [];
  for (let i = 0; i <= 24; i++) {
    const s = -1 + i / 12;
    profile.push(new THREE.Vector2(R - 0.012 * Math.pow(Math.abs(s), 4), s * HW));
  }
  profile.unshift(new THREE.Vector2(0.001, -HW)); profile.push(new THREE.Vector2(0.001, HW));
  const tyre = part(new THREE.LatheGeometry(profile, 72), mat.rubber, 'wheel', 2, wheel);
  tyre.rotation.z = PI / 2;
  const ribGeo = new THREE.BoxGeometry(HW * 1.62, 0.0075, 0.0072);
  const ribs = new THREE.InstancedMesh(ribGeo, mat.rib, 40);
  ribs.name = 'wheel-ribs'; ribs.userData.btn = 2;
  const m4 = new THREE.Matrix4(), q = new THREE.Quaternion(), one = new THREE.Vector3(1, 1, 1), xAxis = new THREE.Vector3(1, 0, 0);
  for (let i = 0; i < 40; i++) {
    const ang = i / 40 * PI * 2;
    q.setFromAxisAngle(xAxis, ang);
    m4.compose(new THREE.Vector3(0, Math.cos(ang) * R, Math.sin(ang) * R), q, one);
    ribs.setMatrixAt(i, m4);
  }
  wheel.add(ribs);
  wheel.position.set(0, topY(tWheel) - R + 0.03, zOf(tWheel));
  root.add(wheel);

  // Botões laterais (esquerda): índice 4 = avançar (dianteiro), 3 = voltar (traseiro).
  const halfT = 0.075, halfH = 0.022;
  for (const [tc, btn, name] of [[0.358, 4, 'side-forward'], [0.527, 3, 'side-back']]) {
    deco(relief(sidePill(tc, halfT + 0.007, halfH + 0.006, 0.0015, 0.0006)), mat.seam, name + '-gap');
    part(relief(sidePill(tc, halfT, halfH, 0.017)), mat.gloss, name, btn);
  }

  // Frente: recorte preto com a porta USB-C.
  const front = (hwBottom, hwTop, y0, y1, lift) => grid(16, 40, (u, v, p, n) => {
    const y = y0 + (y1 - y0) * u;
    const hw = (hwBottom + (hwTop - hwBottom) * u) * (1 - 0.12 * Math.pow(Math.abs(u * 2 - 1), 6));
    frontPoint((v * 2 - 1) * hw, y, lift, p, n);
  });
  deco(front(0.066, 0.084, 0.05, 0.106, 0.0016), mat.black, 'usb-recess');
  deco(front(0.033, 0.033, 0.066, 0.088, 0.0028), mat.skate, 'usb-shell');
  deco(front(0.027, 0.027, 0.071, 0.083, 0.004), mat.hole, 'usb-port');

  // Sola: aba preta que sai da borda da casca e fecha num fundo plano.
  const ring = (t, k, sign, p) => {
    shellPoint(t, sign > 0 ? -1 : PI + 1, p);
    const e = Math.sin(k * PI / 2), c = 1 - Math.cos(k * PI / 2);
    p.x *= 1 - 0.09 * c;
    p.y = p.y * (1 - e);
    p.z *= 1 - 0.012 * c;
    return p;
  };
  for (const sign of [1, -1]) {
    part(relief(grid(180, 10, (u, v, p, n) => {
      ring(ease(u, 0, 1), v, sign, p);
      n.set(sign, -v, 0).normalize();
    })), mat.base, 'sole-side');
  }
  part(grid(180, 2, (u, v, p, n) => {
    ring(ease(u, 0, 1), 1, 1, p);
    p.x *= 1 - 2 * v; p.y = 0; n.set(0, -1, 0);
  }), mat.base, 'sole');

  // Itens da sola: pés de deslize, sensor, botão DPI (5) e chave liga/desliga.
  const flat = (outline, holes, depth, y, m, name, btn) => {
    const shape = new THREE.Shape(outline);
    shape.holes = holes;
    const g = new THREE.ExtrudeGeometry(shape, { depth, bevelEnabled: true, bevelSize: 0.0025, bevelThickness: 0.0015, bevelSegments: 2, curveSegments: 32 });
    g.rotateX(PI / 2);                                  // (x, y da forma) -> (x, z); espessura para baixo
    g.translate(0, y, 0);
    return part(g, m, name, btn);
  };
  const skate = (t0, t1) => {
    const pts = [];
    const x = t => ring(t, 1, 1, new THREE.Vector3()).x * 0.84;
    for (let i = 0; i <= 20; i++) { const t = t0 + (t1 - t0) * i / 20; pts.push(new THREE.Vector2(x(t), zOf(t))); }
    for (let i = 20; i >= 0; i--) { const t = t0 + (t1 - t0) * i / 20; pts.push(new THREE.Vector2(-x(t), zOf(t))); }
    flat(pts, [], 0.004, -0.001, mat.skate, 'skate');
  };
  skate(0.045, 0.14);
  skate(0.84, 0.945);
  const circle = (r, z) => new THREE.Path().absarc(0, z, r, 0, PI * 2).getPoints(48);
  const pill = (hw, hl, x, z) => {
    const s = new THREE.Shape();
    s.absarc(x + hl - hw, z, hw, -PI / 2, PI / 2);
    s.absarc(x - hl + hw, z, hw, PI / 2, PI * 1.5);
    return s.getPoints(16);
  };
  flat(circle(0.062, zOf(0.47)), [new THREE.Path(circle(0.044, zOf(0.47)).reverse())], 0.002, -0.0005, mat.skate, 'sensor-ring');
  flat(circle(0.026, zOf(0.47)), [], 0.001, -0.0012, mat.gloss, 'sensor-lens');
  flat(circle(0.05, zOf(0.64)), [], 0.002, -0.0008, mat.rib, 'dpi-ring');
  flat(circle(0.037, zOf(0.64)), [], 0.004, -0.003, mat.insert, 'dpi-button', 5);
  flat(pill(0.025, 0.072, 0, zOf(0.76)), [], 0.001, -0.0008, mat.skate, 'switch-slot');
  flat(pill(0.019, 0.034, -0.032, zOf(0.76)), [], 0.004, -0.0026, mat.insert, 'switch-knob');

  // "AJ179" discreto no dorso, legível na vista de cima.
  const draw = (c, w, h) => {
    c.clearRect(0, 0, w, h);
    c.fillStyle = 'rgba(92,97,106,0.62)';
    c.font = '600 92px "Barlow Semi Condensed", "Barlow", "Segoe UI", sans-serif';
    c.textAlign = 'center'; c.textBaseline = 'middle';
    c.letterSpacing = '8px';
    c.fillText('AJ179', w / 2, h / 2);
  };
  const tex = canvasTexture(384, 128, draw);
  root.userData.fontReady = document.fonts?.load('600 92px "Barlow Semi Condensed"').then(() => {
    draw(tex.image.getContext('2d'), 384, 128);
    tex.needsUpdate = true;
  }).catch(() => {});
  const decal = deco(grid(24, 40, (u, v, p, n) => {
    const t = 0.775 - u * 0.075;                        // v=0 (base do texto) fica atrás
    onShell(t, aFromR((1 - 2 * v) * 0.105 / halfWidth(t)), 0.0016, p, n);
  }), new THREE.MeshStandardMaterial({ map: tex, transparent: true, depthWrite: false, roughness: 0.55, polygonOffset: true, polygonOffsetFactor: -2 }), 'wordmark');
  decal.renderOrder = 1;

  return root;
}

// Textura radial para a sombra de contato e a luz de chão.
const radial = () => canvasTexture(256, 256, (c, w) => {
  const g = c.createRadialGradient(w / 2, w / 2, 0, w / 2, w / 2, w / 2);
  g.addColorStop(0, 'rgba(255,255,255,1)');
  g.addColorStop(0.45, 'rgba(255,255,255,0.55)');
  g.addColorStop(1, 'rgba(255,255,255,0)');
  c.fillStyle = g; c.fillRect(0, 0, w, w);
});

// Ambiente de estúdio procedural: dá um reflexo leve sem carregar imagem.
function studioEnv(renderer) {
  const env = new THREE.Scene();
  env.background = new THREE.Color(0x1b1d22);
  const panel = (w, h, color, k, x, y, z) => {
    const m = new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({ color: new THREE.Color(color).multiplyScalar(k), side: THREE.DoubleSide }));
    m.position.set(x, y, z); m.lookAt(0, 0, 0); env.add(m);
  };
  panel(5, 3, 0xffffff, 1.7, 1, 5, 2);
  panel(1.2, 5, 0xbfd3ff, 1.4, -5, 1, -2);
  panel(1.5, 3, 0xffffff, 0.8, 5, 1.5, 0);
  panel(8, 8, 0x6b6f78, 0.6, 0, -6, 0);
  const pmrem = new THREE.PMREMGenerator(renderer);
  const rt = pmrem.fromScene(env, 0.035);
  pmrem.dispose();
  env.traverse(o => { if (o.isMesh) { o.geometry.dispose(); o.material.dispose(); } });
  return rt;
}

// Monta o visualizador num <canvas>: giro com arrasto, clique nas peças devolve o índice do botão.
export function mountMouseViewer(canvas, { onPick, onViewChange, view = 'iso' } = {}) {
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true, preserveDrawingBuffer: true });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.27;
  renderer.outputColorSpace = THREE.SRGBColorSpace;

  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(28, 1, 0.05, 50);
  const envRT = studioEnv(renderer);
  scene.environment = envRT.texture;
  scene.environmentIntensity = 0.55;
  scene.add(new THREE.HemisphereLight(0xe6ecf5, 0x4a4d55, 0.55));
  const key = new THREE.DirectionalLight(0xfff6ec, 1.5);
  key.position.set(1.6, 2.6, 1.3); scene.add(key);
  const rim = new THREE.DirectionalLight(0x8fb0ea, 1.05); rim.position.set(-2.2, 0.9, -1.8); scene.add(rim);
  const under = new THREE.DirectionalLight(0xdde4ef, 1.0); under.position.set(0.8, -2, 0.6); scene.add(under);

  // Chão: tudo de face única, então some sozinho na vista de baixo.
  const soft = radial();
  const floor = (w, h, m, y, order) => {
    const mesh = new THREE.Mesh(new THREE.PlaneGeometry(w, h), m);
    mesh.rotation.x = -PI / 2; mesh.position.y = y; mesh.renderOrder = order;
    scene.add(mesh);
    return mesh;
  };
  const glow = new THREE.MeshBasicMaterial({ map: soft, color: ACCENT, transparent: true, opacity: 0.3, depthWrite: false, toneMapped: false });
  floor(1.55, 2.1, glow, -0.012, -3);
  floor(0.86, 1.46, new THREE.MeshBasicMaterial({ map: soft, color: 0x000000, transparent: true, opacity: 0.75, depthWrite: false }), -0.008, -2);

  const model = createAJ179Model();
  scene.add(model);

  const VIEWS = { iso: [0.82, 0.55], top: [PI, 1.54], side: [PI / 2, 0.09], bottom: [0, -1.53] };
  let [yaw, pitch] = VIEWS[view] || VIEWS.iso;
  let target = [yaw, pitch], dist = 3, raf = 0, disposed = false;
  const CY = 0.16;

  function place() {
    camera.position.set(Math.sin(yaw) * Math.cos(pitch) * dist, CY + Math.sin(pitch) * dist, Math.cos(yaw) * Math.cos(pitch) * dist);
    camera.lookAt(0, CY, 0);
  }
  function resize() {
    const w = canvas.clientWidth || 400, h = canvas.clientHeight || 300;
    renderer.setSize(w, h, false); camera.aspect = w / h; camera.updateProjectionMatrix();
    // Enquadra a esfera que envolve o mouse no menor ângulo de visão.
    const vf = THREE.MathUtils.degToRad(camera.fov), hf = 2 * Math.atan(Math.tan(vf / 2) * camera.aspect);
    dist = 0.66 / Math.sin(Math.min(vf, hf) / 2);
  }

  // Desenha só quando algo muda (arrasto, troca de vista, destaque, redimensionar): parado = 0% de GPU.
  const still = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches || document.documentElement.dataset.animacoes === 'off';
  function frame() {
    raf = 0;
    const k = still() ? 1 : 0.14;
    yaw += (target[0] - yaw) * k; pitch += (target[1] - pitch) * k;
    const moving = Math.abs(target[0] - yaw) > 1e-3 || Math.abs(target[1] - pitch) > 1e-3;
    if (!moving) [yaw, pitch] = target;
    place(); renderer.render(scene, camera);
    if (moving) invalidate();
  }
  function invalidate() { if (!raf && !disposed) raf = requestAnimationFrame(frame); }

  const events = new AbortController(), on = (type, fn) => canvas.addEventListener(type, fn, { signal: events.signal });
  let dragging = false, moved = 0, lx = 0, ly = 0;
  on('pointerdown', e => { dragging = true; moved = 0; lx = e.clientX; ly = e.clientY; canvas.setPointerCapture(e.pointerId); });
  on('pointermove', e => {
    if (!dragging) return;
    const dx = e.clientX - lx, dy = e.clientY - ly; lx = e.clientX; ly = e.clientY; moved += Math.abs(dx) + Math.abs(dy);
    if (moved <= 4) return;
    target = [target[0] - dx * 0.01, clamp(target[1] + dy * 0.008, -1.53, 1.54)];
    onViewChange?.(null);
    invalidate();
  });
  const ray = new THREE.Raycaster(), ndc = new THREE.Vector2();
  on('pointercancel', () => { dragging = false; });
  on('pointerup', e => {
    const wasDragging = dragging;
    dragging = false;
    if (!wasDragging || moved > 4 || !onPick) return;
    const r = canvas.getBoundingClientRect();
    ndc.set((e.clientX - r.left) / r.width * 2 - 1, -(e.clientY - r.top) / r.height * 2 + 1);
    camera.updateMatrixWorld();
    ray.setFromCamera(ndc, camera);
    // Só vale a primeira superfície atingida: não dá para clicar através da carcaça.
    const btn = ray.intersectObject(model, true)[0]?.object.userData.btn;
    if (btn !== undefined) onPick(btn);
  });

  const observer = new ResizeObserver(() => { resize(); invalidate(); });
  observer.observe(canvas);
  model.userData.fontReady?.then(invalidate);
  resize(); invalidate();

  // Destaque por cor + brilho próprio: aparece tanto na peça branca quanto na preta.
  const highlighted = new Map();
  const hiMaterial = base => {
    if (!highlighted.has(base)) {
      const m = base.clone();
      m.color.set(0xe8453c);
      m.emissive.set(ACCENT); m.emissiveIntensity = 0.28;
      highlighted.set(base, m);
    }
    return highlighted.get(base);
  };

  const probe = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  probe.canvas.width = probe.canvas.height = 1;

  window.__aj179Renderer = renderer;
  return {
    setView(name) {
      if (!VIEWS[name]) return;
      const [y, p] = VIEWS[name];
      // Gira pelo caminho mais curto, mesmo depois de várias voltas arrastando.
      target = [y + Math.round((yaw - y) / (2 * PI)) * 2 * PI, p];
      invalidate();
    },
    highlight(btn) {
      model.traverse(o => {
        if (!o.isMesh || o.userData.btn === undefined) return;
        o.userData.baseMat ||= o.material;
        o.material = o.userData.btn === btn ? hiMaterial(o.userData.baseMat) : o.userData.baseMat;
      });
      invalidate();
    },
    setLed(cssColor) {
      probe.clearRect(0, 0, 1, 1);
      probe.fillStyle = '#d92b23'; probe.fillStyle = cssColor;
      probe.fillRect(0, 0, 1, 1);
      const [r, g, b] = probe.getImageData(0, 0, 1, 1).data;
      glow.color.setRGB(r / 255, g / 255, b / 255, THREE.SRGBColorSpace);
      model.getObjectByName('dpi-led').material.color.copy(glow.color);
      invalidate();
    },
    dispose() {
      disposed = true;
      if (raf) cancelAnimationFrame(raf);
      events.abort();
      observer.disconnect();
      scene.traverse(o => {
        if (!o.isMesh) return;
        o.geometry.dispose();
        for (const m of [o.userData.baseMat || o.material]) { m.map?.dispose(); m.dispose(); }
      });
      highlighted.forEach(m => m.dispose());
      envRT.dispose();
      // Devolve o contexto limpo: um novo visualizador no mesmo canvas reclamaria do estado herdado.
      const gl = renderer.getContext();
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
      renderer.dispose();
    },
  };
}
