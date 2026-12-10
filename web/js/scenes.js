// Tema latar + Pet: tombol palet di pojok kanan atas membuka panel di sisi kanan dengan dua tab: "Tema latar" (latar bergambar) dan "Pet" (js/pets.js).
// Gambar latar dibuat sebagai SVG di sini (tanpa berkas gambar), warna panel & aksen diatur oleh css/scenes.css
// lewat atribut data-scene di <html>. Pilihan disimpan di peramban (localStorage) dan dipasang lebih awal oleh theme.js.
import { h, icon } from './util.js';
import { mountFx, setFx } from './fx.js';
import { mountPet, petPane } from './pets.js';

const KEY = 'neva.scene';
const KEY_ANIM = 'neva.sceneAnim';
export const SCENES = [
  { id: '', name: 'Bawaan', sub: 'Krem & teal, tanpa gambar' },
  { id: 'ubur', name: 'Ubur-ubur pixel', sub: 'Laut dalam bergaya 8-bit' },
  { id: 'cyber', name: 'Cyberpunk', sub: 'Kota neon di malam hujan' },
  { id: 'alam', name: 'Alam', sub: 'Bukit, pinus, dan awan pagi' },
  { id: 'galaxy', name: 'Galaxy', sub: 'Box bercahaya saat disentuh kursor' },
  { id: 'natal', name: 'Malam Natal', sub: 'Salju menumpuk, sapu dengan kursor' },
];
const valid = (id) => SCENES.some((s) => s.id === id);
const NS = 'http://www.w3.org/2000/svg';
const num = (n) => Math.round(n * 10) / 10;
const rng = (seed) => () => { seed = (seed * 1664525 + 1013904223) >>> 0; return seed / 4294967296; };
const wrap = (inner) => `<svg xmlns="${NS}" viewBox="0 0 1600 900" preserveAspectRatio="xMidYMid slice" aria-hidden="true" focusable="false">${inner}</svg>`;

/** Baris-baris huruf → kotak piksel (kotak berurutan yang sama digabung). */
function rects(rows, u, row0 = 0) {
  let out = '';
  rows.forEach((row, r) => {
    let c = 0;
    while (c < row.length) {
      const ch = row[c];
      if (ch === '.') { c++; continue; }
      let e = c; while (e < row.length && row[e] === ch) e++;
      out += `<rect class="p${ch}" x="${c * u}" y="${(r + row0) * u}" width="${(e - c) * u}" height="${u}"/>`;
      c = e;
    }
  });
  return out;
}

// ---------------------------------------------------------------- ubur-ubur pixel
const JELLY = [
  '.....dddddd.....',
  '...ddbbbbbbdd...',
  '..dbbhhhbbbbbd..',
  '.dbbhhbbbbbbbbd.',
  '.dbhhbbbbbbbbbd.',
  'dbbhbbbggbbbbbbd',
  'dbbbbbgggbbbbbbd',
  'dbbbbbbggbbbbbbd',
  'dbbbbbbbbbbbbbbd',
  'ddbbbbbbbbbbbbdd',
  '.dd.dbbbbbbd.dd.',
  '..d..dd..dd..d..',
];
const TENT_A = ['...t..t..t..t...', '...t.t....t.t...', '..t..t..t..t....', '...t..t..t..t...', '..t....t..t.....', '...t..t....t....'];
const TENT_B = ['...t..t..t..t...', '....t..t..t.t...', '...t..t..t...t..', '..t..t..t..t....', '...t....t..t....', '..t..t....t.....'];
const CORAL = ['..k...k..', '..k.k.k..', 'k.kkkkk.k', 'kkkkkkkkk', '.kkkkkkk.'];

