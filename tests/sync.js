// Проверка слияния: gjs tests/sync.js (из корня проекта)
const { GLib } = imports.gi;
const Sync = new Function(new TextDecoder().decode(GLib.file_get_contents("ui/sync.js")[1]) + "; return Sync;")();
let bad = 0;
const check = (name, ok) => { if (!ok) bad++; print((ok ? "ok   " : "СБОЙ ") + name); };
const T = (id) => ({ id, title: "t" + id, artist: "a" });
const state = () => ({ favs: [], lists: [], banned: { tracks: [], artists: [] }, versions: {}, stats: {} });
class Device {
  constructor() { this.S = state(); this.doc = Sync.empty(); }
  save(now) { return Sync.stamp(this.doc, this.S, now); }
  full() { return JSON.parse(JSON.stringify({ ...this.doc, stats: this.S.stats })); }
  take(remote) { const m = Sync.merge(this.full(), remote); Object.assign(this.S, Sync.read(m)); delete m.stats; this.doc = m; }
}
const ids = (l) => l.map((t) => t.id).join("");
const meet = (a, b) => { const x = a.full(), y = b.full(); a.take(y); b.take(x); };

{ const a = new Device(), b = new Device();
  a.S.favs = [T("2"), T("1")]; a.save(1000); b.S.favs = [T("3")]; b.save(2000); meet(a, b);
  check("избранное объединяется, новые первыми", ids(a.S.favs) === "321" && ids(b.S.favs) === "321");
  a.S.favs = a.S.favs.filter((t) => t.id !== "2"); a.save(3000); b.S.favs.unshift(T("4")); b.save(3001); meet(a, b);
  check("удаление и добавление на разных устройствах", ids(a.S.favs) === "431" && ids(b.S.favs) === "431");
  check("без изменений ничего не помечается", !a.save(4000) && !b.save(4000));
  a.S.favs.unshift(T("2")); a.save(5000); meet(a, b);
  check("удалённое можно вернуть", ids(b.S.favs) === "2431"); }
{ const a = new Device(), b = new Device();
  a.S.lists = [{ id: "10", name: "Дорога", tracks: [T("1"), T("2")] }]; a.save(1000); meet(a, b);
  a.S.lists[0].tracks.push(T("3")); a.save(2000); b.S.lists[0].name = "В путь"; b.S.lists[0].tracks.shift(); b.save(2500); meet(a, b);
  check("плейлист: имя, добавление и удаление сходятся", a.S.lists[0].name === "В путь" && ids(a.S.lists[0].tracks) === "23" && Sync.same(a.full(), b.full()));
  b.S.lists = []; b.save(3000); meet(a, b);
  check("удалённый плейлист не возвращается", !a.S.lists.length && !b.S.lists.length && !a.save(4000)); }
{ const a = new Device(), b = new Device();
  a.S.stats = { x: { t: T("x"), score: 1, last: 100 } }; b.S.stats = { x: { t: T("x"), score: 2, last: 200 }, y: { t: T("y"), score: 1, last: 50 } };
  a.S.banned.artists = ["кто-то"]; a.S.versions = { v: "alt" }; a.save(1000); b.save(1000); meet(a, b);
  check("история, скрытое и версии", a.S.stats.x.score === 2 && a.S.stats.y && b.S.banned.artists[0] === "кто-то" && b.S.versions.v === "alt");
  a.S.stats = {}; a.doc.cleared = 300; meet(a, b);
  check("«забыть историю» действует везде", !Object.keys(b.S.stats).length); }
{ // Случайные действия на трёх устройствах и обмен в случайном порядке через общий файл
  let x = 11; const rnd = (n) => (x = (x * 16807) % 2147483647) % n;
  let okAll = true;
  for (let round = 0; round < 60; round++) {
    const ds = [new Device(), new Device(), new Device()]; let file = null, now = 1e6;
    const sync = (d) => { if (file) d.take(file); file = d.full(); };
    for (let i = 0; i < 40; i++) {
      const d = ds[rnd(3)], id = String(rnd(8)); now += 10 + rnd(50);
      const k = rnd(6);
      if (k < 2) d.S.favs = d.S.favs.some((t) => t.id === id) ? d.S.favs.filter((t) => t.id !== id) : [T(id), ...d.S.favs];
      else if (k === 2) d.S.lists.push({ id: String(now), name: "n" + now, tracks: [T(id)] });
      else if (k === 3 && d.S.lists.length) d.S.lists[0].tracks = [...d.S.lists[0].tracks.filter((t) => t.id !== id), T(id)];
      else if (k === 4 && d.S.lists.length > 1) d.S.lists.splice(rnd(d.S.lists.length), 1);
      d.save(now); if (rnd(3) === 0) sync(d);
    }
    ds.forEach(sync); ds.forEach(sync);
    const s = ds.map((d) => JSON.stringify(Sync.read(d.full())));
    if (s[0] !== s[1] || s[1] !== s[2] || ds.some((d) => d.save(now + 1000))) okAll = false;
  }
  check("60 случайных сценариев на трёх устройствах сходятся", okAll); }
{ let err; try { Sync.merge(Sync.empty(), { ...Sync.empty(), v: 2 }); } catch (e) { err = e; } check("файл более новой версии не портится", !!err); }
imports.system.exit(bad ? 1 : 0);
