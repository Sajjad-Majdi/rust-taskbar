// Runs the approved Start menu page's own search, packing and category rules on its own data and writes the answers
// as a test fixture for core/src/startmenu. Names that belong to one PC only are replaced by invented ones first.
//   node tools/startmenu-page.mjs <index.html> core/src/startmenu/page-fixture.json
import fs from 'node:fs';
const [, , page, out] = process.argv;
const names = {
  Kargah: 'Workbench', Goya: 'Gallery One', Bionic: 'Readmore', RDM: 'QLN', RPlayer: 'LPlayer', Squish: 'Squeeze', 'Open Design': 'Open Sketch',
  'Rust File Explorer': 'Iron File Explorer', 'Rust Task Manager': 'Iron Task Manager', 'دفترچه کنکور ارشد': 'دفترچه یادداشت درسی', 'قهرمانان': 'پهلوانان',
};
let src = fs.readFileSync(page, 'utf8');
for (const [a, b] of Object.entries(names)) src = src.replaceAll(`"${a}"`, `"${b}"`).replaceAll(`'${a}'`, `'${b}'`);
const line = start => {
  const i = src.indexOf('\n' + start) + 1;
  if (!i) throw new Error('not in the page: ' + start);
  return i;
};
// from the line that starts with `a` up to the line that starts with `b`
const cut = (a, b) => src.slice(line(a), line(b));
const one = a => src.slice(line(a), src.indexOf('\n', line(a)));
const appsAt = src.indexOf('const APPS=');
const code = [
  src.slice(appsAt, src.indexOf('</script>', appsAt)),
  "const HASH='';const I=()=>'';const FT={};",
  one('const USE='),
  "const apps=APPS.map(([n])=>({t:'app',n,u:USE[n]||0,key:'a:'+n}));const A=Object.fromEntries(apps.map(a=>[a.n,a]));",
  one('const files=').replace('ty:/', 'x:/'),
  cut('const S=(', 'const SB='),
  one('const COLS='),
  one('const spanOf='),
  one('const canZ='),
  one('function pack('),
  one('function bestIndex('),
  cut('const FA=', 'const rin='),
  'let order=[],more={},late=null;',
  cut('function search(raw)', 'const markT='),
  'export{apps,files,sets,search,pack,bestIndex,canZ};export const set=(m,l)=>{more=m;late=l};',
].join('\n');
const p = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));

const queries = [
  'c', 'co', 'code', 'vs', 'vsc', 'visual studio code', 'chr', 'chrome', 'chrmoe', 'crome', 'telegarm', 'tele web', 'res', 'rest', 'restart',
  'shut', 'shu', 'lock', 'loc', 'sleep', 'sle', 'sign out', 'dark', 'light', 'blue', 'bright', 'mouse', 'vpn', 'sound', 'node', 'node.js', 'python 3',
  'iron', 'هقخد', 'زاقخئث', 'sghl', '[cthi', 'دفترچه', 'دفترجه', 'پهلوانان', 'يادداشت', 'فصل ۴', 'فصل 4', 'main.rs', 'camera_test', 'pdf', 'xlsx', 'mus', 'win',
  'windows', 'microsoft', 'wmpl', 'word', 'wrod', 'ps', 'git', 'zzzz', 'q', '64', 'mee', 'no', 'pro', 'desk',
  '2+3*4', '(2+3)^2', '۱۲×۳', '200*15%', '200+10%', '20% of 50', '1/3', '1000000*3', '10/4', '2.5*4', '7+', '87', '2026-12-25', '0912-345-6789', '12 x 3', '1,234*2',
];
const rows = r => r.rows.map((x, i) => {
  const o = { t: x.t, n: x.n };
  if (x.t === 'set') o.id = x.id;
  if (x.t === 'web') o.n = x.q;
  if (x.t === 'more') o.k = x.k;
  if (x.m) o.m = [...x.m].sort((a, b) => a - b);
  if (i && x.gap) o.gap = true;
  return o;
});
const cases = [];
for (const q of queries) {
  p.set({}, null);
  const r = p.search(q);
  cases.push({ q, none: r.none, rows: rows(r) });
}
for (const [q, more, late] of [['win', { app: 1 }, null], ['no', { file: 1, app: 1 }, null], ['main', {}, 'main'], ['doc', {}, 'doc'], ['pro', {}, 'pro']]) {
  p.set(more, late);
  const r = p.search(q);
  cases.push({ q, more: Object.keys(more), late: !!late, none: r.none, rows: rows(r) });
}

// packing: random lists, the cells and the best places the page gives
let seed = 7;
const rnd = n => ((seed = (seed * 48271) % 2147483647), seed % n);
const packs = [];
for (let k = 0; k < 40; k++) {
  const sizes = [...Array(rnd(16))].map(() => [0, 0, 0, 1, 4, 6, 9][rnd(7)]);
  const arr = sizes.map((z, i) => (z ? { t: 'grp', z, i } : { t: 'app', i }));
  const { pos, rows } = p.pack(arr);
  const z = [0, 1, 4, 6, 9][rnd(5)], col = rnd(5), row = rnd(6), near = rnd(arr.length + 1);
  packs.push({ sizes, rows, cells: arr.map(i => pos.get(i)), item: z, col, row, near, best: p.bestIndex(arr, z ? { t: 'grp', z } : { t: 'app' }, col, row, near) });
}
const fixture = {
  apps: p.apps.map(a => [a.n, a.u]),
  sets: p.sets.map(s => [s.id, s.n, s.c, s.k]),
  files: p.files.map(f => [f.n, f.d]),
  cases, packs,
};
const body = Object.entries(fixture).map(([k, v]) => {
  if (!Array.isArray(v)) return JSON.stringify(k) + ':' + JSON.stringify(v);
  return JSON.stringify(k) + ':[\n' + v.map(x => JSON.stringify(x)).join(',\n') + '\n]';
}).join(',\n');
fs.writeFileSync(out, '{\n' + body + '\n}\n');
console.log(cases.length, 'searches,', packs.length, 'packings,', Object.keys(cats).length, 'apps,', body.length, 'bytes');