function ubur(p, thumb) {
  const r = rng(7);
  let s = `<defs><linearGradient id="${p}bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#0d2f5a"/><stop offset=".5" stop-color="#0a2044"/><stop offset="1" stop-color="#040b1a"/></linearGradient>
<linearGradient id="${p}ray" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#9fe8ff" stop-opacity=".22"/><stop offset="1" stop-color="#9fe8ff" stop-opacity="0"/></linearGradient></defs>`;
  s += `<rect width="1600" height="900" fill="url(#${p}bg)"/>`;
  for (const [x, w, sk] of [[120, 90, 300], [520, 140, 380], [900, 100, 320], [1280, 160, 420]]) {
    s += `<polygon class="sc-ray" style="animation-delay:${num(-x / 100)}s" points="${x},0 ${x + w},0 ${x + w + sk},900 ${x + sk - 60},900" fill="url(#${p}ray)"/>`;
  }
  for (let i = 0; i < (thumb ? 34 : 70); i++) {
    s += `<rect class="sc-tw" x="${Math.round(r() * 396) * 4}" y="${Math.round(r() * 200) * 4}" width="4" height="4" fill="#bfeaff" style="--d:${num(2 + r() * 4)}s;--l:${num(-r() * 5)}s"/>`;
  }
  if (!thumb) {
    for (let i = 0; i < 34; i++) {
      const z = [6, 8, 10, 12][Math.floor(r() * 4)];
      s += `<rect class="sc-rise" x="${Math.round(r() * 190) * 8}" y="920" width="${z}" height="${z}" fill="none" stroke="#cdeeff" stroke-width="2" style="--d:${num(10 + r() * 14)}s;--l:${num(-r() * 24)}s"/>`;
    }
  }
  const jelly = (x, y, u, color, bd, bl) => `<g transform="translate(${x} ${y})" style="color:${color}"><g class="sc-bob" style="--bd:${bd}s;--bl:${bl}s">${rects(JELLY, u)}<g class="sc-ta">${rects(TENT_A, u, JELLY.length)}</g><g class="sc-tb">${rects(TENT_B, u, JELLY.length)}</g></g></g>`;
  s += jelly(150, 250, 10, '#7dd3fc', 7, -2) + jelly(420, 40, 6, '#fda4af', 6, -4) + jelly(640, 470, 7, '#c4b5fd', 8, -1)
    + jelly(940, 600, 5, '#fde68a', 5, -3) + jelly(1050, 90, 14, '#ff7ac8', 9, -5) + jelly(1330, 470, 9, '#5eead4', 7, -6);
  const seabed = (base, color) => {
    let d = 'M0 900'; const tops = [];
    for (let x = 0; x < 1600; x += 32) { const y = base + Math.floor(r() * 4) * 16; tops.push(y); d += ` V${y} H${x + 32}`; }
    return { path: `<path d="${d} V900Z" fill="${color}"/>`, tops };
  };
  const back = seabed(740, '#0b2a46'); const front = seabed(808, '#06182b');
  s += back.path + front.path;
  [[3, '#ff7ab6'], [11, '#ffa45e'], [19, '#c084fc'], [27, '#ff7ab6'], [36, '#5eead4'], [44, '#ffa45e']].forEach(([i, c]) => {
    s += `<g transform="translate(${i * 32} ${front.tops[i] - 5 * 8})" style="color:${c}">${rects(CORAL, 8)}</g>`;
  });
  return s;
}

