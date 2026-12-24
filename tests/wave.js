// Проверка подбора: gjs tests/wave.js (из корня проекта)
const { GLib } = imports.gi;
const src = new TextDecoder().decode(GLib.file_get_contents("ui/wave.js")[1]);
const Wave = new Function(src + "; return Wave;")();
let bad = 0;
const check = (name, ok) => { if (!ok) bad++; print((ok ? "ok   " : "СБОЙ ") + name); };
let x = 7; const random = () => (x = (x * 16807) % 2147483647) / 2147483647;
const T = (id, artist, title = "песня " + id) => ({ id, artist, title, duration: 200 });
const base = () => ({ favs: [], lists: [], stats: {}, banned: { tracks: [], artists: [] }, start: [], mode: "mix", queue: [] });
const catalog = Array.from({ length: 40 }, (_, i) => T("r" + i, "Артист" + (i % 8)));
const radio = async () => catalog;
const now = 1e12, opt = { now, random };
const share = async (p, artist, n = 200) => {
  let k = 0;
  for (let i = 0; i < n; i++) k += (await Wave.build(p, radio, { ...opt, size: 5 })).tracks.filter((t) => t.artist === artist).length;
  return k / n;
};
async function main() {
  let r = await Wave.build(base(), radio, opt);
  check("без вкусов волна пуста", r.tracks.length === 0);
  const p = { ...base(), favs: [T("f", "Любимый")] };
  r = await Wave.build(p, radio, opt);
  check("полная порция без повторов", r.tracks.length === 10 && new Set(r.tracks.map((t) => t.id)).size === 10);
  check("исполнители не идут подряд", r.tracks.every((t, i) => !i || t.artist !== r.tracks[i - 1].artist));

  const stats = {};
  Wave.learn(stats, T("a", "А"), "finish", now); Wave.learn(stats, T("b", "Б"), "skip", now);
  check("пропуск в 10 раз слабее дослушивания", stats.a.score === 1 && Math.abs(stats.b.score + 0.1) < 1e-9);
  for (let i = 0; i < 50; i++) Wave.learn(stats, T("b", "Б"), "skip", now);
  check("пропуски не опускают ниже -1", Math.abs(stats.b.score + 1) < 1e-9);

  const neutral = await share(p, "Артист1");
  const s1 = {}; Wave.learn(s1, T("z", "Артист1"), "skip", now - 1e9);
  const skipped = await share({ ...p, stats: s1 }, "Артист1");
  const disliked = await share({ ...p, banned: { tracks: [T("z", "Артист1")], artists: [] } }, "Артист1");
  print(`     доля исполнителя: обычно ${neutral}, после пропуска ${skipped}, после дизлайка ${disliked}`);
  check("дизлайк бьёт намного сильнее пропуска", neutral - disliked > 3 * Math.abs(neutral - skipped));

  r = await Wave.build({ ...p, banned: { tracks: [catalog[0]], artists: ["артист2"] } }, radio, { ...opt, size: 40 });
  check("скрытое не возвращается", !r.tracks.some((t) => t.id === "r0" || t.artist === "Артист2"));
  r = await Wave.build({ ...p, favs: [catalog[3], catalog[4]], mode: "new" }, radio, { ...opt, size: 40 });
  check("«Незнакомое» без своих треков", !r.tracks.some((t) => ["r3", "r4"].includes(t.id)));
  r = await Wave.build({ ...p, queue: catalog.slice(0, 20) }, radio, { ...opt, size: 40 });
  check("нет повторов из очереди", !r.tracks.some((t) => +t.id.slice(1) < 20));
  let err; try { await Wave.build(p, async () => { throw "нет сети"; }, opt); } catch (e) { err = e; }
  check("ошибка сети видна", err === "нет сети");
}
const loop = GLib.MainLoop.new(null, false);
main().catch((e) => { bad++; print("СБОЙ " + e + "\n" + e.stack); }).finally(() => loop.quit());
loop.run();
imports.system.exit(bad ? 1 : 0);