// ---------------------------------------------------------------- cyberpunk
function cyber(p, thumb) {
  const r = rng(11); const HZ = 660;
  let s = `<defs>
<linearGradient id="${p}sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#05010f"/><stop offset=".4" stop-color="#190536"/><stop offset=".68" stop-color="#5a0e72"/><stop offset=".82" stop-color="#d11a83"/><stop offset="1" stop-color="#ff5aa0"/></linearGradient>
<linearGradient id="${p}sun" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#ffe45e"/><stop offset=".55" stop-color="#ff7a4a"/><stop offset="1" stop-color="#ff2d95"/></linearGradient>
<linearGradient id="${p}gnd" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2a0640"/><stop offset="1" stop-color="#05010d"/></linearGradient>
<mask id="${p}m"><rect width="1600" height="900" fill="#fff"/>${[[470, 4], [498, 7], [526, 10], [554, 13], [582, 16]].map(([y, hh]) => `<rect x="560" y="${y}" width="480" height="${hh}" fill="#000"/>`).join('')}</mask>
<filter id="${p}gl" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="4" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs>`;
  s += `<rect width="1600" height="900" fill="url(#${p}sky)"/>`;
  for (let i = 0; i < 60; i++) s += `<circle cx="${num(r() * 1600)}" cy="${num(r() * 380)}" r="${num(0.6 + r() * 1.3)}" fill="#fff" opacity="${num(0.25 + r() * 0.6)}"/>`;
  s += `<circle cx="800" cy="430" r="200" fill="url(#${p}sun)" mask="url(#${p}m)"/>`;
  const pal = ['#22d3ee', '#ff3ea5', '#ffe45e', '#22d3ee'];
  const near = [];
  const city = (minW, maxW, minH, maxH, fill, lit, edge, keep) => {
    let x = -20, out = '';
    while (x < 1620) {
      const w = minW + r() * (maxW - minW);
      let hh = minH + r() * (maxH - minH);
      if (x + w / 2 > 560 && x + w / 2 < 1040) hh = Math.min(hh, keep ? 130 : 90); // sisakan matahari
      out += `<rect x="${num(x)}" y="${num(HZ - hh)}" width="${num(w)}" height="${num(hh)}" fill="${fill}"${edge ? ` stroke="${edge}" stroke-width="1.5"` : ''}/>`;
      if (lit) {
        for (let cx = x + 8; cx < x + w - 10; cx += 14) for (let cy = HZ - hh + 14; cy < HZ - 10; cy += 18) {
          if (r() < lit) out += `<rect x="${num(cx)}" y="${num(cy)}" width="6" height="9" fill="${pal[Math.floor(r() * pal.length)]}" opacity="${num(0.55 + r() * 0.4)}"/>`;
        }
      }
      if (keep) {
        near.push({ x, w, top: HZ - hh });
        if (hh > 360 && r() < 0.6) out += `<line x1="${num(x + w / 2)}" y1="${num(HZ - hh)}" x2="${num(x + w / 2)}" y2="${num(HZ - hh - 40)}" stroke="#ff3ea5" stroke-width="2"/><circle class="sc-blink" cx="${num(x + w / 2)}" cy="${num(HZ - hh - 42)}" r="3.5" fill="#ff2d4a" style="animation-delay:${num(-r() * 1.6)}s"/>`;
      }
      x += w + (r() < 0.3 ? r() * 14 : 0);
    }
    return out;
  };
  s += city(40, 110, 120, 330, '#1d0b3d', 0.06, null, false);
  s += city(60, 140, 200, 480, '#0a0420', 0.26, 'rgba(255,62,165,.35)', true);
  near.filter((b) => b.top < HZ - 300).slice(0, 4).forEach((b, i) => {
    const c = i % 2 ? '#ff3ea5' : '#22d3ee';
    s += `<rect class="sc-glow" x="${num(b.x + b.w * 0.2)}" y="${num(b.top + 40)}" width="14" height="${90 + i * 18}" rx="3" fill="none" stroke="${c}" stroke-width="4" filter="url(#${p}gl)"/>`;
  });
  s += `<rect y="${HZ}" width="1600" height="${900 - HZ}" fill="url(#${p}gnd)"/>`;
  let g = '';
  for (let k = -10; k <= 10; k++) g += `<line x1="800" y1="${HZ}" x2="${800 + k * 230}" y2="900"/>`;
  for (let j = 1; j <= 7; j++) { const y = HZ + (900 - HZ) * Math.pow(j / 7, 2.1); g += `<line x1="0" y1="${num(y)}" x2="1600" y2="${num(y)}"/>`; }
  s += `<g stroke="#ff3ea5" stroke-opacity=".6" stroke-width="1.6" class="sc-glow">${g}</g><rect y="${HZ - 1}" width="1600" height="3" fill="#ff7ac8" filter="url(#${p}gl)"/>`;
  if (!thumb) {
    [[190, 22, -4, '#22d3ee'], [250, 30, -12, '#ff3ea5'], [320, 18, -7, '#ffe45e'], [140, 26, -18, '#ff3ea5']].forEach(([y, d, l, c]) => {
      s += `<g class="sc-car" style="--d:${d}s;--l:${l}s"><rect x="-70" y="${y}" width="70" height="3" fill="${c}" opacity=".45"/><rect x="0" y="${y}" width="30" height="3" fill="#fff"/></g>`;
    });
    for (let i = 0; i < 64; i++) {
      const x = num(r() * 1700 - 50);
      s += `<line class="sc-rain" x1="${x}" y1="-60" x2="${num(x - 8)}" y2="-30" stroke="#b9d7ff" stroke-opacity=".35" style="--d:${num(0.7 + r() * 0.7)}s;--l:${num(-r() * 1.5)}s"/>`;
    }
  }
  return s;
}

// ---------------------------------------------------------------- alam
function alam(p, thumb) {
  const r = rng(23);
  const hill = (base, amp, fr, ph) => (x) => base + amp * (Math.sin(x * fr + ph) * 0.6 + Math.sin(x * fr * 2.3 + ph * 1.7) * 0.4);
  const path = (fn, fill) => { let d = `M0 900 L0 ${num(fn(0))}`; for (let x = 20; x <= 1600; x += 20) d += ` L${x} ${num(fn(x))}`; return `<path d="${d} L1600 900Z" fill="${fill}"/>`; };
  const pine = (x, y, H, W, c) => `<path fill="${c}" d="M${num(x)} ${num(y - H)} L${num(x + W * .34)} ${num(y - H * .62)} L${num(x + W * .16)} ${num(y - H * .62)} L${num(x + W * .5)} ${num(y - H * .3)} L${num(x + W * .24)} ${num(y - H * .3)} L${num(x + W * .62)} ${num(y - H * .04)} L${num(x - W * .62)} ${num(y - H * .04)} L${num(x - W * .24)} ${num(y - H * .3)} L${num(x - W * .5)} ${num(y - H * .3)} L${num(x - W * .16)} ${num(y - H * .62)} L${num(x - W * .34)} ${num(y - H * .62)}Z"/><rect x="${num(x - W * .06)}" y="${num(y - H * .05)}" width="${num(W * .12)}" height="${num(H * .08)}" fill="${c}"/>`;
  const pines = (fn, c, gap, hmin, hmax) => { let out = '', x = 10 + r() * 30; while (x < 1600) { const H = hmin + r() * (hmax - hmin); out += pine(x, fn(x) + 6, H, H * 0.48, c); x += gap * (0.6 + r() * 0.9); } return out; };
  const cloud = (x, y, sc, d, l) => `<g transform="translate(${x} ${y}) scale(${sc})"><g class="sc-cloud" style="--d:${d}s;--l:${l}s" fill="#fff" fill-opacity=".82"><ellipse cx="0" cy="0" rx="90" ry="26"/><ellipse cx="-50" cy="-14" rx="44" ry="26"/><ellipse cx="14" cy="-28" rx="52" ry="32"/><ellipse cx="60" cy="-8" rx="40" ry="22"/></g></g>`;
  const h0 = hill(560, 55, .004, 1), h1 = hill(630, 60, .0055, 2.2), h2 = hill(700, 55, .0065, 4), h3 = hill(775, 45, .008, 5.5), h4 = hill(850, 22, .011, .5);
  let s = `<defs><linearGradient id="${p}sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#8fd3ea"/><stop offset=".55" stop-color="#cfeadf"/><stop offset=".8" stop-color="#f8f0cf"/></linearGradient>
<radialGradient id="${p}sun"><stop offset="0" stop-color="#fff8cf" stop-opacity=".95"/><stop offset=".35" stop-color="#fff3b8" stop-opacity=".55"/><stop offset="1" stop-color="#fff3b8" stop-opacity="0"/></radialGradient>
<linearGradient id="${p}mist" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="0"/><stop offset=".5" stop-color="#fff" stop-opacity=".32"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient></defs>`;
  s += `<rect width="1600" height="900" fill="url(#${p}sky)"/><circle cx="1180" cy="200" r="340" fill="url(#${p}sun)"/><circle cx="1180" cy="200" r="62" fill="#fffbe0"/>`;
  s += cloud(260, 170, 1.3, 110, -30) + cloud(700, 110, 0.9, 80, -50) + cloud(1050, 300, 1.1, 100, -10) + cloud(1450, 140, 0.8, 90, -70) + cloud(480, 330, 0.7, 120, -20);
  if (!thumb) {
    for (let i = 0; i < 3; i++) s += `<g transform="translate(0 ${200 + i * 55})"><path class="sc-bird" d="M0 0 q8 -9 16 0 q8 -9 16 0" fill="none" stroke="#35564a" stroke-width="2" stroke-linecap="round" style="--d:${46 + i * 9}s;--l:${-i * 15}s"/></g>`;
  }
  s += path(h0, '#b9dccf') + path(h1, '#93c7ad') + `<rect y="560" width="1600" height="200" fill="url(#${p}mist)"/>`;
  s += path(h2, '#64a67f') + pines(h2, '#4c8f6a', 70, 46, 90);
  s += path(h3, '#3f8159') + pines(h3, '#2f6a4a', 90, 70, 130);
  s += path(h4, '#2b6246');
  if (!thumb) {
    for (let i = 0; i < 26; i++) s += `<circle class="sc-pol" cx="${num(r() * 1600)}" cy="${num(420 + r() * 440)}" r="${num(1.6 + r() * 2)}" fill="#fff" style="--d:${num(6 + r() * 8)}s;--l:${num(-r() * 12)}s"/>`;
  }
  return s;
}

// ---------------------------------------------------------------- galaxy
function galaxy(p, thumb) {
  const r = rng(31);
  const gauss = () => (r() + r() + r() - 1.5) / 1.5;
  const dot = (x, y, rad, c, o) => `<circle cx="${num(x)}" cy="${num(y)}" r="${num(rad)}" fill="${c}" opacity="${num(o)}"/>`;
  const neb = (id, c, o) => `<radialGradient id="${p}${id}"><stop offset="0" stop-color="${c}" stop-opacity="${o}"/><stop offset="1" stop-color="${c}" stop-opacity="0"/></radialGradient>`;
  let s = `<defs>${neb('n1', '#7a3cff', .5)}${neb('n2', '#0fa9d8', .34)}${neb('n3', '#e0489a', .3)}${neb('core', '#ffe9c9', .95)}</defs><rect width="1600" height="900" fill="#06041a"/>`;
  s += `<ellipse cx="420" cy="700" rx="620" ry="330" fill="url(#${p}n1)"/><ellipse cx="980" cy="500" rx="520" ry="240" transform="rotate(-24 980 500)" fill="url(#${p}n2)"/><ellipse cx="1260" cy="240" rx="480" ry="320" fill="url(#${p}n3)"/>`;
  const tint = ['#ffffff', '#cfe0ff', '#ffd9f2', '#a8ecff'];
  // pita bima sakti melintang
  for (let i = 0; i < (thumb ? 180 : 620); i++) { const x = r() * 1600; s += dot(x, 820 - x * .42 + gauss() * 130, .5 + r() * 1.1, tint[(r() * 4) | 0], .25 + r() * .55); }
  // galaksi spiral
  let sp = '';
  for (let arm = 0; arm < 3; arm++) {
    for (let i = 0; i < (thumb ? 90 : 260); i++) {
      const t = r(), a = arm * 2.094 + t * 4.4 + gauss() * .32, d = 16 + t * 300 + gauss() * 22;
      sp += dot(Math.cos(a) * d, Math.sin(a) * d, .6 + (1 - t) * 1.5 + r() * .6, t < .3 ? '#ffe6c4' : tint[1 + ((r() * 3) | 0)], 1 - t * .5);
    }
  }
  s += `<g transform="translate(900 610) rotate(-18) scale(1.7 .9)">${sp}<circle r="95" fill="url(#${p}core)"/></g>`;
  for (let i = 0; i < (thumb ? 30 : 90); i++) s += `<circle class="sc-tw" cx="${num(r() * 1600)}" cy="${num(r() * 900)}" r="${num(.9 + r() * 1.5)}" fill="#fff" style="--d:${num(2 + r() * 4)}s;--l:${num(-r() * 5)}s"/>`;
  if (!thumb) {
    for (const [x, y, d] of [[260, 80, 11], [900, 40, 17]]) s += `<g transform="translate(${x} ${y})"><path class="sc-shoot" d="M0 0 L-120 -52" stroke="#dff4ff" stroke-width="2" stroke-linecap="round" style="--d:${d}s"/></g>`;
  }
  return s;
}

// ---------------------------------------------------------------- malam natal
function natal(p, thumb) {
  const r = rng(25);
  let s = `<defs><linearGradient id="${p}sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#070d24"/><stop offset=".6" stop-color="#14244a"/><stop offset="1" stop-color="#2f4372"/></linearGradient>
<linearGradient id="${p}hill" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#7b92c4"/><stop offset=".5" stop-color="#455a8d"/><stop offset="1" stop-color="#35487a"/></linearGradient>
<radialGradient id="${p}moon"><stop offset="0" stop-color="#fff4d6" stop-opacity=".55"/><stop offset="1" stop-color="#fff4d6" stop-opacity="0"/></radialGradient></defs>`;
  s += `<rect width="1600" height="900" fill="url(#${p}sky)"/><circle cx="1330" cy="170" r="230" fill="url(#${p}moon)"/><circle cx="1330" cy="170" r="54" fill="#fdf1cf"/><circle cx="1352" cy="154" r="46" fill="#14213f" opacity=".16"/>`;
  for (let i = 0; i < (thumb ? 40 : 110); i++) s += `<circle class="sc-tw" cx="${num(r() * 1600)}" cy="${num(r() * 480)}" r="${num(.7 + r() * 1.3)}" fill="#fff" style="--d:${num(2 + r() * 4)}s;--l:${num(-r() * 5)}s"/>`;
  s += '<path d="M0 700 Q300 610 640 700 T1280 690 T1600 660 V900 H0Z" fill="#3d5285"/>';
  const house = (x, y, w, hh, c) => {
    let o = `<path d="M${x} ${y} h${w} v${-hh} l${-w / 2} ${-w * .42} l${-w / 2} ${w * .42}Z" fill="${c}"/><path d="M${x - 8} ${y - hh} L${x + w / 2} ${y - hh - w * .46} L${x + w + 8} ${y - hh}" fill="none" stroke="#eef4ff" stroke-width="11" stroke-linecap="round" stroke-linejoin="round"/>`;
    for (let i = 0; i < Math.floor(w / 44); i++) o += `<rect class="sc-glow" x="${x + 16 + i * 42}" y="${y - hh + 22}" width="20" height="24" rx="3" fill="#ffcf6b"/>`;
    return o;
  };
  s += house(90, 770, 150, 90, '#26324f') + house(270, 790, 110, 70, '#33284a') + house(420, 760, 180, 105, '#24304c') + house(900, 780, 130, 80, '#33284a') + house(1050, 765, 170, 100, '#26324f');
  s += '<path d="M0 780 Q360 730 760 790 T1600 750 V900 H0Z" fill="url(#${p}hill)" stroke="#b9cbee" stroke-width="5"/>';
  // pohon natal
  const cx = 1420;
  s += `<rect x="${cx - 16}" y="778" width="32" height="46" fill="#4a3226"/>`;
  for (const [y, w, hh] of [[790, 250, 150], [700, 200, 135], [615, 148, 120]]) s += `<path d="M${cx - w / 2} ${y} L${cx} ${y - hh} L${cx + w / 2} ${y} Q${cx} ${y - 26} ${cx - w / 2} ${y}Z" fill="#17503f"/>`;
  const lamp = ['#ff6b5e', '#ffd46b', '#7fd0ff'];
  [[-86, 758], [-30, 744], [34, 750], [92, 764], [-62, 672], [4, 662], [64, 678], [-40, 592], [30, 586], [-8, 540]].forEach(([dx, y], i) => {
    s += `<circle class="sc-tw" cx="${cx + dx}" cy="${y}" r="7" fill="${lamp[i % 3]}" style="--d:${num(1.2 + (i % 4) * .35)}s;--l:${num(-i * .3)}s"/>`;
  });
  s += `<path class="sc-glow" d="M${cx} 462 l11 28 30 2 -23 19 8 29 -26 -17 -26 17 8 -29 -23 -19 30 -2Z" fill="#ffd46b"/>`;
  s += `<path d="M0 860 Q420 820 900 868 T1600 840 V900 H0Z" fill="url(#${p}hill)" stroke="#b9cbee" stroke-width="5"/>`;
  return s;
}

const BUILD = { ubur, cyber, alam, galaxy, natal };
const sceneSvg = (id, prefix, thumb) => (BUILD[id] ? wrap(BUILD[id](prefix, thumb)) : '');

// ---------------------------------------------------------------- antarmuka
const root = document.documentElement;
let cur = '';
try { const v = localStorage.getItem(KEY) || ''; if (valid(v)) cur = v; } catch { /* abaikan */ }
let animOn = true;
try { animOn = localStorage.getItem(KEY_ANIM) !== '0'; } catch { /* abaikan */ }

const layer = h('div', { id: 'scene', 'aria-hidden': 'true' });
let swapTimer = 0;

export function applyScene(id, { save = true, instant = false } = {}) {
  if (!valid(id)) id = '';
  cur = id;
  if (id) root.dataset.scene = id; else delete root.dataset.scene;
  if (save) { try { localStorage.setItem(KEY, id); } catch { /* abaikan */ } }
  clearTimeout(swapTimer);
  const paint = () => { layer.innerHTML = sceneSvg(id, 's', false); layer.style.opacity = id ? '1' : '0'; };
  if (instant) paint(); else { layer.style.opacity = '0'; swapTimer = setTimeout(paint, 220); }
  setFx(id, animOn);
  syncCards();
}

function setAnim(on) {
  animOn = on;
  if (on) delete root.dataset.sceneAnim; else root.dataset.sceneAnim = 'off';
  try { localStorage.setItem(KEY_ANIM, on ? '1' : '0'); } catch { /* abaikan */ }
  setFx(cur, on);
}

const card = (s) => {
  const thumb = h('div', { class: `sc-thumb${s.id ? '' : ' def'}` });
  if (s.id) thumb.innerHTML = sceneSvg(s.id, `t${s.id}`, true);
  return h('button', { class: 'sc-card', type: 'button', 'data-id': s.id, 'aria-pressed': 'false', onclick: () => applyScene(s.id) },
    thumb,
    h('div', { class: 'sc-meta' }, h('div', {}, h('b', {}, s.name), h('small', {}, s.sub)), h('span', { class: 'sc-check' }, icon('check'))));
};

const btn = h('button', { class: 'sc-btn', type: 'button', title: 'Tema latar & pet', 'aria-label': 'Tema latar dan pet', 'aria-haspopup': 'dialog', 'aria-expanded': 'false', onclick: () => setOpen(!drawer.classList.contains('open')) }, icon('palette'));
const TABS = [['tema', 'Tema latar'], ['pet', 'Pet']];
const tabBtns = TABS.map(([id, label]) => h('button', { class: 'sc-tab', type: 'button', role: 'tab', id: `sc-tab-${id}`, 'data-tab': id, 'aria-selected': 'false', 'aria-controls': `sc-pane-${id}`, onclick: () => setTab(id), onkeydown: tabKeys }, label));
const themePane = h('div', { class: 'sc-pane', id: 'sc-pane-tema', role: 'tabpanel' },
  h('p', { class: 'sc-sub' }, 'Pilih suasana latar. Warna panel dan aksen ikut menyesuaikan.'),
  h('div', { class: 'sc-list' }, SCENES.map(card)),
  h('label', { class: 'sc-foot' }, h('span', {}, 'Animasi latar'), h('input', { type: 'checkbox', checked: animOn, onchange: (e) => setAnim(e.target.checked) })));
const pane = { tema: themePane, pet: petPane() };
const drawer = h('aside', { class: 'sc-drawer', role: 'dialog', 'aria-label': 'Tema latar dan pet' },
  h('div', { class: 'sc-head' }, h('div', { class: 'sc-tabs', role: 'tablist', 'aria-label': 'Tampilan' }, tabBtns),
    h('button', { class: 'ic-btn', type: 'button', title: 'Tutup', 'aria-label': 'Tutup', onclick: () => setOpen(false) }, icon('x'))),
  themePane, pane.pet);
let tab = 'tema';
try { const v = localStorage.getItem('neva.sceneTab'); if (v === 'pet') tab = 'pet'; } catch { /* abaikan */ }
function setTab(id, focus = false) {
  tab = id;
  try { localStorage.setItem('neva.sceneTab', id); } catch { /* abaikan */ }
  tabBtns.forEach((b) => { const on = b.dataset.tab === id; b.setAttribute('aria-selected', String(on)); b.tabIndex = on ? 0 : -1; if (on && focus) b.focus(); });
  for (const k of Object.keys(pane)) pane[k].hidden = k !== id;
}
function tabKeys(e) {
  if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return;
  e.preventDefault(); setTab(tab === 'tema' ? 'pet' : 'tema', true);
}
setTab(tab);
drawer.inert = true;

function syncCards() {
  drawer.querySelectorAll('.sc-card').forEach((c) => c.setAttribute('aria-pressed', String(c.dataset.id === cur)));
}

function setOpen(open, focusBack = true) {
  drawer.classList.toggle('open', open);
  drawer.inert = !open;
  btn.setAttribute('aria-expanded', String(open));
  if (open) setTimeout(() => (drawer.querySelector('.sc-tab[aria-selected=true]'))?.focus(), 80);
  else if (focusBack && drawer.contains(document.activeElement)) btn.focus();
}

document.addEventListener('pointerdown', (e) => {
  if (drawer.classList.contains('open') && !drawer.contains(e.target) && !btn.contains(e.target)) setOpen(false, false);
});
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && drawer.classList.contains('open')) setOpen(false); });

document.body.prepend(layer);
document.body.append(btn, drawer);
mountFx(layer);
mountPet();
if (!animOn) root.dataset.sceneAnim = 'off';
applyScene(cur, { save: false, instant: true });
